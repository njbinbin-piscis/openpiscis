# 多智能体主控（Orchestrator）生态调研 —— 三方 runtime 协同与 DSH 支持度

> 2026-11-30 调研。目的：为 Step13/14（p3-executor：DSH adapter + 混合池）提供决策依据。
> 调研问题：主流多 agent 主控项目如何协同 Claude Code / Codex / Pi / Hermes 等三方智能体？对 DSH（DeepSeek Harness）的支持有多少？

## 一、结论速览

1. **协同三方 agent 已是红海标配**：Claude Code + Codex 是必接项，Pi / Hermes / OpenCode / Cursor 属于第二梯队长尾，34.6k★ 的 AionUi 已接 20+ CLI agent。
2. **DSH 支持极度稀缺**：全网检索仅找到 **1 个显式接入 DSH 的编排器**（cospan，85★）。主流大厂项目（AionUi/omnigent/happier/LoopForge）**均未接入 DSH** —— 这是空档，也是机会（DSH 288k★ 社区、国内用户基本盘）。
3. **接入协议正在收敛到 ACP（Agent Client Protocol，Zed 发起，JSON-RPC/stdio）**：
   - DSH 官方自带 **`@deepseek-ai/dsh-acp` 桥接层**（stdio JSON-RPC ACP）；
   - Claude Code 有 ACP adapter，Gemini CLI 原生 ACP；
   - OpenClaw 官方 `acpx` 插件用 ACP 统一调度 10+ 编码 agent；
   - AionUi 的 repo topics 含 `acp`；oh-my-opencode 可把任何 ACP agent 变成可委派子智能体。
   - **含义：OpenPiscis 接 DSH 不必自造协议，优先做 ACP client 可一次覆盖 Claude Code/Codex/DSH/Gemini 四家。**
4. **三种集成架构并存**：
   - **子进程 CLI + tmux/pty**（Claude Squad、awslabs/cli-agent-orchestrator）——最简单，但无结构化事件；
   - **ACP stdio JSON-RPC**（OpenClaw acpx、oh-my-opencode、dsh-acp）——结构化、官方背书，**推荐**；
   - **编排器以插件形式反向装进各 harness**（cospan：`claude plugin update` / `codex plugin add` / `dsh plugin add`）——安装体验最好，但各 harness 插件 API 不统一，维护成本高。

## 二、主控项目清单（按 star 排序）

| 项目 | Star | 协同的三方 agent | DSH | Hermes | Pi | 接入方式 |
|---|---|---|---|---|---|---|
| **AionUi**（iOfficeAI） | **34.6k** | OpenClaw、Hermes、Claude Code、Codex、OpenCode + 20+ CLI | ❌ | ✅ | 未见 | Leader 编排 + 自动识别本机 CLI；topic 含 acp |
| **Vibe Kanban** | 18.3k（本项目已知 sunsetting） | Claude Code、Gemini CLI、Codex、Amp | ❌ | ❌ | ❌ | 任务看板分派 |
| **omnigent** | 11.6k | Claude Code、Codex、Cursor、**Pi**、custom | ❌ | ❌ | ✅ | meta-harness，harness 可热插拔 + policy/sandbox |
| **Tencent/LoopForge** | 6.2k | CodeBuddy、Codex、Claude Code | ❌ | ❌ | ❌ | 脚本 + 人工审批门 |
| **21st-dev/1code** | 5.6k（archived） | Claude Code、Codex | ❌ | ❌ | ❌ | 编排层 |
| **sandbox-quantum/switch** | 4.9k | Claude Code、Codex、Gemini、Cursor（Slack/Teams/TG 内） | ❌ | ❌ | ❌ | ChatOps |
| **golutra** | 3.9k | Codex、Claude Code、OpenClaw | ❌ | ❌ | ❌ | 桌面编排平台 |
| **stellarlinkco/myclaude** | 2.8k | Claude Code、Codex、Gemini、OpenCode | ❌ | ❌ | ❌ | workflow |
| **happier** | 2.3k | Codex、Claude Code、OpenCode、**Pi**、Cursor、Grok、Antigravity、Kimi、Qwen 等 13 个 | ❌ | ❌ | ✅ | Web/桌面/移动 E2E 加密客户端 |
| **awslabs/cli-agent-orchestrator** | 1.8k | Claude Code、Kiro、Codex | ❌ | ❌ | ❌ | 隔离 tmux session |
| **open-mercato/cezar** | 1.2k | Claude Code、Codex、OpenCode、**Pi** | ❌ | ❌ | ✅ | 本地/24-7 并行 ADE |
| **hristo2612/jinn** | 329 | Claude Code、Codex、**Hermes**、Grok、Antigravity | ❌ | ✅ | ❌ | 网关 daemon + engine fallback 链 |
| **keli-wen/cospan** | 85 | Antigravity、Codex、Claude Code、**DeepSeek Harness** | ✅ | ❌ | 提及 | 异步委派协议；**以插件装进各 harness**（含 `dsh plugin add`） |

