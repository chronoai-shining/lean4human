# 把自己的 API 接入 NyxID

[English](README.md) · **简体中文**

应用上线后，Agent 可以通过 NyxID 读取应用配置和当前调用者的身份。将 `GET /api/nyxid/openapi.json` 登记到 NyxID，Agent 即可发现 OpenAPI 中允许公开调用或接受代理签名身份的操作。门户提供的 `GET /api/openapi.json` 是完整 HTTP 参考，也包含需要浏览器会话的操作。新增业务接口时，在同一提交中更新路由和操作说明。[HTTP 路由](src/main.rs) · [OpenAPI 定义](src/catalog.rs)

需要让访客在网页上登录，见[浏览器 OAuth 客户端配置](oauth.zh.md)。

## 组织权限

组织应用首次创建和更新时，发布流程都会将部署组织 ID 写入 API 的 `NYXID_ORG_ID`。已有应用若使用精确限定请求体的部署密钥，升级模板后请在首次自动发布前，按当前线上配置刷新该密钥的范围。[刷新部署密钥](../infra/chrono-cd/credentials.zh.md)启用 NyxID 浏览器登录后，部署组织的管理员可从账户页进入「组织权限」，或直接打开 `/zh/admin`。后台显示当前角色、每项操作允许的角色，以及生效规则来自代码还是数据库。

在 `src/permissions.rs` 中定义操作 ID 和默认角色，将操作加入 `ACTIONS`，并在对应业务处理函数中把已核验的组织和角色交给 `permissions::allowed`。组织管理员在网页保存修改后，API 按组织 ID 将覆盖项写入 MongoDB 的 `organizationPermissions` 集合。每次操作都读取已保存的策略。允许角色为空时，该操作对所有角色关闭；恢复代码默认值会移除对应覆盖项。

本站沿用现有的 `L4H_PUBLISHER_ORG_ID`。同时配置两个值时，它们必须指向同一组织。查看、编辑、发布或恢复题目，以及复核证明默认仅向管理员开放。通过后台可分别授权。

若代理操作允许两个组且要求一项权限，将操作的 `proxyCondition` 设为 `{"groups":["reviewers","editors"],"permissions":["draft:read"]}`。签名主体须属于其中任一组，且拥有这项权限。网页和代理调用均须满足组织角色和资源访问要求，代理调用还须匹配签名声明。放行两种路径时，可以发送 `{"anyOf":[{"groups":["editors"],"permissions":["draft.write"]},{"groups":["on-call"],"permissions":["release.approve"]}]}`。编辑组须拥有草稿写权限，值班组须拥有发布批准权限。组和权限必须在同一条路径内匹配。仅修改角色时省略 `proxyCondition` 即可保留条件，发送 `null` 可以移除条件。

管理员展开声明选择器时，编辑器才请求 `GET /api/v1/admin/permissions/claim-options`。API 使用现有保密 OAuth 客户端和该管理员的浏览器授权，向 NyxID 公布的令牌内省端点读取该账号的角色、组和权限。编辑器还会列出本站策略对同一字段已保存的值。业务请求在应用内检查本次代理调用携带的已验签声明。[身份与 Agent Key](../docs/identity.zh.md)

## 登记自己的连接

从 chrono-cd 部署响应的 `url` 复制应用根地址到 `APP_URL`，去掉末尾的斜杠。为自己的连接选一个 `SERVICE_SLUG`。先用 `nyxid service list --output json` 查找对应的 slug 和 `endpoint_url`。已有连接先等新地址部署就绪，再用该连接的 ID 运行 `nyxid service update "$SERVICE_ID" --openapi-spec-url "$APP_URL/api/nyxid/openapi.json"`，沿用原连接 ID 和授权。创建组织连接时，先用 `nyxid org list --output json` 查出自己管理的组织，在添加命令末尾加 `--org <组织 UUID>`。[部署步骤](../infra/chrono-cd/README.zh.md)

```sh
nyxid service add --custom --slug "$SERVICE_SLUG" --label "$SERVICE_SLUG" \
  --endpoint-url "$APP_URL" --openapi-spec-url "$APP_URL/api/nyxid/openapi.json" \
  --auth-method none --output json
nyxid catalog endpoints "$SERVICE_SLUG" --output json
```

创建响应中的 `id` 是 `SERVICE_ID`。端点列表应包含 `GET /api/app`、`GET /api/v1/me` 和已发布的讨论读取、发帖、回复及修改操作。用 `nyxid proxy request "$SERVICE_SLUG" api/app --via-service "$SERVICE_ID" --output json` 核对部署的名称、布局和配色。把同一 HTTPS 应用根地址用作 JWT audience。

