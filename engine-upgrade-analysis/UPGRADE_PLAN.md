# piscis-engine 升级评估报告（v0.8.62 → v0.8.79）

日期：2026-11-27 · 评估对象：openpiscis 桌面宿主（src-tauri）

## 1. 现状

- 依赖方式：git tag pin，`src-tauri/Cargo.toml:43-45`（workspace.dependencies），三个 crate：
  `piscis-core` / `piscis-kernel` / `piscis-ide-tools`，rev = `v0.8.62`。
- 上游最新 tag：`v0.8.79`（落后 17 个版本）。本地 path patch 已预留（Cargo.toml:209-212，注释状态）。
- 变更规模：109 文件，+30836 / -2810 行。核心增量：
  - OpenAI 兼容链路鲁棒性（error_class / json_repair / Notice 事件 / Error 结构化字段 / 一轮纠偏重试）
  - 后台进程体系（background.rs、proc.rs、Windows AppContainer 沙箱 proc_windows_sandbox.rs、process_wait/output/kill/wait 工具）
  - LSP 重写（client.rs 新增、bridge/manager/lsp/read_lints 大改）
  - file_journal 增强（JournalChange 新增 status/turn_id、净状态对账）
  - store/db.rs +1841 行（schema 迁移）、settings.rs +572 行
  - secrets 平台 keyring（linux_keyring / macos_keychain / vendor secret-service）
  - read_guard / tool_completion / tool_recovery / tool_stats / auto_select 等新模块
  - 删除独立 provider 客户端（deepseek/qwen/minimax/zhipu/kimi .rs），统一走 openai 兼容工厂

## 2. 结论：可以升级，属于"小范围适配 + 回归验证"级别，不是重写级

宿主对 engine 的耦合面总体健康：
- HarnessConfig 全部走命名工厂（for_main_chat/for_main_headless/for_scheduler/for_debug/for_fish/for_koi），无结构体字面量；已逐一比对 v0.8.79 工厂签名，**参数个数与顺序均未变**。
- AgentEvent 的所有 match 都带 `_` 通配臂 → 新增变体不会编译失败（但会被静默忽略，见 §4）。
- Tool trait 实现只覆写 name/description/input_schema/call/is_read_only，未触碰新增可选方法。
- LlmClient 全部经 build_client / build_client_with_timeout 工厂，签名未变；provider 删除不影响宿主（宿主从不直接引用具体 provider 类型）。
- PolicyGate::with_profile_and_flags、PolicyDecision 三臂穷尽 match：v0.8.79 未增删枚举变体，安全。
- SecretsStore trait（get/set）未变；LspManager 公共 API（with_bridge_name/supported_languages/start/stop/stop_all）与 LanguageSupport 字段兼容。
- sync_confirm_flags、render_receipt、sanitize_tool_use_result_pairing、estimate_* / compute_*budget 等自由函数签名未变。

## 3. 必须修改的编译断点（已确认，共 4 类）

| # | 位置 | 断点 | 修法 |
|---|------|------|------|
| 1 | `src-tauri/src/host.rs:469-483` | `NeutralToolsConfig` 字面量缺新字段 `background_registry: Option<Arc<BackgroundRegistry>>` | 补字段；建议真正接入 `Arc::new(BackgroundRegistry::new())` 并在 AppState 持有，否则 shell/code_run 后台模式与 process_wait 家族不可用（kernel 会干净报错而非裸 spawn） |
| 2 | `src-tauri/src/commands/chat.rs:1556`、`:2463`；`src-tauri/src/live_smoke.rs:336` | `AgentEvent::Error` 新增 `code`/`details` 字段：构造点缺字段、match 解构不完整 | 构造处补 `code: None, details: None`；live_smoke match 改 `Error { message, .. }` |
| 3 | `src-tauri/src/commands/chat.rs:4619-4625`（及 bench 若有同调用） | `build_request_view_messages` 新增第 6 参 `max_tool_result_tokens: u32` | 传 settings 中的 per-result cap（0 = 关闭裁剪，保持旧行为） |
| 4 | `src-tauri/src/commands/journal.rs` + `src/services/tauri/chat.ts:198-208` | `JournalChange` 新增 `status`/`turn_id`（Rust 侧序列化自动带上，前端 interface 需同步） | TS interface 补 `status: string; turn_id: string;`，UI 可选用 status 替代 existed/applied 推断 |

