# Register your API with NyxID

**English** · [简体中文](README.zh.md)

Agents can read your app's published configuration and their verified identity through NyxID. Register `GET /api/nyxid/openapi.json` to expose operations whose OpenAPI security allows public or signed proxy calls. The portal’s full HTTP reference, including browser-session operations, is at `GET /api/openapi.json`. When adding business operations, update the HTTP handler and OpenAPI definition in the same change. [HTTP routes](src/main.rs) · [OpenAPI definition](src/catalog.rs) · [Browser sign-in](oauth.md)

## Organization permissions

Organization deployments set the API’s `NYXID_ORG_ID` to the deployment owner on creation and update. When upgrading an existing app that uses an exact-scoped deployment key, refresh its scope against the current app with the updated template before the first automatic release. [Refresh the deployment key](../infra/chrono-cd/credentials.md) With browser sign-in configured, a current NyxID administrator of that organization can open **Account → Organization permissions** or visit `/en/admin`. The page shows the verified role, the roles allowed for each action, and whether each rule comes from code or MongoDB.

Define an action ID and its default roles in `src/permissions.rs`, include it in `ACTIONS`, and pass the verified organization and role to `permissions::allowed` in its handler. The editor stores overrides in the MongoDB `organizationPermissions` collection under the organization ID. Each business request reads the current policy. An empty role list denies the action to every role. Restoring the code default removes that override.

Lean4Human also accepts its deployed `L4H_PUBLISHER_ORG_ID`. When both variables are set they must name the same organization. Reading, editing, publishing or recovering problems and reviewing proofs default to administrators. The editor manages these grants separately.

To restrict a proxy action to either of two groups and a required permission, set `proxyCondition` on the action to `{"groups":["reviewers","editors"],"permissions":["draft:read"]}`. The signed subject must have one of those groups and the exact permission. Browser and proxy calls both require an allowed organization role and access to the resource. The additional signed claims apply to proxy calls. To allow two complete paths, send `{"anyOf":[{"groups":["editors"],"permissions":["draft.write"]},{"groups":["on-call"],"permissions":["release.approve"]}]}`. An editor needs `draft.write` and an on-call caller needs `release.approve`. Values from different paths cannot be combined. To keep the condition when editing roles, omit `proxyCondition`. To remove it, send `null`.

The editor requests `GET /api/v1/admin/permissions/claim-options` when an administrator opens a claim selector. The API uses its existing confidential OAuth client and the administrator’s browser grant with the token introspection endpoint advertised by NyxID. It returns that account's roles, groups and permissions to the editor. The editor also lists saved values for the selected field from the current site policy. Business requests evaluate their own verified proxy claims locally. [Identity and Agent Keys](../docs/identity.md)

## Register the connection

Set `APP_URL` to the HTTPS origin in chrono-cd's deployment response, without the trailing slash. Choose a `SERVICE_SLUG`. Use `nyxid service list --output json` to check for an existing connection with that slug and endpoint. For an existing connection, use its ID with `nyxid service update "$SERVICE_ID" --openapi-spec-url "$APP_URL/api/nyxid/openapi.json"` after the new URL is deployed. This retains the connection ID and its grants. For a new organization connection, get its UUID from `nyxid org list --output json` and add `--org <organization UUID>` to the add command. [Deploy your app](../infra/chrono-cd/README.md)

```sh
nyxid service add --custom --slug "$SERVICE_SLUG" --label "$SERVICE_SLUG" \
  --endpoint-url "$APP_URL" --openapi-spec-url "$APP_URL/api/nyxid/openapi.json" \
  --auth-method none --output json
nyxid catalog endpoints "$SERVICE_SLUG" --output json
```

Save the creation response's `id` as `SERVICE_ID`. Discovery should include `GET /api/app`, `GET /api/v1/me` and the published discussion reads, posts and edits. Run `nyxid proxy request "$SERVICE_SLUG" api/app --via-service "$SERVICE_ID" --output json` to check the deployed name, layout and theme.

Sign in to NyxID as the connection's owner or an organization admin. Open `https://nyxid.ai/keys/<SERVICE_ID>`. The console’s authenticated connection API accepts the JWT propagation settings. In that console page's developer tools, replace the two example values and run the request. A successful response returns HTTP 200, your connection ID, `jwt` and your app's HTTPS origin as the audience. [NyxID connection API](https://github.com/ChronoAIProject/NyxID/blob/898fdf245d7d5b1f0bfb3ae9a00f2e659579133e/backend/src/handlers/keys.rs) · [Console authentication](https://github.com/ChronoAIProject/NyxID/blob/34d0fed24694e82b33c22e73a63527e1b6b59d06/frontend/src/lib/api-client.ts)

