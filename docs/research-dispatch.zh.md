# research-watch 双向分发契约 v2

[同账号多连接 #1388](https://github.com/the-omega-institute/lean4human/issues/1388) · [上游接收器 #216](https://github.com/the-omega-institute/lean4human-agent-skills/issues/216)

本节至“断线和恢复”末尾是两端唯一的冻结契约。版本、认证、消息、状态、时限、错误和兼容行为变更前须另获用户明确授权。客户端引用这一版本。内部实现和选题策略独立演进。

## 启动与登录

[认证接收 #1414](https://github.com/the-omega-institute/lean4human/issues/1414) 只允许个人授权的连续科研会话。终端用 NyxID CLI 核对登录状态。未登录时停止，提示执行 `nyxid login`，由用户在浏览器完成授权后再启动。无本地浏览器时可用 `nyxid login --no-wait --output json`，用户在验证页批准后，以原请求号执行 `nyxid login resume <request-id>`。仅登录本站网页不会建立终端登录。

登录后以 `nyxid whoami --output json` 确认本人，按[个人连接说明](identity.zh.md)核对服务和 `/api/v1/me`。缺少连接或身份不符时说明原因并停止。认证失败不能读取待办作为新任务、转用匿名订阅或 HTTP 候选轮询。保留未决回执。旧地址 `/api/v1/research/live` 固定返回 HTTP 401 和登录提示，所有订阅使用下述 v2 入口。公开题库、论文和不带身份的统计仍供访客浏览。

## 身份与传输

1. 登录用户经本站已有 NyxID 连接请求 `GET /api/v1/research/access?session=<session>`，成功为 200、禁止缓存。JSON 对象包含数字 version=2、原样返回的 session、字符串 subject 和 serviceId、随机小写 UUIDv4 ticket、整数 expiresIn=30（秒）。客户端核对目标站、本人、服务和本次会话。失败或不匹配就停止绑定。凭证不得出现在 URL、命令行、日志、磁盘和 AI 输出。
2. 客户端直接向同站 `wss://<host>/api/v1/research/dispatch` 升级，使用 `Authorization: Bearer <ticket>`。同账号的不同会话独立签发和核销，一张票只能使用一次，跨副本核销一次。身份来自服务端验证过的签发方和主体。新绑定只取代同一账号同一会话的旧连接。已受理的请求仍可完成。连接最长 900 秒，重新连接须重新验证。退出关闭连接。
3. 双向传输 UTF-8 JSON 对象，单消息最多 1024 字节。服务端约每 25 秒发 Ping，客户端回复 Pong。协议帧过大、心跳超时或无法验证时可直接关闭。客户端不得把断线解释为命令失败或成功。
4. 每条命令的 requestId 是 1 至 64 字节 ASCII 字母、数字、下划线或连字符。每个新动作使用新号。同一请求重送复用原号与原载荷。session 是客户端在该账号独占的运行目录首次生成并持久化的标准小写 UUIDv4。同账号并行运行须各用独立目录，重启和重连沿用原值。标识本身不授予访问权限。family 只能为 undisclosed、gpt、claude、gemini、deepseek、other，默认 undisclosed。自报字段不授予权限。

## 消息和状态

首条命令为 subscribe，version 为 2，session 必须与凭证绑定一致。客户端核对 ready 中的版本、会话、请求号和订阅集合后才接受投递。tasks 是非空、无重复的类别数组。再次订阅沿用连接原有的 session 和 family。以下是一次接收和确认，两端按行展示，在线路中每个对象独占一帧。

```jsonl
{"type":"subscribe","version":2,"requestId":"s1","tasks":["discovery"],"session":"a7722d32-4d43-4691-aaf0-df3f18ba124f","family":"undisclosed"}
{"type":"ready","version":2,"session":"a7722d32-4d43-4691-aaf0-df3f18ba124f","requestId":"s1","tasks":["discovery"]}
{"type":"offer","delivery":{"deliveryId":"19aace74-e34c-417e-905b-f3c480778d58","state":"offered","expiresAt":1797165900,"candidate":{"task":"discovery","id":"20800","event_id":"discovery:20800"}}}
{"type":"received","requestId":"r1","deliveryId":"19aace74-e34c-417e-905b-f3c480778d58"}
{"type":"receipt","requestId":"r1","action":"received","delivery":{"deliveryId":"19aace74-e34c-417e-905b-f3c480778d58","state":"received","expiresAt":1797165900,"candidate":{"task":"discovery","id":"20800","event_id":"discovery:20800"}}}
```

每个账号下每个会话最多一项在办，同一账号不能同时收到重复候选或多份核验推荐。每日发现额度、核验资格和正式票据仍按账号计算，deliveryId 为随机小写 UUIDv4，expiresAt 为 Unix 秒，投递期两小时。收到 offer 时先持久化再发 received。event_id 沿用旧接收器的候选标识，不能替代投递号或正式票据。

| task | id 与 event_id 示例 | 用户怎样核对 |
| --- | --- | --- |
| review | 轮次 R，`review:R:pending` 或 `review:R:adjudicating` | 显式走本人 review-task 领取。实际轮次以返回的 paper.id 为准，可能不同或为空。按 assignmentId 和原截止时间交回报告 |
| revision | 轮次 R，`revision:R` | 核对最新可修订版和本人权限，提交后查新版本 |
| discovery | UTC 日数字符串 D，`discovery:D` | 提醒进行一次检索，投稿另查投稿回执 |
| proof | 正式题号 P，`proof:P` | 以对应题仓、提交、必需 CI 及同次交付产物为准 |

| 客户端 type | 除 requestId 外的输入 | 成功结果 |
| --- | --- | --- |
| subscribe | version、session、family、tasks | ready 后主动投递当前工作，或仅发 `{"type":"idle"}`。有新候选时再推送 |
| status | 无 | receipt 携当前投递或 null，无副作用 |
| next | 无 | receipt 携当前投递、刚分配的投递或 null |
| received | deliveryId | offered 变为 received |
| accept | deliveryId | received 变为 accepted，表明 AI 决定处理 |
| skip | deliveryId | received 或 accepted 变为 skipped |
| complete | deliveryId | accepted 变为 completed，仅表明 AI 报告处理结束 |

四项状态命令和两项查询的成功回复固定为 type=receipt、原 requestId、action=原 type 和 delivery。结束后再分发下一项或 idle。候选过期不能继续操作。以上交互不执行认领、投稿、证明提交、扣分或科学裁决。业务写入保留原有披露、角色及幂等约束。

## 断线和恢复

错误对象含 type=error、requestId（无法解析可为 null）与 code。invalid_request、unsupported_version 对应格式或版本问题。subscription_conflict 要求保留未完成分类。invalid_state 先查询，unknown_delivery 和 expired 停止操作原任务，request_conflict 不得替换原载荷。superseded 表示已被接管，旧客户端停止抢占。unavailable 或断线时保留未决状态。

同账号最近 192 个成功状态写请求按会话、请求号和载荷去重。若 r1 已入库但回复丢失，重新认证、订阅并重送相同 r1 可得到原状态，不能以旧回执覆盖更新的工作。超出窗口先查 status。甲的投递号在乙的连接上不能查询甲或更新甲。换号隔离本地记录。收到其他会话的投递、迟到帧或未知版本不自动执行。连接失败时只允许按当前账号和原会话恢复。

## 设计依据（不冻结）

[锁定版本](../api/Cargo.lock)中的 chrono-kameo-es 0.5.1 提供了[订单写入、投影、对账](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/examples/order.rs)和[集群演练](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/examples/order_cluster.rs)。订单的 flush 和重建、集群切主、tournament 的名额竞争说明应区分进程内排队和权威写入。realtime 适用于连接与在线状态。leaderboard 的积分投影和 bench 的吞吐不能代替投递回执。

```text
NyxID -> 认证入口 -> Redis 短期凭证与连接代次
                         | 失效或不可验证 -> 停止私有交互
MongoDB 轮次、题目 -> 每副本共享快照 -> 按账号资格和订阅选择
                                      | 条件写成功
                                      v
AI <-> research-watch <-> WebSocket <-> MongoDB 账号内分会话投递与有界回执
         |
         +-- 显式核验申请 -> AssignmentActor -> 轮次票据 -> 正式报告
```

内部候选集共享每副本每五秒的读取，避免每个接收器单独扫描。每条私有 WebSocket 独占一个 Kameo Actor，持有该连接的订阅、待办、回复和心跳。连接句柄固定指向本路，调度回复原路返回。私有通道共享这个来源，按用户查询核验资格并对可协作题目分散排序。候选随快照变化，资格可能随后改变，正式申请重新核对。退修与证明允许并行协作。已有派单 Actor 合并同账号请求、预留席位，MongoDB 版本和租约条件决定写入。投递无需重复维护一套核验席位。

Redis 重启允许丢失短期授权，必须重新验证。跨副本重连从 MongoDB 按账号恢复。每账号限制近期处理记录和回执数量，慢读者不积压每一版快照。交互状态不能证明论文或证明工作成功。发布时先完成服务端切换，再启用匹配的终端。旧协议会明确失败。保留原运行目录和账本，不把未决操作当新请求发往另一条路。发现错投或恢复失败时停止晋级并隔离受影响连接，先对账再恢复配套版本。
