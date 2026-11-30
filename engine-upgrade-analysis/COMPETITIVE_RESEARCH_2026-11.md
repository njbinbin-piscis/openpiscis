# OpenPiscis 竞品调研与 Harness 工程借鉴分析

日期：2026-11-28 · 调研方式：web 检索 + 官方 README/文档抓取 + 本仓库 git 历史核对

---

## 一、开源后进展的事实核对（git 历史）

| 月份 | commit 数 | 说明 |
|---|---|---|
| 2026-02 | 4 | 初始 Rust 实现（阶段1-7）+ NSIS 打包 |
| 2026-03 | 109 | 开源冲刺期 |
| 2026-04 | 70 | 持续迭代 |
| 2026-05 | 111 | 峰值 |
| 2026-06 | 66 | 收尾 |
| **2026-07 ~ 10** | **0** | **四个月完全停滞** |
| 2026-11 | 12 | 本次会话恢复：engine v0.8.79 升级、v0.8.67~70 四连发、时间线/任务合并视图 |

结论：用户判断准确——**3~6 月密集开发后，7~10 月零提交**。而同期外部生态发生了范式级变化（见第四节），OpenPiscis 的架构假设停留在上半年。

## 二、竞品全景（按定位分四类）

### A. 个人 AI 助理 / Agent Harness（与 OpenPiscis 的"鱼池+Koi"最接近）

| 项目 | Stars | 技术栈 | 多智能体形态 | 关键能力 |
|---|---|---|---|---|
| **CowAgent**（zhayujie，原 chatgpt-on-wechat） | **48.1k** | Python，一行安装/Docker/桌面端 | 多 Agent 团队：各自角色/模型/技能/知识，共享会话内协作 | 三层记忆（context→daily→core）+ Deep Dream 蒸馏；知识自动整理成 Markdown wiki + 知识图谱；**Self-Evolution 自动复盘改进技能**；Skill Hub 一键装技能；9+ IM 渠道；iOS/Android/鸿蒙 App；v2.3.0（2026.11.25）月更节奏 |
| **OpenClaw**（Peter Steinberger → 基金会） | 极高（页面 958KB，生态最大） | Node/TS，自托管 Gateway | 多智能体路由：按 agent/工作区/发送者隔离会话 | 单 Gateway 接 20+ 聊天渠道；ClawHub 插件市场；macOS App + iOS/Android 节点（Canvas/相机/语音）；Web Control UI；非营利基金会治理，MIT |
| **LobsterAI**（网易有道） | ~6k+ | Electron + **内置 DSH 运行时** | Cowork 会话 + 套件/技能/DSH 插件扩展 | **国内大厂首个 100% 开源桌面 Agent**；Office 原生实时协同编辑（docx/xlsx/pptx）；SQLite 调度器定时任务；微信/企微/飞书/钉钉/QQ/TG/Discord 远程派活；权限预设（read-only/workspace-write/full）+ 交互审批；默认禁上游遥测；微软商店上架 |

### B. 多智能体协作 OS / 编排层（与 OpenPiscis 的"协作页"直接对标）

| 项目 | Stars | 技术栈 | 核心差异 |
|---|---|---|---|
| **OpenAgents Workspace**（openagents-org） | 4.5k | Python 服务端 + 桌面 launcher（MIT）+ npm connector | **"协作 OS"**：人+Agent 同 workspace，threads/issues/共享浏览器/routines；**不自研 runtime，而是连接你已有的 30+ 种 agent**（Claude Code、Codex、OpenCode、Gemini CLI、Cursor、DeepSeek Harness、OpenClaw、Kimi、Qwen…）；设备配对码接入；成果审阅流（draft→review→approve）；移动端随时回复；Apache-2.0，4395 commits，v1.1 |
| **Vibe Kanban**（BloopAI） | **28.8k** | **Rust + React**（与 OpenPiscis 同栈！） | 看板规划 → 每任务一个 workspace（branch+terminal+dev server）→ diff 内联评论回传 agent → 内置浏览器预览；切换 10+ coding agents；**已宣布 sunsetting**——纯编排层被上游 harness 原生能力挤压的警示案例 |
| **Conductor**（conductor.build） | 闭源 | Mac App | 并行 Claude Code 实例，每个隔离 worktree；已转 cloud multiplayer |
| **AgentMesh**（MinimalFuture / google/agentmesh 同名不同物） | 中小 | Java/Spring 或 Python SDK | 多 Agent 通信协议 + 任务规划框架，偏后端基础设施 |