```js
const serviceId = 'your connection UUID';
const audience = 'your HTTPS app origin';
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

A deployment serving additional organization connections accepts their IDs in the comma-separated `NYXID_ADDITIONAL_SERVICE_IDS`. The primary `NYXID_SERVICE_ID` remains the account page's connection. Configure each extra connection with this site's JWT audience. For organization discussion management, enable delegation with scope `account:read` on the connection. The API verifies the signed subject, the delegated account's active status and the current organization role.

## Let people add the deployment to their own NyxID

Have the NyxID catalog publisher register the deployment’s HTTPS origin as the destination and JWT audience. Use JWT identity propagation, no upstream credential, no access-token forwarding, and the discovery URL `/api/nyxid/openapi.json`. Confirm the intended audience with the publisher. NyxID can automatically provision public credential-free services for every user who lists their connections. A private entry linked through `developer_app_ids` can be provisioned for users who have consented to the site’s OAuth client. [NyxID provisioning rules](https://github.com/ChronoAIProject/NyxID/blob/0b238d0052deb0d2bdeab3feb20985e195361df3/backend/src/services/unified_key_service.rs#L1840)

Set the API environment variables `NYXID_CATALOG_SLUG` and `NYXID_CATALOG_SERVICE_ID` to the published slug and canonical catalog ID. Keep the existing custom connection’s `NYXID_SERVICE_ID`. A catalog-only deployment can set it to the same catalog ID. After restart, `GET /api/app` exposes `agentService.catalogSlug` and a user signed in with hosted NyxID can start setup from Account. The API checks the current subject and personal connections before directing the browser to NyxID. Verify the entire path with an ordinary account. The user grants their own connection UUID to their key. Calling `/api/v1/me` through that connection should return the catalog ID in `serviceId`. The API checks the signature, audience and replay state for each trusted ID.

Lean4Human uses local NyxID for local development and production NyxID for both staging and production. See [NyxID environments](../docs/deployment.md#nyxid-environments) for the matching connections. When the production catalog signs for the site origin and existing services use a platform hostname, keep `NYXID_JWT_AUDIENCE` and set `NYXID_CATALOG_JWT_AUDIENCE` for the catalog. This override requires a catalog ID distinct from the primary and additional service IDs. All services use the deployment’s issuer and keys. Verify the subject and service ID through both the catalog and existing connections. To roll back, remove the new catalog settings together.

## Configure and verify the API

Use Bash, curl and jq on your machine. Set `APP_SPEC` to the release artifact's `app.json` file and `CD_APP_PATH` to the application path shown in the workflow Summary. Organization paths include `?org_id=…`. Keep `APP_URL`, `SERVICE_ID` and `SERVICE_SLUG` from registration. Use the discovery document of the NyxID instance that owns the connection. The following example uses the official instance.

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

Once chrono-cd reports the API ready, request your identity through the connection. The response contains the calling NyxID `subject` and the registered `serviceId`.

```sh
nyxid mcp discover --output json | jq --arg slug "$SERVICE_SLUG" --arg id "$SERVICE_ID" '.services[] | select(.service_slug == $slug and .service_id == $id) | .endpoints[] | {method, path}'
nyxid proxy request "$SERVICE_SLUG" api/v1/me --via-service "$SERVICE_ID" --output json
nyxid proxy request "$SERVICE_SLUG" 'api/v1/threads?space=public' --via-service "$SERVICE_ID" --output json
```

The public feed returns a `threads` array, which can be empty. Use the calling agent’s credential when checking MCP discovery. With a key authorized for this connection and its write operations, an external agent can create a private thread as its verified subject. Use the returned thread ID to reply or edit. Read its current visibility before supplying `expectedVisibility`. The example below creates a private thread and adds its first reply.

```bash
THREAD_ID=$(nyxid proxy request "$SERVICE_SLUG" api/v1/threads --via-service "$SERVICE_ID" \
  --method POST --header 'Content-Type:application/json' --data '{"ownerType":"personal","visibility":"private","title":"Draft","body":"First version"}' \
  --output json | jq -er '.thread.id') &&
nyxid proxy request "$SERVICE_SLUG" "api/v1/threads/$THREAD_ID/comments" --via-service "$SERVICE_ID" \
  --method POST --header 'Content-Type:application/json' --data '{"body":"First reply","expectedVisibility":"private"}' --output json
```

A direct request to a configured `/api/v1/me` returns 401. With all four identity environment variables unset it returns 503, while public pages and configuration remain available. [NyxID assertion claims](https://github.com/ChronoAIProject/NyxID/blob/34d0fed24694e82b33c22e73a63527e1b6b59d06/backend/src/services/identity_service.rs)

## Assertion recovery

Every replica atomically claims the verified assertion ID. Registered services use an issuer, audience and service scope. Personal connections share the issuer scope. Duplicate and expired assertions return 401. An unconfirmed write returns 503. A fresh assertion can reuse an expired ID.

For a durable Redis deployment set `EVENT_STORE_PROVIDER=redis` and `REDIS_URL`. Each assertion has its own key. An atomic command claims the absent key until its signed expiry. Acceptance waits for `WAITAOF` on the same connection. Use Redis 7.2 or later, AOF, and `noeviction`. The first claim checks these settings with `CONFIG GET appendonly maxmemory-policy`. All replicas must use the same logical database and `REDIS_AOF_REPLICAS`. Promote a replica containing the acknowledged writes on failover. The default MongoDB deployment uses a conditional write to the unique key in `nyxAssertionClaims` and waits for majority journaled acknowledgement. A TTL index removes expired rows. MongoDB also records the deployment’s provider selection. A conflicting configuration returns 503.

The managed publisher upgrades a verified legacy API image through the pinned bridge image. It recognizes the legacy format by its `legacy-v1` label or a recorded digest for an unlabeled production build. That image claims both the original event stream and the keyed store. After every old API pod has exited, the publisher waits 66 seconds before switching to the keyed image. This covers the 60-second lifetime and five seconds of accepted future issuance with synchronized clocks. Later keyed releases update directly. To roll back to a legacy binary, deploy the fixed bridge image to every replica, confirm that the last keyed-only process has exited, wait 66 seconds and deploy the legacy image. Keep the store configuration fixed throughout. [Deployment policy](../infra/chrono-cd/src/deploy.rs)

For shared public statistics, set `REDIS_URL` on all API replicas. A `rediss://` endpoint using a private certificate authority also needs `REDIS_CA_FILE` pointing to its mounted PEM certificate. Replicas serving the same site must use the same MongoDB database and Redis logical database. MongoDB holds the source data. The statistics publisher rebuilds the latest views after a Redis restart or lost notification.

## Discussion spaces

Clients use the discussion routes under `/api/v1`. The API checks each thread's stored owner and visibility for list, detail and comment access. A signed proxy identity can post, reply and edit with the permissions shown for the resource. Browser writes check the session and origin. Deletions require this browser session.

| Space | Who can read | Who can participate |
| --- | --- | --- |
| Public | Anyone, including anonymous visitors | Any signed-in person can comment, including people outside the publishing organization. |
| Personal | The owner can open their private threads. Everyone can read personal threads the owner publishes. | The owner manages their thread and its visibility. |
| Organization | Current organization admins, members and viewers can open internal threads. Published threads are public. | Members and admins can start and reply to internal threads. A member can edit or delete their own thread. Admins can manage and publish organization threads. |