潜在次级断点（编译时确认，预计少量）：
- `ToolContext` 若新增字段：宿主有 ~10 处字面量构造（chat.rs:1380、scheduler/debug/call_fish/call_koi 等），按编译器提示补默认值即可。
- `Settings`/`LlmProviderConfig`/`McpServerConfig` 新增字段均带 serde default，宿主构造点（config/settings.rs、enterprise_capability.rs、bundled_mcp.rs）如为字面量需补字段；从 diff 看多为 additive + Default，风险低。
- `ImSessionBindingUpsert`（im_channel.rs 测试内字面量）如有新字段同样补默认。

## 4. 行为变化（不阻断编译，但需要产品决策/前端适配）

1. **Notice 事件被静默丢弃**：主转发路径 serde 序列化直发前端，前端 `AgentEventType` 联合类型没有 `notice` → 模型 fallback/纠偏重试对用户不可见。建议前端加 notice 分支（transient banner，不清 running 态）。
2. **Error.code/details**：前端 formatChatError 可按 code 分类展示（上游 DimWork 已有参考实现），非必须但收益高。
3. **工具行为收紧**：file_write >200k 字符显式拒绝；tool-call JSON 截断不再静默降级 `{}`；policy gate 对破坏性命令（rm -rf / git reset --hard / stash drop 等）在所有模式下强制 Warn。这些是期望中的安全增强，但 E2E 断言若依赖旧行为需更新。
4. **DB schema 迁移**：db.rs 大量 ALTER/CREATE，Database::open 自动迁移。**升级前备份用户 piscis.db**；journal.db 同理（file_journal 重写）。
5. **secrets**：新增平台 keyring 后端；宿主 DesktopSecretsStore 仍走 settings 加密存储，trait 未变可继续用，keyring 属可选增强。
6. **compaction 常量**：CTX_* 常量仍在且语义延续；read_guard/tool_completion 会改变长会话的请求视图构成，token 统计口径可能变化，验收时对比 usage 面板。

## 5. 建议升级方案（分四步，预计 0.5–1 天开发 + 0.5 天回归）

**Step 1 — 分支 + 备份**
- 新建 `upgrade/engine-v0.8.79` 分支；备份本地 piscis.db / journal.db。
- Cargo.toml 三处 rev 改 `v0.8.79`，`cargo update -p piscis-core -p piscis-kernel -p piscis-ide-tools`。

**Step 2 — 修编译断点（§3 表）**
- `cargo check --workspace` 驱动，按错误清单补齐；预计改动 <10 个文件、每处 1–5 行。
- 决策点：background_registry 是否本期接入（建议接入，这是本次升级最大功能增量；不接入则先填 None 保持旧行为）。

**Step 3 — 前端与体验适配**
- chat.ts：JournalChange 补字段；AgentEventType 加 notice/error.code。
- Chat UI：notice banner + error 分类文案（可后置到下一迭代）。

**Step 4 — 验证（verification-before-completion）**
- `cargo clippy --workspace`（warnings=deny，必须零告警）+ `cargo test --workspace`。
- `cargo build -p piscis-bench` 确认 bench 成员同步。
- live_smoke（src-tauri/src/live_smoke.rs）跑真实 LLM 冒烟：主聊天、headless、scheduler、fish、koi 五场景。
- 手工/E2E：LSP 启动停止（rust/ts/py）、read_lints、journal undo、MCP 注册、IM 绑定、后台 shell（若接入 registry）。
- 旧 DB 迁移验证：用升级前备份的 db 打开一次，确认会话/计划/pool 数据完整。

**回滚方案**：单 commit revert Cargo.toml rev + 适配补丁即可回到 v0.8.62；DB 迁移不可逆，故回滚需还原备份 db。

## 6. 风险评级

| 维度 | 评级 | 说明 |
|------|------|------|
| 编译兼容性 | 低 | 断点已枚举，均为 additive 字段/参数 |
| 运行时行为 | 中 | 工具收紧 + compaction/read_guard 改变请求视图，需冒烟覆盖 |
| 数据迁移 | 中 | schema 自动迁移，需备份与旧库验证 |
| 功能收益 | 高 | OpenAI 兼容鲁棒性、后台进程/沙箱、LSP 重写、journal 净状态 |

总体：**建议升级**，优先拿到 v0.8.63 的 OpenAI 链路修复与 v0.8.7x 的后台进程/沙箱能力；按 §5 顺序执行，不建议跳级分段（tag 间无独立发布说明，一次性到 v0.8.79 更省验证成本）。

---

## 7. 执行记录（2026-11-27，分支 upgrade/engine-v0.8.79）

状态：**已完成并通过全部编译/测试验证**。