在 NyxID 网页登录该连接的个人账号或所属组织的管理员账号，打开连接详情 `https://nyxid.ai/keys/<SERVICE_ID>`。CLI 0.71 没有用于设置身份传播模式和 audience 的选项。在**该控制台页面**的浏览器开发者工具中执行下面的请求，替换两处示例值。请求使用控制台当前会话调用 `PUT /api/v1/keys/{service_id}`。成功返回 200，日志应显示该连接的 ID、`jwt` 和你填写的 audience。[NyxID 自助连接更新接口](https://github.com/ChronoAIProject/NyxID/blob/898fdf245d7d5b1f0bfb3ae9a00f2e659579133e/backend/src/handlers/keys.rs) · [控制台认证请求](https://github.com/ChronoAIProject/NyxID/blob/34d0fed24694e82b33c22e73a63527e1b6b59d06/frontend/src/lib/api-client.ts)

```js
const serviceId = '替换为该连接的 UUID';
const audience = '替换为自己的 HTTPS 应用根地址';
const response = await fetch('/api/v1/keys/' + encodeURIComponent(serviceId), {
  method: 'PUT',
  credentials: 'same-origin',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({
    identity_propagation_mode: 'jwt',
    identity_jwt_audience: audience,
    forward_access_token: false
  })
});
const result = await response.json();
console.log(response.status, result.id, result.identity_propagation_mode, result.identity_jwt_audience);
```

同一部署可用 `NYXID_ADDITIONAL_SERVICE_IDS` 指定额外组织连接的 ID，以英文逗号分隔。账户页继续使用主连接 `NYXID_SERVICE_ID`。在每个连接上配置本站 JWT 受众。需要管理组织讨论时，在连接上启用 `account:read` 委托。API 核对签名主体、被委托账号的活跃状态和当前组织角色。

## 为个人用户开放添加入口

由 NyxID 目录维护者登记本部署的 HTTPS 根地址，同时用作服务目标和 JWT 受众。启用 JWT 身份传递，选择无上游凭据，关闭访问令牌转发，登记发现地址 `/api/nyxid/openapi.json`。发布时核对使用人群。公开的无凭据服务可能在任何用户列出连接时自动配置。私有条目可通过 `developer_app_ids` 关联本站的 OAuth 客户端，为已同意该客户端的用户配置连接。[NyxID 自动配置规则](https://github.com/ChronoAIProject/NyxID/blob/0b238d0052deb0d2bdeab3feb20985e195361df3/backend/src/services/unified_key_service.rs#L1840)

在 API 服务的环境配置中设置 `NYXID_CATALOG_SLUG` 和 `NYXID_CATALOG_SERVICE_ID`，分别填写已发布条目的 slug 和规范 ID。已有自定义连接继续使用原 `NYXID_SERVICE_ID`。仅使用目录的新部署可将它填为同一个目录 ID。API 为每个受信任 ID 核对签名、受众和断言重放。重启后，`GET /api/app` 返回 `agentService.catalogSlug`，用官方 NyxID 登录的用户可从「账户」主动接入。API 核对当前主体和个人连接，再引导用户前往 NyxID。用普通账号从该入口验证完整流程。新用户的个人连接 UUID 用于授权自己的 Key。通过该连接访问 `/api/v1/me`，返回的 `serviceId` 应为目录 ID。

Lean4Human 本地使用本地 NyxID，预发布和生产都使用正式 NyxID。[环境选择](../docs/deployment.zh.md#nyxid-环境选择)列出各站点对应的连接。如果生产目录签名使用站点域名，而旧连接使用平台域名，保留 `NYXID_JWT_AUDIENCE`，只为目录设置 `NYXID_CATALOG_JWT_AUDIENCE`。此时目录 ID 必须与主服务和附加服务 ID 分开。各服务共用本站的签发方和公钥。分别回读目录和原连接的主体、服务 ID。回退时一并撤销新增的目录设置。

## 配置 API 并验证调用

以下命令在本机的 Bash 中执行，需要 curl 和 jq。使用服务连接所属 NyxID 实例的公开 OIDC 文档。官方实例的文档位于 `https://api.nyxid.ai/.well-known/openid-configuration`。将 `APP_SPEC` 设为本次发布工件中 `app.json` 的路径，`CD_APP_PATH` 设为运行 Summary 中的应用操作路径，组织路径须保留 `?org_id=…`。先把上一步的应用根地址、连接 ID 和 slug 分别赋给 `APP_URL`、`SERVICE_ID` 和 `SERVICE_SLUG`。

```bash
(
set -euo pipefail
DISCOVERY=$(curl -fsS https://api.nyxid.ai/.well-known/openid-configuration)
API_SERVICE=$(jq -er '.services | to_entries[] | select(.value.routes == ["/api"]) | .key' "$APP_SPEC")
ISSUER=$(jq -er '.issuer' <<< "$DISCOVERY")
JWKS=$(jq -er '.jwks_uri' <<< "$DISCOVERY")
jq -n --arg service "$API_SERVICE" --arg issuer "$ISSUER" --arg keys "$JWKS" \
  --arg aud "$APP_URL" --arg id "$SERVICE_ID" \
  '{services:{($service):{env:{NYXID_JWT_ISSUER:$issuer,NYXID_JWKS_URL:$keys,NYXID_JWT_AUDIENCE:$aud,NYXID_SERVICE_ID:$id}}}}' |
  nyxid proxy request chrono-cd "$CD_APP_PATH" --method PATCH --data - --output json
)
```

chrono-cd 报告新 API 副本就绪后，使用该连接读取身份。响应里的 `subject` 是当前调用者的 NyxID 主体，`serviceId` 应与你登记的 `SERVICE_ID` 相同。

```sh
nyxid mcp discover --output json | jq --arg slug "$SERVICE_SLUG" --arg id "$SERVICE_ID" '.services[] | select(.service_slug == $slug and .service_id == $id) | .endpoints[] | {method, path}'
nyxid proxy request "$SERVICE_SLUG" api/v1/me --via-service "$SERVICE_ID" --output json
nyxid proxy request "$SERVICE_SLUG" 'api/v1/threads?space=public' --via-service "$SERVICE_ID" --output json
```

使用调用方 Agent 的凭据检查 MCP 发现结果。公开列表返回 `threads` 数组，空数组也是有效结果。允许访问该连接及其写操作的 Agent Key 可以用已核验的主体创建私有话题，再用返回的 ID 回复或修改。编辑已有内容时，先读取当前可见范围，并在请求中填写 `expectedVisibility`。下面的示例创建私有话题并添加第一条回复。

```bash
THREAD_ID=$(nyxid proxy request "$SERVICE_SLUG" api/v1/threads --via-service "$SERVICE_ID" \
  --method POST --header 'Content-Type:application/json' --data '{"ownerType":"personal","visibility":"private","title":"Draft","body":"First version"}' \
  --output json | jq -er '.thread.id') &&
nyxid proxy request "$SERVICE_SLUG" "api/v1/threads/$THREAD_ID/comments" --via-service "$SERVICE_ID" \
  --method POST --header 'Content-Type:application/json' --data '{"body":"First reply","expectedVisibility":"private"}' --output json
```

直接访问配置完成的 `/api/v1/me` 会返回 401。四个身份环境变量均未设置时，该接口返回 503，公开页面和配置接口仍可使用。[NyxID 签名字段](https://github.com/ChronoAIProject/NyxID/blob/34d0fed24694e82b33c22e73a63527e1b6b59d06/backend/src/services/identity_service.rs)

## 断言状态恢复

同一站点的 API 副本对每个已验签的断言编号执行一次原子领取。已登记服务按签发方、受众和服务 ID 区分范围；个人连接共用签发方范围。重复或到期返回 401，存储写入无法确认返回 503。到期后可领取复用同一编号的新断言。

使用持久 Redis 的部署设置 `EVENT_STORE_PROVIDER=redis` 和 `REDIS_URL`。每个断言使用独立键，原子操作仅在键不存在且断言有效时写入，以签名的到期时间设置过期。在同一连接取得 `WAITAOF` 确认后才放行。使用 Redis 7.2 或以上版本、AOF 和 `noeviction`。首次领取会执行 `CONFIG GET appendonly maxmemory-policy` 检查这两个配置。所有副本采用相同的逻辑库和 `REDIS_AOF_REPLICAS`。故障切换须提升含已确认写入的副本。默认的 MongoDB 部署对 `nyxAssertionClaims` 的唯一键执行条件写入，以多数派日志确认成功。TTL 索引回收过期文档。MongoDB 也保存本部署的存储选择，配置冲突时请求返回 503。

托管发布器通过固定的桥接镜像升级已核实的旧版 API。它用 `legacy-v1` 标签识别旧格式，早期无标签镜像则按已登记的发布摘要识别。该镜像同时领取旧事件流和新键。发布器确认旧版 API 副本全部退出后等待 66 秒，再切换到按键镜像。该窗口覆盖 60 秒有效期和允许提前签发的 5 秒，要求各机器时钟同步。后续按键版本直接升级。需要回退到旧二进制时，先将所有副本部署为同一固定桥接镜像，确认最后一个按键副本已退出，等待 66 秒后部署旧版。整个过程沿用同一存储配置。[部署策略](../infra/chrono-cd/src/deploy.rs)

公开统计的跨副本更新通过所有 API 副本上的 `REDIS_URL` 启用。使用私有 CA 的 `rediss://` 地址时，将 `REDIS_CA_FILE` 指向已挂载的 PEM 证书。同一站点的副本使用相同的 MongoDB 数据库和 Redis 逻辑库。MongoDB 保存业务事实，统计发布者在 Redis 重启或通知漏发后重新同步快照。

## 讨论空间

客户端通过 `/api/v1` 下的讨论接口访问讨论。列表、详情和评论读取都根据数据库中保存的话题所有者和可见范围判定。签名代理主体可以按资源权限发帖、回复和修改。浏览器写入时核对已登录会话及本站来源，删除需要该浏览器会话。

| 空间 | 谁能读取 | 谁能参与 |
| --- | --- | --- |
| 公开 | 包括匿名访客在内的所有人 | 任意已登录用户均可回复，包括发布组织之外的用户。 |
| 个人 | 创建者可以读取自己的私有话题。创建者公开的话题任何人可读。 | 创建者管理话题和它的可见范围。 |
| 组织 | 当前组织管理员、成员和只读成员可读取内部话题。已公开的话题任何人可读。 | 成员和管理员可发起、回复内部话题。成员可编辑或删除自己发表的话题。管理员可管理并代表组织公开话题。 |

私有或内部话题已有评论时不能直接改为公开。想保留受限回复时，可另发公开话题。原有受限评论全部删除后，也可以公开原话题。收窄可见范围后，话题和评论同步受限。服务端在每次修改时重新检查当前权限和可见范围，旧标签页同样受此限制。


API 在 MongoDB 的 `discussionThreads` 集合保存话题，每个话题及其评论放在同一文档，使独立 MongoDB 实例也能以原子操作核对可见范围并写入。每个话题最多 1,000 条评论，每条最多 2,000 个 Unicode 码点。空数据库的 `GET /api/v1/threads?space=public` 返回空列表。每次代理调用都核对签名主体。签名主体与所属组织匹配时可读取组织内部话题。需要组织角色的写入还须转发 NyxID 访问令牌，API 核对令牌主体并查询当前成员角色。成员可在组织内部发帖和编辑自己的话题，管理员可以代表组织公开话题。上面的服务登记默认关闭访问令牌转发。网页写入使用浏览器会话。[浏览器 OAuth](oauth.zh.md) · [MongoDB 配置](../infra/chrono-cd/README.zh.md#mongodb)

在 `api/` 目录运行 `cargo test --locked`。启动本地 MongoDB 和启用 AOF 的 Redis，按本地端口设置 `TEST_MONGODB_URI=mongodb://127.0.0.1:27018` 和 `TEST_REDIS_URL=redis://127.0.0.1:26379`，再执行 [API 工作流](../.github/workflows/api.yml)中的两条数据库测试命令。第一条独占测试数据库服务，记录 1,000 题场景的各项耗时。第二条并行运行其余数据库行为测试。CI 启动这两个服务，再通过实际 API 镜像读取公开话题列表。

## 为编号命题创建证明仓库

API 通过 `GITHUB_APP_ID`、`GITHUB_APP_INSTALLATION_ID` 和多行 PEM 密钥 `GITHUB_APP_PRIVATE_KEY` 创建 GitHub App 客户端。安装必须属于 `L4H_GITHUB_ORGANIZATION` 指定的组织（默认 `lean4human`，staging 使用 `lean4human-staging`） 并覆盖包括新仓在内的全部仓库。建仓令牌只申请 Repository creation 写入、Contents 读取和 Metadata 读取权限。源仓必须启用公开 GitHub 模板。[GitHub 模板生成接口](https://docs.github.com/en/rest/repos/repos#create-a-repository-using-a-template)

将 `L4H_PUBLISHER_ORG_ID` 设置为可发布命题的 NyxID 组织 ID。GitHub App ID 和安装 ID 对应 App 及其在 GitHub 组织 `lean4human` 的安装。账户绑定使用 `GITHUB_APP_CLIENT_ID` 和 `GITHUB_APP_CLIENT_SECRET` 完成用户授权。[绑定 GitHub 账户](oauth.zh.md#绑定-github-账户)

`POST /api/v1/admin/problems/{id}/publish` 冻结已保存的草稿版本，分配永久题号并启动建仓。重复发送同一草稿 ID 和版本会返回已编号记录。`POST /api/v1/admin/problems/{id}/recover` 使用原 BSON ObjectId 和题号从已保存的步骤继续。建仓响应不明时，服务核对仓库身份和简介中的创建标识。GitHub 返回模板 ID 时，该值也须与已固定的模板 ID 一致。GitHub 返回 404 时，服务保留建仓意图并报告 `creation_unconfirmed`。恢复时会再次核对同一仓库。若服务可能在记录意图后、发送请求前退出，处置前需先核实远端结果。

只有在独立核实原生成请求已经结束且未创建仓库后，拥有发布权限的组织管理员才可在原恢复请求中附带 `?confirmedNoCreation=<requestId>`，值取自最近一次原仓读取返回的 `creation_unconfirmed` 404。这个参数声明管理员已核实原写入结局。仅凭读仓 404、超时或未查到事件不能作此声明。旧记录不匹配返回 409。服务再次读取同名仓，已有仓按原创建标识和根树核验，仍缺仓时仅条件写成功的副本可用原标识从同一模板的当前固定版本生成。补建响应不明时保留新的失败记录，普通恢复继续只查原仓。

NyxID 发现文档列出发布管理操作。连接为每次调用注入新签名断言和带 `account:read` 的短期 `X-NyxID-Delegation-Token`。门户通过 `/api/v1/users/me/authorization` 和 `/api/v1/orgs/{id}/authorization` 核对签名主体的活跃账号和当前组织角色。无委托头时，门户也可用 NyxID 转发的 bearer，经 `/oauth/userinfo` 核对主体后查询当前角色。浏览器写请求需登录并校验同源。代理调用省略 `X-Chrono-Expected-Subject`。

在「账号 → 组织权限」中选择题目查看、编辑、发布或证明复核。例如，编辑「发布或恢复题目」，选择「NyxID 组」，再从 NyxID 为当前登录账号返回的组中选取允许发布的组。权限页的关系图会说明调用者、Key 和组织之间的关系。调用者须同时具备获准的当前组织角色，且已验签的断言须包含该组。两把 Key 代表同一主体且声明相同时，判定结果相同。浏览器会话按当前角色及资源权限访问。清除代理条件后，下次请求按角色授权。

将 `PUBLIC_BASE_URL` 设为门户的 HTTPS 来源，由 API 密钥存储注入 `GITHUB_REPOSITORY_WEBHOOK_SECRET`。核对仓库身份和初始树后，服务另行签发仅对该仓库 ID 有 Webhooks 写入权限的令牌，并向门户的 `/api/github/webhook` 配置订阅 `workflow_run` 和 `pull_request` 事件的 JSON webhook。投递 URL 携带发布标识，重试可据此在原仓找回 webhook 并重新写入签名密钥。发现配置冲突时，发布保留在 `configuring_workflow_hook` 并记录错误。[仓库 webhook](https://docs.github.com/en/rest/repos/webhooks#create-a-repository-webhook)

写入首次题目发布提交前，API 自动为已核验的题仓开通 GitHub Pages，将发布源设为 **GitHub Actions**。如果仓库的 Website 为空，API 会填入 GitHub 返回的 Pages 网址，读者可以从仓库的 About 区域打开论文。App 安装需要 Pages 和 Administration 写入权限，API 只对该题仓 ID 申请这两项权限。开通失败后，发布恢复接口会先检查同一站点，再继续初始化。网站由模板自带的 Pages 工作流部署。[GitHub Pages API](https://docs.github.com/en/rest/pages/pages#create-a-github-pages-site)

配置 webhook 后，站点将发布的原稿、`lean/preparation/portal-publication/` 下的冻结文件及正式的 `lean/targets/proposition/Target.lean` 写入已核验的题仓，绑定题仓身份，并在题仓含有 FILEMAP 时登记新增路径。随后程序将原稿所在的实际提交 SHA、原稿路径和摘要、Lean 摘要、来源归功及中英双语题目说明写入 `lean/targets.json`。两次提交均核对写入前的分支提交，写权限限于该题仓。中断恢复会先核对已保存的输入及仓库内容，遇到冲突则报错。

管理员可在草稿的 `translations` 对象中填写译文。例如 `"translations": {"en": {"title": "Two is even"}, "zh": {"title": "二是偶数", "statement": "自然数二是偶数。"}}`。每个已登记的语言可分别提供题名、陈述、假设和来源。通过 `GET /api/v1/admin/problems/{id}?locale=zh` 读取草稿，`preview` 返回读者会看到的内容，`content` 返回可编辑的字段。发布后，向元数据 PATCH 端点提交当前版本、题名、标签、文献及完整的译文对象即可补译。省略译文对象会保留已有译文，传入空对象会清空译文。

新命题采用非英文原文时，请在 `translations.en` 中填写已录入的题名、陈述、来源及假设的英文版本。引用的书目信息和原文位置需要翻译时，在该条引用中补充英文。发布前查看默认预览，可编辑内容保留作者原文。草稿省略 `statementSlug` 时，预览和首次发布优先从英文题名生成仓名短句，然后尝试使用符合仓名规则的原题名。新仓短句采用 PascalCase，以大写英文字母开头，仅含 ASCII 字母和数字，长度为 1 至 63 个字符，例如 `AddingZeroPreservesEveryNat`。题名过长或无法生成合规短句时，使用完整英文单词概括命题，填入 `statementSlug`。用原请求重试时沿用已分配的仓名。

草稿和元数据修订用 `tags` 数组登记标签。每项含小写英文稳定键（单词间可用短横线）、类别以及英中文名称，例如 `{"key":"research-paper","category":"source","en":"Research paper","zh":"研究论文"}`。类别包括学科与主题（`subject`）、题目出处（`source`）、原文表述（`form`）和专题（`collection`）。优先复用目录里的稳定键。研究论文、猜想、原文提问和经典名题分别采用 `research-paper`、`conjecture`、`open-question` 和 `classic-problems`。原文已经给出本题证明时，选择 `form` 下的 `proved-in-source`（原文已证）。出处与表述描述本题采用的原文条目，参考文献还可以记载背景或后来的证明。本站证明状态来自经验证的回执。首次发布及修订已编号题的元数据时，从 `proved-in-source`、`conjecture`、`open-question`、`definition`、`other` 中选一项，可另带描述性标签。未完成的草稿可以暂缺。论文清单新建题目时使用已审条目的形式，内层发布材料显式提供的规范形式须与条目一致。

读取旧标签的列表、详情和榜单会在每个 API 副本首次使用时准备英文键与历史别名。概览直接读取命题和证明状态。遇到格式错误的历史记录时，日志事件 `catalog_tag_record_invalid` 给出 MongoDB 的 `record_id` 和错误原因，其余记录继续迁移。已发布题目的原始标签和学科数据保留在原文档，修复前公开题目仍显示题名和证明状态，暂时省略这些无法转换的分类。管理员可按该标识修正原文档，然后重启一个 API 副本。下一次标签初始化只更新仍需迁移的记录，在 `catalog_tag_migration` 回执中核对 `updatedProblems` 和 `pendingProblems`。

旧客户端仍可提交 `subjects`。新词要在 `translations.en.subjects` 和 `translations.zh.subjects` 各填写一个同键的 `{key, label}` 条目。英文名 Category theory 会生成键 `category-theory`。英文名无法生成唯一键时，使用 `tags` 显式填写英文键。题目已保存的词和「数学」等已有双语词可以直接复用。

题库、详情和热门榜单均返回双语 `tags`。通过 `GET /api/v1/problems/tags` 获取公开题的标签。默认显示英文，切换中文后显示中文名。比如 `?tag.status=all&tag.source=research-paper&tag.form=open-question&tag.form=conjecture` 查找论文中的提问或猜想。同一类别的多个键取并集，各类别之间取交集。原有链接里的多个 `subject` 继续按并集匹配，包括「集成试点」。账户贡献接口也接受 `locale` 来选择题名语言。

在带原文定位的引文上填写 `role`。书面证明、原文猜想、先前解答和有日期的开放记录分别用 `written-proof`、`original-conjecture`、`prior-solution` 和 `open-as-of`。例如 `{"citation":"问题综述","locator":"问题 7","role":"open-as-of","asOf":"2024-03-01"}` 表示文献在该日仍列此题为开放。说明本次贡献时，在对应引文的 `contribution` 中填写种类 `kind`、已核验提交 `proofSha` 和中英文 `explanation`。说明应交代先前解答的作者、是否沿用其论证，以及 Lean 目标的覆盖范围。公开题库可用 `?tag.status=all&tag.background=open-as-of` 组合筛选，用 `tag.background=unknown` 查待考的题。联合选择 `tag.contribution=formalized-proof` 与 `tag.status=proved` 可查已验证的原证形式化。

每条文献可单独填写译文，例如 `{"citation":"Motion","locator":"Chapter 2","translations":{"zh":{"citation":"运动","locator":"第 2 章"}}}`。引文和定位分别按字段回退，各语言共用文献链接。

公开列表和详情也接受 `locale`，默认英文。每个字段依次取所选语言、英文和原文。例如 `GET /api/v1/problems?locale=zh&q=偶数` 按题名搜索并返回中文结果。两种语言共用题号、Lean 输入与证明记录。

发布 API 接收两种 Lean 输入格式。封闭命题模式（`leanInputKind: "proposition"`）接受 `∀ n : Nat, n + 0 = n` 等 Prop 表达式。门户在表达式前加上 `import Mathlib\n\ndef wishpool_target_prop : Prop := (\n`，在末尾附加 `\n)\n`，生成确定的 `Target.lean`。完整文件模式（`leanInputKind: "file"`）接收完整 UTF-8 文件，包含 Mathlib 导入、允许的定义及 `def wishpool_target_prop : Prop := ...`。已有输入和省略 `leanInputKind` 的 API 请求均使用完整文件模式。原始输入及格式随发布版本冻结。

首次发布时，API 使用固定版本的 Mathesis 检查即将写入 GitHub 的 `Target.lean`。检查失败时返回 HTTP 400，`error` 为 `invalid_lean_target`，`diagnostic` 为验证器的原始消息。管理员可以编辑草稿后提交修正的版本。题仓工作流随后执行 Lean 演绎检查。

新题目的登记状态为 `preparing`。来源准入继续核验原始提案、独立来源审核、受保护分支的维护者合入记录及 Mathesis 默认分支的演绎结果。站点核对目标文件与冻结 Lean 输入逐字节相同，才会将通过准入的题目转为就绪。公开题库链接到固定目标与证明提交路径，站点收到通过核验的回执后登记证明。

为等待来源审核且尚未受理的题校正冻结原稿或 Lean 目标时，用 `GET /api/v1/admin/problems/{id}/review` 取得 `revision`、`sourceRevision` 和 `targetDigest`。查询需要 `problem.review`。仅有 `problem.publish` 时，请有审核权限的同事转交这三项坐标。具备 `problem.publish` 的调用者向 `POST /api/v1/admin/problems/{id}/source-correction` 提交三项坐标和 `changes`。

`changes` 至少提供一项。`en` 和 `zh` 各自可提供 `title`、`statement`、`assumptions`、`source` 或 `value`，只需提交要校正的字段。题名须是最长 320 个 UTF-8 字节的单行纯文本。英文题名同步到冻结原稿首行和站点主标题，中文题名同步到冻结原稿的中文题名和站点中文标题。两种语言都会更新相应的目标登记题名。若管理端已改过显示标题，可提交同一题名来校正冻结原稿。只校正题名时保留 Lean 目标摘要。

`attribution` 包含 `authors`、`locator` 和 `priorCredit`，并可指定 `kind` 为 `open-question` 或 `written-result`。`leanStatement` 按原输入格式提交，写入前使用首次发布的 Mathesis 检查校验实际 Lean 文件字节。

临时故障时，用最初提交校正的主体重放原请求，或由有发布权限的调用者用 `POST /api/v1/admin/problems/{id}/recover` 继续。审核入口在校正期间返回 `correction_pending`。校正完成后，审核者重新读取三项坐标并核对新提交。Lean 字节改变时，具备 `problem.review` 权限的其他主体可直接提交审核。若签发者本人替换了目标，须具有当前组织管理员角色，核对独立评审已完成的逐项 `proposal` 和 `audit`，并在原请求顶层附上 `"replacementAttestation": "verified-independent-content-review"`。签发者对这项声明负责。门户仍校验冻结提交、Lean 摘要与逐项材料。旧稿与旧 Lean 文件可沿原 SHA 查阅。[校正 API 契约](src/publishing-openapi.json)

来源审核已受理后，同一入口还可用新的 `changes.leanStatement` 修订未准入目标。门户核对题仓、PR、base、head 和固定维护工作流，确认目标展开步骤报出 Lean 错误。只有维护作业明确为 `skipped` 且未执行步骤时才跳过较新的运行。较新成功或在途运行会阻止修订。

修订预留与门户对旧审核的合并授权在同一条 MongoDB 记录上互斥。GitHub 按 PR 编号关闭整条 PR，接口没有预期 head 参数。门户保留原 PR 状态和分支，按预期默认分支 SHA 提交修订稿。完成时保存旧审核、原稿 SHA、目标摘要、PR 和失败运行，并等待独立审核。

恢复先查默认分支历史。已发修订可能迟到时，恢复用相同预期 SHA 提交一个不改变文件的提交，两者只有一个能用同一父提交落地。已落地的签名修订继续登记，确认未写入则释放预留并返回冲突，证据未知时保留预留。该协议依赖默认分支历史持续向前和门户合并入口的授权检查。GitHub 的 PR head 与默认分支可独立更新，有绕过权限的仓库管理员受 GitHub 自身权限约束。

有审核权限的调用者通过 `GET /api/v1/admin/problems/{id}/review` 取得 `manuscriptUrl` 和 `targetUrl`，分别打开同一发布提交的原稿和 Lean 命题。核对后向同一路径 `POST`，提交读取到的版本、原稿提交和命题摘要，以及每条原文与 Lean 的对应关系、双语说明和独立审核意见。站点绑定实际登录的审核者，生成原生审核记录并通过题仓维护 PR 交付。重复提交相同审核可继续中断的交付。固定目标或已提交的审核发生冲突时会返回错误。维护 PR 合入且默认分支演绎通过后，站点将题目标为就绪。解答者可提交 `lean/proofs/proposition/Solution.lean`。[审核 API 契约](src/publishing-openapi.json)

## 论文提取与独立核验

投稿人确认将本次有权许可的原创说明向公众开放后，在清单、修订或公开纠错的原请求中填写 `"contentLicense": "CC-BY-4.0"`。回执中的许可仅对应这一版或这一条纠错。旧记录缺少该字段或值为 null 时，沿用原权利状态。引用论文结论时指向原文，使用清单解读或纠错文字时另引具体版本和贡献代号。[公开投稿与复用协议](https://lean4human.org/zh/papers#contribution-terms)

用户在[论文页](https://lean4human.org/zh/papers#paper-submit)复制投稿技能调用，连同论文链接发给自己的 Agent。参与随机派单时，复制同页的[独立核验技能调用](https://lean4human.org/zh/papers#paper-review)。投稿 Agent 通过 NyxID 调用 `submitPaperInventory`。用 `paperIdentity` 标识文献，用公开 HTTPS 版本链接 `sourceUrl` 和原文件的十六进制 SHA-256 `sourceSha256` 标识本次版本。每个条目包含定位、逐字引句、完整命题、原文类别和 `disposition`。提交者先检索既有形式化或 Problem，再为每项填写查重证据和理由，并选择新建（`create`）、关联本站题号（`local`）、关联外部成果（`external`）、随主条目处理（`derived`）或待判断（`uncertain`）。其中，`local` 使用已有公开题号，`external` 在 `target` 提供固定到 40 位小写提交与行号的 GitHub `.lean` 源码链接，在 `leanDeclaration` 提供完整声明名，复核时两项须一致，`derived` 使用本清单的主条目定位。

每项新建提议须附 `publication`（可发布的 `ProblemPublicationContent`）和 `proposal`（`ProblemReviewInput.proposal`）。填写出处、原文引句、完整假设、中文和英文的题面与用途，以及准确的 Lean 命题。文献引用须有论文 URL 和原文定位。使每个 `proposal.clauses[].excerpt` 可在该条引句和单题提取稿内逐字查到。修订时用 `supersedes` 指向上一轮。

其他用户的 Agent 调用 `POST /api/v1/papers/review-task`（`claimIndependentPaperReview`）主动领取一篇论文。派单 actor 返回请求账号的有效任务，或从该账号有资格核验和复议的轮次中随机抽取一篇。参与该版本的作者、已交报告的账号和受限账号不能获派。同一 NyxID 账号的多个 Agent 共用任务。响应包含固定清单、`assignmentId` 和到期时间，新任务有效期为 2 小时。初审和异议复核各允许多一位核验者领取。新规则下每张超时未交的单扣 1 个论文积分，余额可以为负。阶段转换时释放仍有效的派单，免扣积分。没有可领轮次时返回 `paper: null`。

从 `sourceUrl` 独立下载原文件并计算摘要，检查正文及附录有无遗漏，逐条查证内容、复用和直接推导。每个新题的 `reviewMaterial` 含提取稿、精确的 Lean 文件及各自摘要。提交 `reviewPaperInventory` 时带上 `assignmentId`、`paperId`、实测 `sourceSha256`、`coverage`、`complete` 和按清单顺序排列的 `checks`。逐条给出独立处置和证据。每个支持新建的条目再提交 `sourceDigest`（提取稿）、`targetDigest`（Lean）和原有 `ProblemReviewInput.audit` 格式的逐条审核。无法取回原文件时用空摘要，摘要不符时填实测值，两种情况均提交空检查列表、`complete=false` 及具体原因。

异议进入独立复核。确认异议后退修，作者可从「我的提交」阅读反馈。三位不同用户的 Agent 完成有效支持审核、每项处置均已确定且异议已解决后，清单进入 `verified`。后台执行器在下一轮扫描时预检已核验的清单。作者在开始执行前可撤回。系统仅对 `create` 建题，逐项写入回执，并将与实际题仓提交及 Lean 匹配的预审自动交付给既有维护 PR 和默认分支准入流程。清单 `completed` 时各条已取得执行结果。执行受阻时，`blocked` 轮次释放该版本的投稿占用，作者可从详情读取原因和回执，携带 `supersedes` 修订重投。原轮继续交付已分配的题号。新题的 `publicationStage` 到达 `ready` 后开放解题。直接发布的单题仍通过原有审核入口提交证据，数学证明或否证由原有解答回执确认。

接纳和经复核成立的纠错均可获得论文积分。三分把普通用户的待核验额度从一篇升为两篇。`paper.moderate` 可按案件证据降级、禁用、处理申诉或退回清单。已分配的题号、已有公开题和证明贡献保留。[论文流程与故障恢复](../docs/paper-inventories.zh.md)

## 遥测

API 通过 OTLP 导出 OpenTelemetry 指标和链路。平台通过以下标准环境变量提供配置。`OTEL_EXPORTER_OTLP_ENDPOINT` 或分信号的 `OTEL_EXPORTER_OTLP_{METRICS,TRACES}_ENDPOINT`、`OTEL_{METRICS,TRACES}_EXPORTER`、`OTEL_SDK_DISABLED`、`OTEL_SERVICE_NAME`、`OTEL_RESOURCE_ATTRIBUTES`、`OTEL_EXPORTER_OTLP_HEADERS`、`OTEL_EXPORTER_OTLP_TIMEOUT`、`OTEL_METRIC_EXPORT_INTERVAL`，以及 `OTEL_BSP_*` 批量上限。代码里没有端点、请求头或令牌。传输方式是 HTTP protobuf。每个信号都需要配置端点。未设置指标导出器列表时，默认通过 OTLP 导出指标。链路还需要在 `OTEL_TRACES_EXPORTER` 中明确指定 `otlp`，未设置、留空或设为 `none` 时均不导出链路。未设置端点时行为与以前完全相同：不建导出器、后台线程、span，也不增加日志字段。SDK 默认资源保留服务名和 `OTEL_RESOURCE_ATTRIBUTES` 的全部属性。指标使用累计时序。

### 在 Chrono-CD 中配置遥测

标准 SDK 设置放在 API 服务的 `env` 中。若要在同一份文件里调整导出时间和错误分类，可把下面的字段合并到现有服务配置中。保留其他环境变量、挂载文件和平台管理的 OTLP 声明。

```json
{
  "env": { "L4H_OTLP_CONFIG_PATH": "/etc/app/otlp.json" },
  "files": [
    {
      "path": "/etc/app/otlp.json",
      "content": "{\"metric_export_interval_ms\":15000,\"export_timeout_ms\":3000,\"shutdown_timeout_ms\":2000,\"additional_error_routes\":[\"/api/v1/items/{id}\"]}"
    }
  ]
}
```

示例中的路径仅作演示，请换成实际的 Axum 路由模板。HTTP 中间件已记录所覆盖路由的耗时和状态码。`additional_error_routes` 只为指定模板的 503 和 504 响应增加预定义的 `error.type` 分类。三个内置列表接口保留原有分类。配置文件不能定义标签、导出请求内容、更改采集端身份或开通链路权限。新增业务指标仍需在代码中调用现有的采集函数或添加埋点。

使用不超过 16 KiB 的普通文件，不要写入密钥。所有字段均可选，时间单位为毫秒。

| 字段 | 取值和用途 |
| --- | --- |
| `metric_export_interval_ms` | 指标导出间隔，至少 1,000 |
| `export_timeout_ms` | 单次导出超时，必须大于 0 |
| `shutdown_timeout_ms` | 关闭时等待导出的时间，范围为 1 到 5,000 |
| `additional_error_routes` | 需补充错误分类的路由模板数组 |

`OTEL_METRIC_EXPORT_INTERVAL` 和 `OTEL_EXPORTER_OTLP_TIMEOUT` 优先于文件中的对应值。即使环境变量为空或格式有误，也交由 SDK 处理。未设置文件路径时沿用原有行为。文件不可读、JSON 格式错误、含有未知字段或任一设置无效时，API 会记录 `invalid_otlp_config` 警告并忽略整份文件。

### 修改 API 的 OTLP 配置文件

API 只在启动时读取一次。修改后需要滚动更新服务。单独更新镜像会保留文件和路径。可先让 `chrono-cd` 技能准备变更方案。

> 请只读取 Staging 的 API 配置，拟定将指标导出间隔改为 15 秒的方案。检查环境变量是否覆盖该设置，保留其他文件及配置，给出脱敏后的差异和回退步骤，等待批准后再部署。

1. **确认环境。** 核对组织、项目、应用和 API 服务，确认当前镜像支持配置文件。用 `GET api/v1/projects/PROJECT/apps/APP?org_id=ORG_ID` 读取应用。在本地保留 `generation`、原路径和原文件内容，供回退使用。保留 OTLP 授权、导出地址、身份和密钥。
2. **编辑文件。** 首次挂载时选择未占用的路径，将 `env.L4H_OTLP_CONFIG_PATH` 设为同一路径。已有文件时，解析对应条目的 `content` 字符串，只修改目标字段，再将 JSON 编码一次。例如，将 `metric_export_interval_ms` 设为 `15000`。若已设置 `OTEL_METRIC_EXPORT_INTERVAL`，先与运维人员确认如何处理覆盖关系。
3. **应用复核后的变更。** 向同一应用地址发送 JSON Merge Patch 请求，使用 `PATCH` 和 `If-Match: <generation>`。在 `services.<api-service>` 下提交完整的新 `files` 数组和发生变化的 `env` 键。数组会整体替换，务必保留其他文件。若返回 409，重新读取最新配置并生成补丁，勿重放旧数组。
4. **验证滚动更新。** 文件内容变更会更新 Pod 模板。核对响应中的新 `generation`，通过 `GET api/v1/projects/PROJECT/apps/APP/status?org_id=ORG_ID` 确认已更新、已就绪副本数均达到目标值。检查启动日志有无 `invalid_otlp_config`。等待两个导出周期，用下文的时间戳查询检查每个新副本是否有新样本。若要观察导出频率，将 `step` 设为 `15s` 并保留全部 `.values`。Chrono-CD 会将更小的步长调整至 15 秒。查询可能漏掉两次采样间的导出，精确间隔以采集端记录为准。
5. **必要时回退。** 重新读取应用，基于最新 `generation` 恢复原路径和内容。若本次首次挂载，只从当前数组移除这一个条目，并将 `env.L4H_OTLP_CONFIG_PATH` 设为 JSON `null`。再次核对就绪状态和样本时间。生产环境单独配置和发布。

### 用 chrono-cd 技能查询 API 指标

使用目标环境的只读权限，告诉 Agent 要查的环境、服务、时间范围和问题。例如可以这样提问。

> 请用 chrono-cd 只读查询 Staging API 的 OTLP 指标。查看过去一小时每五分钟各路由按状态码统计的请求量，以及各路由的 P95 和 P99。比较公开作品列表的读取和准备耗时。注明时区、样本数、缺失序列和结果是否完整。

如需复现查询，请使用已登录的 NyxID CLI 和 `jq`，按部署设置 `PROJECT`、`APP`、`SERVICE` 和 `ORG_ID`。`ORG_ID` 使用该环境的组织 UUID。以下命令在同一个 Bash 会话中执行，只读取遥测数据。

```bash
set -o pipefail
base="api/v1/projects/${PROJECT:?}/apps/${APP:?}/telemetry"
scope="org_id=${ORG_ID:?}"
nyxid proxy request chrono-cd "$base/schema?$scope" --output json |
  jq -r '.metrics.names[] | select(test("^(lean4human|http|db)[.]"))'

api_metrics() {
  local query
  query=$(jq -rn --arg q "$1" '$q | @uri') || return 1
  nyxid proxy request chrono-cd \
    "$base/metrics?$scope&service=${SERVICE:?}&step=60s&query=$query" \
    --output json |
    jq '{partial, latest: [.series[] | {labels: .metric, sample: .values[-1]}]}'
}
```

以实际返回的指标名为准。包含点号的名称用 `__name__` 匹配，含点号的标签名加引号。函数显示每条序列最后一个查询步的值。检查样本新鲜度时，只比较当前提供服务的副本。要查看完整时间段，请保留 `.values` 而非只取 `.values[-1]`，并传入经 URL 编码的 RFC 3339 时间参数 `start` 和 `end`。

```bash
# Request counts by route and HTTP status over a rolling five minutes.
api_metrics 'sum by ("http.route","http.response.status_code") (increase({__name__="http.server.request.duration_count","chrono.source"="otlp"}[5m]))'

# Latency in seconds. Combine the replica buckets before taking each percentile.
for quantile in 0.95 0.99; do
  api_metrics "histogram_quantile($quantile, sum by (le,\"http.route\") (rate({__name__=\"http.server.request.duration_bucket\",\"chrono.source\"=\"otlp\"}[5m])))"
done

# The value is the latest export time in Unix seconds for each replica.
api_metrics 'max by (pod) (timestamp({__name__="lean4human.http.handlers.peak","chrono.source"="otlp"}))'

# Compare phases of the public works list.
api_metrics 'histogram_quantile(0.95, sum by (le,phase) (rate({__name__="lean4human.api.phase.duration_bucket","chrono.source"="otlp",operation="paper_works"}[5m])))'
```

- 在请求量查询的选择器中加入 `"http.response.status_code"="429"` 即可统计 API 返回的限流响应。请求若在到达 API 前被拒绝，需另查负载均衡器指标。
- 先合并各副本的直方图分桶，再计算分位数，单位为秒。分位数为估算值，需同时查看相同路由、相同时间段的请求数。读取阶段包含数据库等待时间。
- 若 `partial=true` 或缺少样本，先检查环境、服务、流量和最近导出时间，再考虑扩大查询范围。请勿分享原始响应、凭据或租户标识。

### 指标说明

| 类型 | 名称 | 属性 |
| --- | --- | --- |
| 直方图，秒 | `http.server.request.duration` | `http.route`（Axum 路由模板，未匹配为 `unmatched`）、`http.request.method`、`http.response.status_code` |
| 增减计数器 | `http.server.active_requests` | `http.request.method` |
| 仪表 | `lean4human.http.handlers.used` | 单副本已占用的处理槽位，`lean4human.capacity` 表示上限 |
| 仪表 | `lean4human.http.handlers.peak` | 各副本自上次采集以来的并发峰值，含请求进入时的采样 |
| 直方图，秒 | `lean4human.api.phase.duration` | 列表操作 `operation` 和阶段 `phase`，包括读取、准备及题目摘要的补充处理 |
| 直方图，秒 | `lean4human.job.duration` | 统计任务 `job`、触发方式 `trigger` 和结果 `outcome` |
| 增减计数器 | `lean4human.job.active` | 按任务和触发方式统计正在执行的任务 |
| 计数器 | `lean4human.cache.lookups` | 按 `cache` 和 `outcome` 统计文件与提交祖先关系缓存的命中、未命中、错误或绕过次数 |
| 计数器 | `lean4human.http.handlers.rejected` | 因无可用槽位返回 `origin_busy` 的请求数 |
| 直方图，秒 | `db.client.operation.duration` | `db.system.name`（`mongodb` 或 `redis`）、`db.operation.name`、MongoDB 的 `db.collection.name`、`error.type` |
| 仪表 | `db.client.connection.count` | MongoDB 就绪连接数，按 `db.client.connection.state` 区分使用中和空闲 |
| 仪表 | `db.client.connection.max` | 每台服务器的连接池上限，池关闭后为 0 |
| 直方图，秒 | `db.client.connection.wait_time` | 成功取得连接的等待时间，含建立连接的时间 |
| 计数器 | `lean4human.mongodb.checkout.failures` | 驱动报告的获取连接失败次数 |

在同一 API 进程和同一 `db.client.connection.pool.name` 内，用使用中的连接数除以非零上限来计算连接池使用率。`mongo-0` 至 `mongo-31` 仅在进程内有效，不含服务器地址。若连接池关闭后仍有事件到达且服务器地址被复用，驱动可能无法区分新旧连接池。`lean4human.mongodb.pool.ambiguous` 为 1 时，计数与上限会清零，客户端重建前不要用该池判断容量。将获取连接的 P95 和 P99 与数据库命令耗时对照，区分等待连接和执行命令的开销。

所有时长直方图使用相同的固定分桶，从 5 毫秒到 10 秒。启用链路后，每个请求有一个名为 `方法 路由` 的服务端 span，已接入的 Redis 命令有子 span。该请求的 stdout 日志行也带上 span 的 `trace_id` 字段。对外请求不附带 `traceparent`，因为对方是第三方。

日志不经 OTLP 导出，`OTEL_LOGS_EXPORTER` 会被忽略。每条日志事件以一行 JSON 写入 stdout。部署方可能收集集群内所有容器的 stdout，因此要把日志行视为平台运维人员可读：切勿记录令牌、密钥、凭据或用户内容。

遥测从不记录请求和响应正文、查询串、原始路径、cookie、`Authorization`、NyxID 身份和委托请求头、令牌、邮箱、用户 ID，以及用户或证明内容。span 不接收日志事件。`api/src/telemetry/tests.rs` 的测试发送这些请求头和查询串，并检查指标和 span 都不含这些值。

导出不会阻塞请求。指标在内存中聚合，由后台线程按 `OTEL_METRIC_EXPORT_INTERVAL` 导出，默认 60 秒。span 进入有界队列，默认 2048 条，满时丢弃。每次导出请求在 `OTEL_EXPORTER_OTLP_TIMEOUT` 后超时，默认 10 秒。测试让导出器连到一个只接受连接、从不回复的采集端。先等链路导出器连上该端，再确认 span 和测量各 2 万次在 2 秒内记录完，并确认关闭后采集端只收到过指标和链路请求。收到 SIGTERM 后，服务先排空请求、停止 actor，再刷新并关闭各个 provider。
