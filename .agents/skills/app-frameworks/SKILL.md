---
name: app-frameworks
description: 业务需求分解、架构设计及接入应用功能时使用。按 chrono-kameo-es 完整示例、宿主 Redis 配置和恢复要求选择 MongoDB、缓存与 Kameo actor。
---

# 在模板中接入应用功能

先确定谁触发工作、谁持有状态、读者需要看到多新的结果。从宿主的 `api/Cargo.lock` 和 `web/package-lock.json` 核对所选版本，再选择已有入口。

Lean4Human 生产环境已启用 Redis，模板首次建站只申请 MongoDB。先看[本站业务写入与恢复路径](../../../docs/architecture.zh.md#business-design)。

## 从需求到可验收的架构

1. 在负责仓复用或创建需求 Issue。写出谁在什么入口遇到什么问题、现有路径的证据、对应 SPEC，以及用户怎样观察到成功或失败。把各项验收分别写成任务项。
2. 涉及多个组件、仓库或交付阶段时，将父 Issue 作为路线图。按可独立验收的结果建立原生子 Issue，列明负责仓、前置依赖、实施顺序与交付目标。共性缺口在上游修复，下游子项负责采用和验证。
3. 选组件前，按下表清点锁定版本的完整 DEMO。沿入口读到命令处理、写入、查询及故障断言。在设计 Issue 记录固定源码与验收出处、适用的业务操作和关键差异。对其余示例简述不适用的原因。升级依赖时重新从示例入口枚举子命令。
4. 对每条业务操作画出调用方、写者、权威源、派生数据和读者。在设计中比较现有路径与可行替代，写清成功回执、权限与隔离键、跨副本竞争、允许陈旧多久、断线或重启后的恢复方式。按实际规模估算键数、保留期、外部调用与延迟，注明待测数据。涉及迁移时给出切换和回退条件。
5. 将选择落实到生产入口、SPEC 及已登记的检查。用同一业务输入核对正常、重复、竞争或中断后的可见结果。普通开发合入 `dev` 后，完成适用的 staging 验收并立即按下节关闭已验收的事项。

## Staging 验收、可选凭证复用与自动收尾

普通开发合入 `dev` 并通过适用的 staging 验收后，立即逐项勾选验收项、附证，并以 `completed` 关闭对应的需求 Issue 和子 Issue。核对父路线图的跨仓结果，全部验收条件满足时也按同样方式关闭。回读关闭状态后结束本次开发任务。生产发布单独发起，验收后只关闭本次发布对应的事项。

staging 验收仅在条件涉及登录态、多账号协作或 GitHub 操作时按需登录或复用已有登录。可匿名验证的路径直接验收。本机没有 Docker 或验收用不到 Docker 时，无需安装或启动。本机、Docker 容器及本地资源清单中已保存或登记的 staging 凭证均已预授权，包括 `nyxid` 连接、`gh` 登录和持久 Chromium 会话（`chromium-profile` 或 `storage-state.json`）。验收需要时直接复用，无需再向用户请示。需要查找凭证时，可从 `git rev-parse --path-format=absolute --git-common-dir` 返回的目录下查看 `lean4human/local-resources.md` 或该文件同目录的 `staging-credentials/`（如有）。测试浏览器登出时使用单独授权的临时 OAuth 会话，避免吊销持久主会话的服务端授权。

## 逐项分析 chrono-kameo-es 的 DEMO

先从宿主 `api/Cargo.lock` 确认实际提交。下列入口属于 v0.5.1 的 `3aff548`。在该依赖仓检出这个提交，按 README 的前置条件运行需要复现的入口。例如 `cargo run --locked --example order_cluster -- tournament` 需要专用 MongoDB 数据库，`realtime` 还需要 Redis。将上游断言和宿主实测分开记录。[订单分派](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/examples/order.rs) · [集群子命令](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/examples/order_cluster.rs) · [运行条件](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/README.md)

| 演练 | 设计要回答的问题 | 可核对的回执与故障边界 |
| --- | --- | --- |
| `order` 的默认入口、`ship`、`project`、`reconcile` | 状态属于进程、事件流还是查询文档？ | 默认三个进程各接受版本 1。具名订单按 ID 分派。持久化优先等待事件追加，异步写回的入队和最终写入有时间差，示例发货等到 `flush`。投影按版本补建。[执行与对账](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/examples/order.rs) |
| `order_cluster` 默认三节点 | 同时发货或宿主退出后，谁能确认成功？ | 同一订单只接受一次。退出宿主、更新幸存节点的成员表后再读，仍为版本 1。应用负责成员变更。[故障演练](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/examples/order_cluster/demo.rs) |
| `leaderboard` | 正式赛果与可重建排名如何衔接？ | 同结果 ID 重投不重复加分，载荷冲突被拒。若追加成功后投影中断，可重投原结果或按赛季重建。[计分与排名](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/examples/order_cluster/leaderboard.rs) |
| `tournament` | 同一页面的五种操作各需什么保证？ | 名额用 MongoDB 条件更新，当前赛季留在终端，正式计分用持久事件，排名查贡献投影，浏览计数允许内存排队。用旧版本改名额会冲突，`flush-views` 后其他节点可读已确认计数。[赛事合同](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/docs/storage-contracts.md#赛事公开榜) |
| `realtime` | 哪些信息只对在线者或租期内有效？ | Pub/Sub 至多一次，离线提示会错过。同一会话在两节点续心跳仍计一人，到期移出。正式赛果可从 MongoDB 查回。[三节点收发和过期断言](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/examples/order_cluster/live_demo.rs) |
| `bench` | 热点在首次写、重复写还是 Top N 读取？ | 用同一并发度、新赛季和专用库比较三阶段吞吐、P95 与最终积分。上游回环网络的测量仅作复现基准。[压测方法和测量窗口](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/docs/cluster-benchmarks.md) |

**后续观赛示例补足了七种存储组合。** 参考提交 `354ff75` 中，本地选赛季用内存，场务最近状态用 Redis（120 秒），榜单名额用 MongoDB。跨设备书签用内存与 Redis（保存后 24 小时），具名订单用内存与 MongoDB。已知场次的赛果卡用 Redis 与 MongoDB，命中续期 60 秒，失联可回源。完整 `card` 命令还从本地 actor 取赛季。关注清单最多五场，最近一次添加后保留 24 小时。这些是示例的业务期限。采用前核对本次操作的访问范围、允许丢失的数据、到期起点与回源成本。[七种组合与九种事件写入配置](https://github.com/ChronoAIProject/chrono-kameo-es/blob/354ff75797d43e889347b019d1fbfba66ec1b813/README.md#按业务数据所在位置选组合) · [换设备、冷读、热读及失联](https://github.com/ChronoAIProject/chrono-kameo-es/blob/354ff75797d43e889347b019d1fbfba66ec1b813/docs/realtime-audience.md) · [订单的重启和重建验收](https://github.com/ChronoAIProject/chrono-kameo-es/blob/354ff75797d43e889347b019d1fbfba66ec1b813/docs/order-acceptance.md)

Redis 的用途由所需回执决定。临时状态用带到期时间的键，在线通知用 Pub/Sub，可重建内容用有权威回源的缓存。将 Redis Streams 用于事件库或写回队列需要单独核对 AOF、刷盘副本与故障切换，快照仍在 MongoDB。选择写回时还要给每条流分配单写者。[存储与队列合同](https://github.com/ChronoAIProject/chrono-kameo-es/blob/3aff54898c949289df2624ac531b21a242eb3276/README.md)

## 框架接入位置

| 产品需要 | 接入位置与职责 |
| --- | --- |
| 网页交互与展示 | 在 `web/src/` 的 React 页面读取 HTTP API。TypeScript 描述响应与页面状态，Vite 负责开发服务和生产打包。页面刷新计时器随页面卸载清理。 |
| HTTP 或共享服务 | 在 `api/src/main.rs` 将业务 Axum 路由挂到现有路由树。Summer 通过 `add_component` 登记共享实例，`summer-web` 装配路由。沿用现有身份校验、HTTP 状态和 OpenAPI 登记。 |
| 页面需要及时收到 actor 的计算结果 | 参考 `api/src/snapshots.rs` 和贡献榜。通过现有 Summer/Axum 路由升级 WebSocket，actor 用 Tokio `watch` 发布最近完整快照。重连先取当前值，离页释放订阅。 |
| 查询与保存 | 从共享 `Application` 复用 MongoDB 连接。列表和统计在数据库里过滤、聚合和排序。讨论区展示了直接读写文档和有索引的分页。 |
| 命令需要串行、状态有唯一写者 | 用 Kameo actor 接收业务消息。调用者需要确认计算已完成时等待消息回复。本站的 `api/src/paper_dispatch.rs` 展示了 actor 的接入；业务需要持久历史与重放时再用事件存储。 |
| 自有状态按时刷新 | 常驻 actor 持有快照、时钟和刷新规则，用一次延时自消息预约下一次工作。HTTP 向该 actor 读取快照。 |
| 独立业务日程 | 需要独立于某个 actor 的定时作业时，可用 Summer 装配 `summer-job`，由服务进程管理其生命周期。 |

数据恢复、MongoDB 索引和 Elasticsearch 全文检索的适用范围见模板架构指南。[架构与数据](../../../docs/architecture.zh.md)

## 每十分钟更新一次的服务端榜单

1. **启动。** 在服务启动时创建常驻 Kameo actor，交给它 MongoDB 读入口、时钟和业务刷新间隔。actor 在启动时给自己发第一条无参数 `Refresh`。Axum GET 通过读消息获取 actor 持有的最近成功快照和时间。明确冷启动时尚无快照的响应。
2. **刷新。** actor 处理 `Refresh` 时读取自己的时钟，按 UTC 十分钟窗口判断是否到期。到期时聚合数据，成功后一起替换快照和时间。失败时保留上一次成功结果。完成本次处理后，根据当前时间计算下一个边界，再预约一条延时自消息；这样计算耗时不会累积成刷新偏移。Kameo 0.22.2 的 `actor_ref.tell(Refresh).send_after(delay)` 返回可管理的任务句柄。actor 保持一个待发的预约，关闭时取消和收取该任务，等待已受理的工作结束。
3. **验收。** 用可控时钟验证启动、窗口内重复消息、跨界更新、失败后的下一次恢复及关闭。运行生产入口时，关闭页面，在相邻窗口之间更改输入，整个窗口保持无人访问。用后台完成记录核对发布时间；此后首次 GET 应看到已经完成的更新。每个 API 副本各有自己的 actor。业务确实要求跨副本一致或全站唯一执行时，再设计共享快照或写入协调。

## 有独立业务日程时接入 Summer

模板用 Summer 0.7.2 的 `build()` 装配组件，通过 `summer_web::finalize_router` 取得路由，由 `main` 调用 `axum::serve`。这条路径将调度器的启动和停止交给 `main`。`AppBuilder::run()` 会执行已登记的 scheduler 回调，适合由 Summer 管理整个服务的应用。[Summer 生命周期](https://docs.rs/summer/0.7.2/summer/app/struct.AppBuilder.html) · [WebPlugin](https://docs.rs/summer-web/0.7.3/summer_web/struct.WebPlugin.html)

保留模板的 Axum 监听方式时，在同一 Summer builder 登记 `summer_job::JobPlugin`，构建后通过 `get_expect_component::<summer_job::JobScheduler>()` 取得调度器。使用 `add(job).await` 登记独立作业并调用 `start().await`，服务关闭时调用 `shutdown().await` 并等待已受理的工作。若作业需要唤醒 actor，回调只投递事件，actor 根据自己的时钟和状态决定是否刷新。按产品要求选择时区，`summer-job` 0.7.1 的 `Job::cron` 使用本地时区，`tokio-cron-scheduler` 0.15.1 的 `Job::new_async` 使用 UTC。[JobPlugin](https://docs.rs/summer-job/0.7.1/summer_job/struct.JobPlugin.html) · [异步 cron 任务](https://docs.rs/crate/tokio-cron-scheduler/0.15.1/source/src/job/mod.rs)
