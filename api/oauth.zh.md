# 让访客使用 NyxID 登录

[English](oauth.md) · **简体中文**

示例站的 **Account → Sign in with NyxID** 使用 OpenID Connect 授权码流程。登录成功后，页面显示 NyxID 确认的用户身份。部署自己的应用时，使用自己的 OAuth 客户端；Agent 经代理调用 API 的连接另按[服务注册指南](README.zh.md)登记。

## 注册 OAuth 客户端

将 `APP_URL` 设为 chrono-cd 返回的 HTTPS 站点根地址，末尾去掉斜杠。组织应用在下面的注册命令加入 `--org <自己的组织 UUID>`。已登录 NyxID 的终端可以使用以下命令。请在同一个 Bash 会话中执行本页命令，以便临时目录及变量继续有效。

```bash
set +x
umask 077
oauth_dir=$(mktemp -d)
nyxid developer-app create --name 'My Nyx app' --client-type confidential \
  --redirect-uri "$APP_URL/api/auth/nyxid/callback" --allowed-scopes 'openid profile' \
  --delegation-scopes '' --broker-capability false --terminal --output json > "$oauth_dir/client.json"
```

`id` 是公开的客户端 ID，`client_secret` 只交给 API。官方 NyxID 提供 S256 PKCE、RS256 签名和 `client_secret_post`。自托管 NyxID 可通过 API 环境变量 `NYXID_OAUTH_DISCOVERY_URL` 指向其 HTTPS OIDC 发现文档。

## 配置 chrono-cd

设好自己的 `CD_PROJECT`、`CD_APP`、`API_SERVICE`（创建工件中路由为 `/api` 的服务名），组织应用再设置 `CD_ORG`。在 API 服务存入两项密钥，然后将公开配置和密钥名称加入规格。下例读取当前 generation 和完整密钥名称，保留已有配置。

```bash
(
  set -euo pipefail
  app_path="api/v1/projects/$CD_PROJECT/apps/$CD_APP"
  scope=""
  if [[ -n "${CD_ORG:-}" ]]; then scope="?org_id=$CD_ORG"; fi
  openssl rand -base64 32 > "$oauth_dir/cookie-key"
  jq --rawfile key "$oauth_dir/cookie-key" \
    '{NYXID_OAUTH_CLIENT_SECRET:.client_secret,NYXID_OAUTH_ENCRYPTION_KEY:($key|rtrimstr("\n"))}' \
    "$oauth_dir/client.json" |
    nyxid proxy request chrono-cd "$app_path/services/$API_SERVICE/secrets$scope" \
      --method PUT --data - --output json
  nyxid proxy request chrono-cd "$app_path$scope" --output json > "$oauth_dir/app.json"
  jq --arg svc "$API_SERVICE" --arg origin "$APP_URL" --slurpfile client "$oauth_dir/client.json" \
    '{services:{($svc):{env:{PUBLIC_BASE_URL:$origin,NYXID_OAUTH_CLIENT_ID:$client[0].id},
      secret_keys:(((.spec.services[$svc].secret_keys // []) +
        ["NYXID_OAUTH_CLIENT_SECRET","NYXID_OAUTH_ENCRYPTION_KEY"]) | unique)}}}' "$oauth_dir/app.json" |
    nyxid proxy request chrono-cd "$app_path$scope" --method PATCH \
      --header "If-Match:$(jq -r .generation "$oauth_dir/app.json")" --data - --output json
)
```

将需要留存的密钥移入自己的密钥管理器，然后删除本次临时文件。更换 Cookie 密钥会使既有网页会话失效。若仓库已启用自动部署，按[更新部署 Key 权限](../infra/chrono-cd/credentials.zh.md)从新规格刷新受限权限。

打开 `/zh/account` 完成登录，账户页会显示已核验的账号。本地开发可以使用 `PUBLIC_BASE_URL=http://localhost:5173`，并在测试客户端登记完全相同的回调地址。

## 使用组织讨论区

打开**讨论区**并选择自己所属的组织。登录时 API 申请 `openid profile`。加密的 HttpOnly Cookie 保存已验证的主体、可用的显示名称和指向服务端授权记录的随机标识。浏览器会话最长一小时，ID token 提前到期时会话随之结束。

