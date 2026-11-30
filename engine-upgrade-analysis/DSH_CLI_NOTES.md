# DSH CLI 契约核验（Phase 0 产物 + h3 验收）

> 2026-11-30。核验对象：`@deepseek-ai/dsh@0.2.2-rc.5`（npm 官方包，已 npx 拉取到本地缓存直接读源码）+
> `@deepseek-ai/dsh-acp`（ACP 桥）+ `@deepseek-ai/dsh-headless`（无头 one-shot bundle）。
> 回填 `EXECUTOR_PLUGIN_DESIGN.md` §5「Phase 0 必须核验的 dsh CLI 契约」6 项。**风险 R2（协议未知）解除。**

## 0. 结论速览

| # | 设计文档待核验项 | 结论 |
|---|---|---|
| 1 | 无头/单轮模式参数与 stdin 协议 | ✅ `dsh --profile headless "<task>"`；`-` 读 stdin；`--session-id` 续跑 |
| 2 | 最终 assistant 输出位置 | ✅ stdout=最终文本（`--json` 时为 NDJSON 事件流）；stderr=诊断/推理，互不污染 |
| 3 | 退出码语义 | ✅ `0`=completed；`1`=错误/取消/其余；错误行 `dsh: <code>: <message>` 落 stderr |
| 4 | `--cwd` / 模型与 key 注入 | ✅ 无 `--cwd` 参数——**cwd 取父进程 spawn cwd**；key 走环境变量 `DEEPSEEK_API_KEY`（可用 `apiKeyEnv` 配置改名） |
| 5 | 工具执行沙箱参数 | ✅ `--permission-mode`（read-only / workspace-write / danger-full-access）+ `--approval-policy`（ask / never）+ `--add-dir`（追加可写根） |
| 6 | Windows 支持 | ✅ bin 入口有 win32 `realpathSync.native` 分支；包内含 `dsh-win32-process`；**注意 npx `.cmd` shim 与进程树 kill 需按 Tauri 现有模式处理** |

**另有 ACP 路径**（调研建议的首选）：`@deepseek-ai/dsh-acp` = Automation-only ACP server over JSON-RPC stdio，与本清单正交，见 §7。

## 1. 无头模式（Phase 1 adapter 首选形态）

```text
dsh --profile headless "answer one task and exit; the answer goes to stdout and diagnostics to stderr"
echo "task text" | dsh --profile headless            # `-` 或无位置参数时读 stdin
dsh --profile headless --json "task"                 # 机器可读 NDJSON 事件流
dsh --profile headless --session-id <id> "continue"  # 续一个已持久化 Session
```

- 实现包：`@deepseek-ai/dsh-headless`（"one-shot bundle: direct core Agent/Session runner over dsh-base with **no Host, HTTP, or browser layer**"）——正是子进程 adapter 需要的最小面。
- 多词 positional 以空格 join；空任务 + 交互 stdin → usage error。
- launcher 与 app 的关系（`lib/bin-CwxESKe-.js`）：`dsh` 是 **profile 启动器**（`--profile <name>` 起一个 Cordis 插件栈），`headless` 是其中一个 profile；`dsh --help` 打印的是 launcher 自己的 help，各 app 打自己的（`dsh <app> --help`）。
- ⚠️ **踩坑记录**：`npx -y @deepseek-ai/dsh --help` 挂起 >9 分钟无输出——不带 `--profile` 时可能进入默认 profile 的交互/服务循环而非打印帮助。**adapter 一律显式 `--profile headless` 并带任务参数**，不要裸调 `--help` 做探活。

## 2. 输出契约

- 默认：**最终 assistant 文本 → stdout**；provider 推理流 → stderr；诊断 → stderr。
- `--json`：stdout 输出 **newline-delimited run events**（`projectJsonRun`）；错误也变成一行 `{"type":"error","message":"..."}`（JSON 模式下 commander error 被覆写为 JSON 行，退出码仍为 1）。
- 结构化程度：事件流含 cwd、session 事件、最终消息等；**未提交的 provider delta 不上 wire**（与 dsh-acp 同哲学：committed answers only）。→ 宿主解析建议以「stdout 全量 = 答案」为主路径，`--json` 为增强路径。

## 3. 退出码语义（源码 `dsh-headless/lib/index.js`）

```js
io.exit(outcome.reason?.kind === "completed" ? 0 : 1);   // 正常收尾
// fail(): stderr 写错误 → io.exit(1)
// agent/error → 记入 stopErrors，最终 failure 抛出 → exit 1
```

