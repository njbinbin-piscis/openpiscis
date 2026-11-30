# Koi Executor 插件化设计（P3 Step13）

> 状态：**已批准（2026-11-30 用户确认），进入实现（Step14）；首接路径 = ACP 通用 client**
> 日期：2026-11-29 ｜ 更新：2026-11-30（Phase 0 核验 + ACP 路径决策）｜ 关联：`ROADMAP.md` P3、`COMPETITIVE_RESEARCH_2026-11.md:111,127`
> 前提：P0 协同审计（`COLLAB_AUDIT.md`）+ P1/P2 已证明自有闭环可靠（v0.8.73 发版绿）。
> 依据：`DSH_CLI_NOTES.md`（Phase 0 产物）、`ORCHESTRATOR_RUNTIME_LANDSCAPE.md`（竞品与协议收敛调研）。

---

## 1. 目标与非目标

**目标**：让 Koi 的执行器可插拔 —— 同一个鱼池里，Koi 既可以是原生 piscis-engine agent，也可以是外部 runtime（首选 DeepSeek Harness / DSH，其次 Claude Code、Codex）跑出来的进程。派发、监督、审批、合并、产物登记、IM 事件全部复用现有链路。

**非目标（本期不做）**：
- 反向兼容 dsh-plugin 生态（把 DSH 插件装进鱼池当工具）——那是 `COMPETITIVE_RESEARCH:84` 的另一条路径，独立立项。
- 改变 engine 的 coordinator / 合并门 / 事件协议。
- GUI 全面改造（本期只加最小配置入口）。

## 2. 现状盘点（关键事实）

| 事实 | 位置 |
|---|---|
| **executor trait 已存在**：`SubagentRuntime { spawn_koi_turn, cancel_koi_turn, wait_koi_turn }`，coordinator 不感知实现（注释明言 "CLI/eval can opt into subprocess isolation"） | `.engine-checkout/piscis-core/src/host.rs:713-722` |
| 注入钩子已就绪：`HostRuntime::subagent_runtime() -> Option<Arc<dyn SubagentRuntime>>` | `piscis-core/src/host.rs:180-205` |
| 唯一实现：`DesktopInProcessSubagentRuntime`（进程内 spawn agent loop） | `src-tauri/src/runtime/koi.rs:29-79` |
| 工厂硬编码 in-process：`build_subagent_runtime(app)` | `src-tauri/src/pool/bridge.rs:85-87` |
| 一轮执行的输入契约 `KoiTurnRequest { pool_id, koi_id, session_id, todo_id, system_prompt, user_prompt, workspace, task_timeout_secs, extra_tool_profile, extra_system_context }` | `piscis-core/src/host.rs:649-677` |
| 输出契约 `KoiTurnOutcome { handle, exit_kind, response_text, error, exit_code }`，`KoiTurnExit { Completed, Cancelled, TimedOut, Crashed }` | `piscis-core/src/host.rs:691-711` |
| **监督在 runtime 之外**：认领（try_claim）、超时（tokio select+sleep 合成 TimedOut）、重试、终态收敛（complete/needs_review/block）、`PoolEvent` 全在 coordinator | `piscis-kernel/src/pool/coordinator.rs:185-242,360-391,797-840` |
| worktree setup/cleanup + 分支名 `koi/<safe>-<8id>` 也在 coordinator（runtime 只拿到 `workspace` 路径） | `coordinator.rs:257-348`、`pool/git.rs:137-150,237-293` |
| 合并门按 `todo.git_branch` + `integration_status` 走，与 executor 无关 | `commands/pool/board.rs:200-227`、`pool/services.rs:1918-1965` |
| prompt 组装（org_spec/记忆/skill 绑定/board state）在 **runtime 实现内部**，不在 coordinator | `src-tauri/src/runtime/koi.rs:188-198`、`runtime/koi_prompt.rs:34-197` |
| per-Koi LLM override 结构 `KoiDefinition.llm_provider_id` / `LlmProviderConfig` | `piscis-core/src/models.rs:101-118`、`kernel/store/settings.rs:49-83` |
| DSH = DeepSeek Harness（`deepseek-ai/deepseek-harness`，npm `@deepseek-ai/dsh`，288k★，Cordis 一切皆插件，Node CLI `npx @deepseek-ai/dsh` 一行跑） | `COMPETITIVE_RESEARCH_2026-11.md:44,139` |

