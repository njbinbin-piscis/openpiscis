# Koi 工作时间线 — 实现说明与验收清单

日期：2026-11-27 · 计划：`.agentz/plans/110231b3-bd8b-4705-a186-4b1082023908.md`

## 功能概述

协作页（Collab）右侧图标条新增 🕒「时间线」视图（看板之后）：视频剪辑式泳道，
每个当前鱼池成员 Koi 一行，色块表示五种状态的时间区间。

| 状态 | 颜色 | 数据来源 | 精度 |
|---|---|---|---|
| 工作中 working | 绿 #22c55e | todo claimed_at + pool_messages 事件流（task_claimed/resumed → completed/failed/blocked/auto_retry） | 精确 |
| 等你 waiting_user | 橙 #f59e0b | todo status=blocked/needs_review（启发式） | 推断（虚线斜纹标注） |
| 等同事 waiting_peer | 蓝 #3b82f6 | depends_on 未完成期间 / created→首次 claim（启发式） | 推断（虚线斜纹标注） |
| 空闲 idle | 灰 #4b5563 | 工作/等待区间补集 | 精确 |
| 未入组 not_member | 深灰斜纹 | pool_members.joined_at 之前 | 精确 |

交互：滚轮缩放（以光标为锚，30s–全程）、拖拽平移、＋/－按钮、⏱ 跟随现在、
↻ 手动刷新、底部 minimap（全程概览+视口框，点击定位）、红色「现在」线每秒推进、
进行中色块随时间生长、色块 hover tooltip（任务/状态/起止/时长/推断标记）、
点击色块跳转聊天对应消息并紫色高亮 2.2s（自动向上翻页 ≤20 轮）。

实时：订阅 koi_todo_updated / koi_status_changed / pool_message_{poolId}，
防抖 500ms 重拉 get_koi_timeline。

## 变更文件

后端（Rust）：
- `src-tauri/src/commands/pool/timeline.rs`（新增）：get_koi_timeline 聚合命令
  + parse_ts_lenient 时间归一化（RFC3339 / SQLite datetime('now')）+ 5 单测
- `src-tauri/src/commands/pool.rs`：pub mod timeline
- `src-tauri/src/app/bootstrap.rs`：generate_handler 注册

前端（TS/React）：
- `src/services/tauri/pool.ts`：TimelineEvent/TimelineMember/KoiTimelineData + timelineApi
- `src/components/Pond/Timeline/buildLanes.ts`（新增）：区间重建纯函数
- `src/components/Pond/Timeline/buildLanes.test.ts`（新增）：16 单测
- `src/components/Pond/Timeline/index.tsx`（新增）：UI 组件
- `src/components/Pond/Timeline/Timeline.css`（新增）
- `src/components/Pond/Timeline/Timeline.test.tsx`（新增）：4 冒烟测试
- `src/components/Pond/Collab/index.tsx`：timeline 视图接入 + handleJumpToMessage + MessageBubble id
- `src/components/Pond/ChatPool/ChatPool.css`：jump-highlight 动画
- `src/i18n/en.ts` / `zh.ts`：pond.tabTimeline + pond.timeline.*（22 键对称）
- `src/services/tauri/tauri.test.ts`：timelineApi 用例

## 自动化验证结果（2026-11-27）

- `cargo test --workspace`：**82 passed**（含 timeline 5）+ 5 integration，0 failed
- `cargo clippy --workspace`：exit 0，无 error/unused warning
- `cargo fmt --check`：exit 0
- `npx tsc --noEmit`：exit 0
- `npx vitest run`：**43 passed**（tauri 23 + buildLanes 16 + Timeline 4），3 files
- read_lints 全部修改文件：0 error

## GUI 手工验收清单（需重新构建应用后执行）

运行中的旧版应用不含此功能，需 `npm run tauri dev` 或重新打包后验收：

- [ ] 协作页右侧图标条出现 🕒，title 显示「时间线」，位于看板之后
- [ ] 切到时间线：每个当前项目成员 Koi 一条泳道，左侧 icon+名字+状态徽标
- [ ] 五态图例齐全；推断态（等你/等同事）色块为虚线斜纹
- [ ] 有历史任务的项目：绿色工作色块位置与任务实际执行时间吻合
- [ ] 派发一个新任务：≤1s 内出现绿色色块并随时间向右生长；完成后停止
- [ ] 滚轮缩放以光标为中心；拖拽平移；⏱ 回到跟随现在
- [ ] minimap 显示全程色块缩略与当前视口框；点击可定位
- [ ] 红色「现在」线每秒右移
- [ ] hover 色块显示 tooltip（任务名/状态/起止/时长）
- [ ] 点击带锚点的色块：跳到聊天视图，目标消息滚动到中央并紫色闪烁 2.2s
- [ ] 目标消息在更早历史中时自动翻页加载（最多 20 轮）
- [ ] 无成员项目显示空态提示；IPC 失败显示错误+重试
- [ ] 中英文切换文案正确

## 已知限制（设计决策，非缺陷）

- 「等你/等同事」为启发式推断（数据库无专门状态位），UI 已用虚线+「推断」标注；
  历史 blocked→resumed 的中间等待段无法精确重建（无状态变更日志）。
- 退组时刻不可重建（pool_members 无 left_at），泳道左边界以 joined_at 为准。
- 事件拉取上限 5000 条/次刷新（典型使用数月量级足够）。