| 退出码 | 含义 | 宿主动作 |
|---|---|---|
| 0 | completed（任务完成） | 读 stdout 答案 → 走正常 merge/审批流 |
| 1 | 错误 / 取消 / usage error / 模型错误 | 读 stderr `dsh: <code>: <message>` → 标记 Koi 失败并重试策略 |

无更多细分码；**区分「用户取消」与「错误」需靠 `--json` 事件流**（`session/prompt` 层面 cancel 与 error 是不同事件）——Phase 1 若要细粒度状态机，启用 `--json`。

## 4. cwd / 模型 / API key 注入

- **无 `--cwd` 参数**：`const cwd = fs === void 0 ? process.cwd() : fs.processPath(await fs.resolve("."))` —— cwd 由**宿主 spawn 子进程时的工作目录**决定 → 宿主直接把 Koi worktree 目录作为子进程 cwd 传入即可（与现有 kill-tree/merge 语义天然对齐）。
- 续跑 `--session-id` 时校验 `header.cwd === cwd`，cwd 不一致直接报错 → **session 与 worktree 绑定，换目录需新 session**（对混合池的 worktree-per-task 模型正好）。
- **API key**：`dsh-llm-deepseek-api-key` 的 `apiKeyEnv` 默认 **`DEEPSEEK_API_KEY`**（`credentialRef`），可通过 profile 配置改名 → 宿主 `llm_provider::resolve` 下发 key 时注入该 env 即可。
- 模型选择：headless 支持 `--session-id` 续跑时的模型/agent-preset 记录；新 session 模型由 profile 配置（`provider`/`model`，ACP composition 中为必填）。
- **多 provider 能力（2026-11-30 补充核验）**：默认 bundle 同时携带 `dsh-llm-pi-ai`（“pi-ai-backed multi-provider adapter”），README 明确支持 **OpenAI-compatible 网关与自托管端点**（hand-declared gateway，endpoint/protocol/model 全可声明，`apiKeyEnv` 按请求解析，无需重启）；与 `dsh-llm-deepseek` 可共存（路由名不冲突）。→ **DSH 不绑 DeepSeek 官方 API**：宿主可把现有 openpiscis LLM 配置（如 dimrouter 的 `custom_base_url` + key + model）声明成一条 gateway 路由复用，验收不再需要单独的 `DEEPSEEK_API_KEY`（默认的 `dsh-llm-deepseek` 直连才需要）。

## 5. 沙箱与审批（对应风险 R1）

```text
--permission-mode <preset>   read-only | workspace-write | danger-full-access（另有 custom / auto 两个规范预设）
--approval-policy <policy>   ask | never        # never = 自动拒绝需审批的动作
--add-dir <path>             追加可写绝对路径（repeatable，需 profile 的 sandbox-policy 行显式允许）
```

- 源码 `dsh-permission-presets`：`preset: z.enum(["read-only","workspace-write","danger-full-access"])`；`AUTO_PRESET = "auto"`（`sandbox: "danger-full-access"` 的实验性逐调用审查预设）。
- `--approval-policy never` + `--permission-mode workspace-write` = **无人值守子进程模式**，对应宿主 PolicyGate 放行后的执行态；`ask` 模式下审批走 `session/request_permission`（ACP）或 headless 的用户审批插件。
- ⚠️ R1 仍然成立但**可控**：DSH 侧沙箱是独立于宿主 PolicyGate 的第二道闸；adapter 需把宿主三档权限映射到 `--permission-mode`（read-only→read-only，workspace-write→workspace-write，full→danger-full-access），并在文档中声明「DSH 内部还有一层沙箱，两层取更严者」。

## 6. Windows 支持

- `lib/bin.js`：`process.platform === "win32" ? pathToFileURL(realpathSync.native(...))` —— 官方处理了 Windows 入口。
- 包内存在 `@deepseek-ai/dsh-win32-process`、`dsh-pwsh-local`/`dsh-pwsh-sandbox`、`dsh-sandbox-windows-acl` → Windows 进程与 shell 有专门实现。
- 宿主侧注意：`npx` 在 Windows 是 `npx.cmd` shim，spawn 需 `shell:true` 或直接定位 `node_modules/.bin/dsh.cmd`；进程树 kill 沿用宿主现有 CREATE_NO_WINDOW/JobObject 模式（注意 clippy `disallowed_methods` 白名单）。