**结论**：插件化的正确切面**已经存在**——不需要新造 trait，只需要 (a) 第二个 `SubagentRuntime` 实现、(b) 工厂分派、(c) 语义补齐与配置。

## 3. 设计总览

```
coordinator::execute_todo_turn (engine, 不改)
   │  KoiTurnRequest（含 workspace = 已建好的 worktree）
   ▼
HostRuntime::subagent_runtime()                ← 注入点（piscis-core）
   │
   ├─ DesktopInProcessSubagentRuntime          ← 现有（native 默认）
   │     └─ assemble_koi_task_system_prompt → run_agent_headless → AgentLoop
   │
   └─ RoutingSubagentRuntime (新增, 宿主侧)    ← 按 resolve_executor 分派
         ├─ native → DesktopInProcessSubagentRuntime
         └─ acp    → AcpSubagentRuntime (新增)  ← Step14 主体（用户选定路径）
               └─ spawn `dsh --profile acp` 子进程
                  → newline-JSON-RPC over stdio（initialize → session/new → session/prompt）
                  → 收集 committed 文本 → KoiTurnOutcome
   │
   ▼
coordinator 记录结果 / needs_review / merge 门 / PoolEvent / IM  —— 全部复用（不改）
```

配置分派（新增）：

```rust
// src-tauri/src/runtime/executor.rs（新文件）
pub enum ExecutorKind { Native, Acp }            // 未来: ClaudeCode, Codex, ...（同为 ACP client）

pub struct AcpExecutorConfig {
    pub command: String,        // 默认 "npx"（或绝对路径 dsh / node）
    pub args: Vec<String>,      // 默认 ["-y", "@deepseek-ai/dsh", "--profile", "acp"]
    pub extra_env: Vec<(String, String)>,  // DEEPSEEK_API_KEY 等（llm_provider::resolve 下发）
    pub provider: Option<String>,          // dsh-acp 的 provider/model 配置（经 --patch/配置注入）
    pub model: Option<String>,
    pub auto_approve: bool,     // session/request_permission 自动应答策略（对齐宿主三档权限）
}

// 分派优先级：Koi 级 override > pool 级配置 > 全局默认(Native)
pub fn resolve_executor(koi: &KoiDefinition, pool: &PoolSession) -> ExecutorKind;
```

- `build_subagent_runtime` 改为**按 Koi 动态分派**：`SubagentRuntime::spawn_koi_turn` 已带 `koi_id`，工厂返回一个**路由器**（`RoutingSubagentRuntime`），内部按 `resolve_executor` 把 turn 转发给 in-process 或 ACP 实现——coordinator 与 engine 零改动。
- 配置存储：复用 engine `Settings`（宿主 `settings.rs` 白名单扩展 `acp_*` 字段）+ `KoiDefinition` 加可选 `executor_kind: Option<String>`（engine schema 加列，走下次 engine 窗口；**Phase 1 只做 pool/全局级配置规避 engine 改动**，已获用户确认）。

## 4. 语义映射（native → 外部 runtime）