### C. Coding Agent 本体（harness 内核，OpenPiscis kernel 的直接参照系）

| 项目 | Stars | 要点 |
|---|---|---|
| **DeepSeek Harness (dsh)** | **288k**（36k forks，28972 commits） | 2026.8.13 发布即爆红。**"一切皆插件"**：基于 Cordis 框架（时空可组合性编程范式），模型适配器/工具注册/会话日志/主循环全部可配置替换；`npx @deepseek-ai/dsh` 一行跑；Web UI + Desktop（Make targets）；`dsh-plugin` topic 插件生态 + 社区插件目录；developer preview 快速迭代；MIT |
| **OpenCode**（anomalyco/sst） | 高 | 终端 TUI + **桌面 App + 手机** + SDK；75+ LLM provider；100% 开源免费 |
| **OpenAI Agents API**（2026.9.10 公测） | — | **把 Codex 背后的 harness 作为 API 开放**：调度框架/沙箱/基础设施产品化输出，任何开发者可调用——harness 本身成为云服务的标志事件 |
| Hermes Agent / Pi / NanoClaw / OpenWorker 等 | 中小 | OpenAgents 支持列表里的长尾 runtime，说明 runtime 已高度商品化 |

### D. 桌面聚合控制台（与 OpenPiscis 的 IDE 壳最像）

| 项目 | Stars | 要点 |
|---|---|---|
| **WeSight**（freestylefly/苍何） | 978 | Electron + React + TS；**一键安装/复用 Claude Code、Codex、Kimi Code、OpenClaw、Hermes、OpenCode、Qwen Code、DeepSeek-TUI + 内置 runtime**；可视化 chat/tools/files/IM/skills/model routing/runtime metrics；签名公证 mac + win 安装包；SQLite 本地存储；渲染进程禁 Node、敏感操作走主进程 IPC、工具执行前权限请求 |

## 三、OpenPiscis 现状 vs 竞品：差异与差距

### OpenPiscis 独有/领先的设计（应保留并放大）
1. **Rust/Tauri 原生桌面 + 自研 kernel（piscis-engine）**：比 Electron 系（LobsterAI/WeSight/CowAgent 桌面端）内存/体积占优；与 Vibe Kanban 同栈但后者已退场。
2. **鱼池（pool）隐喻的多智能体协同**：Piscis 主管 + Koi 成员 + todo 看板 + depends_on 串行波次 + worktree 隔离 + 分支合并审查——这套**监督式协作闭环**比 CowAgent 的"共享会话多 Agent"更工程化，接近 OpenAgents 的 threads+review 但完全本地。
3. **IDE 深度集成**：Monaco/LSP/journal undo/Git 面板/搜索——竞品中只有 WeSight 部分覆盖，OpenAgents/Vibe Kanban 都靠跳转外部编辑器。
4. **刚补齐的时间线/任务合并视图**：工作区间重建 + minimap + 点击跳迭代过程，这类**可观测性**在竞品中罕见（Vibe Kanban 有看板无时间线）。

### 明确差距（按严重度排序）

> **勘误（2026-11-28，用户指正后代码核实）**：OpenPiscis 是**最早带 IM 的 Agent 产品之一**，gateway 已有 10 个渠道模块（wechat 70KB / feishu 50KB / dingtalk 22KB / wecom 22KB 为完整实现；telegram 5.4KB 部分实现；discord/slack/teams/matrix/webhook 为 outbound-only webhook 桩，listen 未启用）。SkillHub/ClawHub 市场也早已支持（`clawhub_search`/`clawhub_install` 命令 + Skills UI + claude_plugins/openaiSkills 目录）。**差距不是"没有"，而是"早期功能不完善"**。下表已据此修正。