## 7. ACP 路径（调研建议首选，与 headless 二选一或并存）

`@deepseek-ai/dsh-acp`（0.2.2-rc.5，仓库 `packages/acp/acp`）：

- **Automation-only ACP server over JSON-RPC stdio**；依赖 `@agentclientprotocol/sdk@0.25.1`。
- 方法面：`initialize`（baseline-only，无 image/audio/MCP 能力）、`session/new`（绝对 cwd；`additionalDirectories`/`mcpServers` 非空则 reject）、`session/prompt`（文本拼接、单飞、等 agent idle）、`session/cancel`、`session/update`（仅 `agent_message_chunk`，committed 文本）、`session/request_permission`（一次性 allow/reject，**客户端可自动应答**）。
- 生命周期：**connection 拥有全部 session**，断连即整体释放；无 per-session close；不支持 load/list/resume/fork。
- 局限（对齐度检查）：无 live progress/reasoning/tool 活动上 wire；token 上限结束不映射为 prompt 级 stop reason（一律 `end_turn`）。
- 运行：`pnpm run demo:acp`（仓库内）；父 harness 可经 `dsh-subagent-acp` spawn；**其他 ACP client 只需实现上述 core methods**。

**Phase 1 建议**：主路径 = headless one-shot（简单、退出码清晰、stdout 即答案，与现有 kill-tree/merge 流程同构）；ACP 作为 Phase 2 演进（需要流式进度/统一 Claude Code·Codex·DSH 三家协议时再上，参照 `ORCHESTRATOR_RUNTIME_LANDSCAPE.md` §4）。

## 8. 信息来源

- 本地 npx 缓存源码直读：`E:\Nodejs\cache\_npx\1e7f6d9597241db0\node_modules\@deepseek-ai\{dsh, dsh-headless, dsh-user-approval, dsh-permission-presets, dsh-llm-deepseek-api-key, dsh-acp}`（版本均 0.2.2-rc.5，dsh-acp dist-tags latest=0.0.1-rc.1 / next=0.2.2-rc.5 / alpha=0.2.3-alpha.3）。
- npm registry：`npm view @deepseek-ai/dsh`（bin: `dsh`→`lib/bin.js`）、`npm view @deepseek-ai/dsh-acp`（README 全文）。
- `dsh-headless` README 描述与 `startup.js`/`index.js` 源码（退出码、输出、参数）。

## 9. h3 真实验收（2026-11-30，PONG 通过）

**结论：DSH 可完全复用 openpiscis 自己的 LLM 配置，不需要 DEEPSEEK_API_KEY。**

验收链路（`engine-upgrade-analysis/dsh_acp_probe.py`，stdio newline-JSON-RPC 驱动）：
`initialize` ✓ → `session/new` ✓（模型选择器显示 `[openpiscis, qwen4-max]`）→ `session/prompt` ✓ → `agent_message_chunk: "PONG"` → `usage_update 6488/131072` → `stopReason: end_turn`。

落地形态（配置三件套）：
1. **profile** = `$DSH_HOME/profiles/acp/{package.json, cordis.patch.yml}`；`package.json` 的 `dsh.profile.bundles = ["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-acp-app"]`。
2. **cordis.patch.yml 用户层**（bundle 之后应用）：
   - `- id: acp` 覆盖 `provider/model`（bundle 默认 `deepseek-official`）；
   - `- id: llm-pi-ai` **id-merge** 进 base 已挂的休眠 pi-ai 条目（勿 insert 第二实例——会报 `amazon-bedrock already declared`），`providers.<route>` 提供 `apiKeyEnv` / `api: openai-completions` / `baseURL` / `models`。
3. **key 注入**：`apiKeyEnv` 指向的环境变量由 spawn 方注入——openpiscis config 里的 key 是 `SecretStore.encrypt_hex`（ChaCha20-Poly1305，主密钥在 `<app_data>/.secret_key`，DPAPI 包裹）；**宿主进程内存里本就有明文 settings，直接注入即可，无需解密**；外部工具需 DPAPI+ChaCha 解（probe 已实现）。

坑：profile 文件必须 UTF-8 **无 BOM**（PS5.1 `-Encoding utf8` 带 BOM 会让 `JSON.parse` 挂）；`session/new` 必填 `mcpServers`（可 `[]`）；npx 缓存安装可能不完整（缺包），用 `npm i @deepseek-ai/dsh@<ver>` 装完整运行时（验收用 `engine-upgrade-analysis/dsh-runtime`）。