| 维度 | native（现状） | DSH subprocess | 结论 |
|---|---|---|---|
| 派发 | coordinator → runtime | 同左，只换实现 | 复用 |
| prompt | runtime 内 `assemble_koi_task_system_prompt`（6 层协议 + 记忆 + skills 绑定） | **复用同一函数**（宿主函数可直接调），把组装后的 system/user prompt 作为子进程输入 | 需抽取共享；DSH 的系统提示词槽位映射见 §6 |
| 工具 | `build_registry_for_scene(KoiTask)` + `PolicyGate` 权限门 | DSH 自带工具执行，**绕过 PolicyGate** | ⚠ 风险 R1，缓解见 §7 |
| workspace | in-process 直接用 | `cwd = KoiTurnRequest.workspace`（coordinator 已建好 worktree） | 复用；分支纪律靠 prompt 约束 + 事后 merge 门 |
| 产物提交 | agent 自己 `git commit`（cleanup_worktree 再兜底 add -A） | 同左：子进程在 workspace 内 commit；cleanup 兜底不变 | 复用 |
| 结果回执 | `AgentLoop::run` 返回消息 → response_text | 解析 dsh 输出（协议待核验）→ response_text | **Phase 0 核验点** |
| exit 映射 | `KoiTurnExit` | 进程 exit 0→Completed；被 kill→Cancelled；超时 kill→TimedOut；崩溃/协议错→Crashed | 直接映射 |
| 超时/取消 | coordinator select+sleep → `cancel_koi_turn` | `cancel_koi_turn` = kill 子进程树（Windows `taskkill /T`，Unix 进程组） | 需实现 |
| 认领/重试/终态 | coordinator | 不变 | 复用 |
| needs_review → merge | `review_koi_todo` → `merge_todo_branch`（按 `git_branch`） | 不变——只要 DSH 在 workspace 分支上提交 | 复用 |
| 产物 → Artifacts 面板 | 提示词 Deliverables → `artifact_submit` | 同一提示词段随 prompt 下发（见 §5） | 复用 |
| 记忆/知识库 | prompt 注入 + memory plugin 写回 | prompt 注入照旧；**写回**（memory consolidation）只覆盖 native 会话——外部 turn 的记忆回写 Phase 2 再评估 | 部分复用 |
| IM/事件 | coordinator → `DesktopEventSink` → fan_out | 不变 | 复用 |
| 监督心跳 | watchdog / `task_timeout_secs` / recovery | 不变（超时即 kill 子进程） | 复用 |

## 5. ACP adapter 最小契约（Phase 1，已核验）

> **Phase 0 结论（2026-11-30）**：ACP 路径可行，且优于 headless one-shot（流式 chunk、会话内多轮、审批可编程应答）。核验事实来自 `DSH_CLI_NOTES.md` §7 与 npx 缓存源码直读。

```rust
// src-tauri/src/runtime/acp.rs（新）
pub struct AcpSubagentRuntime { cfg: AcpExecutorConfig, inflight: ... }

#[async_trait]
impl SubagentRuntime for AcpSubagentRuntime {
    async fn spawn_koi_turn(&self, req: KoiTurnRequest) -> Result<KoiTurnHandle> {
        // 1. spawn `npx -y @deepseek-ai/dsh --profile acp`（cwd = req.workspace，env 含 DEEPSEEK_API_KEY）
        // 2. stdio newline-delimited JSON-RPC：initialize → session/new { cwd: workspace }
        // 3. session/prompt：user_prompt + 同源 system prompt（组装函数与 native 共享）
        // 4. 后台任务读 session/update 收集 agent_message_chunk → response_text
        // 5. session/request_permission 按 auto_approve/宿主权限档自动 allow/reject
        // 6. 返回 handle { turn_id, session_id, child_pid }
    }
    async fn cancel_koi_turn(&self, h: &KoiTurnHandle) -> Result<()> {
        // session/cancel（优雅）+ 超时/强退则 kill 进程树
    }
    async fn wait_koi_turn(&self, h: &KoiTurnHandle) -> Result<KoiTurnOutcome> {
        // prompt 响应 stopReason: end_turn→Completed / cancelled→Cancelled；
        // 进程崩溃/协议错→Crashed；coordinator 层超时→TimedOut（select+sleep 不变）
    }
}
```

