# 架构与数据

[English](architecture.md) · **简体中文**

沿请求路径了解网页与 API 如何配合，再为自己的应用选择写入确认、状态恢复和查询方式。

<a id="business-design"></a>

## 本站 Redis 与业务设计

**Lean4Human 的生产部署已启用托管 Redis。** API 通过 `REDIS_URL` 连接，按部署组织、Redis 逻辑库和 MongoDB 库名隔离统计。首次建站规格继承模板，只申请 MongoDB。核对运行中的站点可读生产验收记录，其中两个版本共观察到 258 次固定提交文件缓存命中。[首次创建规格](../infra/chrono-cd/src/release.rs) · [统计连接](../api/src/stats.rs) · [生产记录](https://github.com/the-omega-institute/lean4human/issues/722#issuecomment-7590841760)

| 业务操作 | 成功回执与 Redis 的职责 | 故障与验收 |
| --- | --- | --- |
| 在副本 A 投票，在副本 B 看首页热门榜 | MongoDB 确认选票后通知统计变化。Redis 合并变更题号、协调刷新租约、保存带版本的榜单并通知各副本。个人选票按当前账号读取。 | 漏通知由 UTC 十分钟校准补回，Redis 失联期间从 MongoDB 刷新。三副本健康时，在另一副本十秒内读到新的排名。[协调器](../api/src/stats.rs) · [三副本验收](https://github.com/the-omega-institute/lean4human/issues/633) |
| 另一副本再次读取 GitHub 固定提交的小文件 | 先匹配部署、App、安装、权限范围、仓库 ID、提交和路径，仅复用已核验的内容。首次成功填充保留一小时，读取与竞争填充维持原到期点。 | 热命中可省一次 GitHub GET。缓存丢失、过期或不可用时，同一授权范围的邮箱合并回源。以跨副本命中、原到期时间和权限变化分别验收。[读取实现与故障用例](../api/src/provisioning/file_reads.rs) |

新业务按操作选择存储。需要回放的命令还应核对事件库的确认策略；启用业务 Redis 并不会自动选择 Redis Streams。[业务设计步骤与完整 DEMO](../.agents/skills/app-frameworks/SKILL.md)

### 公开回执通知

同一道题新增第二份已验证证明时，题库的已证明题数可能不变。[透明日志采集器](https://github.com/the-omega-institute/lean4human-transparency/issues/31)需要知道该读哪道题。它通过同源 `/api/v1/problems/receipts/live` 订阅[最近变化](../api/src/live/receipts.rs)，无需登录或发送消息。

```text
公开写入 -> 校验题目已公开且已裁决 -> MongoDB 追加题号并分配序号
        | 仍未公开 -> 跳过             |                |
        |                             |             Redis 唤醒各副本
        |                             |                |
        +-> HTTP 详情 <- 采集器 <- WebSocket <- 各副本共享最新窗口
```

每个部署的 MongoDB 库只保存一份 `publicReceiptChanges` 窗口，原子追加后保留最近 128 项。Redis 在已隔离的统计频道发送唤醒信号，重连时各副本回读窗口。慢连接只保留最新帧。首帧及后续帧的 `epoch` 为窗口创建时的 UUID，`sequence` 为末项通知序号，空窗口为 0。若末项为 N，数组长度为 L，题号依次对应 N−L+1 到 N。序号是通知顺序，同题可重复。首次连接、换代、上次成功序号不在 [N−L,N] 时核对全量目录。遇到 `{"type":"unavailable"}` 保留游标，依靠公开 HTTP 核对。

新连接等待副本重新读取窗口再发首帧。只要仍有订阅者，副本在连续 25 秒未被唤醒时也会回读一次，补上漏掉的唤醒或一次读取失败。每个副本的所有连接共享这次读取。

写者不等客户端确认。公开写入和通知窗口分开提交，通知写入和唤醒合计最多等一秒。进程中断或通知失败时保留原回执，接收方用低频全量核对补漏。撤回通知服务不改写历史。

## 运行时架构

```text
Browser
|
+-- React / TypeScript
|   +-- HTTPS --> chrono-cd ingress (one origin)
|                 |
|                 +-- /     --> Web × 2 (Nginx) --> HTML / JS / CSS
|                 |
|                 +-- /api  --> Rust API × 3 (summer-web + Axum + Tokio)
|                               +-- Login and roles --> NyxID
|                               +-- Grants and discussions --> MongoDB
|                               +-- Signed proxy assertions
|                                   +-- Scoped assertion key --> Redis (AOF) or MongoDB
|
+-- Nyx Assistant SDK
    +-- Authorization --> NyxID
    +-- Voice call (microphone + playback) <-- WebRTC --> Voice provider
```

浏览器访问 `/` 加载网页，访问同一 HTTPS 源下的 `/api` 则由 Rust 服务处理。API 通过 NyxID 处理登录和组织角色，在 MongoDB 中保存 OAuth 授权和讨论。每通电话使用自己的麦克风轨道和 WebRTC 连接，挂断时在浏览器中释放两者。[部署路由](../infra/chrono-cd/README.zh.md#服务) · [身份与助手指南](identity.zh.md)

### 扩展 API

派生站点在 `web/src/main.tsx` 编排自己的导航与产品页。在应用根组件调用一次 `useAccountShell(page, locale, config)`，将返回的 `menu` 放入页头，在页面区域渲染 `content ?? hostPage`。共享模块持有浏览器账号会话，为 `account`、`admin` 和 `permission-guide` 提供标题与内容。宿主可继续使用同一会话渲染 `account/agent-activity` 等自己的子页面。

API 读取 `APP_CONFIG_PATH`（默认 `../app.config.json`）和部署环境，构建共享的 `Application`。Rust 入口将该实例登记到 summer-rs，通过 `WebPlugin` 装配 Axum 路由。公开接口 `GET /api/app` 用 `Component<App>` 取得共享配置。将新业务路由挂入现有路由树即可复用数据库和身份校验器。需要管理员分配授权的操作，同时登记到 `permissions::ACTIONS`。[服务装配](../api/src/main.rs) · [公开配置接口](../api/src/catalog.rs) · [组织操作](../api/src/permissions.rs)

应用监听 `PORT`（默认 3001）并运行装配好的路由。端口绑定失败会使进程以错误状态退出。派生应用的后台任务可与 HTTP 服务一同运行。受保护的业务操作通过 NyxID 核验身份，并读取 MongoDB 当前策略。策略相同时 Casbin 复用已编译的执行器，管理员的修改在下一次请求生效。

### 题仓发布和证明恢复

每个 Lean4Human API 副本绑定配置的 `PORT`，提供 summer-web 装配的路由。同一 Tokio 进程还处理待发布题仓和待处理证明。这三项工作共用启动时创建的应用，包括 MongoDB 连接、身份校验器、策略缓存和题仓初始化器。新增业务动作时在动作表登记，并在负责该资源的处理函数中鉴权。网页、Agent Key 和服务账号请求分别执行对应的 NyxID 和 Casbin 检查。[进程入口](../api/src/main.rs) · [业务动作与授权](../api/src/permissions.rs)

三个 API 副本共用托管 MongoDB 中的浏览器会话、OAuth 授权和待处理任务。证明回执用有期限的条件写入领取。论文清单按持久化游标推进，草稿写入中断后按唯一的原文条目和目标签名恢复。题仓发布完成时核对仓库、修订、运行和已存事件，成功后清除对应收件记录。后续请求或任务可以交给其他副本。[证明回执](../api/src/proofs.rs) · [论文交付](../api/src/papers/execution.rs) · [题仓发布恢复](../api/src/provisioning.rs)

核验者向任一 API 副本主动领单。副本从共享 MongoDB 读取派单 actor 的宿主与地址，将当前用户的命令送入同一个 Kameo 邮箱。邮箱合并同账号请求，对不同账号的候选席位作内存预留。最多四个读写 worker 并行查询资格、尝试签票并返回持久回执。未确定写入的请求保留原任务号和轮次版本。宿主用 MongoDB 的时间续租，签票时由数据库再核对租期与论文轮次版本。同一账号的唯一索引覆盖所有有效评审轮次。若宿主退出，后续请求在租约到期后可由另一副本接管，持票人仍能读回原任务号。API 副本之间需要能直连宿主公布的私有 TCP 地址。[派单与接管](../api/src/paper_dispatch.rs) · [资格、席位与报告](../api/src/papers/community.rs)

论文评审中，同一份原文的竞争清单共享一个建题决定。Kameo actor 按决定处理达额候选；提交共识时使用 chrono-kameo-es 的持久化优先模式。两个副本同时选中不同版本时，只有一个可以在该事件流的预期位置追加胜出记录。另一方重放该记录并返回同一个决定。后台执行器按已确认结果交付，题库用原有幂等键分配题号。[论文评审与题库职责](paper-inventories.zh.md)

### ReplayGuard

签名、受众和时间校验通过后，API 在共享存储中原子领取该范围内的断言编号。不同编号可以并行领取。Redis 使用带到期时间的独立键和 AOF 确认。MongoDB 使用唯一键和多数派日志写入。副本重启后直接查询同一存储。旧事件流只在版本切换期间参与双重领取。[领取实现](../api/src/replay.rs) · [升级和回滚](../api/README.zh.md#断言状态恢复)

每个密钥缓存保存一个不可变 JWKS 快照。仍有效的已知密钥直接参与验签。刷新者在独立互斥锁内访问公钥端点，其他缓存读者可继续取用当前快照。缓存满 300 秒须重新取得密钥，缺失密钥和获取失败受共享冷却期约束。[公钥缓存](../api/src/identity.rs)

### GitHub App 安装的额度与文件读取

题目发布、来源审核、手动恢复和证明核验都可能消耗同一安装的额度。每个 API 副本在发送安装请求前查询该安装与资源已确认的暂停时间。限流 actor 使用持久化优先的命令处理，先记录 GitHub 返回的截止时间，再让后续调用据此恢复。已在途的请求仍可能收到限流响应。写入结果未知时，发布流程沿用原有检查点核对 GitHub 上的实际状态。[订单示例](https://github.com/ChronoAIProject/chrono-kameo-es/tree/v0.5.1/examples/order_cluster) · [实现与验收](https://github.com/the-omega-institute/lean4human/issues/529)

固定提交的文件通过私网 Kameo 邮箱复用读取。MongoDB 按安装登记邮箱地址和租约，派单和文件邮箱共享同一进程监听器。邮箱按 App、安装、权限、题仓、提交和路径发放读取资格并复用成功结果。取得资格的调用者用本地令牌请求 GitHub，检查返回路径、编码和大小后唤醒等待者。邮箱在内存中为相同读取条件复用不超过 64 KiB 的成功结果。读回后五分钟到期，最多保留 2,048 项和 16 MiB 的文件内容。分支引用每次取当前值。配置 Redis 的部署在申请邮箱读取资格前查询共享缓存。缓存键包含部署、App、安装、令牌权限范围、仓库数字 ID、完整提交和路径。首次成功填充设置一小时有效期，读取和竞争填充均沿用原到期时间。缓存未命中或 Redis 不可用时，邮箱合并回源请求。证明回执按实际单仓权限复用冻结登记表，MongoDB 保存收件记录与核验证据。[文件读取](../api/src/provisioning/file_reads.rs) · [宿主接管](../api/src/file_routing.rs)

用户在账户页授权后，API 先核对站内角色，再按验证过的签发方和主体查本人授权。请求结束即释放解密后的令牌，后台任务不会继承。公开 Git 对象与 PR 读取在授权失效或个人主额度不足时回到原安装门控，权限拒绝和二级限流不盲目重试。Redis 只缓存主额度暂停至 GitHub 的重置时刻，缓存丢失后从实际响应头恢复。按 `operation_timing` 的 `business`、`credential` 与资源分别统计，避免把用户请求记入安装。见[授权流程](../api/oauth.zh.md)和[实现](../api/src/provisioning/github/delegate.rs)。

固定提交比较先查本进程，再查 Redis 中一小时有效的结果。按部署、App、安装、权限、用户授权指纹、仓库和有方向的提交对隔离。主分支有匹配的 ETag 时仍向 GitHub 复核，只有同一身份收到 304 才使用对应提交。Redis 不可用时重新读取。初始化把模板指南、注册表和两份配置一起批读，准入把目标、提案和审计材料按相同提交合并读取。原文件校验与单文件回退保持有效。新仓的已核验身份和下次读取时间保存在 MongoDB。发布工作进程到期后按仓库数字 ID 核对根提交，遇到暂未就绪的分支可延后再读。重启后可接管同一个检查点，超出尝试预算时保留原错误供管理员恢复。[设计、测量口径与验收](https://github.com/the-omega-institute/lean4human/issues/673)

来源审核在核实受管 PR、来源审核摘要、base 和 head 后，把等待正式维护检查的记录存入 MongoDB。普通论文任务遇到这项等待即可返回。等待期间向 GitHub 发起的定时请求为零。签名回调可唤醒核验。必需的 CI 成功后，如站点仍在等待，有 `problem.publish` 权限的调用者可用原发布 ID 请求一次 `POST /api/v1/admin/problems/{id}/recover`。收到主分支发布通知后，先核对当前 head 和保存回执的作业步骤。步骤通过后，继续核验该次运行的身份、工作区和准入证据。[来源审核](../api/src/provisioning/source_review.rs) · [恢复与认领](../api/src/provisioning.rs)

证明 PR 的签名回调将待办写入 MongoDB。已就绪题仓可将同批的重复 PR 编号合并，超过一页时改为核对全仓开放 PR。worker 按当前登记、受保护 main 和首解归属决定后续操作。名单处理与回执核验分别进行。下载后的证明和升级 ZIP 在 Tokio 阻塞线程池解压并解析其中的 JSON，再按原始字节保存回执。[PR 工作队列](../api/src/proofs/pull_work.rs) · [回执核验](../api/src/proofs/receipt.rs)

## 业务选型与自动扩容

先选**哪一步完成后可以向调用方返回成功**，再选事件存放位置和读侧索引。每行是一套可直接采用的组合。

| 业务场景 | 写入路径 | 成功时刻 | 崩溃恢复与一致性 | 查询路径 | 扩容单位 |
| --- | --- | --- | --- | --- | --- |
| 评论、账户设置、普通表单 | 直接条件更新 MongoDB | 数据库确认写入 | 按文档原子更新，按配置的写关注恢复 | MongoDB 复合索引 | 无状态 API 副本 |
| 临时房间、单局辅助状态 | `Entity::memory()` | 内存状态更新完成 | 重启清空；同一实体由单个进程处理 | actor 内存 | 按房间或会话分配所有者 |
| 单写者处理的有序更新 | `Entity::write_behind` 或 `Entity::write_behind_with_queue` + MongoDB 或 Redis 事件库 | 内存状态已更新，选定的队列已确认入队 | 各队列的恢复语义见下表，`flush()` 等待事件写入与消费确认 | 所有者内存或持久化投影 | 按独立业务流分片 |
| 订单状态变更 | `Entity::open` + MongoDB | 预期版本追加已持久化，内存已更新 | 跨副本版本竞争时重新求值，可从快照与尾部恢复 | 权威状态或 MongoDB 索引 | 独立订单、租户或服务流 |
| 有顺序要求且选用 Redis 日志 | `Entity::open` + Redis Streams | 预期版本追加并取得配置的刷盘确认，内存已更新 | 快照存 MongoDB；故障切换要提升含已确认写入的副本 | 权威状态或独立读模型 | 多流并行，同一流保持有序 |
| 可延迟的筛选、排序、分页 | 任一持久化事件组合 + `MongoProjection` | 写侧按所选模式确认，投影稍后可见 | 按版本更新查询文档，任务可重试和重建 | MongoDB 复合索引 | 独立读服务与投影消费者 |
| 分词、相关性排序、多维聚合 | 任一持久化事件组合 + `ElasticsearchProjection` | 写侧按所选模式确认，索引刷新后可搜索 | 外部版本阻止迟到任务覆盖新文档 | Elasticsearch 索引 | 搜索节点、索引分片和投影消费者 |

### 异步写回队列

每条异步写回流由一个写者负责。队列和 EventStore 独立选择，例如队列用 Redis Streams，事件用 MongoDB，快照也用 MongoDB。纯内存 actor 和持久化优先模式直接调用原有入口。

```text
Entity.execute
  |
  +--> WriteQueue [memory (default) | Redis Streams | Kafka]
         | local state applied + admission confirmed --> command returns success
         v
       FIFO worker --> EventStore [MongoDB | Redis Streams]
         |                |
         | durable append | idle snapshot --> StateStore [MongoDB]
         v
       acknowledge delivery (pop | XDEL | commit offset)
```

| 写回队列 | 命令何时返回成功 | 进程退出后怎样恢复 |
| --- | --- | --- |
| 有界内存（默认） | 内存状态已更新，事件已入队 | 从 EventStore 恢复已写入的前缀，内存中待写的事件会丢失。适合可重建的计数。 |
| Redis Streams | 内存状态已更新，入队的 XADD 已获主节点及配置副本的 AOF 刷盘确认 | 新写者读取同一专属 stream。事件库确认追加后才 XDEL。故障切换须提升含已确认写入的副本。 |
| Kafka（可选 feature） | 内存状态已更新，幂等生产者收到 `acks=all` 确认 | 每条流独占一个有序分区，新写者复用消费组。事件库确认追加后才提交 offset。按耐久性要求配置复制因子和最少同步副本，关闭日志压缩，保留期及容量须覆盖最长停机与积压。 |

三种 actor 模式共用 `execute`。异步写回在队列满时拒绝新命令，等待容量之外最多还有一条事件正在写入。重启时先恢复快照与日志，再依次核对并处理待确认事件，完成后才接新命令。切换队列前，停接新命令，等旧写者 `flush()` 成功并退出，再交接同一条流。若入队或追加结果未知，先用原队列恢复。

运行订单示例时，设定 `ORDER_WRITE_MODE=write_behind`，再通过 `WRITE_QUEUE_PROVIDER` 选择 `memory`（默认）、`redis` 或 `kafka`。Redis 和 Kafka 各用自己的连接配置。选用 Kafka 时开启同名 Cargo feature。[连接配置和运行示例](https://github.com/ChronoAIProject/chrono-kameo-es/tree/v0.5.1#执行一条命令)

### 讨论写入与断言判重

**普通读写用 MongoDB。** 讨论、评论和 OAuth 授权只需要当前状态。模板直接按文档检查权限。发布回复时，MongoDB 确认条件更新命中目标话题后，API 才返回 HTTP 201。API 重启后，下一次请求仍从同一 MongoDB 集合读取话题和回复。流量增加时，负载均衡可把请求分给多个 API 副本，同时要核对查询计划、连接数和数据库容量。[讨论空间与存储](../api/README.zh.md#讨论空间)

**需要命令顺序或历史恢复时用 Kameo 事件溯源。** 订单系统可以每个订单一条流，不同订单交给不同 worker 并行处理。同一条流的写入保持有序。

### 公开统计的写入与发布

三个 API 副本各自承接投票、发布和核验。MongoDB 确认选票、题目状态和首解回执后，写入方通过 Redis 通知受影响的统计。Redis 键和通知通道由部署组织、Redis 逻辑库与 MongoDB 数据库名共同隔离。热门榜、贡献榜和账本各保存最近一份成功结果。Redis 中的租约把同一项计算交给一个副本，写入结果时再次检查租约身份。计算期间收到的新变化留给下一次刷新。各副本订阅发布通知，将完整快照送到本地读者。

chrono-kameo-es 的三节点示例通过 Redis Pub/Sub 发送在线通知，并把可重建的榜单投影保存在 MongoDB。本站额外保存带版本的最新结果，让错过通知的副本能够恢复。[三节点演示](https://github.com/ChronoAIProject/chrono-kameo-es/blob/354ff75797d43e889347b019d1fbfba66ec1b813/examples/order_cluster/live_demo.rs) · [广播](https://github.com/ChronoAIProject/chrono-kameo-es/blob/354ff75797d43e889347b019d1fbfba66ec1b813/examples/order_cluster/broadcast.rs) · [榜单投影](https://github.com/ChronoAIProject/chrono-kameo-es/blob/354ff75797d43e889347b019d1fbfba66ec1b813/examples/order_cluster/leaderboard.rs)

| 数据与读者 | 计算与更新 |
| --- | --- |
| 首页热门待证题 | MongoDB 对账号和题号的唯一索引负责计票。单批至多 64 个不同题号可按实际票数更新前 20 名，包含原先未入榜的题。批次超过上限、题目资格变化或基线缺失时重建。每张选票的题内唯一序号与选票同时写入，按索引取最大序号得到总数。旧选票按缺序号索引补号。Redis 的构建租约与已发布值分别读取，其他副本可在下一轮构建期间安装上一轮结果。 |
| 贡献榜与最近首解 | 首解归属和分类取自已发布题目与核验回执。按完整来源排序后发布分类前 100、总榜、三项焦点及总计。HTTP 和 WebSocket 共享本机已序列化结果。 |
| 首页与故事页账本 | 租约持有者在 MongoDB 的 `catalogSnapshots` 文档中一起发布五项计数、源读取时间和发布序号。同一十分钟窗口可以发布多次。HTTP 按主键读取已提交值，各副本可以转发同一份快照。 |
| 标签与学科 | 发布、撤题和编辑元数据会唤醒各副本的目录 actor。后台计算保留上一份已完成的目录，查询按语言、已选项和别名筛选。 |

订阅中断后，副本在重连时重新同步。每个 UTC 十分钟窗口还会校准，覆盖数据库已提交而通知未发出的中断。失败时保留最近成功值，首次取得结果前返回 503。Redis 清空后可以从 MongoDB 重建；未配置 Redis 的部署保留各 actor 原有刷新路径。[协调器](../api/src/stats.rs) · [Redis 存储与通知](../api/src/stats_redis.rs) · [三副本交付与验收](https://github.com/the-omega-institute/lean4human/issues/633)

每道已发布的题目最多贡献一分。门户核对题仓受保护 main 的第一父提交历史、原 PR 作者和当前目标的证明或否证回执，把首解的回执 ID 与合入提交固定在题目上。题目详情用这份记录展示作者、PR 和合入提交。匿名接口 `GET /api/v1/leaderboard` 按这份记录的 GitHub 数字 ID 汇总题数，并依原文表述标签给首解分类。每份公开快照从全部贡献者中分别选出原文已证（`formalizations`）和猜想或开放问题（`openResolutions`）的正分前 100 人。页面读取同一快照中的两份榜单。v1 响应同时保留原有的总榜字段 `entries`。通过验证的后续解答仍可在个人贡献和题目验证历史中查看。[计分规格](../spec/catalog.zh.md#按被接纳的首解题数比较贡献者)

`proofProblems` 与 `proofRecords` 保存首解事实。应用用 chrono-kameo-es v0.5.1 的 `MongoProjection` 按题号写入 `honorsAcceptedSolutions`。榜单刷新和作者查询在读取物化行前后核对集合内的修订记录。一次读取须落在同一个已完成的版本内。投票、登录和租约续期可以与读取同时进行。

完整重建从源表读取全部已接纳首解，按新版本写入。重建的版本是可读行的下界。接受首解、更正作者、撤题或编辑已就绪题目的元数据后，应用按题更新。写入中的版本、未完成的重建和上个 UTC 十分钟窗口的版本都会让读者转向源表。后台按窗口从源数据校准，恢复中断的写入和漏发的通知。失效行保留修订号，迟到的写者无法覆盖较新的行。[投影与恢复](../api/src/honors_projection.rs)

榜单的 HTTP 与 WebSocket 共用已发布快照。公开档案与个人荣耀共用按 GitHub 数字 ID 索引的进程内缓存。不同作者可以并发查库。命中的条目必须仍在有效期内并匹配当前投影版本。缓存逐条淘汰，零公开首解的查询不占槽。公开页按请求页补充文献详情。个人荣耀在证明和论文查询结束后再核对 GitHub 绑定。命题账本保留 `catalogSnapshots` 单发布者租约，在 Rust 里对平面结果计数。HTTP 监听及健康检查与索引和回填独立运行。

<a id="paper-contributor-queries"></a>

### 论文贡献按当前公开记录查询

荣耀殿堂和代号档案共用[论文贡献查询](../api/src/papers/contributors.rs)。最近四轮只能反映近期进度。作品目录按书目合并多个轮次，最新投稿的署名和最近有执行回执的版本可能不同。按作品页摘要加总会把上一版的工作归给下一位投稿者。

```text
按决定选择胜出版本的 actor --> 持久决定 --> papers 轮次写回
                                             |
                           当前公开、整篇、已采纳、有代号
                              |              |           |
                            整理者    同版 planResults    引用的前版评论
                              |         |        |        |
                              |   题库就绪检查   复用/推导  公开父版 + 作者
                              +---------+--------+--------+
                                        |
                                  按公开代号汇总
                             /                     \
                    指标排名和代表作             档案及分页证据
```

**决定和恢复。** 原有 [Kameo 决策](../api/src/papers/decision.rs)按决定键确认唯一胜者。查询只认写回的采纳状态，投票达标但尚未写回时等原有恢复流程完成，后续请求可读。建题暂停时仍承认已采纳的清单。相同决定若出现两个获采纳版本则查询失败，避免任意取一个。治理退回后按当前状态排除。原评论所处版本被取代时，沿用论文评论的可见性判断，原版撤下则同时撤下该条纠错归属。

**读取与成本。** 按请求执行一次 MongoDB 聚合。先筛选，按轮次 ID 降序，批量关联公开题号、前版和被引用的评论。Rust 用全代号累计，只序列化公开字段。榜单在全局排序后截页，同分沿用前一名次。代表作取有该项贡献的最近轮次。翻页会重新读取，期间发生变更会移动名次。读取成本随公开采纳轮数、回执和评论数增长，进程只在请求内保留汇总及来源，分页限制响应大小。当前没有生产 P95 基线。数据增长时先核对执行计划、扫描量与请求内存，再决定是否优化索引。

**隔离与降级。** 首解榜允许旧快照，论文出口必须能在下一次读取时反映撤回。沿用论文源数据，免去维护第二套计分及跨副本缓存失效。公开请求省略身份凭据，浏览器切回时重新获取，失败清空对应区域并允许重试。账号余额和匿名核验沿用本人查询。回滚时先撤网页入口，再撤路由，无需迁移数据。验收覆盖[公开归属和跨页行为](../api/tests/community_honors.rs)及[网页契约](../web/src/leaderboard.test.ts)。

### 哪些页面订阅 WebSocket

| 页面和数据 | 更新如何到达浏览器 | 可见性与一致性 |
| --- | --- | --- |
| 贡献榜 | `/api/v1/leaderboard/live` 推送最近成功的完整榜单，以及 actor 此后发布的榜单。 | 数据公开；两份分类榜共用一次计算和时间。 |
| 首页、故事页的命题账本 | `/api/v1/problems/overview/live` 推送 MongoDB 已发布的完整统计。 | 胜出的租约持有者发布，每个副本向本地连接转发已确认的结果。 |
| 首页热门待证题 | `/api/v1/problems/hot/live` 按请求语言直接推送最近一次公开前 20 名。每条连接在五秒内合并多次变化。 | 本人的 `voted` 来自当前会话的 HTTP 读取和投票回执。浏览器分散重连和回退请求时间。四个实时端点在每个副本共用 4096 个连接名额，断开即归还。 |
| 科研接收器 | 登录 NyxID 后，个人连接用一次性凭证升级 `/api/v1/research/dispatch`。原 `/api/v1/research/live` 返回 401。 | 每个有订阅的副本每五秒从 MongoDB 刷新候选。连接 Actor 只给本会话发送匹配任务。断线沿用原账号和会话，认证失败停止。正式核验票仍须单独领取。 |
| 标签、学科筛选和题库分页 | 打开或更改筛选时读取 HTTP。 | 结果依赖语言、所选项及游标，后台刷新可供下一次查询使用。 |
| 论文轮次与执行、讨论、个人贡献和服务授权 | 页面按操作和身份读取 HTTP。 | 论文工作者会更新持久状态，详情按读者权限呈现；私有讨论和授权在读取时核对当前主体。 |
| 仓库供应和论文任务分配 actor | 后台完成工作，通过对应业务对象查询结果。 | 内部消息供执行者使用，其中包含租约、身份或任务数据。 |

快照适合允许跳过中间版本的页面。连接恢复时重新取得当前值，更新失败时保留上次成功的数据及时间；浏览器在实时链路不可用时可以走原 HTTP 读路径。订阅数量不会改变后台生成快照的频率。[产品验收](../spec/catalog.zh.md) · [项目路线图 #453](https://github.com/the-omega-institute/lean4human/issues/453)


### 游标分页与索引

模板用 summer 0.7.2 和 summer-web 0.7.3 装配 Axum API，由 MongoDB Rust 驱动 3.10.2 执行讨论查询并创建索引。使用 MySQL、PostgreSQL 或 SQLite 的 SQL 应用可采用 Summer SeaORM 插件的 `PaginationExt::page`。它接收页码和页长，先统计符合条件的总行数，再用 SQL `LIMIT` 和 `OFFSET` 读取指定页。MongoDB 讨论列表用本页最后一个可见话题的 ID 响应网页的“加载更多”。[模板依赖](../api/Cargo.lock) · [Summer WebPlugin](https://docs.rs/summer-web/0.7.3/summer_web/struct.WebPlugin.html) · [Summer SQL 分页](https://github.com/summer-rs/summer-rs/blob/018aeee8c9b483a0f4851f14e9761c876cb544cc/summer-sea-orm/src/pagination.rs#L254) · [SeaORM 查询](https://github.com/SeaQL/sea-orm/blob/2.0.0-rc.38/src/executor/paginator.rs#L45)

公开话题按 `visibility: "public"` 筛选，以唯一且不可变的 `_id` 降序排列，最多读取 21 条。每页展示 20 条，读到第 21 条时，API 将第 20 条的 ID 作为 `nextCursor` 返回。下一次请求将它作为 `before`，沿用同一空间和筛选条件，增加 `_id < ObjectId(before)`。符合条件的记录不超过 20 条时，游标为 null。如果派生应用按可能有重复值的字段排序，再加一个稳定且唯一的字段区分同值记录，把两者都写入游标、范围条件和索引。[话题查询](../api/src/discussions.rs) · [分页边界](../api/src/pagination.rs) · [MongoDB 范围分页](https://github.com/mongodb/docs/blob/8240438911cf7b2a75f7609fb9a9f21c0034b05d/source/reference/method/cursor.skip.txt#L113)

公开话题的 `public_feed` 索引按 `{visibility: 1, _id: -1}` 排列。个人和组织话题使用 `owner_feed`，键为 `{ownerType: 1, ownerId: 1, _id: -1}`。两种查询都先按前导字段等值筛选，MongoDB 可以定位到游标，再沿索引顺序读取后续记录。[索引定义](../api/src/store.rs) · [MongoDB 复合索引字段顺序](https://github.com/mongodb/docs/blob/8240438911cf7b2a75f7609fb9a9f21c0034b05d/source/tutorial/equality-sort-range-guideline.txt)

从有代表性的一组公开话题中，取靠后某页返回的游标字符串，在 mongosh 中赋给 `before`，运行下列深页查询。测量首页时省略 `_id` 条件。两次使用同一批数据、筛选、投影和条数上限。

```javascript
db.discussionThreads.find(
  { visibility: "public", _id: { $lt: ObjectId(before) } },
  { comments: 0, body: 0 }
).sort({ _id: -1 }).limit(21).explain("executionStats")
```

在获选计划中查看 `IXSCAN` 使用的索引是否为 `public_feed`，以及是否出现单独的 `SORT` 阶段。这个索引本身就能提供所需顺序。对仍有后续记录的满页，把 `totalKeysExamined`、`totalDocsExamined` 与查询返回的 21 条记录比较。首页和深页扫描数都接近 21，表明数据库能直接定位到该页。增加筛选条件可能需要检查更多候选记录。如果列表通过聚合判断哪些记录可见，测量完整管道，把条数限制之前的关联查询与筛选也计入。[MongoDB 执行统计](https://github.com/mongodb/docs/blob/8240438911cf7b2a75f7609fb9a9f21c0034b05d/source/reference/explain-results.txt)

### 查询投影与自动扩容

**读写分离时按查询选择投影。** 投影 worker 按流 ID 从快照和后续事件恢复状态，再写入带版本的查询文档。按状态筛选、排序、游标分页可用 MongoDB 投影及复合索引。分词、相关性排序和搜索聚合可用 Elasticsearch。两种实现都能重试并防止旧版本覆盖新版本。业务队列负责投递、重试及遗漏流的对账。权限和要求立即看到刚提交写入的判断，直接读取权威状态。[投影实现和示例](https://github.com/ChronoAIProject/chrono-kameo-es/tree/v0.5.1#构建查询投影)

Axum 在每个 API 副本上允许 32 个 HTTP 处理器同时运行。满额时，仅科研接收器取凭证和升级连接的两个 GET 请求可共用 18 个等待位，最多等 2 秒，计入原请求期限。等待超时、等待位已满或其他请求遇到满额时返回 503。健康探针独立于该限额。带搜索词的目录查询与题目详情共用一个每秒 64 次的计数器，普通目录分页使用总并发限额，投票和登录路径各有同额的独立计数器。一个单调时钟秒内超额返回 429 和 `Retry-After: 1`。计数器各占固定空间，重启后从零开始。普通 GET/HEAD 有 20 秒响应期限，写入、认证、管理员导出，以及须等首次证据迁移完成的目录、详情、投票和证明历史读取有 300 秒；超时返回 504。写入超时后按原回执核对结果。WebSocket 完成升级后交给已有连接数和心跳策略。副本仅按 Axum 匹配的路由计数；按访客 IP 的边缘规则须在能够验证地址的网关生效。[入口验收](https://github.com/the-omega-institute/lean4human/issues/854)

<a id="mongo-pool-budget"></a>

**API 容量由数据库连接和租户权限共同约束。** 每个 API 进程创建一个 MongoDB 客户端，HTTP、榜单、来源审核、论文交付和证明任务共享它。在同一台 MongoDB 服务器上，按进程数 ×（每池上限 + 最多 2 条驱动监控连接）预留，再加上离线修复和其他客户的占用。池上限为 8 时，3 个进程的预留为 30 条；若滚动发布期间有 4 个仍连接的进程，则为 40 条。多节点拓扑要对每个节点单独核算。后台 worker 若移到独立进程，须加入进程数。Redis 的读命中会减少查询次数；数据库连接预算仍须覆盖回源。[MongoDB Rust 驱动连接池](https://www.mongodb.com/docs/drivers/rust/current/connect/connection-options/connection-pools/)

chrono-cd 的 `GET /api/v1/account` 返回该组织的 `autoscaling` 权限。生产和预发布组织在 #855 核验时均为 `false`，实际各有 3 个 API 副本，单副本 CPU 请求 100m、上限 500m。生产遥测未提供 MongoDB 实例连接限额。取得实例预算后才能上调池上限；启用 CPU HPA 还需组织已有对应权限，并按实际资源、CPU 使用率、并发和 P95 延迟验收。发布人可以从 #855 查到取样窗口与每副本 CPU 分布。[容量核验](https://github.com/the-omega-institute/lean4human/issues/855) · [Kubernetes Pod 水平自动扩缩容](https://kubernetes.io/zh-cn/docs/concepts/workloads/autoscaling/horizontal-pod-autoscale/)

存储、快照及两种投影实现都在独立 Rust 库中。模板显式编写业务命令、事件和状态转换。[独立库和可运行的 Kameo 订单示例](https://github.com/ChronoAIProject/chrono-kameo-es/tree/v0.5.1)
