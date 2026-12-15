# Lean4Human

[原始审计](https://github.com/the-omega-institute/lean4human/issues/1116)统计了 4,890 道公开题。2026-12-12 16:58 UTC 复查[主站总览](https://lean4human.org/api/v1/problems/overview)时已有 4,891 道。各学科均可写明假设，提交闭合的 Lean `Prop`。

[English](README.md) · **简体中文**

Lean4Human 致力于**发现未知命题、共同构建由 Lean 内核验真的人类知识图谱**——万物皆有其逻辑结构，凡可清晰言说的科学命题，皆可以逻辑为共通骨架汇入同一张人类知识图谱并由内核定真。图谱当前以**数学**（数论、组合与图论、代数学、几何与拓扑、分析学、概率与信息论）与**量子物理及理论物理**（量子信息、贝尔非局域性、纠缠与量子信道、玻色哈密顿谱、统计力学与可积系统）为主力疆域，并向一切可明确陈述为封闭命题的科学公理体系开放，贯通整篇文献清点测绘、随机匿名独立核验、冻结题仓离线内核试金，以及首个有效解答（证明 `P` 或反例否证 `¬P`）的永久铭刻与多角色社区荣耀。每道已发布命题都冻结为独立的永久编号仓库（`L4H-`）；无论手写证明还是驱动编程 Agent，首个通过离线内核试金并合入的证明或否证，都会将发现者的 GitHub 数字身份、提交摘要与原始运行永久铭刻在命题与公开发现者档案页之上。访客可匿名浏览。[中文题库](https://lean4human.org/zh/problems) · [English catalog](https://lean4human.org/en/problems) · [全链路故事](https://lean4human.org/zh/story) · [社区荣耀榜](https://lean4human.org/zh/leaderboard)

按永久 `L4H-` 题号、按真实题量排序的学科与出处标签（数论、组合图论、代数、分析、量子信息、数学物理、统计力学等）或标题检索命题。打开详情即可阅读问题原文、文献背景、上游测绘作品回链、冻结 Lean 目标与首证发现者铭牌；点击**提交证明或否证**即可复制针对该题的证明技能调用，首页默认提供 `$lean4human-auto`，让 Agent 持续参与文献核验和命题证明，也可选择单题任务。整篇论文与文献作品的投稿、公开纠错与匿名独立核验调用可在论文页复制；登录用户可在账号页一屏查看个人证明与测绘荣耀、8 项可核验里程碑、积分额度与治理申诉状态。[技能安装说明](https://github.com/the-omega-institute/lean4human-agent-skills/blob/main/README.zh-CN.md) · [论文与作品页](https://lean4human.org/zh/papers) · [账号与荣耀中心](https://lean4human.org/zh/account)

**题库拒收无法明确验证的题目。** 发布前必须把原问完整固定为一个 Lean 命题，证明或否证该命题就能回答原问。命题的真假可以未知。原文只问“是否存在最大值”时，可以收录存在性命题。原文问“最大值是多少”时，仅能验证最大值存在就拒收。要求分类或构造时，若还需解答者自行定义判据或补充验收条件，也拒收。

录入者可在本仓调用 `$import-open-problems`，按原论文批量录题，查找已有条目，并在题仓 PR 中引用既有形式化结果。[批量录题技能](.agents/skills/import-open-problems/SKILL.md)

生产账本已持续运行并收录数千道经 Lean 内核验证或待解的真实数学与量子物理等前沿命题、首证发现者档案与公开测绘作品清单。参与门户开发可以在本仓提交 Issue 或 PR。[社区荣誉体系 PRD](docs/PRD-community-honors.zh.md) · [品牌审计与战略方案](docs/brand-audit-and-strategy.zh.md) · [发现铭刻架构设计](docs/architecture-brand-story.zh.md) · [人类知识图谱跨学科愿景路线图 #1122](https://github.com/the-omega-institute/lean4human/issues/1122) · [门户 Issues](https://github.com/the-omega-institute/lean4human/issues)

Agent 投稿、核验或讨论时，在本站 API 原业务请求顶层随附 `agentDisclosure.agents`，逐人说明工具、当前运行时确认的实际模型和分工。GitHub 协作沿用 chrono-harness 工作事件，在正文简述分工。任一参与者无法确认模型就停止参与和提交。第一期仅收集参与信息。[参与说明与社区规则](docs/PRD-agent-disclosure.zh.md)

## 门户开发

Lean4Human 基于 Chrono App Template。网页使用 React、TypeScript 和 Vite，API 使用 Rust、Axum、Kameo、Tokio 和 MongoDB。前后端共用一个站点域名，分别由 chrono-cd 把 `/` 和 `/api` 路由到独立服务。[上游应用模板](https://github.com/ChronoAIProject/chrono-app-template) · [模板快速开始](https://chrono-app-starter-chronoai.apps.nyxid.ai/zh/developers/quickstart) · [API、身份与助手](docs/identity.zh.md) · [架构与数据](docs/architecture.zh.md) · [部署与验证](docs/deployment.zh.md)

让终端 Agent 参与已部署的网站时，将站点的 HTTPS 根地址和参与技能一起交给它。技能涵盖官方 CLI 安装、无头登录、个人连接及业务回执核验。[读取参与技能](.agents/skills/chrono-app-participate/SKILL.md)

## 运行时架构

架构指南沿浏览器请求介绍 chrono-cd、API、NyxID 和 MongoDB 的职责，解释 ReplayGuard，并对照 MongoDB 直接读写、有序 actor 命令、MongoDB 和 Elasticsearch 查询投影的适用场景。[请求路径与恢复](docs/architecture.zh.md#运行时架构) · [业务选型与自动扩容](docs/architecture.zh.md#业务选型与自动扩容)

## 本地启动

在 Apple Silicon 上做独立多节点故障与负载验收时，使用[本地可靠性实验室](docs/reliability-lab.zh.md)。下文的日常开发环境保持独立。

准备 Git、mise、Docker Engine（含 Buildx 和 Compose v2 或更高版本）、curl 7.70+、jq 和 OpenSSL。启动本机 Docker 后，在仓库根目录执行以下命令。

```sh
mise trust
mise run app-dev
```

打开 <http://localhost:5173/zh/>。首次启动构建开发镜像，配置[本地 NyxID](http://localhost:3000)、两个测试账号和 OAuth 客户端。Vite 将 HTTP 请求和 WebSocket 握手轮流交给 3001、3002、3003 上的三个 API。修改 Rust 后重新执行启动命令。执行 `mise run app-dev check` 会启动集群、验证双账号登录、施加并发负载，并短暂停掉再恢复 B 副本。`mise run app-dev down` 停止项目并保留数据。

同仓工作树共用一个环境，一次运行一棵工作树。Docker 卷保存数据库和签名密钥。OAuth 配置和测试账号保存在 `$(git rev-parse --path-format=absolute --git-common-dir)/lean4human/dev-cluster/docker`。其中 `keys/account.json` 为本地 NyxID 初始管理员，`keys/second.json` 为普通账号。仅限本机开发，勿上传。可在该目录的 `context` 文件指定本机 Docker 上下文。[分布式验收与故障恢复](docs/deployment.zh.md#本地集群验收)

## 站点配色

在 `app.config.json` 中配置部署使用的配色。

新增页面会继承当前配色、文字颜色和字体。自己的组件也可以写 `background: var(--panel)` 和 `color: var(--fg)` 来使用这些颜色。要为整站换品牌色，在主题文件的预设层之后添加下面的规则。[主题文件](web/src/theme.css)

```css
:root {
  --accent: #087e78;
  --on-accent: white;
  --text-accent: #68d9d0;
}
```

## 部署到 chrono-cd

Lean4Human 的复杂变更先在本地完成压力、故障和性能验收。普通开发合入 `dev` 并通过适用的 staging 验收后，关闭已验收的 Issue 并结束任务。生产发布单独发起。整批发布用 `release/current` 晋级验收过的镜像，需要单发时用 `hotfix/<事项>` 验收并发布单发候选。以下步骤适用于单独部署的实例。[主站上线与恢复](docs/deployment.zh.md#合并后自动部署)

1. 在该部署对应的仓库运行 **Actions → Publish Nyx app**，填项目名和应用名。个人应用留空组织字段，组织应用填写自己的 NyxID 组织 UUID。
2. 打开该次运行的 **Summary**，按其中的命令登录 NyxID、下载规格并创建应用。私有 GHCR 包还需授予镜像拉取权限。
3. 在响应的 `url` 打开站点，用 Summary 的状态命令确认 `phase` 为 `ready`。以后发布同一个目标时，使用 Summary 中更新两个镜像的命令。[完整部署步骤、私有镜像与回退](infra/chrono-cd/README.zh.md)

已启用连续部署的仓库只需合并 PR。发布分支检查通过后，Actions 会构建并推送两个镜像，使用对应环境的部署凭据更新应用，核对线上就绪副本与镜像摘要。模板示例站使用这条流程。[在下游仓库启用 CI/CD](infra/chrono-cd/README.zh.md#启用自动部署)

如需监控 API，请参阅[修改 OTLP 配置文件](api/README.zh.md#修改-api-的-otlp-配置文件)和[用 chrono-cd 技能查询 API 指标](api/README.zh.md#用-chrono-cd-技能查询-api-指标)。

## 登录与服务注册

按调用者选择浏览器登录、助手授权或代理服务接入。[中文身份指南](docs/identity.zh.md) · [English identity guide](docs/identity.md)

- 访客可在 **账号** 使用 NyxID 登录或退出。派生应用登记自己的 OAuth 客户端及回调地址，再将客户端密钥交给 API。[门户账号](https://lean4human.org/zh/account) · [OAuth 接入](api/oauth.zh.md)
- 将站点的 `/api/nyxid/openapi.json` 注册为 NyxID 自定义服务，授权的 Agent 即可调用 `getAppConfig` 和 `getMyIdentity`。[注册自己的服务](api/README.zh.md)

## 使用 Nyx Assistant

打开 **Nyx Assistant**，选择「仅文字聊天」或「文字＋语音通话」，再到 NyxID 确认授予哪些服务。可以在文字聊天中试试“打开我的账号”。要语音交流，请清空输入框并点击「语音通话」。助手会向浏览器请求默认麦克风。找不到麦克风时可以继续打字，接入后再次拨打。在「设置」中取消勾选「启用语音通话」可以关闭语音，浏览器会记住本站的选择。文字和临时语音通话均可调用门户工具。[助手身份、权限与本地存储](docs/identity.zh.md)

API 默认启用助手。设置 `NYX_ASSISTANT_ENABLED=false` 可以关闭挂件。浏览器按需从本站加载 SDK 并使用官方 SDK 转发服务。Dependabot 每天检查 SDK 版本标签、前端 npm 包、Rust crates 和 GitHub Actions。网页锁文件固定 SDK 的具体提交。[网页依赖](web/package.json) · [SDK 发行版](https://github.com/ChronoAIProject/nyx-assistant-sdk/releases)

## 开发自己的功能

| 入口 | 修改内容 |
| --- | --- |
| [app.config.json](app.config.json) | 应用名称和配色 |
| [ProblemsPage.tsx](web/src/ProblemsPage.tsx) 和 [AccountPage.tsx](web/src/AccountPage.tsx) | 题库和账号页 |
| [api/src/main.rs](api/src/main.rs) | HTTP 接口。公开配置和健康探针开箱可用 |
| [NyxID 接入说明](api/README.zh.md) | 通过 OpenAPI 登记自己的服务并调用受保护的 `GET /api/v1/me` |

维护本仓时，运行 `mise run harness-setup` 安装所选工程工具并绑定当前 origin 和默认分支。新仓首次安装、工具选装、PR 提醒和 Dependabot 用法见[工程工具说明](.chrono-harness/USAGE.zh.md)。协作规则见[简体中文工作指南](CLAUDE.md)。应用验收与文件职责见[产品规范](spec/catalog.zh.md)和[登记表](.chrono-harness/FILEMAP.json)。

## 添加语言

在 [locales.json](locales.json) 的语言列表加入语言代码和本地名称。英文（`en`）是默认语言。例如添加法语 `fr` 时，把 `web/src/messages/en/` 下每个功能的 JSON 复制到 `web/src/messages/fr/`，保留键和占位符并翻译值。语言选择器读取同一登记，缺少的消息键使用默认语言。法语版账号页路径是 `/fr/account`。[消息目录](web/src/messages)

助手会读取页面语言。随应用打包的 SDK 自带英文和中文挂件文案。选择其他语言时，SDK 会尝试浏览器偏好中的受支持语言，然后使用自身默认语言。要让挂件也显示新增语言，需采用含相应词条的 SDK 版本。

英文文档使用原文件名，新增译文使用同一目录和语言后缀，例如 `README.fr.md`、`api/oauth.fr.md` 和 `docs/identity.fr.md`。更新各语言文档的切换链接，正文引用指向同语言指南。打开新语言的主页，验证切换语言后保留当前页面，登录回跳正常。更新消息后运行[网页检查](.github/workflows/web.yml)。

[机器文件登记](.chrono-harness/FILEMAP.json)列出了宿主文件。