| # | 差距 | 竞品基准 | 影响 |
|---|---|---|---|
| 1 | **生态孤岛**：不兼容任何外部 agent runtime（技能市场已有，但 Koi 只能跑自研 kernel） | OpenAgents 连 30+ runtime；LobsterAI/WeSight 内置 DSH | 用户已有的 Claude Code/Codex 订阅无法带入 |
| 2 | **技能市场体验不完善**：ClawHub 搜索/安装已有，但缺对话式造技能、技能路由/ vetting、与 Koi 角色的绑定 | CowAgent Skill Hub 一键装 + skill-creator 对话造技能 + 技能审查 | 有市场无增长飞轮 |
| 3 | **记忆/知识系统浅**：有 memory consolidation 但无分层蒸馏/知识图谱 | CowAgent 三层记忆 + Deep Dream + wiki + 图谱 + Self-Evolution | "越用越懂你"的成长叙事缺失 |
| 4 | **IM 渠道不完善**：核心四渠道（微信/飞书/钉钉/企微）实现较重但稳定性/双向能力待验证；discord/slack/teams/matrix 仅 outbound 桩；无移动 App | CowAgent 9+ IM 全双向 + 三端 App；OpenClaw 20+ 渠道 | 早期优势未巩固，长尾渠道名存实亡 |
| 5 | **迭代节奏断档**：7~10 月零提交 | CowAgent 月更（v2.1→2.3）；dsh 28972 commits；OpenAgents 4395 commits | 社区信任与 star 增长停滞 |
| 6 | **单模型供应商假设脆弱**：dimrouter 事件暴露 active_api_key 对未知 provider 静默落空 | OpenCode 75+ provider；CowAgent 一键换厂；dsh 模型适配器即插件 | 多 provider 故障转移/本地模型（Ollama/vLLM）支持不足 |
| 7 | **安全/权限模型粗**：sandbox_mode 有但无分级审批 UX | LobsterAI read-only/workspace-write/full 预设 + 逐次审批；WeSight 工具执行前权限弹窗 | 企业/谨慎用户不敢放权 |
| 8 | **无 artifacts/成果中心**：产出散在文件系统 | LobsterAI 侧边栏打开网页/图表/Office 实时协同；CowAgent Artifacts center；OpenAgents 产物+共享浏览器 | "把活干完交成果"的体验闭环弱 |
| 9 | **协同机制自身完善度未知**：鱼池监督闭环（depends_on 波次/needs_review 审批/worktree 合并）是否端到端可靠，缺乏系统性验证 | OpenAgents 审查流经真实团队打磨 | 在接外部 runtime 之前，自有协同必须先证明可靠 |

## 四、Harness 工程发展趋势 → 对 OpenPiscis 的借鉴

### 趋势 1：Harness 与 Runtime 解耦，"一切皆插件"成为主流架构
- dsh/Cordis：主循环、工具、模型、日志全插件化，配置即重组。
- OpenAI 把 Codex harness 做成 API；OpenAgents 干脆不做 runtime 只做协作层。
- **借鉴**：piscis-engine 应从"单体 kernel"演进为**插件宿主**。短期最低成本路径：**兼容 DSH 插件协议或 MCP 超集**，让 dsh-plugin 生态的技能/工具可直接装进鱼池；中期把 HarnessConfig::for_* 六工厂重构为可组合的 plugin registry（本仓库已有 NeutralToolsConfig/background_registry 雏形）。

### 趋势 2：编排层商品化，价值向"协作 UX + 审查闭环"迁移
- Vibe Kanban 28.8k star 仍 sunsetting——因为 Claude Code/Codex 原生 subagent/worktree 能力吞掉了纯编排。
- OpenAgents 活下来靠的是**人+Agent 混合审查流**（draft→review→approve、共享浏览器、移动端签核）。
- **借鉴**：OpenPiscis 的护城河不是"能跑多个 Koi"，而是**鱼池的监督体验**——刚做的时间线/任务合并视图方向正确，下一步应补：diff 内联评论回传 Koi（Vibe Kanban 核心交互）、成果预览/artifacts 面板、审批门（needs_review 状态已有，缺 UX）。**不要**再投入通用编排功能。

### 趋势 3：Context Engineering 工业化
- CowAgent：prompt caching + 上下文成本节省（v2.2.1）、三层记忆自动蒸馏。
- dsh：Spine 论文（子任务树编译为结构化上下文，长程 coding agent）。
- 本仓库 engine v0.8.79 已有 compaction 变体/journal，但缺**分层记忆与知识沉淀**。
- **借鉴**：把 memory consolidation 升级为"context→daily→core"三层 + 定期蒸馏；repo_memory（.agentz/REPO_MEMORY.md）已是源码锚定记忆的好底子，可扩展为 Koi 共享知识库 + 图谱可视化（本仓库 graph.db 已有）。

### 趋势 4：Skills 成为能力分发单元，市场即增长飞轮
- CowAgent Skill Hub / ClawHub / dsh-plugin directory / WeSight 技能路由 UI。
- **借鉴**：OpenPiscis skills 目录已支持 learned/installed 分级——补一个**技能发现/安装 UI + 兼容 ClawHub/Skill Hub 格式**，并允许 Koi 对话式造技能（skill-creator 模式）。这是低成本高感知的增长点。