**已核验的 ACP 契约（dsh-acp 0.2.2-rc.5，源码 + README 直读）**：

| 项 | 事实 |
|---|---|
| 启动 | `dsh --profile acp`（launcher 零选项，serve ACP until stdin EOF；`exitOnStdinEnd` 绑定生命周期） |
| framing | **newline-delimited JSON-RPC**（SDK `LineBuffer` 按 0x0a 分割，非 LSP 的 Content-Length） |
| 方法面 | `initialize`（baseline-only 能力）、`authenticate`（no-op）、`session/new`（绝对 cwd；`additionalDirectories`/`mcpServers` 非空 reject）、`session/prompt`（文本拼接、单飞、等 idle）、`session/cancel`、`session/update`（仅 committed `agent_message_chunk`）、`session/request_permission`（一次性 allow/reject，**客户端可自动应答**） |
| stopReason | `end_turn`（含 token-limit 结束——不映射为 prompt 级错误）/ `cancelled`（cancel/dispose/被拒 prompt） |
| 限制 | fresh sessions only（无 load/list/resume/fork）；无 image/audio/MCP；无 live progress/reasoning（committed only）；connection 拥有全部 session，断连整体释放 |
| 配置 | `provider`/`model` 两个 config 字段（runnable composition 必填）；key 走 `DEEPSEEK_API_KEY` env |
| SDK | `@agentclientprotocol/sdk`（ACP = JSON-RPC 标准化编辑器↔agent 协议，Zed 发起） |

**Phase 1 取舍**：不引 npm SDK（Rust 侧手写最小 client：newline JSON-RPC + 6 个方法），因为 dsh-acp 只暴露 core methods；`--json` 事件流与 headless 路径保留为备选（`DSH_CLI_NOTES.md` §1-3）。

## 6. 适配矩阵

| 能力 | Native | DSH via ACP (Phase1) | Claude Code (ACP, Phase3+) | Codex (Phase3+) |
|---|---|---|---|---|
| spawn 形态 | 进程内 AgentLoop | `npx dsh --profile acp` 子进程 | `claude --acp`（官方 ACP adapter） | 官方/社区 ACP 桥 |
| 协议 | 内部类型 | **ACP newline-JSON-RPC（已核验）** | 同一 ACP client 复用 | 同 |
| prompt 注入 | 6 层协议+记忆+skills | 同源 prompt 下发 | 同左（CLAUDE.md 映射待评估） | 同左 |
| 工具/权限 | PolicyGate 全控 | DSH 自治沙箱 + `session/request_permission` 自动应答（两层取更严，R1） | `--permission-mode` 部分可控 | sandbox 参数部分可控 |
| 取消/超时 | cancel token | `session/cancel` + kill 进程树兜底 | 同 | 同 |
| worktree/合并门 | ✓ | ✓（session/new cwd = worktree） | ✓ | ✓ |
| 产物/artifact | ✓ | ✓（同提示词段） | ✓ | ✓ |
| 记忆写回 | ✓ | Phase2 | Phase2 | Phase2 |
| 落地顺序 | 现状 | **Step14 首选（用户选定）** | Phase3+（同一 client 扩展） | Phase3+ |

## 7. 风险清单

