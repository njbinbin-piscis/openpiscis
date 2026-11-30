# 协同机制端到端审计报告（P0 Step 1）

日期：2026-11-28 · 方法：只读代码审计（宿主 src-tauri + .engine-checkout kernel/core）
范围：depends_on 波次 / needs_review 审批门 / worktree 合并冲突 / 崩溃恢复

> 核心逻辑几乎全在 `.engine-checkout/piscis-kernel` 与 `piscis-core`，src-tauri 是薄封装。
> `commands/chat/scheduler.rs` 不参与多智能体协同（纯 cron），恢复能力在 `db.rs:5681-5740` + `bootstrap.rs:868-948`。

## 场景1 depends_on 波次串行
链路完整，三道闸门一致：
- board.rs:52,84 透传 depends_on，无校验（不查存在/自引用/成环）
- coordinator.rs:1402 扫描跳过未满足；:171 execute_todo_turn 二次校验 bail
- integration.rs:48-67 判定：上游 done 且（有分支则 integration_status==merged）

缺陷：
- D1.1 resolve_todo_dependency 前缀匹配过宽（integration.rs:24），匹配集>1 返回 None → 下游永久卡住无提示
- D1.2 depends_on 指向不存在 id 静默死锁，不转 blocked、无事件
- D1.3 串行依赖人工 merge，无超时/告警区分"正常等待"与"忘合并"

## 场景2 needs_review 审批门
- db.rs:4654 mark_needs_review 不清 claimed_by/claimed_at
- coordinator.rs:792 成功未 complete → needs_review；:690 插 protocol_reminder
- 无专门 approve/reject 命令：board.rs:103 update_koi_todo 任意状态可写，无白名单
- 前端 Board/index.tsx:39 needs_review 折叠进 blocked 列；只有 continue/markDone/cancel，无审批语义按钮、无 diff/branch 预览

缺陷：
- D2.1 needs_review 独占性丢失：不算待办也无法被 patrol 拉起，全靠人工
- D2.2 "批准"=直接改 status 绕过硬围栏，不触发合并/校验
- D2.3 审查后无人合并：update_koi_todo 不写 integration_status，下游仍阻塞
- D2.4 resume 失败前端已乐观翻 in_progress，无回滚事件

## 场景3 worktree 合并/冲突
- git.rs:129 MergeOutcome{Merged,Conflict,Error}；:170 checkout main 失败试 master，两次都失败 let _= 吞掉
- git.rs:195 冲突 abort 后继续下一分支（不短路）
- services.rs:1942 Conflict 和 Error 都塌缩成 conflict；:1952 写库 let _= 静默
- pool_org.rs:598 冲突不是 Err，只进 LLM tool result 文本
- 前端 integration_status 零引用，无 PoolEvent/TodoChanged

缺陷：
- D3.1 冲突 UI 完全不可见，无事件流
- D3.2 签出失败被吞，可能在错误分支上 merge → 假阳性 Merged
- D3.3 Error 与 Conflict 混淆，integration_status 语义失真
- D3.4 批量半成功，调用方需自行解析字符串

## 场景4 崩溃恢复
- claimed_at = Utc::now().to_rfc3339()（db.rs:4567/4584，带 T/纳秒/偏移）
- 恢复条件 updated_at < datetime('now','-N seconds')（db.rs:5683/5715，空格分隔 UTC）
- watchdog_recover(db,0) 被 kernel 拒绝（coordinator.rs:1462）；但 bootstrap.rs:1083 recover_stale_todos() 无条件清全部 in_progress
- retry_count 永不复位（resume/claim 都不清零）
- cleanup_worktree 仅 use_worktrees && workspace.is_some() 时执行（coordinator.rs:341），setup 失败回落或 record_turn_outcome Err 提前 return 时泄漏

缺陷：
- D4.1 时间格式不一致：RFC3339 'T' > 空格，同日比较恒更大 → 漏恢复；跨日相反
- D4.2 max_busy_secs=0 语义矛盾：watchdog 拒绝 0，recover_stale_todos(0) 却全清 → 多实例误杀
- D4.3 needs_review/blocked 永不进入恢复（仅 in_progress）
- D4.4 retry_count 永不复位，人工 resume 3 次后永久失去自动重试
- D4.5 cleanup_worktree 条件跳过 → worktree 泄漏（ide.rs:1017 只是事后补救）
- D4.6 bootstrap.rs:874 诊断日志恒 (0,0)，掩盖启动未恢复事实

## 缺陷清单汇总（17 项）
| ID | 场景 | 严重度 | 修复层 |
|---|---|---|---|
| D1.1 | 依赖前缀匹配过宽 | 中 | kernel integration.rs |
| D1.2 | 不存在依赖静默死锁 | 高 | kernel + board 校验 |
| D1.3 | 忘合并无告警 | 中 | kernel coordinator |
| D2.1 | needs_review 独占丢失 | 高 | kernel db.rs |
| D2.2 | 批准绕过围栏 | 高 | 宿主 board.rs + 前端 |
| D2.3 | 审查后不合并 | 高 | 宿主 + 前端审批流 |
| D2.4 | resume 乐观无回滚 | 中 | kernel coordinator |
| D3.1 | 冲突 UI 不可见 | 高 | kernel 事件 + 前端 |
| D3.2 | 签出失败吞掉 | 高 | kernel git.rs |
| D3.3 | Error/Conflict 混淆 | 中 | kernel services.rs |
| D3.4 | 批量半成功 | 低 | kernel git.rs |
| D4.1 | 时间格式不一致 | 高 | kernel db.rs |
| D4.2 | max_busy_secs=0 矛盾 | 高 | 宿主 bootstrap + kernel |
| D4.3 | needs_review 不恢复 | 中 | kernel db.rs |
| D4.4 | retry_count 不复位 | 中 | kernel db.rs |
| D4.5 | worktree 泄漏 | 高 | kernel coordinator |
| D4.6 | 诊断日志恒 0 | 低 | 宿主 bootstrap |

## 回归测试骨架
见 `src-tauri/tests/collab_e2e.rs`（四场景各一条，当前为 #[ignore] 骨架，Step 2 逐项激活）。

## 结论
场景1/3 判定正确但反馈闭环缺失；场景2 审批门实为普通状态编辑；场景4 恢复被两套时间格式 + 语义矛盾削弱。
修复优先级：D4.1/D4.2/D2.2/D2.3/D3.1/D3.2/D4.5/D1.2/D2.1（高）→ 其余中低。