### 趋势 5：多端触达与"离线继续干活"
- 所有头部项目都有 IM 渠道或移动 App；定时任务结果自动投递。
- **借鉴**：不必自研 App——先做 **Webhook/IM 出站通知**（鱼池任务完成/needs_review 推送到微信/飞书/TG），复用现有 scheduler；入站可后置。Gateway 模块（src-tauri/gateway）已有通道抽象，扩展成本低。

### 趋势 6：安全分级与本地优先成为卖点
- LobsterAI 权限预设+审批、默认禁遥测；WeSight 渲染进程隔离；OpenClaw 基金会治理。
- **借鉴**：把 sandbox_mode 显式化为三档预设 + 工具级审批弹窗（chat_ui confirm 已有基建）；README 明确"数据本地、无遥测"。

### 趋势 7：Rust 桌面栈仍有效，但要拥抱外部 runtime
- Vibe Kanban（Rust）退场不是因为栈，而是因为封闭编排。WeSight（Electron）靠"聚合外部 agent"活着。
- **借鉴**：保留 Tauri/Rust 性能优势，但把 Koi 的 executor 抽象为可插拔——**Koi 可以是 piscis-engine 原生 agent，也可以是外部 Claude Code/Codex/DSH 进程**（OpenAgents connector 模式）。这一步直接解决差距 #1，且鱼池监督 UX 立刻适用于所有主流 agent。

## 五、建议路线图（修订版：先完善自有功能，再谈外部生态）

> **战略修正（用户决策）**：外部主流 agent 规范各异，且 OpenPiscis 自身协同机制的完善度尚未经系统验证。**优先把现有功能做完善**，而非急于接外部 runtime。IM 与技能市场是早期已有优势，应巩固而非重建。

| 优先级 | 事项 | 对应差距 | 预估工作量 |
|---|---|---|---|
| P0 | **协同机制端到端验证与补全**：depends_on 波次串行、needs_review 审批门 UX、worktree 合并/冲突处理、崩溃恢复（stale worktree 已修一例）——用真实多 Koi 任务跑通并固化回归测试 | #9 | 中 |
| P0 | 恢复双周发版节奏 + 公开 ROADMAP.md | #5 | 小 |
| P1 | **IM 渠道完善**：核心四渠道双向稳定性验证；discord/slack/teams 从 outbound 桩升级为双向（或明确标注仅通知）；任务完成/待审事件自动投递 | #4 | 中 |
| P1 | **技能市场体验补全**：对话式造技能（skill-creator）、技能与 Koi 角色绑定、安装前 vetting | #2 | 中 |
| P1 | 权限三档预设 + 工具审批弹窗（chat_ui confirm 基建已有） | #7 | 小 |
| P2 | 三层记忆 + 蒸馏 + Koi 共享知识库（repo_memory 扩展） | #3 | 大 |
| P2 | Artifacts/成果预览面板 | #8 | 中 |
| P2 | 多 provider 故障转移 + 本地模型 + 未知 provider 回退（dimrouter 教训） | #6 | 中 |
| P3 | Koi executor 插件化接外部 runtime（DSH/Claude Code/Codex）——**待自有协同验证可靠后再启动** | #1 | 大 |

## 六、一句话结论（修订）

OpenPiscis 的**鱼池监督式协作 + Rust 原生 IDE + 早期 IM/技能市场**是差异化资产，但 7~10 月的停滞让早期优势未巩固、协同闭环未经打磨。**当前最高 ROI 不是接外部 agent，而是先把自有协同机制端到端验证可靠、把 IM 与技能市场从"有"做到"好用"**——外部 runtime 规范各异，自身地基不牢时接入只会放大混乱。Vibe Kanban 的退场教训依然成立：编排层的价值在监督体验，而监督体验的前提是自身闭环可靠。

---

### 附：信息来源
- github.com/zhayujie/CowAgent（README，v2.3.0 changelog）
- github.com/openagents-org/openagents + openagents.org/zh（v1.1，支持 agent 列表）
- github.com/openclaw/openclaw + docs.openclaw.ai/zh-CN
- github.com/deepseek-ai/deepseek-harness（288k stars，Cordis，everything-is-a-plugin）
- github.com/netease-youdao/LobsterAI/blob/main/README_zh.md
- github.com/BloopAI/vibe-kanban（sunsetting 公告）
- github.com/freestylefly/wesight
- opencode.ai/zh；OpenAI Agents API 公测报道（2026.9.10-11）
- 本仓库 git log 月度统计 + CHANGELOG.md