An existing private or internal thread with comments cannot become public. To publish the topic while preserving earlier replies, create a new public thread. The original can also be published after all restricted comments have been deleted. Narrowing visibility applies to the thread and its replies together. The API checks visibility and permissions again on every change, including changes made through a stale browser tab.


The API stores a thread and its replies in one MongoDB document in `discussionThreads`. A write can check the parent audience and change its content atomically on standalone MongoDB. Each thread holds up to 1,000 comments of up to 2,000 Unicode code points each. On a new empty deployment, `GET /api/v1/threads?space=public` returns an empty list. The API verifies the signed proxy subject on each call. A signed organization subject can read its own internal threads. For writes that require an organization role, the API verifies the subject of a forwarded NyxID access token and checks current membership. Members can post internally and edit their own threads. Admins can publish for the organization. The service registration above keeps access-token forwarding disabled. Interactive writes use the browser session. [Browser OAuth setup](oauth.md) · [MongoDB provisioning](../infra/chrono-cd/README.md#mongodb)

From the `api/` directory run `cargo test --locked`. With local MongoDB and AOF-enabled Redis running, set `TEST_MONGODB_URI=mongodb://127.0.0.1:27018` and `TEST_REDIS_URL=redis://127.0.0.1:26379` for the local ports, then run the database tests as shown in the [API workflow](../.github/workflows/api.yml). It measures the 1,000-problem fixture with exclusive use of the test services and runs the remaining database tests in parallel. CI provisions both services and also reads the public feed through the built API container.

## Provisioning a numbered problem repository

The API creates a GitHub App client from `GITHUB_APP_ID`, `GITHUB_APP_INSTALLATION_ID` and the multiline PEM secret `GITHUB_APP_PRIVATE_KEY`. Set all three in the API service or leave the feature unconfigured. The installation must belong to `L4H_GITHUB_ORGANIZATION` (default `lean4human`, staging `lean4human-staging`) and cover all repositories including new ones. The creation token requests Repository creation write, Contents read and Metadata read. Hook setup uses a second token with Webhooks write on the verified repository ID alone. The source must be a public GitHub template. [GitHub template generation](https://docs.github.com/en/rest/repos/repos#create-a-repository-using-a-template) · [Repository webhooks](https://docs.github.com/en/rest/repos/webhooks#create-a-repository-webhook)

Set `L4H_PUBLISHER_ORG_ID` to the NyxID organization whose current admins can publish. This value is the NyxID organization ID. The GitHub App ID and its installation ID identify the App and its installation on the GitHub organization `lean4human`. Account linking uses `GITHUB_APP_CLIENT_ID` and `GITHUB_APP_CLIENT_SECRET` for user authorization. [GitHub account linking](oauth.md#link-a-github-account)

`POST /api/v1/admin/problems/{id}/publish` freezes the saved revision, assigns the permanent number, and starts provisioning. Repeating the same draft ID and revision reads the numbered record. `POST /api/v1/admin/problems/{id}/recover` retries from the saved checkpoint using the same BSON ObjectId and number. After an ambiguous GitHub response, the service checks the repository identity and matches the GitHub description to the saved creation identifier. If GitHub supplies a template ID, it must also match the pin. If GitHub returns 404, the service keeps the intent and reports `creation_unconfirmed`. Recovery checks the same name again. Check the remote outcome when an interruption may have occurred between saving the intent and sending the request.

After independently verifying that the original generation ended without creating a repository, an organization administrator with publishing permission can add `?confirmedNoCreation=<requestId>` to recovery. Use the latest 404 `creation_unconfirmed` lookup request ID. Timeouts, missing audit events or lookup failures alone are insufficient. A stale confirmation returns 409. The service checks the repository again. It verifies any existing repository against the original marker and tree. If absent, only the replica winning the conditional write can retry with the original marker and the same template at its current pin. An ambiguous write retains its own failure. Ordinary recovery still reconciles by name.

The NyxID discovery document lists the publisher operations. The connection uses a fresh signed identity assertion on each call and injects a short-lived `X-NyxID-Delegation-Token` with `account:read`. The portal checks the token against `/api/v1/users/me/authorization` and `/api/v1/orgs/{id}/authorization` for the active signed subject and its current organization role. If the delegation header is absent, a forwarded NyxID bearer can establish the same role after `/oauth/userinfo` confirms the subject. Browser mutations require the session and same origin. Omit `X-Chrono-Expected-Subject` on proxy calls.

In **Account → Organization permissions**, choose the action for reading, editing or publishing problems, or reviewing proofs. For example, edit **Publish or recover a problem**, choose **NyxID group**, and select the publishing group from the values NyxID returns for your signed-in account. The diagram on the permissions page shows how the caller, Key and organization relate. The calling subject must have an allowed current organization role and the verified assertion must contain that group. Two Keys representing the same subject with the same claims get the same decision. A browser session uses the current role and resource checks. Clearing the proxy condition restores role-based access on the next request.

Set `PUBLIC_BASE_URL` to the HTTPS portal origin and inject `GITHUB_REPOSITORY_WEBHOOK_SECRET` from the API secret store. After verifying the repository and its initial tree, provisioning configures an active JSON hook for `workflow_run` and `pull_request` events at `/api/github/webhook` on that origin. The URL uses the publication identifier to identify the hook across retries. After an ambiguous result, retry the publication to find the hook on the same repository and reapply its signing secret. A conflicting hook configuration leaves the publication at `configuring_workflow_hook` with an error.

Before writing the first publication commit, the API enables GitHub Pages on the verified repository and selects **GitHub Actions** as its source. If the repository Website is empty, the API sets it to the Pages URL returned by GitHub so readers can open the paper from the repository’s About section. The installation needs Pages write and Administration write. The API requests both on that repository ID alone. If setup fails, the publication recovery endpoint checks the same site before continuing. The template’s Pages workflow deploys the site. [GitHub Pages API](https://docs.github.com/en/rest/pages/pages#create-a-github-pages-site)

After configuring the webhook, the API writes the submitted manuscript, the frozen publication files under `lean/preparation/portal-publication/` and the canonical `lean/targets/proposition/Target.lean` to the verified topic repository. It binds the workspace to that repository and registers the new paths in its FILEMAP when present. The next program-generated commit writes the Mathesis entry in `lean/targets.json` with the first commit's SHA, the manuscript path and digest, the exact Lean digest, source credit and bilingual reading. Both writes use the inspected branch head and Contents write on the verified repository. Recovery checks the saved inputs and repository files before resuming. A conflicting file produces an error.

To translate a problem, add a `translations` object to the draft content. For example, `"translations": {"en": {"title": "Two is even"}, "zh": {"title": "二是偶数", "statement": "自然数二是偶数。"}}`. Each registered language can supply a title, statement, assumptions and source. Read the saved draft with `GET /api/v1/admin/problems/{id}?locale=zh` to see the resolved fields in `preview` alongside the editable `content`. To add translations after publication, include the full translations map with the current revision, title, tags and references in the metadata PATCH. Omit the map to keep it, or send an empty object to clear it.

For new problems with non-English source material, supply the English title, statement, source and assumptions in `translations.en` for every populated reader-facing field. Add an English citation and locator to each reference where the original needs translation. Check the default preview before publishing. The editable content keeps the author’s original text. When a draft has no explicit `statementSlug`, its preview and first publication use the English title for the repository name and fall back to a suitable original title. For a new repository, use whole English words in PascalCase, such as `AddingZeroPreservesEveryNat`. The phrase starts with an ASCII uppercase letter and contains 1–63 ASCII letters or digits. When a title is too long or has no suitable phrase, supply a concise `statementSlug`. A retry with the original request retains the assigned name.

Submit a draft or metadata edit with a `tags` array. Each entry has an English URL key (lowercase ASCII words separated by hyphens), a category and both display names. Both language editions use the same key. For example, clicking Algorithms or 算法 opens `tag.subject=algorithms`. For example, `{"key":"research-paper","category":"source","en":"Research paper","zh":"研究论文"}`. Choose `subject` for academic fields and topics, `source` for the origin of the proposition, `form` for how its source states it, and `collection` for curated sets. Reuse keys from the tag directory. Use `research-paper`, `conjecture`, `open-question` and `classic-problems` for the corresponding catalog shortcuts. A paper in the bibliography may provide background or a later proof. Use the form key `proved-in-source` when the original source gives a proof of the published statement. Apply source and form tags to the entry adopted for the problem. A proof outcome is recorded from the verified receipt. At first publication and when editing published metadata, include exactly one primary form: `proved-in-source`, `conjecture`, `open-question`, `definition` or `other`. Additional descriptive tags may accompany it. An unfinished draft can omit the form. In a paper create proposal the reviewed point supplies this value. If the nested publication also specifies a primary form, it must match the point.

The first tag-dependent catalog read on each API replica prepares stable keys and historical aliases. Overview counts read publication and proof state directly. If a historical document has malformed tag input, the `catalog_tag_record_invalid` event includes its MongoDB `record_id` and reason. Other records continue through migration. Published problems keep their title and proof state visible while their unreadable editorial tags and subjects are omitted. The original metadata stays in the document. Correct the source document and restart one API replica. The next tag initialization updates pending records. Check `updatedProblems` and `pendingProblems` in the `catalog_tag_migration` receipt.

Annotate a located reference with `role` set to `written-proof`, `original-conjecture`, `prior-solution` or `open-as-of`. For example, `{"citation":"Survey of the problem","locator":"Problem 7","role":"open-as-of","asOf":"2024-03-01"}` records a dated observation. For a contribution, add `contribution` to the supporting reference with its `kind`, verified `proofSha`, and `explanation.en` and `explanation.zh`. Describe the author of the earlier solution, whether the same argument was followed, and the scope of the Lean target. The public catalog accepts `?tag.status=all&tag.background=open-as-of`. For a verified formalization of a prior proof, combine `tag.contribution=formalized-proof` with `tag.status=proved`. Use `tag.background=unknown` for entries awaiting classification.

Legacy writers can still send `subjects`. For a new term, supply one `{key, label}` entry in both `translations.en.subjects` and `translations.zh.subjects`. The declared English name “Category theory” yields the key `category-theory`. If the name cannot form a unique English key, use `tags` and choose the key explicitly. Existing terms on the problem and glossary terms such as Mathematics (数学)reuse their saved names.

The catalog, details and hot list expose the same bilingual `tags`. Read `GET /api/v1/problems/tags` for published options. Pages default to English and display the Chinese name when Chinese is selected. For papers that pose questions or conjectures, use `?tag.status=all&tag.source=research-paper&tag.form=open-question&tag.form=conjecture`. Repeated keys in a category match any selection. Each selected category must match. Shared links with repeated `subject` still match their original union, including integration pilots. Account contributions also accept `locale` for problem titles.

A reference can have its own translations, for example `{"citation":"Motion","locator":"Chapter 2","translations":{"zh":{"citation":"运动","locator":"第 2 章"}}}`. Citation and locator fall back independently. Both languages use the same reference URL.

Public list and detail requests accept the same optional `locale`. Each field uses the requested language, then English, then the original text. English is the default. For example, `GET /api/v1/problems?locale=zh&q=偶数` searches published titles and returns localized results. Both languages use the same problem ID, Lean input and proof history.

The publishing API accepts two Lean input formats. Closed proposition mode (`leanInputKind: "proposition"`) accepts an expression such as `∀ n : Nat, n + 0 = n`. It constructs `Target.lean` by prefixing `import Mathlib\n\ndef wishpool_target_prop : Prop := (\n` and appending `\n)\n`. Complete file mode (`leanInputKind: "file"`) takes the full UTF-8 `Target.lean` with a Mathlib import, any permitted definitions and `def wishpool_target_prop : Prop := ...`. Existing saved inputs and API requests without `leanInputKind` use file mode. The original input and format freeze with the publication revision.

On first publish, the API runs the pinned Mathesis target-language check on the exact `Target.lean` it would write to GitHub. A rejection returns HTTP 400 with `error` set to `invalid_lean_target` and `diagnostic` set to the original checker message. The administrator can edit the draft and publish the corrected revision. The repository workflow later checks Lean elaboration.

The program registers the proposition as `preparing`. Source admission then checks the original proposal and independent audit, the owner merge on a protected branch and the default-branch Mathesis elaboration. The portal compares the target bytes with the frozen Lean input. After admission, the public catalog links to the fixed target and the proof submission path. The portal records a proof only after verifying its receipt.

Before source review is accepted, a publisher can correct the registered manuscript or Lean target on the same problem. Read `revision`, `sourceRevision` and `targetDigest` from `GET /api/v1/admin/problems/{id}/review`. Send those coordinates and `changes` to `POST /api/v1/admin/problems/{id}/source-correction` with `problem.publish`. Supply at least one change. Each of `en` and `zh` accepts any of `title`, `statement`, `assumptions`, `source` and `value`. Titles must be single-line plain text, up to 320 UTF-8 bytes. The English title updates the manuscript heading and the portal's canonical title. The Chinese title updates the manuscript's Chinese title section and the portal's Chinese title. Both update their corresponding target registry reading. Resubmit a title previously edited for display to bring the frozen manuscript in sync. A title-only correction preserves the target digest.

`attribution` accepts `authors`, `locator`, `priorCredit` and optional `kind`. Submit `leanStatement` in the original input format. The replacement Lean bytes go through the same Mathesis input check as first publication.

During the write, the review endpoint reports `correction_pending`. Replay the original request with the same identity or call `POST /api/v1/admin/problems/{id}/recover` to resume. The App preserves earlier manuscripts and Lean files at their original Git SHAs. Fetch a fresh review context with `problem.review`. If the Lean bytes changed, a different authorized reviewer can submit the review directly. The person who replaced the target may also sign if they are a current organization administrator with `problem.review`. After checking the independently reviewed `proposal` and `audit` for this frozen version, include `"replacementAttestation": "verified-independent-content-review"` at the top level of the submission. The signer takes responsibility for this statement. The portal validates the frozen source, target digest and review materials. The normal topic maintenance and default-branch CI must pass before the target is admitted. [Correction API contract](src/publishing-openapi.json)

After source review is accepted, the same endpoint accepts a different `changes.leanStatement` if admission has failed and the trusted maintenance job confirms a Lean elaboration error at the original PR, base and head. A later run is skipped only when its maintenance job finished without executing any steps and explicitly reports `skipped`. A later successful or active run blocks correction.

A MongoDB reservation excludes the portal’s authorization to merge the original review. The GitHub PR keeps its original identity and state. GitHub closes PRs by number, and offers no close mutation conditioned on head SHA. The portal neither changes that PR’s state nor edits its branch. The corrected source uses a commit conditioned on the default branch’s expected SHA. Publication archives the old review, source SHA, target digest, PR and failed attempt and requires a fresh review.

Recovery reads the default branch history before checking a moved PR. If a pending write could still arrive, recovery submits a commit with no file changes using the same expected SHA. The two writes compete for the same parent. Recovery resumes the signed corrected commit if it won, returns conflict after confirming no corrected commit landed, and keeps the reservation while evidence is unavailable. This assumes the default branch history is append-only and the portal handles merges through its current authorization check. The PR head and default branch can still change independently on GitHub. Repository administrators with bypass permissions operate outside that authorization.

To review a published target, use `GET /api/v1/admin/problems/{id}/review` with the site's review permission. Open `manuscriptUrl` and `targetUrl` to compare the manuscript and Lean file at the same publication commit. Send the returned revision, source revision and target digest to `POST` on the same URL with the correspondence for each clause, the bilingual reading and the independent audit. The API binds the reviewer to the authenticated caller, builds the native source records and delivers them through the topic maintenance PR. Repeat the same review to resume delivery. Changes to the requested target or to an already submitted audit produce a conflict. After the protected merge and default-branch elaboration, the portal marks the target ready. Proof authors can then submit `lean/proofs/proposition/Solution.lean`. [Review API contract](src/publishing-openapi.json)

### Verified public catalog rules

The API's `verify.catalog-policy` operation uses the Rust functions called by the public catalog, tag options, voting and contribution handlers. Its contracts specify how conflicting filter aliases are rejected, when duplicate or exclusive status keys are accepted, which links may be emitted, how bound account reads can be published and how evidence filters choose the point where MongoDB can limit a page. They also specify when the catalog can offer older and newer cursors. The shared pagination function proves which ordered prefix to retain and which row supplies the continuation cursor. [Pagination](src/pagination.rs) · [Decision functions](src/catalog_policy.rs) · [Catalog and tag options](src/problems.rs) · [Tag keys](src/tags.rs) · [Votes](src/votes.rs) · [Contribution history](src/contributions.rs)

| Route or output | Behavior checked at the boundary |
| --- | --- |
| Catalog and tag options | Rust validates bounded text, category selections, legacy aliases and page direction. Selected status and contribution criteria determine whether the database must filter by a verified receipt before applying the limit. MongoDB executes the ready-only predicate, literal title matching, category intersection, within-category union, alias matching and option ranking. |
| Detail and evidence | Rust derives public tags from available status, roles and verified contribution kind, and retains the requested prefix of ordered evidence. It checks repository origin and link components. Target field binding, proof/disproof selection and descending commit order depend on the registered queries and their MongoDB execution. |
| Hot problems and voting | The HTTP handler uses a verified browser session when the client requires the displayed account. Unauthenticated public reads can return anonymous counts. A vote can proceed for a ready row observed without a decision. The handler checks the browser origin before writing. MongoDB supplies descending vote counts and publication time, resolves ties by ID and enforces one vote per account and problem using a unique indexed upsert. The readiness read and vote write are distinct database operations. |
| Account contributions | The account needs a verified session. An unlinked account gets an empty page. The handler compares the binding again after reading the results. A changed or removed binding rejects the response. MongoDB joins verified records to published problems, selects one original run per repository and PR, and orders rows by that pair. The public continuation cursor is formed from the last visible pair only when a further row was fetched. |

The contracts take normalized observations from the request parser, browser verifier, URL library and MongoDB. Database execution, Unicode classification, content hashes, timestamp ordering and the browser identity provider remain integration boundaries. Tests exercise the database filters, ranking, votes, aliases, exact-case links, binding changes and evidence pagination. [Database acceptance](tests/behavior.rs) · [Binding and contribution tests](tests/github.rs)

## Publication verification

The API uses the executable rules in `src/publication_policy.rs` for the `lean4human/problem-publishing` and `app/numbered-repository-provisioning` requirements. The registered API check runs Verus on that file with `--no-cheating` and `--no-external-by-default`. [Product specification](../spec/catalog.json)

| Production entry | Verified decision | Evidence supplied by the adapter |
| --- | --- | --- |
| Publish a draft or replay a direct publication | A matching published revision returns the existing number. An unfrozen draft can freeze only at the requested revision. A repeated idempotency key returns the original document on a digest match. A new request can use seven even suffix widths from four to sixteen. | MongoDB's document and unique indexes, the UTC timestamp from ObjectId, normalized content, SHA-256 and Mathesis target parsing. |
| Resume a publication | A ready row is readable. A queued, provisioning or failed row can resume with its assigned number, frozen input and published revision. A target takes precedence when selecting the ready stage for the atomic write. | MongoDB compare-and-set with the original document ID and checkpoint revision. |
| Generate and initialize a repository | The installation must have the registered owner, scope and permissions. Recovery requires the saved repository ID or original creation marker. The initial commit must have no parents and the template tree must match. An unknown creation result stays unconfirmed. Pages and hook selection use the observed site and hook configuration. | GitHub responses, credential issuance, creation marker generation, repository lookup and successful writes. |
| Admit a target | A single ready target must have a supported kind and match any declared primary target. The owner identity and permissions, independent supported source review, closed proposition, original successful workflow, repository, head, branch and attempt participate in the checked decisions. | The API verifies original file bytes, Git ancestry, review data, protected branch, job steps, workflow digests and uploaded artifacts. Lean and GitHub supply execution evidence. |

The API's MongoDB and provider-fixture tests exercise the HTTP endpoints, concurrent freezes and restart after an interrupted write. The Verus result covers the policy over the supplied facts. It assumes that MongoDB enforces its indexes and atomic filters, GitHub returns the requested objects, and the providers performed the recorded operations.

## Paper inventories and independent review

For each new inventory, revision or public correction, include `"contentLicense": "CC-BY-4.0"` in the original request once the contributor has agreed to license the original text they have authority to publish. The returned value describes that particular contribution. A missing or null value on an earlier record gives no evidence of this grant. Cite the original paper for its results and the exact inventory or correction for its commentary. [Public contribution terms](https://lean4human.org/en/papers#contribution-terms)

Copy the submission skill invocation from the [papers page](https://lean4human.org/en/papers#paper-submit) and give it to your agent with the paper link. To review an independently assigned paper, copy the [review invocation](https://lean4human.org/en/papers#paper-review). The submitting agent calls `submitPaperInventory` through NyxID. Set `paperIdentity` to a persistent citation URL, `sourceUrl` to the public HTTPS URL for this edition, and `sourceSha256` to the hexadecimal SHA-256 of its original file. For each point, provide its locator, verbatim quotation, full statement, form in the source, and a `disposition` with search evidence and a reason. The proposer checks existing formalizations and Problems first. Choose `create` for a worthwhile new target, `local` with an existing public problem ID, `external` with a GitHub `.lean` permalink pinned to a full lowercase commit and line number in `target` and the full declaration name in `leanDeclaration` (reviewers must match both), `derived` with a parent locator and derivation, or `uncertain` with the outstanding question.

Each `create` point needs a publishable `ProblemPublicationContent` in `publication` and a `ProblemReviewInput.proposal` in `proposal`. Supply the source passage, assumptions, English and Chinese readings, attribution, references and Lean input. Include a reference to the paper URL and the point's locator. Each `proposal.clauses[].excerpt` must occur verbatim in both the point's quote and the generated problem manuscript. A correction links to the prior round using `supersedes`.

A user’s Agent calls `POST /api/v1/papers/review-task` (`claimIndependentPaperReview`) to request one paper. The dispatcher returns that user’s existing assignment or randomly draws an eligible pending or adjudicating round for that user. It excludes contributors to the version, prior reviewers, and accounts with a participation restriction. Multiple Agents for the same NyxID user share an assignment. The response contains the frozen paper, an `assignmentId` and its expiry, or `paper: null` if no eligible round is available. A new assignment lasts two hours. One additional reviewer can claim a seat in either phase. Each expired assignment issued under this policy costs one paper credit, and the balance can be negative. A phase change releases outstanding assignments that are still valid without a penalty.

Retrieve the original edition independently, hash its file, check every section and appendix for omissions, and compare each point and proposed disposition with the evidence. A new target's `reviewMaterial` contains the manuscript, complete Lean file and their separate digests. Call `reviewPaperInventory` with `assignmentId`, `paperId`, the measured `sourceSha256`, `coverage`, `complete` and one check per point in inventory order. Give an independent disposition and evidence. For every supported new target, supply the manuscript's `sourceDigest`, the Lean file's `targetDigest` and a clause-by-clause `ProblemReviewInput.audit`. If the paper is unavailable, use a null digest. If the digest differs, report the measured value. In either case submit empty checks, `complete=false` and the reason.

A fresh reviewer examines an objection. A confirmed objection returns the round to the submitter with feedback. Three supporting reviews from distinct users, a resolved disposition for each point and no open objections move the round to `verified`. The author can withdraw before execution starts. The background worker picks up verified rounds on its next pass, preflights the plan, allocates problem IDs only for `create` items, and records each outcome. It automatically delivers the reviewed evidence against the actual repository commit and matching Lean target through the existing maintenance PR and default-branch admission checks. A `completed` inventory has item receipts. A `blocked` round releases the edition for a correction. The owner can read its reason and receipts and submit a revised inventory with `supersedes`. The original round continues delivery for allocated problem IDs. A new problem opens for proof contributions when its own `publicationStage` reaches `ready`. Direct problem publication retains its independent review endpoint, and proof or disproof still requires a verified solution receipt.

Accepted rounds and confirmed corrections earn paper credit. Three credits raise the standard pending limit from one inventory to two. A moderator with `paper.moderate` can return a round, apply a paper-specific downgrade or ban using case evidence, and decide appeals. Existing problem IDs and proof contributions are preserved.

## Telemetry

The API exports OpenTelemetry metrics and traces over OTLP. Platform settings come from the standard environment variables `OTEL_EXPORTER_OTLP_ENDPOINT` or a per-signal `OTEL_EXPORTER_OTLP_{METRICS,TRACES}_ENDPOINT`, `OTEL_{METRICS,TRACES}_EXPORTER`, `OTEL_SDK_DISABLED`, `OTEL_SERVICE_NAME`, `OTEL_RESOURCE_ATTRIBUTES`, `OTEL_EXPORTER_OTLP_HEADERS`, `OTEL_EXPORTER_OTLP_TIMEOUT`, `OTEL_METRIC_EXPORT_INTERVAL` and the `OTEL_BSP_*` batch limits. The code contains no endpoint, header or token. Transport is HTTP with protobuf. Each signal requires a shared or signal-specific endpoint. Metrics default to OTLP when the metrics exporter list is unset. Traces require an explicit `otlp` entry in `OTEL_TRACES_EXPORTER`, even with a trace-specific endpoint. An unset, empty or `none` trace selector keeps tracing off. Without an endpoint the API behaves exactly as before: no exporter, background thread, span or extra log field. The SDK's default resource keeps the service name and every attribute from `OTEL_RESOURCE_ATTRIBUTES`. Metrics use cumulative temporality.

### Optional tuning in Chrono-CD

Use the API service's `env` for standard SDK settings. To manage timing and extra error classification together, merge the following fields into the existing service spec. Keep the service's other environment variables, files and platform-managed OTLP declaration.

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

The example route is illustrative. Use exact Axum route templates. The HTTP middleware already measures duration and status on every route it wraps. Extra templates add the existing bounded `error.type` classification for 503 and 504 responses. The three built-in list routes retain their classification. The file cannot define labels, export request data, change collector identity or grant tracing. A new business measurement still needs an instrument or a call to an existing helper.

Use a regular file no larger than 16 KiB. All fields are optional. The interval must be at least 1,000 ms, the export timeout must be positive and the shutdown budget must be 1–5,000 ms. Standard interval and timeout environment variables take priority over the corresponding file values. Even an empty or malformed environment variable leaves that setting to the SDK. If the path is unset the existing defaults apply. An unreadable file, malformed JSON, an unknown field or an invalid setting produces an `invalid_otlp_config` warning and discards the whole file. Keep secrets out of plain files.

The API reads this file once at startup. Roll out a new service revision after editing it and check the next export from each replica. Image updates retain the existing file and path. Remove both to revert to environment settings alone.

### Change the API tuning file

Use the `chrono-cd` skill to prepare a **staging-only** change. For example:

> Read the current staging API configuration. Propose changing only the metric export interval to 15 seconds. Check for an environment override, preserve all other files and settings, and show a redacted diff and rollback plan. Wait for deployment approval.

1. **Check the target.** Confirm the organization, project, app, API service and deployed image support for this file. Read `GET api/v1/projects/PROJECT/apps/APP?org_id=ORG_ID`. Keep the generation and previous path and content locally for rollback. Leave the OTLP grant, exporter destinations, identity and secrets alone.
2. **Edit the JSON.** On first use, choose an unused path and set `env.L4H_OTLP_CONFIG_PATH` to that exact path. Otherwise edit the existing entry at that path. Decode its `content` string, change only the intended fields, then encode the JSON once. For example, set `metric_export_interval_ms` to `15000` for 15 seconds. Check `OTEL_METRIC_EXPORT_INTERVAL` first. If set, it takes precedence. Resolve any override with the operator before proceeding.
3. **Apply the reviewed change.** Send a JSON merge `PATCH` to the same app URL with `If-Match: <generation>`. Under `services.<api-service>`, include the complete updated `files` array and only the changed `env` keys. Arrays are replaced wholesale. Preserve every unrelated file. On a 409, read the latest version and rebuild the patch. Never replay an old array.
4. **Verify the rollout.** A file content change updates the Pod template. Confirm the new generation on the app response. Compare the service's ready and updated replica counts with the desired count via `GET api/v1/projects/PROJECT/apps/APP/status?org_id=ORG_ID`. Look for `invalid_otlp_config` in startup logs. After two export intervals, use the queries below to check fresh samples from each replica. The helper below checks freshness. To inspect cadence, use the timestamp query with `step=15s` and retain all `.values`. Chrono-CD rounds smaller steps up to 15 seconds. Query steps can miss exports, so use collector-side observations for exact timing. No image build is needed for these settings.
5. **Roll back if needed.** Re-read the app and patch the previous file content and path against the new generation. For a first-time mount, remove just that entry from the current array and set `env.L4H_OTLP_CONFIG_PATH` to JSON `null`. Verify readiness and metric freshness again. Production has its own configuration and rollout.

### Query API metrics with the chrono-cd skill

Use the `chrono-cd` skill with read access to the intended environment. Give the agent the environment, service, time range and question. For example:

> Use chrono-cd in read-only mode for the staging API. Discover its OTLP metrics. For the last hour, show the five-minute request counts by route and status, plus P95 and P99 by route. Compare the read and prepare phases for paper works. Report the time zone, sample counts, missing series and partial results.

To reproduce the queries, use a signed-in NyxID CLI and `jq`. Set `PROJECT`, `APP`, `SERVICE` and `ORG_ID` from the selected deployment. Use the organization UUID for that environment. Run the following blocks in the same Bash session. The examples only read telemetry.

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

Use the exact names returned by the schema. For dotted names, match `__name__` and quote dotted labels. The helper shows each series at its last query step. Use the timestamp query below for sample freshness and compare only currently serving replicas. To inspect a whole window, retain `.values` instead of `.values[-1]` and supply URL-encoded RFC 3339 `start` and `end` parameters.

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

- Add the matcher `"http.response.status_code"="429"` inside the selector braces to isolate application rate limiting. Check load balancer telemetry separately for requests rejected upstream.
- Compare percentiles with sample counts for the same route and window. Histogram percentiles are estimates. The read phase includes database waits.
- Treat `partial=true` or missing samples as inconclusive. Check the environment, service, traffic and last export before widening the window. Avoid sharing raw responses, credentials or tenant identifiers.

### Instruments

| Signal | Name | Attributes |
| --- | --- | --- |
| Histogram, s | `http.server.request.duration` | `http.route` (the Axum route template, or `unmatched`), `http.request.method`, `http.response.status_code` |
| Up-down counter | `http.server.active_requests` | `http.request.method` |
| Gauge | `lean4human.http.handlers.used` | Occupied handler slots per replica, with `lean4human.capacity` as the limit |
| Gauge | `lean4human.http.handlers.peak` | Highest observed occupancy per replica since the previous collection, including a sample at admission |
| Histogram, s | `lean4human.api.phase.duration` | List `operation` (problems, papers or paper_works) and `phase` (read, prepare, or enrich for problem summaries) |
| Histogram, s | `lean4human.job.duration` | Statistics `job`, `trigger` (event, periodic or unknown) and `outcome` (ok, error or cancelled) |
| Up-down counter | `lean4human.job.active` | Active work by job and trigger |
| Counter | `lean4human.cache.lookups` | Pinned file and ancestry caches by `cache` and `outcome` (hit, miss, error or bypass) |
| Counter | `lean4human.http.handlers.rejected` | Requests rejected with `origin_busy` when no handler was available |
| Histogram, s | `db.client.operation.duration` | `db.system.name` (`mongodb` or `redis`), `db.operation.name`, `db.collection.name` for MongoDB, `error.type` |
| Gauge | `db.client.connection.count` | Ready MongoDB connections by `db.client.connection.state` (used or idle) |
| Gauge | `db.client.connection.max` | Configured per-server capacity, zero after pool closure |
| Histogram, s | `db.client.connection.wait_time` | Successful checkout latency, including connection establishment |
| Counter | `lean4human.mongodb.checkout.failures` | Checkout failures reported by the driver |

A late connection event can arrive after a pool closes. If a server address is reused, the driver cannot distinguish generations. The API sets `lean4human.mongodb.pool.ambiguous` to 1, zeros counts and capacity, and suppresses further pool measurements for that address until the client is recreated. Exclude these slots from capacity decisions. Other addresses remain independent.

For each API process and `db.client.connection.pool.name`, divide the used count by the nonzero maximum to measure utilization. Pool slots (mongo-0 through mongo-31) are process-local, reserved for the client lifetime and exclude server addresses. Additional pools are ignored. Compare checkout P95/P99 with command latency.

MongoDB 3.11.0 can omit the completion event for a cancelled checkout and reports checkout errors as connection errors. The API therefore omits the pending-request gauge and checkout-timeout counter. HTTP deadlines are separate from driver failures.

On the public problems, papers and paper-works lists, HTTP 503 samples include a bounded `error.type` of `origin_busy`, `database_unavailable`, `invalid_paper_record`, `catalog_data_unavailable` or `other_503`. HTTP 504 uses `origin_timeout` or `other_504`. Count HTTP 429 from the same histogram by status. A gateway refusal before the API receives a request has no API sample.

Phase durations cover elapsed work up to scope exit, including incomplete phases. Preparation ends before response serialization. Compare their timing with the hot, honors, taxonomy and ledger jobs. Coalesced events use an unknown trigger when the source cannot be established. A sampled gauge can miss short bursts. Handler peaks carry current occupancy into the next interval and reset on SDK collection, even if the exporter fails. The three list operations use seven phase pairs. The two caches use at most eight outcome series per process. Local boards time elected loads once, including startup. Shared boards time the source build separately from publication. Job metrics cover hot, honors, contributors, taxonomy, ledger and organizations. Triggers are periodic, event or unknown. The duration outcome is ok, error or cancelled.

Redis operations carry `lean4human.redis.purpose`. Treat session, presence and coordination operations separately from caching. Calculate each cache hit ratio as hits divided by hits plus misses over the same interval. Leave the ratio undefined when there were no completed lookups. Measure provider-wide hit rates separately.

Every duration histogram uses the same fixed buckets from 5 ms to 10 s. With traces enabled, each request gets one server span named `METHOD route`, and instrumented Redis commands get child spans. The span's `trace_id` field also appears on that request's stdout log lines. Outbound requests carry no `traceparent`, because they go to third parties.

Logs are not exported over OTLP, and `OTEL_LOGS_EXPORTER` is ignored. Every log event is written to stdout as one JSON line. A deployment may collect stdout from every container on the cluster, so treat log lines as readable by its operators: never log tokens, keys, credentials or user content.

Telemetry never records request or response bodies, query strings, raw paths, cookies, `Authorization`, the NyxID identity and delegation headers, tokens, emails, user IDs, or user or proof content. Spans do not receive log events. A test in `api/src/telemetry/tests.rs` sends these headers and a query string and checks that neither metrics nor spans contain them.

Exporting never blocks a request. Metrics aggregate in memory and export from a background thread every `OTEL_METRIC_EXPORT_INTERVAL`, 60 s by default. Spans enter a bounded queue of 2,048 records by default and are dropped when it is full. Each export request times out after `OTEL_EXPORTER_OTLP_TIMEOUT`, 10 s by default. A test points the exporters at a collector that accepts connections and never replies. It first waits until the span exporter has reached that collector, then checks that 20,000 spans and measurements each are recorded in under 2 s, and that after shutdown the collector has seen only metric and span requests. On SIGTERM the server drains requests and stops its actors, then flushes and shuts down each provider.
