# OpenPiscis Roadmap

> 战略：**先完善自有闭环，再拥抱外部生态**。协同机制自身可靠性未经验证前，不接外部 agent runtime。
> 详细计划与验收证据见 `.agentz/plans/`；竞品调研见 `engine-upgrade-analysis/COMPETITIVE_RESEARCH_2026-11.md`。

## P0 — 协同机制可靠性 + 发版节奏（进行中）

- [x] 协同端到端审计：depends_on 波次 / needs_review 审批门 / worktree 合并冲突 / 崩溃恢复（`COLLAB_AUDIT.md`，17 项缺陷）
- [x] 核心缺陷修复（engine v0.8.81）：依赖解析歧义、不存在依赖静默死锁、合并签出失败假阳性、Error/Conflict 混淆、watchdog 时间格式不一致、无条件恢复误杀、retry_count 不复位、worktree 泄漏
- [x] needs_review 独立看板列 + 批准（done+自动合并分支）/驳回（返工）专用命令
- [x] 回归测试 `src-tauri/tests/collab_e2e.rs`（5 场景，含真实 git 合并冲突）
- [ ] 遗留中低缺陷：忘合并告警、resume 乐观回滚事件、冲突 PoolEvent 前端渲染、needs_review 崩溃恢复覆盖
- [x] 恢复双周发版节奏（v0.8.67 → v0.8.71）

## P1 — 巩固早期优势：IM / 技能市场 / 权限

- [ ] 核心四渠道（微信/飞书/钉钉/企微）双向稳定性验证与补全
- [ ] 长尾渠道（discord/slack/teams/matrix）升级为双向或明确标注"仅通知"；telegram 补全 inbound
- [ ] 任务完成/待审事件自动投递到已配置 IM 渠道
- [ ] 技能市场体验：对话式造技能（skill-creator）、技能与 Koi 角色绑定、安装前 vetting、ClawHub 搜索 UI 完善
- [ ] 权限三档预设（read-only / workspace-write / full）+ 敏感工具审批弹窗
- [ ] 发版 v0.8.72

## P2 — 成长性与成果闭环

- [ ] 三层记忆（context→daily→core）+ 定期蒸馏 + Koi 共享知识库（repo_memory 扩展）
- [ ] Artifacts 成果中心：Koi 产出集中预览/导出，与 todo 关联
- [ ] 多 provider 故障转移 + 未知 provider 回退（dimrouter 教训）+ 本地模型入口
- [ ] 发版 v0.8.73

## P3 — 外部生态（需设计批准后才启动）

- [ ] Koi executor 插件化设计文档：原生 piscis-engine / DSH / Claude Code / Codex 可插拔，生命周期/审批/产物语义映射
- [ ] 首个外部 runtime 接入（DSH 优先）+ 混合池回归测试
- [ ] 发版 v0.9.0

## 差异化资产（持续放大）

- 🐋 鱼池监督式协作：Piscis 主管 + Koi 成员 + depends_on 波次 + worktree 隔离 + 审批合并
- 🦀 Rust/Tauri 原生桌面 + 自研 piscis-engine kernel（性能/体积优于 Electron 系）
- 🖥️ IDE 深度集成：Monaco / LSP / journal undo / Git 面板
- 📊 协同可观测性：任务看板 + 时间线（工作区间重建 / minimap / 点击跳迭代）
- 📬 早期 IM 接入 + ClawHub 技能市场（先发优势，P1 巩固）