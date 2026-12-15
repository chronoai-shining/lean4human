# 产品验收标准

[English](catalog.json) · [中文快速入门](../README.zh.md)

## 随原 Agent 提交收集工具、实际模型与分工

`lean4human/agent-disclosures`

- 提交 Agent 必须在每次题目、论文、核验、纠错、讨论和治理等原业务写请求的顶层附上 `agentDisclosure.agents`。原来无正文的操作也可以只发该对象。名单为 1–32 行，每行有单行非空的工具（`tool`，最多 32 字）、实际运行模型（`model`，最多 64 字）和具体工作（`role`，最多 80 字）。任一参与者无法确认实际型号，停止参与和提交。代理缺失名单或任一行缺字段、超长、模型为占位值时，在业务写入前拒绝。
- GitHub Issue、PR、评审和评论使用已有 chrono-harness 工作事件记录工具与已确认的实际模型，正文简述各自分工。从 GitHub 原对象核对工作事件与分工。原对象权限决定可见性。纯人工浏览器贡献按现有入口处理。
- 已收取的披露按原业务请求关联。直连响应返回 `X-Agent-Disclosure-Id`，通过 NyxID 代理时可从原响应包读取同值的 `x-request-id`。用原主体请求 `GET /api/v1/account/agent-disclosures/{id}`，回执的参与行、业务结果与可用对象号均须匹配原提交。不同账号无法读取，匿名核验信息不进入公共视图。本人可以查阅已有历史回执。双语门户展示并复制同一条 `/goal` 指令，以自然语言点名技能、任务目标和参数。提示要求缺失时从所列来源安装，按用户偏好在启动和执行期间查新，加载已验证的最新稳定版，更新失败时继续使用可用版。账户连接技能按本仓提供的文件查新。剪贴板拒绝写入时选中原文供手动复制。[通用目标 #1321](https://github.com/the-omega-institute/lean4human/issues/1321)提交步骤由对应技能维护。数学核验、积分和处分各自遵循现行规则。平台保留对经证实恶意作弊采取封禁等措施的一切适用权利。[需求与验收](../docs/PRD-agent-disclosure.zh.md) · [路线图 #748](https://github.com/the-omega-institute/lean4human/issues/748)

## 查询固定目标的已验证证明及贡献者

`lean4human/proof-history`

门户保存已发布目标的已验证证明提交，并提供原始 CI 运行次数和 PR 链接。

- GitHub App 或题目仓库签名的完成事件，按登记的安装、仓库和运行次数去重入库。门户保存证明完成事件后即可确认收件，随后读取凭据核验。服务重启后自动继续处理未完成的核验，发布管理员也可重放原运行次数。门户核对独立工作流的固定版本、原 PR 和提交、已发布的目标与环境、回执与原始内核日志后，固定命题 P 最初显示「待证明」。可信 CI 验证 P 后显示「已证明」，验证 ¬P 后显示「已否证」。首次确认的终态适用于题库、详情和证明历史；后续失败、关闭 PR 与重复投递均保留已确认的结论。
- 门户记录每份经核实的证明或否证回执，并按原 PR 的 GitHub 作者署名。仓库写权限只影响自动合入资格。
- 证明、否证回执或采纳结果公开后，经只读 WebSocket `/api/v1/problems/receipts/live` 通知订阅者。每帧仅给出 `epoch`、通知序号 `sequence` 和最多 128 个按序排列的公开题号 `problemIds`。重连后按序补读，换代或断档时核对公开目录。通知可能重复，回执内容以公开题目详情为准。离线订阅者不阻塞发布。[公开回执推送 #1364](https://github.com/the-omega-institute/lean4human/issues/1364)
- 题页验证历史将与已确认首解 SHA 相同的回执标记为本站首解（`first_accepted`）。已有确认首解时，其余已验证回执标记为后续已验证解答（`verified_followup`）。首解仍待确认时，已验证回执标记为 `verified_unsettled`。每条记录保留自己的作者、PR、已验证提交与可分享定位。[题页和网页 #1004](https://github.com/the-omega-institute/lean4human/issues/1004)
- 工程模板更新沿用站点的受保护合并流程。站点把完整题仓差异与官方证明模板的固定版本核对，将验收版本写入维护回执。公开证明保留原作者和原判题记录。
- App 核验 Lean CI 回执、当前基线、PR 提交及待合并的文件树后，自动合入符合条件的证明或否证 PR。首个合入受保护 `main` 的有效证明或否证确定首证作者，以其 GitHub 数字 ID 为准。此后，首证作者或对题仓有 `write`、`maintain`、`admin` 权限的用户可以提交更新，每次仍须通过相同的 CI。App 关闭其他作者指向 `main` 的在途、新开和重开 PR。归属或权限无法核实时，保留 PR 并暂停合并。[独占证明规则 #133](https://github.com/the-omega-institute/lean4human/issues/133)
- 同一次证明合入可复用同一仓库、同一 SHA 已验过的 Git 提交。直接父提交可以证明祖先关系。实际落地时读取 PR 和受保护分支，遇到不同落地提交或冷恢复时重新取所需证据。全仓扫描按 GitHub 分页读取开放 PR，列表中仓库与首解作者数字 ID 均已核实的条目可直接放行，其他可能关闭的 PR 在写入前核对实时资格。[证明合入与扫描](https://github.com/the-omega-institute/lean4human/issues/947)
- 已就绪题仓的有效 PR 通知在 MongoDB 持久受理后返回 HTTP 202。持租约的 worker 核对当前受保护分支、首解归属和 PR 权限。同一 PR 的待处理通知合并，处理期间新到的通知保留到下一批，重启后可接管未完成工作。[PR 通知收件 #597](https://github.com/the-omega-institute/lean4human/issues/597)
- 门户可在收到签名的运行中事件后，趁 GitHub 仍指向该次运行，在收件箱保存固定工作流来源。如果第一次成功的通知晚于重跑失败，门户可用保存的原始来源核验第一次运行。来源缺失或不一致时保留待核验状态。
- 后续运行失败或 PR 关闭后仍可查原证明 SHA 和运行次数。同一证明提交重送后只有一条历史记录。
- 以 PR 作者的 GitHub 数字 ID 补充署名，并匹配当前账户绑定。

## 从绿色模板首次安装

`template/install-new-template-host`

用户通过 GitHub 模板创建新仓并克隆，安装 mise 后即可从已生成的宿主配置完成首次安装。

- 在未安装 Python 的新检出执行登记的 harness-setup，可从工作树外的安装目录运行所选发行工具。
- 采用已发布的 Copier 正式版并安装正式版组件。
- 派生仓首次推送实际默认分支时，CI 根据原 GitHub 事件盘点文件，支持自定义默认分支名。
- 在无父提交上建立第一棵集成工作树时，使用派生仓实际的远端默认分支。此后按登记的工作流目标建立工作树。

## 从模板启动自己的 Nyx 应用

`app/full-stack`

后端采用 Rust、Axum、Kameo、Tokio 和 MongoDB 驱动，通过 OpenAPI 发布接口目录。

开发者从 GitHub 模板创建仓库，使用一个本地入口启动独立的网页和 API。网页同源读取 API 发布的应用配置。

- 新检出可启动网页、访问两个服务的健康端点，并从 /api/app 读取自己的应用名称与默认外观。
- 受保护的只读示例接口校验 NyxID 为当前服务签发的身份。未启用身份接入时，公开网页仍可用。
- API 在 summer-rs 登记共享应用实例，装配后的公开配置接口使用同一实例。服务监听 PORT（默认 3001），端口绑定失败时进程以错误状态退出。本地 Docker Compose 集群使用 3001 至 3003 三个 API 端口。Vite 轮转 HTTP 请求和 WebSocket 握手，三个 API 副本共享 MongoDB、Redis 和本机 NyxID。只有启用 `local-cluster` 的调试构建可以通过回环 HTTP 访问 NyxID。
- 派生应用复用账号外壳渲染账号中心、组织权限管理与权限指南。宿主的产品路由与账号子页面可读取同一浏览器会话。
- 本地开发入口用独立卷保留 MongoDB 和 Redis 数据，重启后仍可读取讨论并复用本地身份。

## 主站本地可靠性实验

`lean4human/reliability-lab`

主站维护者通过[隔离实验入口](../docs/reliability-lab.zh.md)在本机复现带负载的进程、存储与网络故障，判断候选能否恢复。

- 日常开发集群保持独立。优化构建经受信任的本地 HTTPS 使用两个实验账号，签发方、证书和账号绑定均须有效。
- 对固定样本分开记录计划、发送、业务完成、拒绝和未知结果。欠载、未观察到注入或缺少回读时不能通过。
- 中断已受理的写入后核对持久记录。投票重试只计一次，原断言不能重放，任务接管仍返回原 ID。分别核实扩缩容、切主和空库恢复。

## 应用站点配色

`app/appearance`

维护者通过 `app.config.json` 设定部署使用的配色。

- 题库和账号页使用 `/api/app` 提供的配色。
- 页面继承站点字体与配色，可通过 CSS 变量统一调整。

## 使用派生仓自己的镜像与 NyxID 身份部署

`app/chrono-cd`

开发者从自己的仓库发布前后端镜像，使用 chrono-cd 在个人或组织空间创建应用并更新版本。

- 单发一个修复或功能时，本仓 `hotfix/*` 从当前 main 带入已核对的改动与必要依赖。向 main 提 PR 时核对 dev 已包含这些改动，成功的 dev/staging 验收记录覆盖该改动。生产使用从固定 main 单发候选构建并测试过的 Web、API 镜像，部署锁内再核对 main 候选和 dev 包含情况。
- 工作流发布 linux/amd64、数字非 root 用户的两个 GHCR 镜像。两个服务分别构建一次，按清单摘要通过容器冒烟后，以相同摘要发布到 GHCR 并写入部署规格。服务名取自开发者输入的应用。手动发布对候选与默认分支的共同祖先执行整段差异的登记检查，候选已在默认分支历史时采用第一父提交或更早基线，根提交按首次盘点处理。
- 首次创建与已有应用更新使用平台提供的并发保护和部分更新语义。平台为同一站点的 / 和 /api 路由到相应的健康服务。
- 每个 PR 都产生统一的 check，受影响的检查通过后才可合入。复杂变更合入 dev 前，在本地按 Issue 的验收条件对受影响行为执行压力、故障恢复与性能测试。dev 发布到 staging，核对运行结果并从公网访问网页和 API。staging 验收仅在条件涉及登录态、多账号协作或 GitHub 操作时按需登录或复用已有登录。可匿名验证的路径直接验收。本机没有 Docker 或验收用不到 Docker 时，无需安装或启动。本机、Docker 容器及本地资源清单中已保存或登记的 staging 凭证均已预授权，包括 `nyxid` 连接、`gh` 登录和持久 Chromium 会话（`chromium-profile` 或 `storage-state.json`）。验收需要时直接复用，无需再向用户请示。需要查找凭证时，可从 `git rev-parse --path-format=absolute --git-common-dir` 返回的目录下查看 `lean4human/local-resources.md` 或该文件同目录的 `staging-credentials/`（如有）。测试浏览器登出时使用单独授权的临时 OAuth 会话，避免吊销持久主会话的服务端授权。普通开发合入 dev 并通过适用的 staging 验收后，立即逐项勾选验收项、附证，并以 `completed` 关闭对应的需求 Issue 和子 Issue。父路线图满足全部验收条件时也按同样方式关闭。回读关闭状态后结束本次开发任务。生产发布单独发起并明确改动范围，验收后只关闭本次发布对应的事项。整批晋级使用本仓唯一的 release/current 分支固定已验收的 dev 提交。向 main 提 PR 时核对该提交的 staging 回执和合并结果的发布输入，生产只晋级该批次验过的两个镜像摘要。dev 可继续部署更新的 staging 版本。两套环境各用自己的凭据和 NyxID 组织。
- 新建和更新 Lean4Human 时配置两个 Web 副本、三个 API 副本。自动部署按固定镜像摘要更新服务，保留其他已有配置，核对目标 generation 和路由。当两个服务的已更新、就绪副本数都达到配置要求，且每个就绪 Pod 均运行该服务的目标摘要时，允许在额外 Pod 退出期间晋级。从 GitHub production 部署记录与 Summary 可打开本次验收的站点。
- 新应用创建托管 MongoDB 并将连接地址和数据库名绑定到 API 服务。已有应用可以添加数据库及绑定，并保留原有服务及其环境配置。

## 浏览器登录和服务注册

`app/nyxid-account`

官方目录可选。优先使用与本站匹配的官方目录连接，未配置时默认使用用户自己的同站点连接。预发布当前未配置官方目录。保留用户明确选择的旧连接和需要单独委托的操作。

本地开发使用本地 NyxID。预发布和生产都使用正式 NyxID，各自验证本站的服务 ID 和受众。生产官方目录连接无需委托即可调用 `GET /api/v1/me` 核对主体和目录 ID。原有自定义连接保留各自的受众和个人委托校验。[环境选择](../docs/deployment.zh.md#nyxid-环境选择)

桌面和窄屏页头的账号菜单显示当前身份，提供用户中心和可用的 Agent 服务入口。访客可用键盘登录，已登录用户可在当前页面退出。

账户页按当前语言提供可复制的 chrono-app-participate 调用，带上部署地址和所需访问类型。接入技能负责安装缺少的 NyxID CLI，复用可访问的连接或通过本站目录条目开始接入，并通过代理核对服务身份。无法使用共享连接的访客可将 HTTPS 公开 API 作为免凭据服务添加到个人账号，核对配置并发现操作。

用户在账户页主动添加本站时，API 复用本人的目录连接，或为当前部署申请 NyxID 托管确认链接。用户添加连接并授权 Agent Key 后，可让外部 Agent 或 Nyx Assistant 文字聊天通过 MCP 发私有话题并读回。网页登录和页面工具可以独立使用。

访客使用 NyxID 登录并退出。开发者将同源 API 作为 NyxID 自定义服务登记。

- 配置保密 OAuth 客户端后，网页以授权码与 PKCE 登录，显示验证的主体并可退出。
- NyxID 从登记的 OpenAPI 地址发现公开操作和接受代理身份的操作。需要浏览器会话的操作收录在完整 HTTP 参考。获准的 Agent 可以通过连接验证调用者主体和服务 ID，并读取公开讨论列表。各 API 副本在配置的持久 Redis 或 MongoDB 中原子领取带范围的断言编号。重启和版本切换均保持一次性。有效的缓存密钥在公钥刷新期间继续验签，缓存到期后须重新取回公钥。架构指南对照直接写文档、纯内存 actor、持久化优先、异步写回队列和查询投影的确认与恢复边界。

## 将 GitHub 账户绑定到 NyxID

`app/github-account-binding`

参与者在登录后的账户页绑定或解绑用于提交证明的 GitHub 账户。贡献查询使用 GitHub 数字账号 ID 关联作者。

- 从 GitHub 返回或重新打开账户页时读取实际绑定。解绑移除当前账户的映射。
- 同源请求发起授权。回调核对原浏览器会话并原子消费十分钟有效的 state，使用 S256 PKCE 交换授权码。
- 两个 NyxID 主体并发绑定同一个 GitHub ID，或一个主体尝试绑定不同 GitHub ID 时，唯一索引保护已有归属。再次授权同一 GitHub ID 时更新展示用户名。
- 绑定保存 NyxID 签发方、主体、GitHub 数字 ID 和展示用户名。账户页在主按钮前说明代查范围、个人额度共享、续期期限和停止方式。绑定和重新授权只有一个入口。点击即向 GitHub 申请代查与按需续期，无需另行勾选。保留旧绑定的署名，凭据缺失或过期时提示重新绑定同一账户，原短期授权不自动升级。访问凭据最多有效八小时，且不超过上游期限。发起授权必须同时提供 `delegate=true` 和 `renew=true` 才能申请 `offline_access`。缺少参数或值为假时返回 400，不创建授权流程。没有续期同意的旧回调不能写入绑定。刷新凭据按 GitHub 返回的期限保存，最长六个月。未获刷新凭据时明确显示本次限时授权。两种凭据均加密，不传至浏览器或日志。[绑定 #8](https://github.com/the-omega-institute/lean4human/issues/8) · [续期 #1544](https://github.com/the-omega-institute/lean4human/issues/1544)
- 状态查询不续期。首次符合条件的本人读取才可按需换发。跨副本对同一版本至多领取一次，结果不确定时不重放旧刷新凭据。绑定被替换、撤权、解绑或停止代查后，在途换发不能恢复旧授权。停止代查保留绑定，凭据失效后可重新授权。
- 站内发布、来源审核或证明复核通过鉴权后，当前用户请求内公开提交、比较、分支、Git 对象和 PR 的受支持 GET 优先使用其本人额度。按仓库名称读取的文件还须核实仓库属主、公开可见性、安装范围、路径与固定提交。优先使用有效的安装缓存，个人读取不回填共享缓存。按 ID 读取文件和受保护子路径保留安装身份。收到 403 或 429 时，须同时确认剩余额度为零、重置时间有效、没有 Retry-After 且响应正文确认主额度耗尽，才可回退。缺少可用授权或个人主额度不足时沿用原安装路径和暂停规则。禁止跨用户借用凭据或切换身份重试二级限流。Redis 按部署与 GitHub 数字 ID 暂停个人主额度至上游重置，失联不改变站内权限。[授权查询 #1286](https://github.com/the-omega-institute/lean4human/issues/1286) · [公开读取 #1545](https://github.com/the-omega-institute/lean4human/issues/1545)
- 后台工作、服务账号、写入、受保护读取及 GraphQL 批读使用安装身份。即便 PR 作者已绑定，也不能把一个人的授权用于整批仓库核验。记录来源、实际凭据类别和回退原因，未识别的业务保留未知。按标签查发布凭据时，先前的缺失结果不能掩盖后续新发布的凭据。[归因 #1549](https://github.com/the-omega-institute/lean4human/issues/1549) · [新鲜度 #1550](https://github.com/the-omega-institute/lean4human/issues/1550)

## 在账户页查找自己已验证的 Lean 证明贡献

`lean4human/account-proof-contributions`

- 登录后按 NyxID 签发方和主体读取当前 GitHub 绑定。绑定前已验证的贡献会显示，GitHub 改名后仍按数字 ID 匹配。解绑立即移除贡献视图，新绑定显示对应账号的历史。
- 显示已发布目标的已验证证明与否证，同一仓库和 PR 只显示一条。题名跟随账户页语言。每条链接到已就绪的题目、PR、通过验证的提交和原验证运行的具体尝试。
- 重复记录不会跨页重复显示，后续失败不会移除先前已通过的证据。解绑保留公开证明的署名。[需求 #10](https://github.com/the-omega-institute/lean4human/issues/10)

- 登录用户能分辨当前绑定账号的哪一条已验证 PR 含有首解，并读取可选的结论（`verdict`）与原文分类（`category`）。根据题库登记的已接纳回执选择证据。同一人即使没有绑定 GitHub，也能从账号进入本人论文贡献、额度与申诉。[个人贡献 #504](https://github.com/the-omega-institute/lean4human/issues/504)
- 账号页通过仅限浏览器会话的 `GET /api/v1/account/honors`（`Cache-Control: no-store`，不纳入 `/api/nyxid/openapi.json`）一屏展示本人的证明总览、论文总览、积分余额、待核验额度、有效派单、治理处分与申诉状态，以及完全由真实回执派生的 8 项可核验里程碑。证明侧读前读后核对 GitHub 绑定（未绑定返回 `linked: false` 不报错，并发变更返回 `409 github_binding_changed`），论文侧按 `activity_context` 保护受限轮次不泄露标题，成立异议里程碑严格以 `changes-requested` + `earnedCredit` + 反对票为据，历史缺时间不编造；三类可见性（`public_named`、`public_pseudonymous`、`private_only`）由 Verus 静态证明，其中独立核验与成立异议恒为 `private_only`。账号切换、登出或换绑立即清除旧人私有数据。[荣耀与故事路线图 #519](https://github.com/the-omega-institute/lean4human/issues/519) · [后端荣耀与 Verus #521](https://github.com/the-omega-institute/lean4human/issues/521) · [荣耀殿堂与个人中心 #523](https://github.com/the-omega-institute/lean4human/issues/523)

- `GET /api/v1/account/honors` 的本人证据仅在已验证的 `BrowserSession` 内可读。个人中心把已确认科研成果与当前参与资格分区显示。八项已达成里程碑有可读回执时，通过可选的 `milestones[].evidence` 一跳打开题目验证记录、论文轮次或本人论文活动。`papers.latestEvidence` 指向最近确认的测绘、纠错、核验或异议回执，`papers.chartedEdges` 按 `create`、`local`、`external`、`derived` 汇总本人获采纳清单的核定边。缺历史证据时省略对应链接。Verus 的 `activity_context` 限定题名和定位的可见范围，缺少上下文时省略 `title` 与 `locator`。独立核验与成立异议的证据只走私有活动路径。[API #1003](https://github.com/the-omega-institute/lean4human/issues/1003) · [网页 #1004](https://github.com/the-omega-institute/lean4human/issues/1004)

## 按被接纳的首解题数比较贡献者

`lean4human/proof-contributor-leaderboard`

- 访客可以从中英文主导航打开贡献者排行榜。每道公开题给首个通过验证并合入题仓受保护 main 的证明或否证作者计一分，以 GitHub 数字 ID 归属。首证作者和有写权限的人可以继续提交数学更新；更新记入验证历史，同题的首解归属和分数保持固定。
- 桌面并排展示两个榜，窄屏上下排列。每榜独立展示本类首解题数大于零的前 100 位贡献者，同一人可以同时入围。名次从 1 开始，按本类题数降序、GitHub 数字 ID 升序排列，显示用户名和本类题数。两个榜共用更新时间，各自显示空榜提示。题目详情链接首解的原 PR 和合入提交。[双榜路线图 #297](https://github.com/the-omega-institute/lean4human/issues/297)
- 榜单仅按已发布题目的 5 类主 `SourceForm` 确定首解的 `HonorCategory`。「原文已证」（`proved-in-source`）归入原文已证榜，「猜想」（`conjecture`）和「开放问题」（`open-question`）归入猜想或开放问题榜。每题最多计入一榜一次。单独选「定义」（`definition`）或「其他」（`other`）的首解计入明确的其他形式。缺少主形式或并存多个主形式时计作待归类。补充描述标签不参与首解计分。v1 的 `uncategorized` 继续返回双榜以外的合计，新增子集计数及逐题标记供界面细分。读取缺少拆分信息的旧快照时展示合计。各榜分别从全部贡献者中取前 100 人。公开 v1 接口同时提供两个分类榜和原有总榜数据。下一次快照使用最新表述。[原文分类 #272](https://github.com/the-omega-institute/lean4human/issues/272)
- 网站在服务启动时生成贡献榜快照。启用 Redis 时，已确认的首解和相关编辑触发跨副本更新。每个 UTC 十分钟窗口还会校准，无人访问时也会更新。页面打开后立即取榜，此后通过 `/api/v1/leaderboard/live` 接收成功发布的新快照，重连时取得当前值。显示最近成功快照的时间。刷新失败时保留上次榜单和时间，提示读者可以重试。成功读取零条记录时显示空榜。[路线图 #252](https://github.com/the-omega-institute/lean4human/issues/252)

- 英文和中文分类榜的贡献者行可打开本分类的一道代表题，显示可读的本地化题名、已验证的证明或否证以及核验时间。从该作者在本类的题中按回执时间降序、题号升序挑选。旧快照缺少代表题时仍显示上榜人数与题数，访客在当前题页核对原 PR 和运行。[代表作 #503](https://github.com/the-omega-institute/lean4human/issues/503)
- 同一份公开榜快照与 `/api/v1/leaderboard/live` 推送向后兼容地补充全站最近 3 条已验证首解焦点（`recentHighlights`）、截断前全站诚实总计（`totals`，含总铭刻发现者、已接纳首解、原文已证、开放问题及未分类首解，由 Verus 守恒证明），以及总榜每行的可选代表作（`entries[].representative`），使仅有未分类首解的发现者也可在荣耀殿堂被诚实呈现并直达作品。榜单页另通过匿名直读 `GET /api/v1/papers` 展示近期公开论文轮次，独立于贡献榜快照。[荣耀与故事路线图 #519](https://github.com/the-omega-institute/lean4human/issues/519) · [后端荣耀与 Verus #521](https://github.com/the-omega-institute/lean4human/issues/521)
- 荣耀殿堂的总览和论文分区在浏览器确认登录后，单独从本人荣耀接口读取投稿、接纳、获采纳纠错、独立核验、成立异议和论文积分，可直达本人活动明细。会话重查、换号或退出时隐藏旧数据。个人读取失败不影响公开轮次和首解榜，个人统计不进入公开快照或推送。[论文参与与积分 #1280](https://github.com/the-omega-institute/lean4human/issues/1280)
- 荣耀殿堂的[公开论文贡献榜 #1314](https://github.com/the-omega-institute/lean4human/issues/1314)通过匿名 `GET /api/v1/paper-contributors` 查询。默认按已采纳清单（`sort=accepted`），还可按已核定的四种知识关系总数（`edges`）或获采纳的公开纠错数（`corrections`）分别排名。仅展示本项大于零的贡献者，同分共享名次（1、1、3），按完整论文代号稳定排列。每页 20 条，`offset` 默认 0，按响应的 `nextOffset` 读取下一页，末页为 null。总人数和名次按当次全部合格记录计算。
- `GET /api/v1/paper-contributors/{alias}` 按完整公开代号读取同口径的贡献总数及分页证据。整理可直达被采纳版，纠错可直达原评论和采纳版。缺少公开成果返回 404。胜出决定只计一次，已核验、建题中、已完成和建题暂停仍算采纳。站内关联和新题需要对应题号当前就绪，外部复用和推导按同版执行回执核定。原评论属于直接前版且两版均允许公开时，按原评论 ID 给提出者计一次。没有公开代号的历史记录、递归树节点、私人积分和盲审活动不入榜。两接口均为 `no-store`，公开资格变化在下一次读取生效。[设计和故障恢复](../docs/architecture.zh.md#paper-contributor-queries)
- 访客可通过公开只读接口 `GET /api/v1/contributors/{githubId}`（使用 `majority` 读）与可分享页面 `/{locale}/contributors/{githubId}` 查看任一位已铭刻发现者的永久公开档案，包含分类与结论统计及按验证时间降序、同时间按题号升序稳定分页（默认每页 20 条）的首解铭牌列表。非规范正整数 ID 返回 400，零首解返回 404；档案数据仅来自 `proofRecords` 与已就绪的 `proofProblems`，可用多数读取得源记录或其已发布的首解投影。投票等无关写入后，首解投影与作者缓存仍可命中。不同作者可以并发加载，查无贡献者不会占用有界缓存。公开接口绝不读取 `githubBindings`、`papers`、`paperCases` 或 NyxID 身份。全站仅对已确认的首解作者生成指向该档案页的可点击链接，证明历史中的非首解作者不生成无效链接。[荣耀殿堂与个人中心 #523](https://github.com/the-omega-institute/lean4human/issues/523) · [投影与作者缓存 #592](https://github.com/the-omega-institute/lean4human/issues/592)
- 首页命题账本与荣耀殿堂复用现有 `GET /api/v1/problems/overview` 与 `GET /api/v1/leaderboard` 展示 60 格等比「人类知识图谱疆域」，呈现各可形式化领域题目中已证明、已否证与待证的实时占比（任一非零状态保底占 1 格）及直达筛选入口。已结题单题铭刻牌、公开贡献者档案页以及个人荣耀中心（仅当 `public_named` 已接纳首解存在且当前 GitHub 绑定与身份一致时，绝不混入 `private_only` 或 `public_pseudonymous` 论文信息）提供纯前端 1200×630 黑金铭刻 PNG 战报卡导出、纯文本学术引用、GitHub Profile README Markdown 片段与自愿分享到 X，明确区分文献原作者与本站首证。[荣耀传播 Wave 1 #572](https://github.com/the-omega-institute/lean4human/issues/572) · [战报卡与分享 #574](https://github.com/the-omega-institute/lean4human/issues/574) · [疆域刻度图 #575](https://github.com/the-omega-institute/lean4human/issues/575) · [多领域叙事 #1075](https://github.com/the-omega-institute/lean4human/issues/1075) · [第四期路线图 #1077](https://github.com/the-omega-institute/lean4human/issues/1077)

- 双语 `LeaderboardPage` 同页展示「节点首证铭刻」与「文献测绘成果」。节点柱读取既有首解快照、双分类榜和发现者总账本。文献柱匿名实时读取作品与轮次的四类知识边、作品链接和可核实的纠错致谢。任一柱遇到读取错误时提供独立重试，另一柱仍可浏览。[双柱荣耀殿堂 #1004](https://github.com/the-omega-institute/lean4human/issues/1004)
- 有核定知识边或公开节点的公开作品可导出 `kind: 'paper_work'` 的 1200×630 黑金知识图谱测绘碑刻 PNG，并复制学术引用和 GitHub README 片段。卡片展示作品固定链接、出处及确认状态、四类边统计和可用的论文域公开代号。零新题作品可凭完整核定连边分享。卡片只使用公开作品数据，排除私有核验记录与跨域身份关联。[测绘碑刻卡 #1004](https://github.com/the-omega-institute/lean4human/issues/1004)

## 在公开、个人及组织空间讨论

`app/discussions`

客户端通过 API 浏览已公开的话题，并按 NyxID 身份及空间权限管理话题和评论。

- 任何人都可以阅读公开话题和评论。任何本站已登录浏览器用户都可回复，包括发布组织以外的人。个人私有话题只有所有者能够访问。
- 组织当前的观察者可以阅读内部话题。成员还可以发起内部话题并评论。管理员可以管理话题并代表组织发布。角色被撤销后访问立即受限，角色查询失败时不授予组织权限。
- 列表、详情和评论都按话题已存储的所有者及可见范围判定。通过 NyxID 签名校验的代理主体可以按所有权、组织角色及可见范围发帖、回复和修改话题或回复。删除需要本站的已登录浏览器会话。
- 同时尝试发布话题和添加受限评论时，原有受限回复仍然保密。公开已有受限话题前须先清空评论。客户端按旧可见范围提交或修改评论时，服务端拒绝这次写入。
- 重启 API 后仍能从独立 MongoDB 读取原话题。每个话题和有数量、长度上限的评论放在同一文档，使写入能同时核对范围并修改内容。CI 使用 MongoDB 验证角色变化、并发公开和分页，并通过构建出的 API 镜像读取公开话题列表。[需求 #16](https://github.com/ChronoAIProject/chrono-app-template/issues/16)
- 话题和评论分页保留排序后的前 20 条，仅在还有记录时返回本页最后一项的 ID 作为 nextCursor。列表可按各自的页长调用同一生产函数。Verus 检查函数按原顺序保留前缀，仅在本页非空且还有记录时返回末项下标。页长为零时返回空页和空游标。

## 为编号命题创建证明仓库

`app/numbered-repository-provisioning`

未经用户显式授权，不得改变[证明模板与网站契约 v1](template-contract.zh.md)。模板、网站和验收工具都遵守此约定。[路线图 #1095](https://github.com/the-omega-institute/lean4human/issues/1095)

门户使用发布组织的 GitHub App，从登记的公开证明模板在部署指定的 GitHub 组织下建仓（production 为 `lean4human`，staging 为 `lean4human-staging`），公开仓名与发布时分配的正式题号 `problemId` 完全相同。重试沿用同一题号和持久化的创建证据。

- 建仓前核对安装覆盖新仓并授予 Repository creation 写入及 Contents 读取，令牌限定为这两项及 Metadata 读取。核对源仓是公开模板，保存模板默认分支的提交和树及本次创建标识。
- 建仓响应不明时，核对公开仓身份与本次创建标识。GitHub 返回模板 ID 时也核对其值。归属不明的同名仓保持原样，管理员能看到冲突。
- 核对初始提交的树与模板树一致后，保存初始提交及十进制字符串形式的仓库 ID 和 App 安装 ID。模板的固定目标验证通过前，题目保留供应中状态。[需求 #6](https://github.com/the-omega-institute/lean4human/issues/6)
- 交给目标初始化前，使用仅限已核验仓库 ID 且授予 Webhooks 写入的令牌，在该仓配置订阅 `workflow_run` 和 `pull_request` 事件的 JSON webhook。向 HTTPS 门户的 `/api/github/webhook` 投递仓库密钥签名的事件。保存 webhook ID，响应不明时按原发布标识恢复该 webhook，保留其他 webhook。公开证明状态以核验后的 `proved` 回执为准。[需求 #9](https://github.com/the-omega-institute/lean4human/issues/9)
- 写入首次题目发布提交前，为已核验题仓开通 GitHub Pages，将发布源设为 GitHub Actions。仓库 Website 为空时，填写 GitHub 返回的 Pages 站点地址。重试时复用已配置的站点，并保留已有的 Website。开通令牌只对该仓库 ID 申请 Pages 和 Administration 写入权限。
- 仓库和 webhook 核验后，按[初始化契约](template-contract.zh.md#单文件初始化与校正)选择写入方。新版门户调用一次 Generate，再向已核验仓库单次写入公开的 `problem.json`，初始化不消耗门户 GraphQL。题仓 Actions 负责绑定登记和应答、生成 README 和 Lean 文件。校正只更新同一输入文件，收到签名通知后回查同次生成结果。仓库配置、题仓工作流和正式验收独立计量。
- 旧题沿用原模板和原发布路径。网站仍核验原仓、分支和字节，改绑空登记和两份应答，按现有 FILEMAP 追加必要文件，保留原准备链接。新旧路径都只对已核验的仓库 ID 申请 Contents 写入权限。
- 空登记表、准备中的目标或尚缺匹配默认分支演绎证据的目标留在公开题库之外。仅采纳单一已准入的开放命题，且 `Target.lean` 与由冻结格式和文本生成的 Lean 文件逐字节相同。核验原始来源和审核材料、维护者 PR 和固定 Mathesis 演绎记录属于同一仓库及基线，再原子保存目标和 `ready` 状态。

## 用 Nyx Assistant 文字聊天、语音通话和操作门户

`app/nyx-assistant`

访客为文字聊天和临时语音通话授权助手 Key，两种模式可通过同一组已登记的页面工具操作门户。

- API 未设置环境变量时启用，显式 false 时不加载挂件代码。外观导出不携带助手开关。
- 助手入口和已打开的聊天面板使用站点当前配色。
- 在支持的浏览器上，SDK 重新核验并恢复加密的子凭据。在原标签页和门户账户下刷新，可以恢复同一子凭据的面板开合状态、草稿和最近的文字对话。账户或凭据改变后，记录分别存放。刷新会结束进行中的语音通话。
- 访客可以在挂件内开关语音。拨号时由 SDK 向浏览器请求默认麦克风，开发者无需配置设备。没有输入设备时可继续输入文字，接入麦克风后可以重拨。
- 访客授予麦克风权限后，可使用已授权的 llm-openai 连接开始临时语音通话。文字和临时语音都可以在题库与账号页间导航，并切换已登记的语言。
- 访客可以通过助手打开登录入口。通过助手读取账户详情或退出登录时，需要与当前浏览器账户匹配的个人 Key。[需求 #23](https://github.com/ChronoAIProject/chrono-app-template/issues/23) · [需求 #24](https://github.com/ChronoAIProject/chrono-app-template/issues/24) · [需求 #26](https://github.com/ChronoAIProject/chrono-app-template/issues/26)

## 站点与仓库文档可扩展的多语言支持

`app/localization`

首次访问默认英文，可选择简体中文；URL 指定语言，浏览器记住选择。

- 题库、故事页、账号页及 OAuth 返回保留所选语言。语言切换保留当前页面及已打开的助手。
- 题库、题目详情、故事页、公开贡献者档案页（`/{locale}/contributors/{githubId}`）及账号页使用带语言前缀的可分享路径。故事页的路径为 `/{locale}/story`。直达、刷新及前进后退保留目的页。已有的题库与账号片段式书签会转到相应的新路径。已移除页面跳转到同语言题库。
- 开发协作和仓库 Agent 回复默认使用简体中文。安装后，AGENTS.md 和 CLAUDE.md 均打开简体中文指南，指南链接到英文版。增加语言只需登记代码及翻译资源，无需增加业务分支。

## 发布已保存的 Lean 命题

`lean4human/problem-publishing`

当前部署组织的管理员可在组织权限页下载公开题库备份。备份保留原组织、冻结题面、题仓和目标身份以及与之匹配的证明、否证回执，采用 MongoDB Canonical Extended JSON 保存原始 BSON 类型。

部署者在 API 设置 `L4H_PUBLISHER_ORG_ID`。当前发布组织的 NyxID 管理员可通过发布 API 保存和重开草稿、发布及恢复建仓。浏览器和代理每次读写都重新查询当前组织角色并执行该操作的授权策略。代码默认仅向管理员授权。浏览器写请求校验同源，带有预期主体的请求还要核对当前浏览器账号。

- Agent Key 通过 NyxID OpenAPI 发现列表、草稿读取和保存、发布、恢复、元数据修正及证明重放。每次代理调用都校验新签名断言，使用短期 `account:read` 委托令牌核对同一主体的活跃账号及其当前组织角色。无委托头时，可使用 NyxID 转发的 bearer 和匹配的用户信息核对当前角色。代理请求以签名主体授权，忽略浏览器 Cookie。
- 获得发布权的调用方可以一次提交完整题面，并用小写 UUID 标识这一发布请求。同一主体使用同一键并发或重复提交相同内容，得到相同的永久题号和发布记录，保留实际发布主体、原始出处和译文。用该键提交不同有效内容返回 409。授权、内容和 Lean 验证在保存或建仓之前完成。
- 组织管理员可在组织权限中为活跃且归本组织管理的 NyxID General 服务账号授予或撤销 `problem.publish`。获准账号可用带 `lean4human:problem.publish` scope 的 `client_credentials` 访问令牌提交已保存的版本。API 核对令牌签名、签发方、受众、有效期和 NyxID 令牌状态，并按同一组织动作规则检查获准角色或服务账号 ID。代理使用签名声明，直连服务账号使用实时 UserInfo 声明。两者都须满足已配置的任一完整条件组，缺少必需字段的条件组不能通过。发布授权适用于完整题面和已保存版本的发布，以及对同一已编号记录恢复建仓。

- 首次发布需要题名、数学原文和 Lean 陈述。请求只提交已保存的版本号。服务端冻结该版本的题名、原文、来源、假设和 Lean 陈述，同时记录发布者和永久题号。冻结 Lean 输入格式，完整文件保持原字节，封闭 Prop 表达式生成确定的 `wishpool_target_prop` 模块。
- 具有 `problem.publish` 权限的部署组织管理员可先归档无人投稿的题目。用管理员详情的内部 ID 调用 `POST /api/v1/admin/problems/{id}/archive`，请求示例为 `{"revision":3,"repositoryId":"1234567","archived":true}`。只允许已就绪题仓的原准入合并 PR，尚未生成首稿的题仓须无 PR。发现其他 PR、站内证明或否证活动、待处理投稿或无法核实身份时停止归档。中断在 `archiving` 时可重送原请求。返回 `archived` 后原题退出公开目录，仓库原址只读，资料及历史保留。用当前版本向同一接口提交 `archived: false` 可恢复原来的发布状态和仓库写入。如需重新发题，按已有流程另建新题。[验收 #1183](https://github.com/the-omega-institute/lean4human/issues/1183)
- 首次发布在冻结草稿、分配题号及请求建仓之前，使用固定版本的 Mathesis 检查实际要写入 GitHub 的 `Target.lean` 字节。检查失败时返回 HTTP 400，包含 `invalid_lean_target` 和验证器的原始诊断。管理员可以编辑草稿后重新提交。[发布前检查 #68](https://github.com/the-omega-institute/lean4human/issues/68)
- 各学科共用命题仓名格式。首次发布时，服务端从草稿 ObjectId 生成 UTC 日期时间与至少四位的十六进制短尾码，冻结英文命题短句和完整题号。新短句采用 PascalCase，以大写英文字母开头，仅含 ASCII 字母和数字，长 1 至 63 个字符。例如 `AddingZeroPreservesEveryNat`。题名过长时由发布者用完整英文单词改写，既有题号和原请求重放沿用原拼写。发生碰撞时原子延长尾码。并发发起或重启后重送同一草稿版本，均读取该草稿原来的题号。公开查询仅接受正式题号。
- 管理员可用 `POST /api/v1/admin/problems/{id}/recover` 按原 BSON ObjectId 从已编号发布记录的检查点继续建仓。请求无需提交编辑版本。
- 录入者可按原论文批量收录问题及猜想，保留原文分类、已知解答及作者，复用已收录的同一命题。独立评审核对完整证明或否证与本站精确命题及引文角色，读者在「未收录解答」下可排除已登记完整解答的题。管理员在题仓 PR 引用 trureturing 对应声明，读者可分别核对文献与本站回执。[录入技能](../.agents/skills/import-open-problems/SKILL.md)
- 每个标签持久保存小写英文稳定键、类别、英文名和中文名。支持学科与主题、题目出处、原文表述和专题。出处与表述描述本题采用的原文条目，文献定位和经验证的证明结论各自保留。来源可用原创说明或自由文本。结构化文献可保存书目信息、DOI、带版本的 arXiv ID、公开链接和原文位置。
- 旧客户端通过 `subjects` 新增词表外的主题时，须提供中英文名。用明确提供的英文名生成稳定键，重名或无法生成时可改用 `tags` 指定键。已有题目的标签及旧链接仍可继续使用。
- 题目及其译文只在题面和假设中接受展示公式。Lean 输入、固定稿逐字摘录、对应 Lean 片段和证明按各自协议验收。参考文献 URL 按链接语法验收。其他展示字符串使用纯文本，包括题名、来源、书目、定位、学科、标签、署名、归功、价值和贡献说明。相同规则适用于草稿、发布、论文建题、来源校正及元数据更新。服务返回 HTTP 400 和具体 JSON Pointer，题名沿用 `formula_in_problem_title`，其余公式错误为 `formula_in_plain_text`。机器回执保存在核验记录。遇到旧书目中不能按纯文本展示的字段，公开详情优先读取同条引文的可读语言版本，再使用文献标签与原文链接。引用顺序及冻结原稿按原记录保存。已成功的发布按原幂等键恢复。[字段约束 #819](https://github.com/the-omega-institute/lean4human/issues/819)
- 论文清单的条目陈述、逐字引句、处置理由和检索依据是数学阅读段落。论文名、原文定位和派生条目的定位目标使用纯文本。讨论标题和正文、评论、更正、治理理由和个人分工披露也是纯文本。独立核验中的科学异议依据（`findings[].evidence`）和裁决依据（`responses[].evidence`）可引用公式，详情页为两者排版。形式证据和原稿按业务协议原样比对。服务对 URL、对象号、摘要、日期、枚举、数值和权限声明使用各自的类型约束。[论文和社区入口 #822](https://github.com/the-omega-institute/lean4human/issues/822)
- 管理员可按站点登记的语言保存题名、陈述、假设、来源、引文和原文定位的译文，并按所选语言预览已保存草稿。
- 已编号命题可按当前版本修正显示题名、译文、标签和文献。冻结输入、仓库、目标和证明记录继续关联原题号。
- 草稿可保存未填完的资料。首次发布和已编号题元数据修订要求在原文已证、猜想、开放问题、定义、其他五种规范形式中明确一项，可以附加描述性标签。论文自动建题从已审条目继承形式，内层材料显式填写时须与外层一致，冲突在投稿时给出。对既有编号的相同请求重放继续返回原回执。首次发布要求填写出处、假设、目标类型、作者、原文位置、既有成果归功、中英文题名、陈述和用途，以及 Lean 输入。发布时冻结这些资料，使用正式题号建仓。站点写入原稿和固定的 Lean 文件后，自动用真实原稿提交及其摘要登记目标。恢复须核对对应冻结版本的字节，已准入的命题代码保持冻结。[发布登记路线图](https://github.com/the-omega-institute/lean4human/issues/205)

- 题目已登记且还未受理来源审核时，具备 `problem.publish` 的调用者可用当前版本、原稿提交和 Lean 摘要校正双语题名、题面、假设、来源说明、价值说明、归功或 Lean 目标。请求只需提供要改的文字字段。显示题名已正确时，只要冻结题名仍有差异，或旧稿尚未显示已登记的中文题名，仍可提交同值校正。仅校正题名时保留 Lean 文件字节及摘要。归功可指定文献类别 `open-question` 或 `written-result`，省略时沿用原类别。替换 Lean 时沿用原输入格式，并用首次发布的 Mathesis 检查校验实际文件字节。门户先保存请求，再用 GitHub App 提交新原稿和准备 README。替换 Lean 时一并提交目标文件。门户将待审登记指向新提交。正式题号和题仓保留，旧稿和旧 Lean 文件仍可按原 Git 提交查阅。[原稿校正 #355](https://github.com/the-omega-institute/lean4human/issues/355) · [类别校正 #549](https://github.com/the-omega-institute/lean4human/issues/549#issuecomment-7556315476) · [冻结目标修订 #615](https://github.com/the-omega-institute/lean4human/issues/615) · [说明字段校正 #639](https://github.com/the-omega-institute/lean4human/issues/639)
- 校正与来源审核通过同一题目记录的条件写入争用。校正中显示 `correction_pending` 并拒绝审核提交。重放相同请求或运行恢复接口，可在读取实际提交及登记后继续。校正完成后，独立来源审核使用新提交及该提交的 Lean 摘要。Lean 字节变化时，门户将替换者的认证主体与新提交和摘要一同持久保存。受理新审核前，门户核对这组坐标。不同主体可按原流程签发。替换者本人具有组织管理员角色和 `problem.review` 权限时，可核读独立完成的逐项来源复核材料，并随材料提交 `replacementAttestation: "verified-independent-content-review"`。站点将声明随签发主体、来源提交、目标摘要和材料一同保存。目标准入仍要求现有题仓 CI 通过。
- 已受理来源审核的未准入题，只有在 `failed / awaiting_target` 时才可替换，并须确认固定版本的可信维护工作流中，同题仓、原维护 PR、base 和 head 对应的运行及维护作业均已完成且结论为失败。满足条件后用同一校正入口替换 Lean 字节。准入条件以 CI 结论为准，维护者使用日志定位故障。仅跳过维护作业已确认未执行任何步骤的运行。较新成功或在途运行阻止修订。修订预留和旧审核合并授权在同一 MongoDB 记录上互斥，GitHub 保留原 PR 和分支。门户按预期默认分支 head 提交，登记新来源和摘要时归档旧审核和失败证据。遇并发变更，确认未落地并阻止迟到写入后才释放预留并返回冲突。已经落地的修订按原签名提交和登记恢复，未知时保留预留。[冻结目标修订 #615](https://github.com/the-omega-institute/lean4human/issues/615)
- 已准入题目的双语题名可沿原题号发布勘误。具备审题权限的管理员可对已完成内容复核的候选签发修订。签发记录区分原来源审核者与实际签发者，绑定原准入来源、题仓 PR 的 base 与 head 及候选稿摘要。题仓维护检查核验 README 与目标登记中的题名差异，门户按受保护的 PR 合并结果公布生效稿及原稿坐标。题目已有的准入、证明和否证继续按各自的冻结版本核验。同一候选可恢复，分支提交变化需按新的固定坐标核验。[已准入题名勘误 #868](https://github.com/the-omega-institute/lean4human/issues/868)
- 独立审核接口提供同一冻结提交的原稿与命题文件直达链接，接受真实的逐项题意核对并记录已认证审核者，将审核绑定到原稿提交和冻结 Lean 文件。成功交付原生审核证据并核验默认分支演绎后才开放证明投稿。门户以草稿创建准入 PR，登记实际 PR 编号后才标为待审并验证该提交。重试从已有 PR 的状态继续。审核文件已按相同路径、归属及依赖预留时复用原登记，声明冲突时停止准入。相同审核可以幂等恢复，矛盾的审核或不同的命题不能替换既有记录。[审核 #213](https://github.com/the-omega-institute/lean4human/issues/213)
- 发布 API 返回建仓步骤、已验证的仓库及固定提交的冻结输入链接和失败信息。仓库验证后处于 `awaiting_target`，读回已准入且与候选 Lean 文件匹配的目标及原始演绎证据后才设置 `stage: ready` 并进入公开题库。[发布 #5](https://github.com/the-omega-institute/lean4human/issues/5) · [建仓 #6](https://github.com/the-omega-institute/lean4human/issues/6) · [学科 #14](https://github.com/the-omega-institute/lean4human/issues/14) · [文献 #15](https://github.com/the-omega-institute/lean4human/issues/15)
- 仓库签名的固定 `paper-publish` 工作流在默认分支完成后，门户按已登记的仓库和安装读回已初始化的目标。门户持久保存签名完成事件后确认收件。所有 API 副本由一个持租约的 actor 核验证据，无需等待原回调。租约到期后其他副本可以接管。GitHub App 核心额度用尽时保留原事件，记录请求 ID 和重置时间。接管的 actor 也在同一重置时间后继续核验。证据通过后才登记就绪。管理员仍可主动恢复。
- 已提交的来源审核经核验绑定到受管 PR 的 base 和 head 后，门户保存等待记录。普通论文投递在等待期间不向 GitHub 发请求。签名维护事件或发布者显式恢复按当前候选及实际 jobs 核验合并条件。主分支发布运行的回执保存步骤被跳过时，题目继续等待准入证据。[来源审核恢复 #729](https://github.com/the-omega-institute/lean4human/issues/729)
- 发布、来源审核和证明处理使用同一 GitHub App 安装时，每个副本都先遵守已记录的限流截止时间。主限流按资源区分，安装级退避覆盖该安装。两个副本同时核对同一授权范围、题仓、提交和路径的文件时，共用一次经过内容校验的上游读取。读取失败可重试，文件邮箱可在宿主退出后接管。Redis 从写入时起限时保留已校验的小文件，读取和竞争回填均沿用原到期时间。证明回执可在同一授权范围内复用冻结基线上的登记表，缓存丢失后沿用授权读取和持久收件流程。[读取合并 #527](https://github.com/the-omega-institute/lean4human/issues/527) · [缓存与恢复 #722](https://github.com/the-omega-institute/lean4human/issues/722)
- 初始完整文件树已确认缺少 FILEMAP 时，发布回读可复用该树的检查结果。恢复时按原树身份补取缺失的证据。配置 webhook 前按 GitHub 分页读取全部条目。[发布与回读](https://github.com/the-omega-institute/lean4human/issues/949)
- 初始化时，第一次读取已核实的初始提交可合并取得注册表和两份模板配置，逐文件验证字节并复用已有授权缓存。发布和审核按相同授权、仓库及有方向的固定提交对复用已经核实的祖先关系。新仓身份确认后，MongoDB 保存仓库数字 ID 和根提交核验的到期时间。后台接管到期任务，遇到暂不可读的分支有限重试，核对原模板树后继续发布。[配额设计与生产验收 #673](https://github.com/the-omega-institute/lean4human/issues/673)

## 科研候选调度

登录用户可通过 research-watch 订阅四类定向候选，查询在办任务，确认收到、接受、跳过或反馈处理结束。按[双向分发契约 v2](../docs/research-dispatch.zh.md)绑定连接、核对投递与恢复未决请求。冻结后的跨端契约调整须另获用户明确授权。

[多连接单发 #1388](https://github.com/the-omega-institute/lean4human/issues/1388) 允许同账号并行使用不同的会话 UUID。每条认证 WebSocket 启动一个本地 Kameo Actor，独占该连接的写端、心跳和订阅。读端一次只等待一条消息的处理结果，连接关闭后停止并收取 Actor 结果。每个账号下同一会话的重连才替换原路。账号、会话和连接代次由服务端从签发和核销结果取得。MongoDB 在同一账号文档中按路存放在办，写入时核对版本和代次。不可同时为同一账号重复分发一项候选或多项核验。每日发现名额和正式领票资格按账号计算。历史按账号去重，实时订阅按连接计数。原版未决记录保留到期，禁止转给不明会话。

[调度路线图 #1237](https://github.com/the-omega-institute/lean4human/issues/1237) 的服务端设计沿用已接入的 Kameo 私网和 MongoDB 条件写入。每个连接独立按账号散列时，看不到其他用户在做什么。公开候选也无法单独表达同一轮次的票据到期。服务端按下图分开处理通知、选题和正式领取。

```text
MongoDB 轮次、题目 -> 每副本共享读取 -> 内部快照变化
                         |              +------> 已订阅且空闲的连接
                         +-- 轮次版本或有效票数变化 -> 等待核验的连接
NyxID -> Redis 核销并绑定会话代次 -> 各连接 Actor 按订阅和本人资格筛选
                                          |
                       MongoDB 有效租约 -> Kameo 调度 Actor
                                          | 有在办 -> 恢复原号与期限
                                          | 无候选 -> idle，等下次变化
                                          + 选中 -> 账号版本、会话代次和租期条件写
                                                        |
AI <-> research-watch 0.8.0 <-> 核对代次后投递 <--- researchDeliveries
 |                                                        |
 +-- 本人显式领单 -> AssignmentActor <--- 已接受的核验轮次偏好
                          | 原票有效 -> 返回原票
                          + 重验资格和名额 -> 轮次条件写 -> 正式票据或空结果
```

- 有读者时每副本复用五秒一次的快照。有效票数包含邀请，过期不再阻挡本人。内部变化只触发重新筛选，不向其他会话公开票数、期限、身份。仅正式申请处理逾期结算。用户结束或跳过后先收到回执，三秒内可重新订阅或主动取下一项，未操作时自动补发。
- 每个账号的各会话从上次处理的类别之后轮转。同类优先在办人数少的任务，同人数从上次投递位置之后继续，稳定队列超过最近 64 项也能走遍。核验按本人资格过滤，接受后正式领单优先尝试同轮同阶段，失效时回到合格备选。修订与证明允许协作。发现按账号每 UTC 日至多一次。分散范围限于现有候选集，包括最近 50 道公开未证明题。
- MongoDB 的 `researchDispatch` 按数据库时间登记八秒租约。持有者串行选题，提交前由数据库检查截止时间和账号版本。重连先读 `researchDeliveries` 的在办记录和有界回执。连接失败且尚未发送时等原租期结束再路由一次，结果不明先读回。Redis 仅提供短期凭证、会话代次和在线统计。无法核验时关闭连接重新认证，只有确认代次不同才报告接管。
- 验收使用两独立进程各 50 个并发账号和相同的 100 个候选。统计调用调度至取得结果的耗时，排序取第 95 项，健康隔离环境目标小于两秒。核对 100 个不同题号和投递号，终止持有者后 30 秒内另一个进程恢复原号。该测量不包含登录、客户端网络和候选构造。另测 WebSocket 唤醒、重放和权限隔离。
- dev 验收后从 main 单发。滚动期间旧副本仍可能按旧策略选题，所有入口完成升级后才验收跨副本分散。若出现错投、重复在办或无法恢复，停止推进并按[部署流程](../docs/deployment.zh.md)回退服务端。保留既有票据、投递与回执，新增游标字段可缺省，旧实现忽略它们。回退期间不保证统一排序和席位唤醒。

### 管理员调度监控

[领取与成果核对 #1371](https://github.com/the-omega-institute/lean4human/issues/1371) 在原有统计窗口内按派单调用的最终回复汇总 `history.claimReplies`。返回票（含重复取回）、明确无匹配、参与受限、结果待确认、旧记录或未知分类各列次数、去重账号数和最近时间。五类次数之和是已记录的申请次数，各类账号可能重复。只在明确返回空任务时计空领。异常退出可能已有写入，须核对原任务。回票不能证明客户端已收到，不能用新发或交回数倒推领取结果。旧服务没有该字段时仅显示已知的申请和空领。

本人活动以已有任务、本人交回记录和论文轮次决定分别为据，仅为可读轮次提供详情。贡献按原 PR、固定提交和验证运行查证，已知结论可进入对应题目证明或否证记录，仍须比对提交。禁止借账号、时间或管理员聚合反推匿名核验关系。

[现场诊断 #1340](https://github.com/the-omega-institute/lean4human/issues/1340) 复用管理员浏览器会话或本人 NyxID 委托。读 `subscriptions.intake` 时先判断是否有在线认证订阅（online），没有在线且有未知记录时显示 unknown，其余有失联记录时显示 lost，无记录才显示 none。来源不可用保留 null。六种状态的 `stateCounts` 和仅计等待者的 `waitingReasons` 在分页筛选前计算。持有待办、接受任务和持有正式票分别统计。零订阅时核对 CLI 登录状态、服务授权及 ready 回执。

历史的 `windowStart` 是统计窗口下界，`since` 是开始采集时间。未满 26 小时或起点未知、已知记录缺口、记录可能截断分别在 `coverage` 中标出，可以同时发生。四类任务按事件分别展示 `lastEventAt`。核验的 `lastReviewAt` 包含到期及撤销。时间取窗口内已观测事件的最大值，无记录为 null。同一时刻保留并列事件，不用不同任务的时间拼接一次执行。客户端报告完成与正式交回独立核对。

[路线图 #1260](https://github.com/the-omega-institute/lean4human/issues/1260) 在现有论文管理页提供只读监控。浏览器管理员使用 `GET /api/v1/admin/research/dispatch`，校验当前组织权限与预期主体。接口不缓存，不获取调度权、领取、延长或撤销任务。可选参数 `task` 按四类订阅筛选，`state` 取 waiting、offered、received、accepted、lost 或 unknown，`page` 从 1 开始，每页 20 行。筛选只影响明细和匹配数。用连接期随机代号排序，不披露其他账号、票据、操作凭证或原始消息。

| 来源 | 管理员可以核对的结果 | 边界 |
| --- | --- | --- |
| Redis 在线统计与认证连接 | 已认证的在线、工作、等待，认证订阅范围、最后有效心跳和最近决定 | 同一账号可以有多条连接，不能按在线数推算人数 |
| 公开科研快照与调度 Actor | 当前候选、未匹配原因、租期 | 快照包括最多 50 道证明题和一个 UTC 发现批次。候选仍受本人资格与近期历史限制。租期只说明当前登记 |
| MongoDB 投递与回执 | 每类已投递、已收到和已接受的有效在办，含断线待恢复 | 操作次数、独立账号和投递数分别统计。完成仅代表客户端反馈 |
| 正式领取 Actor 与论文轮次 | 领取负载、正式在办、恢复、空结果、交回报告与超时 | HTTP 成功可能是恢复原票或空结果，不能据此推算新票和接受数 |

从真实决策和条件写获取观测。每个账号或轮次最多保留 512 条精简标记，领取尝试记录闲置一天后由 MongoDB 自动清理。按数据库时间统计最近 24 小时的状态变化，向前多取两小时判断跨窗到期。接受率只统计窗口内新发并在观测时已接受过的不同投递，分母为空返回 null。投递标记随原记录限量保留。首次采集不足 26 小时、记录截断或存在已知缺口时标明覆盖不完整。缺失来源返回 null，全部不可读返回 503。采样并发进行，各来源的时间可能不同。

每副本沿用共享读取和本地 WebSocket，不新增消息队列。Redis 按当前连接代次记录同一投递的有效 Pong。主动退出单独记录。确认连接断开或超时后，距最后有效心跳满 60 秒标记失联，满 120 秒且同一投递仍有效时，允许调低证明和修订的推荐占用并唤醒合格等待者。重新认证后旧连接不能续期。仅记录陈旧、缺少断线证据时显示未知。未观察到有效心跳、Redis 读取失败或关闭该策略时保留原排序。将服务端 `RESEARCH_REDISPATCH_DISABLED` 设为 `1` 并更新各副本即可单独停用补派，保留观测与原号恢复。两小时投递期、正式票和计分规则保持不变。

## 浏览热点问题并投票

`lean4human/hot-problem-voting`

- 首页订阅 `/api/v1/problems/hot/live?locale=zh` 或英文流。首帧直接给出最近已发布的匿名榜单，每条连接每五秒最多收到一次变化后的榜单。匿名访客通过正常的 WebSocket 首帧展示榜单。登录用户首次加载用一次热门题 HTTP 读取校准个人选票。浏览器为断线重连及 HTTP 回退加入随机延迟。每个副本的公开 WebSocket 端点共享 4096 个连接名额，满载时返回 HTTP 503。[首页读写改造 #594](https://github.com/the-omega-institute/lean4human/issues/594)
- 连续科研接收器须先通过 NyxID CLI 登录并核对个人连接。未登录时停止并提示 `nyxid login`。旧地址 `/api/v1/research/live` 返回 401。只有经一次凭证核销的 `/api/v1/research/dispatch` 可以接收推荐。服务内部候选含当前公开异议复核与待核验轮次的 ID、状态，以及最近 50 个已发布未证明题的题号、状态。同时保留按原件摘要去重的最新可公开修订轮次 `revisions`，同版有在审或已选方案时排除。`discoveryDay` 为从 Unix 纪元起的 UTC 日数，提示新一批文献检索。技能启动时选择核验、修订、文献发现、证明中的一类或多类，接收器按所选范围交付和恢复，通知不授予写权限。个人活动、正式认领和票据继续走原有个人接口。升级失败、断线、读取失败或候选过量时，仅允许恢复本人认证会话，禁止回退到匿名或 HTTP 候选轮询。
- 连接 Actor 根据实际待办登记工作或等待，只有已认证会话计入科研在线数。等待和工作期间同一连接用原心跳维持 60 秒租期，跨副本重连去重，被取代的连接不能撤销新租约。首页通过无查询参数的 `GET /api/v1/research/presence` 展示在线、等待和工作会话数，区分零与暂不可用。模型家族自愿披露，按 UTC 分钟首次采样，至少五个会话才展示且向下取五的倍数，不公开原始型号和明细。[架构与验收](../docs/PRD-research-presence.zh.md) · [路线图 #1150](https://github.com/the-omega-institute/lean4human/issues/1150)
- 中英文首页最多展示 20 道已经公开且待证明的题，按累计票数、发布时间和正式题号降序排列。题名和标签按所选语言显示，缺译时依次使用英文和原文。热门待证榜由常驻 Kameo actor 在启动与 UTC 整十分钟窗口聚合维护。匿名请求读取本机最近完成的内存快照。后台计算和其他副本持有的构建租约均允许读者继续取得已发布的结果。启用 Redis 后，已确认的选票、结题、发题、撤题和元数据编辑在健康三副本上十秒内更新公开前 20 名。每批最多记录 64 个投票变更题号，超限时重建。定时校准覆盖漏发通知。登录用户跨副本刷新时，通过投票索引读回本页最多 20 道题的最新票数和本人投票状态。每道题链接到详情，首页提供完整题库入口。[聚合 Actor #289](https://github.com/the-omega-institute/lean4human/issues/289)
- 首页从同语言题库分别取第一道已证明题和已否证题，展示题名、标签与状态入口。待证榜为空时先读已结题示例。某类读取失败可单独重试，暂无示例的类别仍可浏览。[首页结果示例 #104](https://github.com/the-omega-institute/lean4human/issues/104)
- 登录 NyxID 后，每个账号可为每道题投一票。用户可在首页或任何待验证命题的详情投票，包括热门榜外的命题。同源会话提交投票，并发和重试只计一次。两处刷新后均读回总票数和当前账号的投票状态。[详情投票 #246](https://github.com/the-omega-institute/lean4human/issues/246)
- 投票断连或收到 502、503、504 时，首页和详情页按原账号与题号回读一次。仅在本人已投时确认，取消、换号或结果未知时不能显示成功，不自动重送投票。
- 草稿和已证明或已否证的题不能接收新投票。证明与否证继续以已验证的证据为准。[投票 #76](https://github.com/the-omega-institute/lean4human/issues/76)

## 匿名访问高峰时读取公开题库

`lean4human/anonymous-traffic`

- 匿名访客读取站点配置、贡献榜、账本、标签、学科、题目列表和公开详情时，成功的 GET 或 HEAD 可按完整 URL 共享一秒。带身份头的请求、私有路由、写入、错误及设置 Cookie 的响应都带 `no-store`。热门榜按当前账号补齐选票。哈希静态文件可缓存一年。
- 入口饱和时，健康检查仍可用，超过限额的请求收到明确状态码。普通读取有截止时间，持久写入沿用已有回执与恢复流程。合并前记录候选在本机的并发数、延迟和拒绝码。
- 运维人员可按副本配置 MongoDB 驱动池。滚动发布及 CPU 自动扩缩容应符合实测连接预算与租户能力。生产 CDN 命中和按访客 IP 限流通过边缘回执验收。[需求与路线图](https://github.com/the-omega-institute/lean4human/issues/595)

## 在公开题库查找 Lean 命题与已验证的证明

`lean4human/public-proof-catalog`

- 题库列表与详情在题名下先显示有据可查的提出者和提出年份，提出年份待考时展示可核对的原文年份并标明“原文”。仅能证实姓名或一种年份时可单独展示。多人按原文顺序显示，编号指向有原文定位的相应书目。缺少提出者姓名时，按冻结的目标登记顺序另列完整可读的原作者名单（`literature.originalAuthors`）。题库、首页、故事、贡献者档案与引用不得用这份名单推断提出者、年份或引文编号。发布与修订沿用同一文献入口。[学术署名路线图 #283](https://github.com/the-omega-institute/lean4human/issues/283)
- 题库列表与详情显示题目发布时记录的时间。首证、证明与否证历史、账户贡献里的 PR 显示 GitHub 记录的创建时间。界面标注事件和时区，历史记录缺少时间时仍可阅读。正文使用方括号顺序编码，如 `[2]`，链接到同号书目并保留原文定位和网址。[时间 #270](https://github.com/the-omega-institute/lean4human/issues/270) · [引用 #271](https://github.com/the-omega-institute/lean4human/issues/271)
- 迁移完成后，公开列表从题目集合按索引一次读取一页。公开结论、已验证贡献和首解署名依同一题目版本发布。历史无决策指针的题按冻结目标核对回执。直接修改原始回执后，按题重建成功才算完成修正。[目录直读与一致性 #669](https://github.com/the-omega-institute/lean4human/issues/669)
- 匿名访客从中英文首页进入题库，用题号或标题搜索，在单行紧凑筛选工具栏与高密度展开抽屉中组合学科、出处、原文表述、专题、文献背景、Lean 状态和经过核验的贡献，再按筛选结果分页。同类多选取并集，跨类别取交集。题库页面默认选中未收录解答的原文猜想和开放问题，清空标签可看全部题目。只有已就绪的题可被访问。[筛选条空间优化 #305](https://github.com/the-omega-institute/lean4human/issues/305)
- 首页、题库和详情用一致的图标、颜色和本地化文字表示 Lean 状态。Lean 状态、文献背景、贡献类型三个类别内的固定选项各用不同图形与颜色。学科、出处、原文表述和专题仅在组标题显示类别图标，各个自由标签和状态名称使用中性文字。选中与移除有可见的操作提示。[题库筛选 #248](https://github.com/the-omega-institute/lean4human/issues/248)
- 访客可在同一结果页分别展开多道题的完整题面和非空假设。首次展开读取当前语言详情，再次展开复用该行已读内容。加载、重试及题目撤下提示均在对应行显示。[行内预览 #105](https://github.com/the-omega-institute/lean4human/issues/105)
- 题库默认显示英文。每个缺译字段回退到英文，再回退到原文。标签默认显示英文，两种语言新生成的链接都使用英文稳定键，例如 `tag.subject=algorithms`。已分享的中文分类标签链接按原键匹配。旧学科链接继续匹配所选键的并集，包括已归入专题的「集成试点」。[多语言学科与文献 #101](https://github.com/the-omega-institute/lean4human/issues/101)
- 搜索可匹配所选语言、英文或原文标题中的文字，以及完整题号。[多语言题目 #75](https://github.com/the-omega-institute/lean4human/issues/75)
- 访客可分享带语言和题号的永久链接。详情显示题面、假设、冻结的 Lean 陈述和来源，以及当前分类标签、引文和原文定位，并链接仓库及固定提交中的目标文件。
- 发布者可在题面和假设的原文及译文中用 `$...$` 或 `\(...\)` 写行内公式，用 `$$...$$` 或 `\[...\]` 写独立公式。题目详情用 KaTeX 排版，普通文本和无法渲染的公式仍显示原文。
- Detlefs 等已生成公式的题目，在题号、目标 ID、基线提交和源文件摘要都与已发布目标匹配时，中英文详情显示同一公式，按逻辑子句分行，窄屏时可在子句内按运算符折行。详情提供固定的 Lean 源码。[公式展示 #93](https://github.com/the-omega-institute/lean4human/issues/93)
- 题目详情的 Lean 命题、故事页的目标和解答、论文核对材料中可见的 Lean 文件共用 Lean 4 语法高亮。区分声明、类型、证明策略、运算符、字面量和注释，保留源码、缩进和换行，复制时不附加标记。原稿、命令和 JSON 保持原样。[Lean 4 语法高亮 #1328](https://github.com/the-omega-institute/lean4human/issues/1328)
- 从题目详情进入同语言的贡献页。访客可以复制包含实际题仓、固定目标和解答文件的 `lean4human-prove` 技能调用，也可以打开题仓，按步骤 fork、clone、在本地验证解答并提交 PR。中英文首页在命题账本概览条正下方提供显著的「AI 一键参与」技能调用面板，提供 [lean4human-agent-skills 技能仓](https://github.com/the-omega-institute/lean4human-agent-skills)的安装与参与说明，首页首屏主按钮直达同页参与面板。首项「自动参与科研」默认选中，打开页面即可复制使用 `lean4human-auto` 的 `/goal` 提示词。Agent 持续参与论文核验和命题证明，完成一项后接下一项。访客也可选择「自动选一道题」「原证形式化」「攻克开放问题」三种单题预设。选择单题预设即可让编程 Agent 在 GitHub 的 lean4human 组织检索题仓登记表，或从指定题号、链接直接定位题仓。Agent 按准入目标、默认分支的解答路径历史及开放证明 PR 筛选候选，随后 fork/clone、在本地核验并提交 PR。选题全程无需访问本站。解题时使用上游 the-omega-institute/trureturing 固定提交中的技能。原证形式化使用 codex-formalize，开放问题先用 formal-thinking-and-answer 推理，再形式化并向所选题仓提交。[AI 一键参与提示词 #296](https://github.com/the-omega-institute/lean4human/issues/296) · 题仓要求 fork 预检时，贡献者可找到推送提交的证明任务，等预检通过后再开 PR。若已提前开了 PR，可在预检通过后关闭它，从同一分支新开 PR，或重新打开原 PR 以保留讨论。
- 证明 PR 的 Agent 按题仓既有 chrono-harness 工作事件记录工具与已确认的实际模型，在事件前简述本次分工。核验与首证归属只读取现行证明回执和合入事实。维护者可独立复判受控论文赛季的固定题面、原始回答与判据。赛季成绩只描述该次任务表现，正式论文派单、积分及荣誉遵循各自的业务规则。[已发布赛季的固定版本](https://github.com/the-omega-institute/lean4human/tree/5d08e7e58c45d4ac17e7d3ab893b7f2fc0582279/experiments/paper-review) · [论文共识的串谋门槛证明](../experiments/paper-review/README.zh.md)
- 待证明题从题头进入贡献指南。已证明或已否证的题从题头定位同一命题的相应证据，可查看首解作者、原 PR 和合入提交。首解被接纳后，首证作者或题仓写者可以继续更新；只有验证记录时页面注明首解归属待确认。每条记录展示已验证提交、可用的 PR 及其提交者和原始运行尝试。[结论与证据 #106](https://github.com/the-omega-institute/lean4human/issues/106)
- 证明和否证均须匹配登记的安装、仓库及固定目标 ID、摘要与基线 SHA。详情提供已验证的提交及可用的运行链接。真实题目及固定提交的验收依赖建仓和初始化。[题库 #7](https://github.com/the-omega-institute/lean4human/issues/7) · [学科 #14](https://github.com/the-omega-institute/lean4human/issues/14) · [文献 #15](https://github.com/the-omega-institute/lean4human/issues/15)
- 中英文题库可一键筛选原文表述为猜想或开放问题、本站尚待 Lean 验证且未收录文献解答的题目。服务端在分页前排除标有“已有解答”或“文献载有证明”的题目。搜索和分享链接保留筛选条件。[题库筛选 #687](https://github.com/the-omega-institute/lean4human/issues/687)
- 文献背景与 Lean 结果独立展示。可定位、可翻译的引文可以注明书面证明、截至日期的开放问题、原文猜想或先前解答。证据支持的背景、状态和贡献均可点选为标签，既有书签沿用原义。贡献说明只有在种类、说明、固定题面和已验证回执 SHA 一致时显示；没有标注的旧引文继续显示为背景待考。
- 已结题的公开命题在列表与详情中按首个核验通过并合入受保护 `main` 的回执（`acceptedSolution`）返回可选的 `inscription` 铭刻信息，包含结论、提交摘要、PR 与原始 CI 运行链接、UTC 验证时间及作者的 GitHub 身份。合入或作者待确认时省略铭刻。
- `GET /api/v1/problems/tags` 和 `GET /api/v1/problems/subjects` 共用常驻 Kameo actor 的已就绪题目快照。服务启动、启用 Redis 时的公开题库变更及每个 UTC 整十分钟窗口触发刷新。HTTP 从内存处理已选项、历史别名、显示语言回退、排序和截断。失败时保留最近的成功结果，首次成功前返回 503。
- `GET /api/v1/problems/tags` 按编辑标签的类别与键统计去重后的已就绪题数，通过 `TagOption` 返回 `problemCount: u64`。系统标签省略该字段。目录满额时主形式仍可使用形式类配额。冷启动时，只有未被题目使用的主原文形式 `proved-in-source`、`conjecture` 和 `open-question` 可作为 `problemCount: 0` 的种子项。Verus（`verify.catalog-policy`）验证 100 项上限内 `subject`、`source`、`form`、`collection` 四类各有保底配额，未用名额按优先顺序补齐。经验证的排序将已选标签置顶。同一选中状态下，有题标签始终排在零题种子前，按 `problemCount` 降序排列，同题数按主形式种子优先、类别、本地化名称及稳定键排序。[多领域分类与配额 #1072](https://github.com/the-omega-institute/lean4human/issues/1072) · [真实题数与排序 #1118](https://github.com/the-omega-institute/lean4human/issues/1118)
- `GET /api/v1/problems/subjects` 用一一对应的 `subjectKeys`、`subjects` 和 `problemCounts` 数组返回学科键、名称和去重后的已就绪题数。先排已选学科，再按 `problemCount` 降序排列，同题数按稳定键排序，最后取前 100 项。`number-theory`、`quantum-information`、`mathematical-physics`、`statistical-mechanics`、`probability` 和 `topology` 等 `M–Z` 区间的高题量学科由此避开字母序截断。[主站审计与规格 #1116](https://github.com/the-omega-institute/lean4human/issues/1116)
- 命题账本 `GET /api/v1/problems/overview` 在所有 API 副本上按同一主键读取 MongoDB 中已发布的物化视图。启用 Redis 时，已确认新题、结题和首解归属变化唤醒发布者。同一窗口可多次发布，发布序号单调递增。启动和每个 UTC 整十分钟边界校准。每次一起发布公开命题总数、待证数、已证数、已否证数、按 GitHub 数字 ID 去重的已铭刻发现者人数，以及本次成功读取源数据的 UTC 开始时间 `updatedAt`（RFC 3339）。刷新失败时沿用上一次发布的计数与时间。还没有已发布结果或点读失败时返回 503。首页与独立中英文故事页（`/{locale}/story`）的命题账本概览条通过 `/api/v1/problems/overview/live` 同步已发布统计并展示原始快照时间，将总题数链向全部题库、已铭刻发现者链向贡献榜（`/{locale}/leaderboard`）。题库、详情、贡献页及用户中心呈现各领域命题的核验结果与首证铭牌，分别标示文献原作者与本站首证发现者。[品牌故事与铭刻路线图 #260](https://github.com/the-omega-institute/lean4human/issues/260) · [首证铭刻 API #263](https://github.com/the-omega-institute/lean4human/issues/263) · [品牌视觉与故事页 #264](https://github.com/the-omega-institute/lean4human/issues/264) · [公开聚合 Actor 与账本概览路线图 #288](https://github.com/the-omega-institute/lean4human/issues/288) · [聚合 Actor #289](https://github.com/the-omega-institute/lean4human/issues/289) · [账本概览条重构 #290](https://github.com/the-omega-institute/lean4human/issues/290) · [3D 数学观测台与视觉升级路线图 #323](https://github.com/the-omega-institute/lean4human/issues/323) · [几何内核 #324](https://github.com/the-omega-institute/lean4human/issues/324) · [3D 观测台引擎 #325](https://github.com/the-omega-institute/lean4human/issues/325) · [空间视觉升级 #326](https://github.com/the-omega-institute/lean4human/issues/326)
- 首页与故事页 Hero 的全幅黑曜石背景将单个数学结构悬于暖金星盘中央。每次访问随机排列源自 `trureturing-books` 的四种结构：Clifford–Hopf 纤维丛（`hopf`）、极小圆弧测地体（`arc-cell`）、8 字克莱因—莫比乌斯浸入曲面（`klein`）和黄金谐波球与 `Cl(3,0)` 格雷立方（`golden-breath`）。每轮各展示一次，下一轮的首个结构与上一轮末尾不同。每件主体稳定展示约 14 秒，再用约 1.6 秒依次淡出、让金色星盘短暂亮起、淡入下一件。每帧至多绘制一个结构，交接的短暂停顿中主体完全消隐。WebGL2 与 Canvas2D 后备渲染共用顺序和时序，支持桌面被动指针视差，并在 Hero 离屏或标签页隐藏时暂停。启用 `prefers-reduced-motion: reduce` 时只渲染随机选定的静态首帧。背景无边框、HUD、介绍文本或手动控件。首页 Hero 省略单题首证铭牌，让实时命题账本与「AI 一键参与」更早进入首屏。 [全幅 3D 背景与首屏重塑 #335](https://github.com/the-omega-institute/lean4human/issues/335) · [单主体随机轮换 #339](https://github.com/the-omega-institute/lean4human/issues/339)

- 访客从公开题页携带题号、来源或首解证据报告归属问题。具备证明复核权限的调用者可按受保护分支历史和固定目标的核验回执重建首解归属。证据不足或原归属并发变化时保全现有记录。论文行为投诉与个人申诉分别在论文详情和本人账号办理。[归属与申诉 #505](https://github.com/the-omega-institute/lean4human/issues/505)
- 中英文首页、故事页（`/{locale}/story`）、论文页和页脚共同呈现「构建内核验真的人类知识图谱」这一核心愿景。维特根斯坦的「逻辑空间」为跨学科测绘提供哲学依据。研究者与 Agent 把数学、量子物理、理论物理及其他公理科学文献中的复用与推导关系连成边，将假设和结论明确的主张冻结为图谱上的 Lean 命题。四幕依次呈现整份作品的文献测绘与公开纠错、匿名盲审校图、对冻结命题的离线内核定真，以及在图谱中铭刻贡献。访客从各幕进入参与入口或公开依据，并区分文献测绘、题目准入、本站首解与原始文献的优先权。页脚导航覆盖故事、题库、论文、贡献榜与 GitHub。[第三期路线图 #1000](https://github.com/the-omega-institute/lean4human/issues/1000) · [双语叙事 #1004](https://github.com/the-omega-institute/lean4human/issues/1004) · [第四期路线图 #1077](https://github.com/the-omega-institute/lean4human/issues/1077) · [逻辑空间路线图 #1122](https://github.com/the-omega-institute/lean4human/issues/1122) · [愿景主轴校准与首页减负 #1132](https://github.com/the-omega-institute/lean4human/issues/1132)
- 首页（`/{locale}/`）依次展示五部分。首屏以 `MathObservatory3D` 为背景，呈现愿景及 `#agent-quickstart`、`/{locale}/story` 两个入口。命题账本包含 60 格「人类知识图谱疆域」刻度图。接下来是 Agent 快速参与和「从一份原作到人类知识图谱的四幕」。末尾的目录展示「热门待探未知节点」投票榜和「铭刻发现」实例。首页不显示学科题数标签，首次加载不请求 `GET /api/v1/problems/tags`，也不加载或渲染 `LogicSpectrumAtlas`。
- 仅故事页（`/{locale}/story`，`StoryPage`）展示完整宣言并懒加载「人类知识图谱 · 跨学科形式化实录」（`LogicSpectrumAtlas`，生产构建的 JavaScript 分块压缩传输前小于 25 kB）。五个视角覆盖量子物理与量子信息、数学物理与统计力学、数论与算术、组合图论与代数对称、分析几何与熵信息。根据 `GET /api/v1/problems/tags` 仅展示有匹配学科且 `problemCount > 0` 的领域，优先呈现有题的数学、量子物理与理论物理。领域选项卡和题库链接均不显示题数。从 `GET /api/v1/problems` 读取当前学科已发布的 `L4H-` 命题，显示题名和结论，并链接对应题页。每个视角展示原文容易遗漏的条件或边界及冻结在 `Target.lean` 中的命题。访客可在经 Lean 4.35 内核核验的证明（`⊢ P`）、否证（`⊢ ¬P`）和含 `sorry` 的拒收样例之间切换。以确定性 SVG 子图展示 `create`、`local`、`external`、`derived` 四条有向知识边。领域切换栏采用 `tablist`，支持 `ArrowLeft`、`ArrowRight`、`Home`、`End` 键。`prefers-reduced-motion: reduce` 生效时关闭过渡动效，保留全部交互。[交互星谱前身 #1075](https://github.com/the-omega-institute/lean4human/issues/1075) · [实证星谱与叙事 #1119](https://github.com/the-omega-institute/lean4human/issues/1119)
- 首页和故事页的命题账本从 `/api/v1/problems/overview` 的公开快照显示待证、已证、已否证及铭刻人数，沿刻度可进入相应题库筛选。故事页另设文献账本，匿名读取公开轮次或作品的实时核定处置，沿作品和知识边可核对原始依据。[双活账本 #1004](https://github.com/the-omega-institute/lean4human/issues/1004)
- `GET /api/v1/problems/{problemId}` 从已就绪题目的 `workSources` 与 `references` 派生可选 `chartedWorks`。每项提供 `workId`、`title` 和 `confirmed`，并在可用时提供原文 `locator` 与 `sourceUrl`。已确认来源用来源 ID，待确认来源用「来源 ID + 点号 + 题号」。题页经相同作品键一跳回到上游作品，清楚标注待确认的出处。[API #1003](https://github.com/the-omega-institute/lean4human/issues/1003) · [网页 #1004](https://github.com/the-omega-institute/lean4human/issues/1004) · [跨领域作品与 RFC #1074](https://github.com/the-omega-institute/lean4human/issues/1074)

## 科研组织

`lean4human/research-organizations`

- 登录用户在用户中心从本人 NyxID 组织中单选、切换或解除科研归属。个人授权公开、组织主页公开、组织参加分类榜分别设置。组织设置沿用 NyxID 本组织现任管理员资格。账户可撤回历史公开。原有部署权限与个人贡献行为保持不变。
- 独立订阅首解通知并按持久回执及已确认的归属区间增量投影，每题最多一项。回执验证时间所在整秒须在唯一有效区间内。缺证暂不统计，换组和离开不转走旧成果。窗口断档、重启、更正、撤题能校准恢复。首解写入不等待组织模块。
- 中英文一级导航 `/{locale}/research-organizations` 进入公共目录。按组织名称查询、按研究领域筛选，按最近首解、题数或名称排序。允许零成果组织。现任管理员可以维护简介、HTTPS 官网，分别授权主页公开、目录收录和参榜。原有主页和参榜设置保持有效，缺少目录授权默认不收录。关闭主页也会撤出目录和榜单。
- `/{locale}/research-organizations/{id}` 展示组织领域、按领域、分类和结论筛选的首解，以及可逐题核验的历史贡献者。独立 `/{locale}/research-organizations/leaderboard` 按原文已证、猜想或开放问题分别比较，十分钟窗口只安排聚合。各入口读取时核对公开授权。匿名论文、私人身份和成员名单不公开。[设计与验收](../docs/PRD-research-organizations.zh.md) · [公共栏目 #1426](https://github.com/the-omega-institute/lean4human/issues/1426)

## 组织权限

六个已登记的动作可单独设置网页角色、Agent Key 角色和服务账号授权。新动作的三类授权初始均为空。服务账号默认没有授权，每个动作显示 `<permissionNamespace>:<动作 ID>` 的令牌 scope。现有角色覆盖保留升级前对应渠道的权限，原发布授权及 scope 继续生效。当前组织管理员可以为每个动作授予或撤销经过核验的本组织活跃账号。下一次机器请求必须满足令牌范围、当前授权、附加的自动化声明条件和资源约束。

当前的个人组织管理员可通过现有受信的 NyxID 连接读回、授予、撤销或恢复某项动作下单个服务账号的授权。连接提供签名身份和 account:read 委托。管理员先在浏览器登记候选，站点核对账号是否启用及是否归该组织所有。授予时要求当前签发方下的候选记录，浏览器和代理共享组织策略版本。

账号菜单和用户中心在服务端确认当前账号是部署组织管理员后，才显示当前语言的组织权限入口。未登录、权限待查、被拒绝或查询失败时隐藏入口。管理员可在权限页查看角色、业务操作、代码默认授权与 MongoDB 覆盖项。管理员可以设置允许的角色或恢复默认值。Casbin 在下一次业务请求中使用当前策略。并发修改会返回版本冲突。组织话题的他人评论管理使用此授权。管理员可为创建部署组织话题选择多个签名角色、组和权限。每个已选字段至少命中一个精确值，同一条路径内的所有已选字段均须满足。管理员可以另外设置具有不同组和权限要求的路径。调用者必须完整匹配其中一条。保存前分别显示网页适用的组织角色和代理额外需要的声明。已保存的单值条件继续按原值匹配。请求还须通过当前组织角色及资源可见性检查。所需声明缺失、格式错误或未命中时，该路径匹配失败；没有路径匹配时拒绝请求。浏览器会话按组织角色与资源规则授权。代表同一主体且声明相同的 Key 得到相同结果，条件核验无需额外调用 NyxID。

本站另设题目查看、编辑、发布与恢复、证明复核四类授权，默认均为管理员。管理员可为这四项业务分别设置代理签名条件。例如编辑草稿时，调用者须属于编辑组或值班组之一，并持有草稿写入权限。保存前可预览获准的组织角色、获准执行该动作的服务账号和自动化调用的附加条件。代理需要当前组织角色获准，服务账号需要其 ID 列入该动作规则并携带对应的 scope。同一主体访问同一资源时，相同的已验证声明获得相同结果。条件匹配复用本次请求已核验的身份字段。恢复建仓、证明重放及已验证证明合入使用站点在登记题仓上的安装凭据，并核对原冻结输入或证明证据。[六个动作及三种渠道](https://github.com/the-omega-institute/lean4human/issues/197)

权限使用指南用发布题目的例子画出管理员设置规则、Key 代表身份、请求获准或被拒的全过程。管理员可以从 NyxID 提供的可用身份值中选择题库或证明操作要求的条件。重新打开操作时能核对已保存的值，包括当前不在候选列表中的值。[使用场景与验收](https://github.com/the-omega-institute/lean4human/issues/131)

访客可从账户页或权限编辑页打开独立的中英文权限使用指南。编辑页显示业务操作设置，指南可直接阅读。读者可通过关系图了解管理员保存策略、个人 Key、普通组织 Key、由组织管理但拥有独立主体和直接角色的服务账号、NyxID 服务检查、签名主体、应用检查及授权结果。编辑器按需列出当前管理员账号的 NyxID 声明，以及本站同一字段已保存的值。首次配置时，管理员可填写从 NyxID 核对的精确标识。编辑器注明该值由管理员提供，代理实际调用时核对签名声明。候选值绑定当前会话主体和部署组织。当候选值为空或查询失败时，管理员仍可保留或清除现有条件，也可单独编辑角色。

## 管理员查看论文工作进度与最近活跃人数

部署组织管理员从账户入口打开双语论文后台，按既有作品身份统计有投稿的作品，并按当前状态统计全部投稿轮次。筛选和游标翻页保留全站分母。每行显示条目和已有处置回执，旧记录的未知回执可与零条区分。受阻轮次显示已记录的原因和定位，可公开的轮次链接原详情。

同一管理员可用浏览器或携带本人有效 `account:read` 委托的 NyxID 服务读取论文总览、核验派单、定向分发、活跃人数和审核阈值。两种入口返回相同的匿名范围，均复核当前部署组织的管理员资格。核验节点按领取请求取得租约，与推荐调度节点分别观测。无记录、租约到期、节点不可达和来源不可用各自展示。近期核验同时给出统计覆盖、次数和窗口内最近一次申请、空领、新发、续领、交回报告的时间；未观测到的时间为 `null`。

最近 90 秒内，可见登录网页的续期和已受理的认证 Agent 贡献按账号跨副本去重。管理员读到人数、窗口及采样时间。读取失败有独立状态。后台各私有读入口都复查部署组织管理员身份，账号切换后清除旧数据。个人核验材料按原权限读取。[产品定义与验收](../docs/PRD-admin-paper-overview.zh.md)

管理员可在同一页读取派单主节点的租约与实际负载，辨认尚未选主、租期已满和暂不可达。监控只读，选主、续租、认领和结算由原派单路径触发。可核验轮次中已认领且仍有效的票据按账号去重，单列旧邀请与到期待回收票据。匿名任务按到期先后分页，显示轮次、核验阶段、可查的发单时间、截止与剩余时间。可见页面自动刷新，以服务端观测时刻为倒计时基准。[实时派单设计与验收](../docs/PRD-paper-dispatch-monitor.zh.md)

## 从整篇论文生成待解决题单

`lean4human/paper-inventories`

[递归 Paper 的设计和验收样本](paper-tree.zh.md)对应[路线图 #1295](https://github.com/the-omega-institute/lean4human/issues/1295)。这是在研扩展。下面的整篇投稿合同继续适用于现有客户端。

- 作品和实时进展页每 15 秒刷新全站核验汇总。近 90 秒成功申请任务或交回核验报告的 Agent 按账号去重，申请成功但无合适任务也算近期活动。另列当前持有效已认领任务的去重账号、任务总数、初审和异议复核数。缺少读数与真实零值分开显示。公开汇总不随筛选改变，不返回身份、逐篇人数、任务明细、截止或节点信息。[产品定义与验收](../docs/PRD-paper-dispatch-monitor.zh.md#读者怎样判断当前核验活动)

- 作品、实时进展、我的论文共用入口。查作品和题目时保留检索条件、状态筛选、游标及原位置。可见的进展页每 30 秒读取公开轮次。单轮进度与正文共用同一读取权限，仅返回阶段、是否本人投稿、回执数和历史。发生变化时重取正文。访问失效时清空旧内容，网络故障与零值分别提示。
- 我的论文按待处理、等待中和历史记录列出投稿，可从原版核对纠错及修订许可。浏览器按登录主体独立读取全部当前任务，按原截止时间排序，区分已领任务和旧邀请。可见时每 15 秒重验，使用服务端时间显示倒计时，以个人报告和实际超时记录核对结果。查看页面不会领单、延长时限或执行结算。[产品与权限设计](https://github.com/the-omega-institute/lean4human/issues/1063#issuecomment-7651916327) · [读取与恢复](https://github.com/the-omega-institute/lean4human/issues/1063#issuecomment-7651916617)

- 投稿人保留著作权。每份新清单、修订和公开纠错须明确按 CC BY 4.0 向公众许可本次有权授权的原创文字。API 只接受当前的 `contentLicense`，并将其与提交者、版本和内容一同保存。同一提交重试返回既有授权状态。没有确认记录的历史内容不回填许可。
- 两种语言的投稿入口可定位协议。读者从具体清单或纠错核对授权、公开署名与版本链接，可在遵守许可条件时改编和发表后续论文，包括商业出版。引用原文、使用第三方材料和题仓代码时分别查其出处及许可。论文作者、清单代号和形式化贡献者按实际贡献署名。独立核验者保持匿名。[路线图与验收](https://github.com/the-omega-institute/lean4human/issues/1029)

- 读取已受理清单时按保存的原文重建核验提取稿与 Lean 目标，并以实际字节计算摘要。个别新建条目的材料无法重建时，详情标出缺口，保留轮次、引文与可用回执。新投稿仍执行当前展示校验，独立核验须取得完整材料。
Paper 的[可选补交、扩展检索和关注](paper-supplements.zh.md)只在独立入口使用。原目录、投稿与核验没有新增前置条件。

- 访客通过 `GET /api/v1/paper-works`，按题名、引文、DOI、arXiv 或 RFC 标识或受支持的来源 URL，跨清单与已就绪题目检索可公开归属的作品。同一标识的不同写法与受支持的链接归一为同一个 `doi:`、`arxiv:` 或 `rfc:` 作品键，RFC 链接包括 RFC Editor 与 IETF Datatracker。作品详情列出当前公开轮次，以及去重后的已就绪题号、证明状态和原文定位。身份待确认的来源保留各自记录。最后一条公开来源撤下后，目录及作品链接同步撤下。MongoDB 副本集使用快照读取，独立开发数据库使用同一聚合与多数读关注。旧写者退出后可用既有 `rebuild-public-evidence` 重新核对书目标识。[来源检索 #938](https://github.com/the-omega-institute/lean4human/issues/938)
- 按原始出处引用派生作品来源。适用条件为来源 URL 可归一为 `doi:`、`arxiv:` 或 `rfc:` 标识，或 `source` 标签为 `research-paper`、`arxiv`、`arxiv-preprint`、`research-note`、`doctoral-dissertation`、`doctoral-thesis`、`journal-problem`、`research-dossier`、`research-preregistration`、`monograph`、`axiom-system`，或既有规约类 `protocol-specification`、`system-specification`、`standard`、`technical-report`。后续解答引用排除在外。清单与已就绪题目按同一规范标识共用作品键。派生来源以 `workSourcesRule: 3` 幂等对账，每批最多 128 条、8 MiB，并在写入时核对记录版本，保全并发编辑、既有 `doi:` 和 `arxiv:` 作品键及冻结发布原稿的字节。[作品来源分类 #1072](https://github.com/the-omega-institute/lean4human/issues/1072) · [跨领域作品与 RFC #1074](https://github.com/the-omega-institute/lean4human/issues/1074) · [第四期路线图 #1077](https://github.com/the-omega-institute/lean4human/issues/1077) · [主站审计与规格 #1116](https://github.com/the-omega-institute/lean4human/issues/1116) · [科学来源资格 #1118](https://github.com/the-omega-institute/lean4human/issues/1118) · [逻辑空间路线图 #1122](https://github.com/the-omega-institute/lean4human/issues/1122)

- 在可读轮次中，从本轮提交、按日收票到有时间记录的决定和执行节点均可追溯。详情区分同版支持、历史异议、冻结门槛与实际结果，呈现已有公开贡献者代号。已记录的零票与缺资料分别说明，独立核验者保持匿名。
- 桌面和手机目录先呈现论文，两种语言下均可直接使用投稿与核验调用。详情展示来源及本轮状态，读者可按建议处置筛选、展开或按原文位置分享条目。提题标题与陈述采用已提交的译文，并可核对原始依据。纯公式引句和文本中的定界公式可排版阅读，也可查逐字引句。普通文本、解析失败的公式和窄屏长式均可阅读。[真实论文样本与验收路径](../docs/PRD-paper-reading.zh.md)
- 中英文作品目录保留完整书目，逐篇展示非零证明状态及题数，状态链接直达该作品内相应题目。页首可定位投稿与核验调用，搜索无匹配时可直接返回全部作品。[目录设计 #967](https://github.com/the-omega-institute/lean4human/issues/967)
- 中英文「论文」默认按作品汇合公开投稿与已公开题目的可追溯来源。访客可以按题名、引文、DOI、arXiv 或 RFC 标识检索，打开作品，从题目状态筛选进入永久题号。投稿进度按公开轮次状态给出数量及对应分页。切换语言和分享链接保留作品、查询、筛选与页码位置。来源归属待确认及查询失败各有提示。[作品目录与投稿进度 #936](https://github.com/the-omega-institute/lean4human/issues/936)
- 访客可在中英文论文目录浏览投稿，打开清单并查看当前状态。待核验、异议复核、已核验、建题中、已完成及建题暂停的轮次公开。 目录可按当前公开阶段筛选，并可在同一次读取中返回七个公开阶段的全量轮数（含零）。阶段筛选和分页均在计数之后生效。版本化的退修轮次在建题决定开放时仍可见。采纳一版后，同一决定内待核验、异议复核或退修的竞争轮次转为「已被取代」。主目录分页前排除这些轮次，旧链接和版本历史保留票数、公开异议及已获积分。同标题的独立论文分别展示。撤回、治理退回及旧协议的退修轮次由投稿者访问。登录后也默认显示公共目录。[公开论文目录 #383](https://github.com/the-omega-institute/lean4human/issues/383)
- 公开目录、我的投稿与个人 Agent 活动使用相同的轮次状态名称。读者在桌面或手机打开获准读取的详情，可从文字与读屏语义识别本轮在独立核验、等待执行、执行计划、清单完成中的位置和下一步。异议复核、退修、执行暂停标在对应环节。撤回、管理员退回、旧记录的已接纳及未知值按可核实的结果呈现。详情按实际权限显示作者操作，按现有记录展示时间、原因与逐项回执。已完成的轮次中，新分配题号的公开进度以单题回执为准。[论文进度设计与验收](../docs/PRD-paper-progress.zh.md)
- 中英文详情的进度区按原文顺序列出本轮回执中已关联的本站题与已创建的新题。每行展示已分配的永久题号，可跳到原文条目。已有题可直接打开，新题按回执显示发布阶段，就绪后提供公开题页链接。
- 匿名读取 `/api/v1/papers` 的轮次摘要与 `/api/v1/paper-works` 的作品列表及详情时，可取得 `edgeCounts`。它从公开核定的 `planResults` 汇总新建节点 `create`、连接站内节点 `local`、外部关联 `external`、主条目推导 `derived`。作品使用最新有核定回执的公开轮次，草案和历史缺值与真实零计数分别呈现。存在 `decisionSlot` 时可呈现论文域 `contributor` 代号。`addressedCommentCount` 只计本版明确采纳且仍可公开核对的父版纠错。撤回、治理退回及失去公开资格的轮次在下一次匿名读取时退出公开汇总。[公开投影 #1003](https://github.com/the-omega-institute/lean4human/issues/1003)
- 外部复用要求固定到提交及行号的 GitHub Lean 源码和声明全名。核验者独立核对原文、源码和覆盖范围，链接或声明不同不能计作支持。执行前对证据不全的旧条目暂停关联，保留已有回执。轮次详情和图谱返回 `externalEvidence`，分别标识具名声明 `lean`、缺声明的旧源码 `legacy-lean` 和其余引用 `reference`。外部关联数量不能用来推断已形式化的数量。[规则与恢复](../docs/paper-inventories.zh.md#外部-lean-证据)
- `GET /api/v1/paper-works/{id}` 可返回最新公开核定轮次的 `topology`，最多 200 条有向边，保留轮次、处置、原文定位与可用的依据。站内节点只有就绪后才提供公开题号和定真状态，准入中的新项可提供发布阶段。`WorkKnowledgeGraph` 以确定性布局展示这组边，支持按类筛选、键盘与读屏操作、减少动态效果，并打开本站题目、外部依据或同篇原文条目。[拓扑 API #1003](https://github.com/the-omega-institute/lean4human/issues/1003) · [局部星图 #1004](https://github.com/the-omega-institute/lean4human/issues/1004)
- 中英文论文页直接展示 `lean4human-paper-submit` 和 `lean4human-paper-review`。用户复制投稿调用时附上论文链接，修订调用包含当前轮次 ID。参与随机核验的用户复制核验调用。剪贴板不可用时可手动选取页面中的调用。[技能仓库](https://github.com/the-omega-institute/lean4human-agent-skills)投稿 Agent 冻结文献标识、版本链接、原文件 SHA-256 及整篇有序清单。提交者逐项提供原文类别、定位、引句、命题、检索证据与理由，建议新建、关联本站、外部复用、由主条目直接推出或待判断。新建提议附完整发布内容、固定 Lean 目标及 Mathesis 对应提案。
- 用户主动领取时，站内派单 actor 返回请求账号的已有任务，或从其有资格核验的轮次中随机抽取一篇。派单邮箱在内存中合并同账号请求并预留席位，持久化 worker 并行核对和写入。一个账号等待写入时，另一个账号仍能领取无冲突的论文。写入结果不确定时按原轮次、任务号和版本核对。多个 API 副本同时处理领取时，同一账号至多有一个有效任务，新派单有效期为两小时，重复领取保留原截止时间。初审最多允许尚需的支持票数加一人同时领取，复核允许两人同时领取。升级前的邀请凭原任务号在原阶段有效，本人再次领取时，才占用一个尚可领取的名额。同一用户的 Agent 共用一个身份。核验覆盖正文和附录。对于每个支持新建的条目，获派的独立核验者分别审核原文、单题提取稿和固定 Lean 目标，提交各自的逐项审核及对应摘要。异议由新的独立主体复核，成立后退修，修订另起一轮。
- 达到该版冻结的有效支持票数、每项处置确定且异议已解决后确认建题计划。核验通过后即可执行，新版在共识形成前允许作者撤回。自动预检后仅为新建项分配一次题号，逐项记录建题、关联和合并回执。执行受阻时释放该版本以便参与者修订重投，保全已产生的题号和证明工作，继续交付旧轮已分配的题目。
- 预审自动交付时核对真实题仓提交、提取稿及 Lean 字节，题仓维护 PR 和默认分支准入验收完成后开放解题。直接发布的单题沿用已有的独立审核。数学证明或否证仍须取得独立验证的证明回执。
- 普通用户可用自己的 NyxID 自定义连接投稿和核验。本站核实签名、连接目标及个人账号归属，按账号分配独立核验。
- 账号中的 Agent 活动页按已核验的签发方和主体显示本人论文投稿、有效派单、已交核验和已分配题号。旧记录按可核实字段展示。
- 版本与评论保存在站内。普通用户可公开定位纠错、引用直接前版的评论、接手修订。管理员配置正整数支持票数，默认三票，每版采用提交时的值。同一执行决定最多选出一个版本，新版重新接受独立核验。胜出版本引用的纠错按账号记分。
- 新轮次冻结逐项疑点协议。摘要相符、核验完整、逐行认同处置且无待决疑点时，含待判断行的报告也可计为支持。支持数达到冻结门槛时，含待判断行的清单退修。独立复核者逐项提交确认、排除或材料不足的依据。排除甲的疑点后另提的新问题，由下一位独立核验者核对。确认具体疑点后，提出者与确认者同轮各最多得一分。按时交回材料不足的任务不计科学票、积分或核验里程碑。过期派单与重放不能改变新疑点。个人活动可查本人角色，公开退修反馈只列科学理由，旧轮次沿当时规则完成。[需求与验收 #616](https://github.com/the-omega-institute/lean4human/issues/616)
- 接纳及经复核成立的纠错可获论文积分。新规则下每张超时未交的单扣一分，重放只计一次，余额可以为负。系统提前撤销的有效派单免扣。余额至少三分可有两篇待核验清单。具备 `paper.moderate` 的治理者可记录证据、降级或禁用论文参与，下达处分后本人可申诉。[需求 #360](https://github.com/the-omega-institute/lean4human/issues/360) · [设计与交付路线图](../docs/paper-inventories.zh.md)
- 治理者可以从原报告进入同一账号在不同论文上的报告历史。对跨论文重复质量问题作出降级处置时，逐份引用实际报告，记录原文定位和错误。服务按存储中的账号、论文身份及摘要核对引用，本人可以读到各项依据并申诉。[跨论文案件](../docs/paper-inventories.zh.md#跨论文质量案件)
- 治理案件列表自动展示跨论文科学分歧、原文定位、独立复核及分母。有效派单上的合格完整报告若声明了矛盾的源摘要，按不同论文及不同原件去重，首例警告、两例按短档降级（默认 7 天）。恢复后两例按长档降级（默认 30 天），再恢复后两例禁用论文参与直至成功申诉。每次处置向本人提供原始依据，并在到期时重新计算有效资格。[规则与验收](../docs/paper-inventories.zh.md#系统怎样发现跨题风险并自动处置)
- 治理 Agent 可读取当前处分参数、版本历史并预览拟议期限。组织管理员可凭当前版本和理由发布新参数，天数须满足 `1 <= shortDays < longDays <= 365`。每个案件冻结首次警告所用版本，并向本人和治理者提供依据。并发调整、重送及历史恢复均可追溯。[管理员接口](../docs/paper-inventories.zh.md#管理员-agent-如何核查案件和调整期限)

- 登录用户可以在本人论文活动中看到实际记分的轮次、已采纳的纠错角色及适用的超时记录。论文的独立核验身份按本人权限读取。公开履历保留原有代号及汇总结果。[个人贡献 #504](https://github.com/the-omega-institute/lean4human/issues/504)