API 将 OAuth 访问令牌加密存入 MongoDB 的 `discussionOAuthGrants` 集合。授权绑定主体、客户端和当前部署，有效期取会话与访问令牌中较早到期者。MongoDB 通过 TTL 索引清理过期记录。API 在使用前检查到期时间，向 `/oauth/userinfo` 核对令牌主体，再向 NyxID 读取当前组织列表或角色。仅含个人资料的旧会话可重新登录以打开组织讨论区。NyxID 无法核验角色时，依赖该角色的操作暂停。[讨论区权限](README.zh.md#讨论空间)

你在账户页点击「添加到我的 NyxID」时，API 也使用这份授权核对个人连接，并按需申请托管确认链接。[服务目录登记](README.zh.md#为个人用户开放添加入口)

在账户页选择**退出登录**，会删除服务端授权记录并清除本站浏览器会话。若删除授权时 MongoDB 临时不可用，退出操作会返回 503，待数据库恢复后可重新退出。

## 绑定 GitHub 账户

将 GitHub App 的回调配置为 `PUBLIC_BASE_URL/api/auth/github/callback`，与 NyxID 登录使用相同来源。在 API 服务上设置 `GITHUB_APP_CLIENT_ID`，从部署密钥存储注入 `GITHUB_APP_CLIENT_SECRET`。API 通过 [GitHub App 用户授权](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app) 取得令牌，并用 `GET /user` 核对账户。

登录 NyxID，在**账户**页点击**绑定 GitHub 并授权代查**，在同一浏览器完成 GitHub 授权。你主动发布题目、审核来源或复核证明时，本站可以使用你的个人额度读取公开仓库。若原绑定缺少凭据或授权已过期，请直接重新绑定同一 GitHub 账户，原署名不变。只有切换到其他 GitHub 账户才需先解绑。旧 NyxID 会话缺少已核验的签发方时需要重新登录。

- `POST /api/auth/github/start?lang=zh&delegate=true&renew=true` 返回 `{authorizeUrl}`，申请 `offline_access`。两项授权参数必须同时为真，否则返回 400。回调核对同一有效会话，原子消费十分钟有效的 state，并用 S256 PKCE 交换授权码。成功标记为 `github=linked`。
- `GET /api/auth/github/identity` 返回 `enabled`、`identity`（`{githubId, login}` 或 `null`）、`delegation`、`renewRequested`、`accessExpiresAt` 和 `refreshExpiresAt`。时间为 Unix 秒或 `null`。代查状态为 `none`、`temporary`、`renewable`、`expired` 或 `unavailable`。若已请求续期但 GitHub 未签发可用的刷新凭据，返回 `temporary` 和 `renewRequested=true`。读取状态不会续期。
- `DELETE /api/auth/github/delegation` 停止代查并保留绑定。解除绑定使用 `DELETE /api/auth/github/identity`。两者成功都返回 204。写操作要求来源与站点匹配。[账户页](../web/src/GitHubAccount.tsx) · [HTTP 参考](src/github.rs)

MongoDB 的 `githubIdentities` 为已核验的 NyxID 身份 `(issuer, subject)` 和 GitHub 数字账号 ID 的十进制字符串 `githubId` 分别建立唯一索引。证明贡献按当前绑定归属，`login` 仅用于展示。`readGrant` 指向 `githubOAuthStates` 中加密的访问和刷新凭据。密钥由 OAuth 客户端密钥独立派生，密文绑定部署、客户端、双方身份和到期时间。访问凭据最长有效 8 小时，刷新凭据最长有效 6 个月，均以 GitHub 给出的更短期限为准。访问凭据到期后的首次合规读取才尝试续期。各副本对同一版本至多换发一次，结果不确定时不重放。TTL 索引清理过期记录。

`/api/github/webhook` 收到 App 签名的 `github_app_authorization` 撤权通知后暂停该用户的代查，保留署名关系。通知可能晚于重新授权，因此下一次符合条件的请求先由[应用核验当前令牌](https://docs.github.com/en/rest/apps/oauth-applications#check-a-token)。HTTP 200 且授权和暂停标记均未改变时才恢复代查。HTTP 404 会清除该授权。其他结果继续暂停代查。
