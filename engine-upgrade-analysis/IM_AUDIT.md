# IM 核心渠道审计（P0 Step 4 前置）

日期：2026-11-29 · 方法：只读代码审计（gateway + bootstrap + Settings UI）

## 链路现状

- `gateway/mod.rs:73-87` Channel trait（connect/disconnect/send/listen/status + health_check）
- `mod.rs:140-235` 监督任务：listen Err → 指数退避重连（1→60s）；Ok 视为主动断开不重连
- `mod.rs:217-232` 健康检查 120s：**只 warn，不重连不改状态**
- `mod.rs:265-273` send 查表直发：**无重试/队列/限流**
- 消息流：listen → mpsc(256) → `bootstrap.rs:381` 单消费者 → `run_agent_headless`（`bootstrap.rs:126`）→ `gw.send`（`:217`）
- **IM 消息不走鱼池派活**，与 handle_mention 无交叉（设计如此还是缺口待定）

## 四渠道矩阵

| 渠道 | 入站 | 出站 | 重连 | 限流/重试 | 主要缺口 |
|---|---|---|---|---|---|
| wechat (2064行) | iLink 长轮询 或 本地HTTP服务器 | sendmessage/CDN 上传 | 循环内 sleep | 仅 CDN 上传 3 次 | 无 token 仅本地队列(:291)；会话过期不重登(:432)；手写 HTTP 解析无 TLS(:471) |
| feishu (1355行) | 官方 WS 长连接 protobuf | 文本+图片+文件 | 自带退避+外层双保险 | 无 | 视频/文件/语音不落地(:957/:963/:403)；元数据丢失(:982/:991) |
| dingtalk (594行) | Stream WS + ACK | sessionWebhook/group/user | 自带退避+ping | 无 | **非文本入站静默丢弃(:196)**；出站无 media(:291) |
| wecom (614行) | wss 直连 + 自建 ping | 回复/主动推送 mpsc(64) | 退避 MAX 30s | 无 | **connect() 假成功(:61)**；未连接 send 直接失败无缓冲(:48)；URL 硬编码(:13) |
| telegram (159行,对照) | getUpdates 长轮询 | sendMessage | 无 | 无 | **不检查 ok:false(:68)**；仅文本 |

## 跨渠道共性缺口（编号 IM1~IM6）

- **IM1（高）事件级出站通知缺失**：`host.rs:251-254` PoolEventSink 只 emit 到前端，done/needs_review/task_failed 无 IM 推送，仅 heartbeat.rs:442 单点兜底
- **IM2（高）限流全缺**：无 429/retry-after 处理
- **IM3（中）发送重试全缺**：mod.rs:265 失败即丢（除 wechat CDN）
- **IM4（中）健康检查空转**：mod.rs:217 只 warn 不重连
- **IM5（低）配置冗余**：Settings/index.tsx:58/:69-71 wechat_bot_id、dingtalk_corp_id/agent_id/mcp_url 未接线
- **IM6（设计待定）IM 消息不进鱼池**：直接 run_agent_headless 单会话 agent

## 渠道级断点（对应计划 Step4/5）

- IM-C1 wecom connect() 假成功 + send 未连即失败
- IM-C2 dingtalk 非文本静默丢弃
- IM-C3 telegram send 忽略 ok
- IM-C4 feishu 媒体入站不落地 + 元数据丢失
- IM-C5 wechat 无 token 不送达 / 会话过期不重登
- IM-L1~L5 长尾渠道 listen 全 stub（discord/slack/teams/matrix/webhook 仅出站）

## Step 4 修复范围（本步）

1. IM1：PoolEventSink → gateway 事件投递（done/needs_review/task_failed → 已配置渠道）
2. IM4：health_check 失败触发重连（复用监督任务信号）
3. IM3：gateway send 简单重试（2 次退避）
4. IM-C2/C3：dingtalk 非文本回执提示、telegram ok 校验
5. IM5：清理未接线配置项（UI + i18n）
6. mock 集成测试：mpsc 管道 + 事件投递 + send 重试

（真实双向消息往返需渠道凭据，留待用户提供后手工验证；以 mock 服务器集成测试替代作为验收证据）