**唯一 DSH 支持者 cospan 的接法**（可直接借鉴）：
```text
DeepSeek Harness (dsh): dsh plugin --profile desktop add 'github:keli-wen/cospan#<tag-or-commit>'
```
即：不改 DSH 本体，利用 DSH「一切皆插件」的架构，把编排逻辑作为 dsh-plugin 注入。

## 三、DSH 侧的对接面（关键事实）

- DSH 官方桥接：**`@deepseek-ai/dsh-acp`** —— 基于 stdio 的 JSON-RPC（ACP）把持久化 harness 暴露给编辑器/编排器（2026-09 已有协议设计文章）。
- DSH 插件生态成熟：`dsh-plugin` topic、社区插件目录、DSH Desktop（anywhere-labs/dsh-desktop，把 Web UI + Host + 插件系统打包成桌面应用）。
- 即 DSH **同时提供两条接入路径**：① ACP stdio（标准协议）；② dsh-plugin（进程内插件）。路径①可与其他三家共用。

## 四、对 Step14（DSH adapter + 混合池）的决策建议

1. **协议选型：ACP 优先**。做 `AcpExecutor`（stdio JSON-RPC client）而非逐家私有 adapter —— 一个实现覆盖 Claude Code / Codex / DSH / Gemini；DSH 侧用官方 `dsh-acp`，Claude Code 用官方 ACP adapter。风险最低、与行业收敛方向一致。
2. **DSH 是差异化卖点而非跟随项**：主流编排器都没接 DSH（唯一接入者仅 85★），而 DSH 社区 288k★、国内基本盘大。OpenPiscis 若首发 DSH 稳定接入，在中文市场有明确叙事。
3. **混合池（hybrid pool）设计参照 omnigent 的 meta-harness 思路**：executor 抽象为可插拔 harness，kernel 侧 Koi 任务路由到 executor（自研 piscis-kernel 或外部 ACP agent），权限/审批走宿主统一门（与 Step7 p1-permission 三档预设对齐）。
4. **降级路径**：ACP 不通时退回「子进程 CLI + 结构化日志解析」（awslabs 模式），保证最小可用。
5. **暂不采用 cospan 的反向插件模式**：安装体验好但依赖每个 harness 的插件 API 稳定性，维护面大；可作为后续增强。

## 五、信息来源

- GitHub 仓库检索（2026-11-30）：`orchestrate claude code codex agents`、`"deepseek harness" claude code codex orchestrator` 排序 by stars。
- 各项目 README：omnigent、cospan、jinn、AionUi（github.com 页面抓取）。
- AionUi 官网 aionui.com、happier.dev、CSDN/腾讯云技术文章（acpx、dsh-acp、AionUi 多代理模式）。
- 本地基线：`engine-upgrade-analysis/COMPETITIVE_RESEARCH_2026-11.md`（DSH=DeepSeek Harness 288k★ 定义）。