| # | 风险 | 等级 | 缓解 |
|---|---|---|---|
| R1 | 外部进程绕过 PolicyGate/审批弹窗，直接在 workspace 外执行命令 | **高** | Phase1 仅允许 pool 配置显式开启（opt-in）+ workspace cwd 约束 + prompt 明示边界 + 审计日志记录子进程命令行；Phase2 评估 OS 级沙箱（Windows Job Object / macOS seatbelt） |
| R2 | dsh CLI 契约未知（无头参数/输出格式/退出码） | ~~高~~ **已解除** | Phase 0 完成，见 `DSH_CLI_NOTES.md`（headless + ACP 双路径均已核验） |
| R2b | ACP 协议实现偏差（framing/方法面/stopReason） | 中 | 已核验 newline-JSON-RPC + 6 core methods；`dsh-acp` 只需 baseline 能力，客户端手写面小；mock ACP server 集成测试覆盖 |
| R3 | 外部 agent 不遵守分支纪律（在 workspace 外改动 / 不 commit） | 中 | prompt 约束 + `cleanup_worktree` 兜底提交 + merge 门天然拒绝脏分支 |
| R4 | 输出解析脆弱（日志污染、流式截断） | 中 | 优先找 dsh 官方"最终结果"通道；解析失败 → `Crashed` + 保留原始输出到 pool 消息（可观测） |
| R5 | Windows 进程树 kill 不净（npx → node → dsh 层级） | 中 | Job Object / `taskkill /T /F`；集成测试覆盖 |
| R6 | 双 runtime 的成本/超时语义不一致（DSH 内部重试 vs coordinator 重试叠加） | 低 | `max_auto_retries` 对外部 executor 降为 1，DSH 内部重试关闭（参数核验后） |
| R7 | engine schema（executor_kind 列）引发 RobotZ rev 连锁 | 低 | Phase1 规避：只用 pool/全局配置；Koi 级 override 等下次 engine 窗口 |
| R8 | 记忆/知识库只读不写，外部 Koi 长期失忆 | 低 | Phase2 把 response_text 回灌 memory consolidation（已有 scheduler 通道） |

## 8. 分阶段实施（对应 Step14+）

- **Phase 0（核验，已完成 2026-11-30）**：headless + ACP 双路径契约 → `DSH_CLI_NOTES.md`；ACP 可行性确认，用户选定 ACP 为首接路径。
- **Phase 1（最小闭环，Step14 主体）**：`AcpSubagentRuntime`（newline-JSON-RPC client + 6 methods）+ `RoutingSubagentRuntime` 工厂分派 + Settings `acp_*` 配置（opt-in）+ prompt 共享抽取。验收：手动配置后，一个真实 Koi todo 由 `dsh --profile acp` 进程执行、结果回执、`needs_review` → `review_koi_todo` → merge 成功。
- **Phase 2（监督/产物补齐）**：kill tree 兜底、审计日志、artifact_submit 提示词对齐、记忆回灌、Settings UI（executor 选择）。
- **Phase 3（混合池回归 + 发版）**：`collab_e2e.rs` 扩展——同一池 native Koi + acp Koi 并行（depends_on 跨 executor 串行、needs_review 审批、冲突合并）；全量测试绿 → **v0.9.0**。

## 9. 测试与验收映射（Step14）

| Step14 验收 | 覆盖方式 |
|---|---|
| 一个 DSH Koi 完成真实任务并经审批合并 | Phase 1 手动 e2e（录屏/日志入执行记录）+ mock dsh 脚本集成测试 |
| 混合池回归 | `collab_e2e.rs` 新 scenario：`RoutingSubagentRuntime` 注入 stub 外部 runtime（协议层 mock），断言认领/超时/needs_review/merge/事件全链 |
| 全量测试绿 | clippy / cargo test / fmt / tsc / vitest 基线不变 |

## 10. 决策记录（2026-11-30 用户确认）

1. **设计批准**：进入 Step14 实现。
2. **首接路径 = ACP 通用 client**（非 headless one-shot）：一个 client 覆盖 DSH/Claude Code/Codex/Gemini，与行业协议收敛方向一致（见 `ORCHESTRATOR_RUNTIME_LANDSCAPE.md` §4）。
3. R1 安全边界：接受 Phase1「opt-in + prompt 约束 + 权限档自动应答」软边界（OS 沙箱列 Phase2+）。
4. 配置层级：Phase1 只做 pool/全局级（免 engine 改动），Koi 级 `executor_kind` 推迟到 engine 窗口。
5. 无降级需求（ACP 契约已核验通过，无需 Claude Code 兜底）。
