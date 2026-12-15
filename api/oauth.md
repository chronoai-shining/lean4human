# Sign visitors in with NyxID

**English** · [简体中文](oauth.zh.md)

**Account → Sign in with NyxID** uses OpenID Connect's authorization code flow. After sign-in the page shows the user identity NyxID confirmed. Each deployment registers its own OAuth client. Agents calling the API through NyxID use a separately registered connection. [API registration](README.md)

## Register an OAuth client

Set `APP_URL` to the HTTPS site origin returned by chrono-cd, without the trailing slash. For an organization app add `--org <your organization UUID>` to the registration command. Sign in to the NyxID CLI and use the same Bash session for the commands on this page so the variables and temporary directory stay available.

```bash
set +x
umask 077
oauth_dir=$(mktemp -d)
nyxid developer-app create --name 'My Nyx app' --client-type confidential \
  --redirect-uri "$APP_URL/api/auth/nyxid/callback" --allowed-scopes 'openid profile' \
  --delegation-scopes '' --broker-capability false --terminal --output json > "$oauth_dir/client.json"
```

`id` is the public client ID. Store the `client_secret` with the API. The official NyxID provider supports S256 PKCE, RS256 signatures and `client_secret_post`. For a self-hosted NyxID instance, set `NYXID_OAUTH_DISCOVERY_URL` on the API to its HTTPS discovery document.

## Configure chrono-cd

Set `CD_PROJECT`, `CD_APP` and `API_SERVICE` to your deployment values. The API service is the one with route `/api` in the create artifact. Set `CD_ORG` for an organization app. The following commands store two secrets, read the current generation and secret names, then merge the client's public configuration and declarations into the service spec.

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

Move the secrets you need to keep to your secrets manager, then remove the temporary files. Rotating the cookie key invalidates existing browser sessions. If CI/CD is enabled, refresh the deployment credential's scope against the new spec. [Deployment credential scope](../infra/chrono-cd/credentials.md)

Open `/en/account` and sign in. The page shows the verified account. For local development, register the exact callback on a test client and set `PUBLIC_BASE_URL=http://localhost:5173`.

## Use organization discussions

Open **Discussions** and select one of your organizations. The API requests `openid profile` at sign-in. Its encrypted HttpOnly cookie holds the verified subject, optional display name and an opaque reference to a server-side grant. The browser session lasts at most one hour and expires sooner if the ID token expires.

The API encrypts the OAuth access token in MongoDB’s `discussionOAuthGrants` collection. The grant is bound to the subject, client and deployment, and expires by the earlier of the session and access-token expiries. MongoDB removes expired records through a TTL index. The API checks expiration before use, verifies the token’s subject at `/oauth/userinfo` and requests the current organization list or role from NyxID. If an earlier session has only a profile, sign in again to use organization spaces. If NyxID cannot verify a role, operations that require it are unavailable. [Discussion permissions](README.md#discussion-spaces)

Account also uses this grant when you click **Add to my NyxID**. The API reads your personal connections and requests a hosted confirmation link when needed. [Service registration](README.md#let-people-add-the-deployment-to-their-own-nyxid)

Choose **Sign out** in Account to delete the server-side grant and clear this site's browser session. If MongoDB is temporarily unavailable when deleting the grant, sign-out returns 503 and can be retried after recovery.

## Link a GitHub account

Register `PUBLIC_BASE_URL/api/auth/github/callback` on the GitHub App using the NyxID sign-in origin. Configure `GITHUB_APP_CLIENT_ID` on the API and inject `GITHUB_APP_CLIENT_SECRET` from the deployment secret store. The API uses [GitHub App user authorization](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app) and checks the account with `GET /user`.

Sign in to NyxID, open **Account**, and select **Link GitHub and authorize queries**. Complete GitHub authorization in the same browser. When you publish a problem, review a source or verify a proof, the site can use your quota for public repository reads. If your existing link has missing or expired credentials, relink the same GitHub account to keep your attribution. Unlink first only to switch GitHub accounts. Sign in again if your NyxID session lacks a verified issuer.

- `POST /api/auth/github/start?lang=en&delegate=true&renew=true` returns `{authorizeUrl}` and requests `offline_access`. Both flags must be true or the API returns 400. The callback verifies the same session and atomically consumes the ten-minute state before exchanging the code with S256 PKCE. Success redirects with `github=linked`.
- `GET /api/auth/github/identity` returns `enabled`, `identity` (`{githubId, login}` or `null`), `delegation`, `renewRequested`, `accessExpiresAt` and `refreshExpiresAt`. Times are Unix seconds or `null`. Delegation is `none`, `temporary`, `renewable`, `expired` or `unavailable`. When GitHub issues only a usable access token despite a renewal request, the status is `temporary` with `renewRequested=true`. Reading status never renews access.
- `DELETE /api/auth/github/delegation` stops personal queries and keeps the link. `DELETE /api/auth/github/identity` removes the link. Both return 204 on success. All writes require the public origin. [Account page](../web/src/GitHubAccount.tsx) · [HTTP reference](src/github.rs)

The MongoDB collection `githubIdentities` has unique indexes for the verified NyxID pair `(issuer, subject)` and the decimal GitHub account ID `githubId`. Proof attribution uses the current link. The login is display text. The `readGrant` field references encrypted access and refresh credentials in `githubOAuthStates`. The OAuth client secret derives a dedicated encryption key. The ciphertext binds the deployment, client, both identities and expiry. Access lasts up to eight hours and refresh credentials last up to six months, subject to shorter provider deadlines. Only the first eligible read after expiry requests renewal. Replicas claim each version at most once and never replay an uncertain exchange. The TTL index removes expired records.

An App-signed `github_app_authorization` revocation on `/api/github/webhook` suspends delegated reads for the sender while preserving attribution. As delivery can lag behind reauthorization, the next eligible request uses the [app-authenticated token check](https://docs.github.com/en/rest/apps/oauth-applications#check-a-token). HTTP 200 restores only the same authorization if the suspension marker still matches. HTTP 404 invalidates that grant. Any other result keeps delegation suspended.