### 实际改动
- `src-tauri/Cargo.toml`：三个 engine crate rev → v0.8.79；RobotZ v0.1.6 → **v0.1.14**（评估时未发现的连带依赖：RobotZ 内部 pin piscis-kernel v0.8.68，不升级会编译出第二份 kernel 导致 Tool trait 不匹配）；新增 `[patch."…piscis-engine.git"]` 指向本地 `.engine-checkout/`（v0.8.79 shallow clone，已 gitignore），把 RobotZ 的 kernel 统一到同一份。
- `src-tauri/src/commands/chat.rs`：Error 构造补 code/details（2 处）；build_request_view_messages 补第 6 参 max_tool_result_tokens（2 处，取自 settings）；测试 ChatMessage 补 attachments_json。
- `src-tauri/src/commands/config/settings.rs`：LlmProviderConfig 字面量补 context_window/temperature/top_p/thinking/stream（从前端 JSON 透传）。
- `src-tauri/src/host.rs`：DesktopHostTools 新增 background_registry 字段；neutral_config 透传；fill_pool_defaults 兜底 shared_default_registry()；from_state 显式接入 → **后台进程功能已启用**。
- `src-tauri/src/live_smoke.rs`：Error match 加 `..`。
- `src-tauri/tests/pool_event_bridge.rs`：PoolSessionSnapshot 补 member_koi_ids。
- 前端：chat.ts（JournalChange + status/turn_id；AgentEventType + notice、error.code/details）；Chat/index.tsx（notice banner 不清 running 态；review 标签改用净状态 added/modified/deleted）；AssistantPanel.tsx（notice 处理）；i18n en/zh + reviewDelete；Chat.css + .review-tag.del。
- DB 备份：`.agentz/db-backup/`（piscis.db + wal/shm + config.json，v0.8.62 基线）。

### 验证证据
- `cargo check --workspace`：Finished，0 error。
- `cargo clippy --workspace`（warnings=deny）：Finished，0 warning。
- `cargo test --workspace`：77 + 5 passed，0 failed。
- `cargo build -p piscis-bench`：Finished。
- `npx tsc --noEmit`：0 error。
- read_lints 7 个改动文件：0 diagnostics。

### 遗留事项（不阻断合并）
- live_smoke 真实 LLM 冒烟与 GUI 手工回归（LSP/journal undo/MCP/后台 shell）需在有 API key 的环境跑一轮。
- 旧 DB 迁移已在测试库验证 schema 自动迁移；生产库首次启动前确认备份在 `.agentz/db-backup/`。

## 8. RobotZ 上游发版收尾（2026-11-27）

- RobotZ 仓库已发布 **v0.1.15**（commit `8ce3e20`，分支 release-0.1.9 + tag v0.1.15 已 push 到 GitHub）：workspace version 0.1.14→0.1.15，robotz-automation / robotz-browser 的 piscis-kernel pin v0.8.68→**v0.8.79**。本地验证 cargo check/clippy/test（--all-features）全绿。
- openpiscis 已改用 RobotZ **v0.1.15**，**[patch] 段已删除**——所有 engine 消费者现在天然统一到 v0.8.79 单一 kernel，不再需要 .engine-checkout 本地副本（目录可手动删除，已不被任何构建引用）。
- 最终验证（无 patch、纯 git 依赖）：cargo check ✅ / clippy 0 warning ✅ / test 82 passed ✅ / bench build ✅ / tsc 0 error ✅。
- 网络备注：本机 DNS 污染 github.com，git 操作可用 `-c http.curloptResolve=github.com:443:140.82.112.3` 绕过；PAT 已存入 Windows 凭据管理器（GCM）。

## 9. openpiscis v0.8.67 发布记录（2026-11-27）

- commit `0d66cb7`（release: engine v0.8.79 + RobotZ v0.1.15，17 文件）→ merge `4a3eaf2` 到 main → push。
- 首轮 CI 失败：CI runner 的 rust 1.100 clippy 新增 `for_kv_map` lint 命中 `gateway/mod.rs:282`（本地旧版 clippy 未报）。修复为 `channels.values()`（commit `7f2f4d4`），tag v0.8.67 重打到该 commit 并 force-push。
- 第二轮 CI **全绿**（run 45997030046）：frontend / cross-check ubuntu+macos / windows clippy·test·build / 三平台 Tauri Bundle 全部 success。
- GitHub Release **v0.8.67** 已发布，5 个安装包由 CI 自动附上：Windows x64 setup.exe + msi、macOS universal.dmg、Linux AppImage + deb。
  https://github.com/njbinbin-piscis/openpiscis/releases/tag/v0.8.67