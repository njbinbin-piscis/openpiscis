# IM 渠道能力矩阵与升级决策（P1 Step 5）

日期：2026-11-29 · 依据：`IM_AUDIT.md`（代码审计）+ Step 4 修复

## 能力矩阵（当前 = v0.8.71 + Step4 修复后）

| 渠道 | 入站 | 出站 | UI 标注 | 断线自愈 | send 重试* | 事件投递** |
|---|---|---|---|---|---|---|
| wechat | ✅ iLink 长轮询 / 本地 HTTP | ✅ sendmessage（无 token 仅本地队列） | 双向 | ✅ 循环内重试 | ✅ | ✅ |
| feishu | ✅ 官方 WS 长连接 | ✅ 文本+图片+文件 | 双向 | ✅ 内外双层退避 | ✅ | ✅ |
| dingtalk | ✅ Stream WS + ACK | ✅ webhook/group/user（非文本入站已透传占位符） | 双向 | ✅ 内外双层退避 | ✅ | ✅ |
| wecom | ✅ wss 直连 + ping | ✅ 回复/主动推送 | 双向 | ✅ 退避 MAX 30s | ✅ | ✅ |
| telegram | ✅ getUpdates 长轮询 | ✅ sendMessage（ok:false 已校验） | "Bot API"（双向） | ✅ 循环内重试 | ✅ | ✅ |
| slack | ❌ 桩 | ✅ Incoming Webhook | "仅发送" | n/a | ✅ | ✅ |
| discord | ❌ 桩 | ✅ Webhook | "仅发送" | n/a | ✅ | ✅ |
| teams | ❌ 桩 | ✅ Incoming Webhook | "仅发送" | n/a | ✅ | ✅ |
| matrix | ❌ 桩 | ✅ 协议 bot | "仅发送" | n/a | ✅ | ✅ |
| webhook | ❌ 桩 | ✅ POST 任意端点 | 单向描述 | n/a | ✅ | ✅ |

\* send 重试 = Step4 IM3：GatewayManager 统一 3 次尝试 / 1s·3s 退避（`gateway/mod.rs`）。
\*\* 事件投递 = Step4 IM1：任务完成 / 待审批 / 协同超时 → pool origin IM binding（`host.rs fan_out_to_im`），测试 `tests/gateway_pipeline.rs`。

## Step 5 决策：长尾渠道保持 outbound-only，不做双向升级

**决策**：discord / slack / teams / matrix / webhook 维持"仅发送"，UI 标注已一致（i18n `*Desc` 均含"仅发送/send only"），不投入 Socket Mode / Gateway 双向实现。

**理由**：
1. 战略优先级（用户决策"先自有闭环"）：核心四渠道 + telegram 已覆盖双向，长尾渠道是通知出口而非协作入口；鱼池派活的主入口是桌面 UI + 核心 IM。
2. 双向实现成本高：Slack Socket Mode / Discord Gateway 需要长连接 + 事件订阅 + 断线恢复 + 应用审核，每渠道 ~500-1000 行，且无法在无凭据环境验证。
3. 真实需求存疑：这些渠道的 webhook 是用户主动配置的"通知出口"，入站需求可通过 webhook inbound（HTTP 回调）低成本补充——**若未来需要，优先做通用 webhook inbound 端点，一渠道覆盖所有**。

**升级触发条件**（满足任一再立项）：
- 用户反馈明确需要在 Slack/Discord 内 @Piscis 派活；
- 通用 webhook inbound 端点方案先行落地（复用现有 webhook 渠道 + 本地 HTTP 服务器）。

## telegram inbound 补全情况

审计时"telegram 补全 inbound"实际已存在（`telegram.rs:81` getUpdates 长轮询，双向闭环），仅缺媒体附件（入站 media 恒 None）——与核心四渠道的媒体缺口（IM-C4）归为同一后续项：**媒体附件落地**（P2 候选，需下载/存储/预览链路，跨所有渠道统一做）。

## 遗留（移交 P2）

- IM2 限流（429/retry-after）全渠道缺失 → P2 统一中间件
- IM-C4 媒体附件入站落地（feishu 视频/文件、telegram 图片、通用下载存储）
- IM-C1 weconnect connect() 假成功 / send 未连缓冲 → P2
- IM6 IM 消息进鱼池派活（现为单会话 agent）→ 设计议题，随 P3 executor 一并评估
- 通用 webhook inbound 端点（长尾双向的低成本路径）
