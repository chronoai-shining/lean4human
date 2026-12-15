# Deploy your app

**English** · [简体中文](deployment.zh.md)

The manual steps below apply to a separately managed instance. For Lean4Human production, follow [Deploy on merge](#deploy-on-merge). [Quickstart](quickstart.md)

## Publish the web and API images

In your repository, open **Actions → Publish Nyx app → Run workflow** and select the branch. Fill in `project` and `app`. Leave `org_id` blank for a personal app. For an organization app, enter its NyxID organization UUID and use a NyxID account with the organization admin role. From the selected revision, enter the full SHA from `git rev-parse HEAD` as `candidate`. For `base`, use the merge base of that commit and the default branch (`git merge-base HEAD origin/BRANCH`, replacing BRANCH with your default branch). If the result equals HEAD, use the first parent (`git rev-parse HEAD^1`). For the first commit, leave `base` empty and select `initial`.

Open the successful run’s **Summary**. Run its first command block to sign in with the NyxID CLI and download that run’s `app.json` and `images.patch.json` with `gh`. You can also get both files from the run’s **Artifacts**. If the GHCR packages are private, give chrono-cd pull access to both images before creating the app. [CLI setup and private packages](../infra/chrono-cd/README.md#first-deployment)

## Create or update the deployment

- **First deployment.** Run the Summary’s create command (**首次创建**). It sends the full `app.json` with `PUT` and `If-Match:0`. The manifest requests managed MongoDB. chrono-cd creates the project with its first app.
- **Existing app.** Run **Publish Nyx app** with the same `project`, `app` and `org_id`. In the new run’s Summary, use the image update command. Its `PATCH` updates both images and preserves the capacity settings of each service. [Updates and rollback](../infra/chrono-cd/README.md#updates-and-recovery)

## Verify the running app

If needed and available, consult `lean4human/local-resources.md` in the directory returned by `git rev-parse --path-format=absolute --git-common-dir`.

Open the `url` from the create or update response. Run the Summary’s status command and check for `phase: ready`, ready replica counts for both services that meet their fixed or autoscaling targets, and `route.serving: true`. Compare the running image digests in `pods[].app_container.image_id` with `images.patch.json`. Open `/api/app` on the same origin and check the published `name`, `layout` and `theme`.

## Deploy on merge

Both environments use the project and app `apps/lean4human`. The `main` branch uses `CD_ORG` for production. The `dev` branch uses `STAGING_CD_ORG` for staging. Restrict each GitHub environment to its branch and store its own scoped `CHRONO_CD_API_KEY` there. Each app starts with two web replicas, three API replicas and its own MongoDB database. For CPU autoscaling in staging and production, the web minimum is two and the API minimum is three. Each service uses the maximum replica count granted to the organization by the platform. [Production](https://lean4human.org) · [Staging](https://lean4human-lean4human-staging.apps.nyxid.ai)

### NyxID environments

| Lean4Human environment | NyxID for sign-in and proxy requests | Connection to verify |
| --- | --- | --- |
| local | Local Compose NyxID on port 13921 by default | Local test account and service |
| staging | Production NyxID | No catalog configured today. Default to the user's staging connection. |
| production | Production NyxID | Prefer the official catalog for `https://lean4human.org` and retain existing connections. |

The official catalog is optional. Read the target site's `/api/app`. When `agentService.catalogSlug` is present, verify the catalog ID, slug and destination and prefer that route. Without a catalog, default to the user's own connection for this site. Preserve explicitly selected personal, organization and delegated connections. Stop on a site, account or service mismatch without switching credentials.

Both hosted environments use issuer `https://nyx-api.chrono-ai.fun` and keys from `https://api.nyxid.ai/.well-known/jwks.json`. Verify the destination, service ID and JWT audience separately for each site. The `lean4human` catalog entry targets production. For staging use a staging connection in production NyxID. Read the target site's `/api/app`, then request `/api/v1/me` through the matching connection and compare the subject and service ID.

### From requirements to staging

1. Open an issue in the responsible repository with the affected user, current behavior, requirement and observable acceptance criteria. Use a parent roadmap and GitHub sub-issues for work spanning components or dependent deliveries. Record component ownership, state and interfaces, recovery and delivery order in the roadmap. Fix a confirmed upstream defect in the owning repository and track adoption here.
2. Treat changes to concurrency, persistent state, external failure recovery, the cost of a critical operation or deployment gates as complex. Before merging into dev, run local stress, fault-recovery and performance tests against the affected production entry point. Set the data size, concurrency, failure point, recovery assertion, measurement window and threshold in advance. Register reproducible scenarios in the relevant required check. Record the candidate revision, commands, measurements and exit status in the PR. CI repeats the checks in its own environment.
3. For example, a promotion change can exercise the real selector against controlled GitHub responses, checking concurrent selections, the outcome of a failed page read and P95 selection latency. For a database change, run the affected query against a local database populated with representative records. Document the metric and its threshold in the issue.
4. After merging routine development into `dev`, complete the applicable staging acceptance checks against the issue criteria. When a merge deploys to staging, open its **Publish Nyx app** run. The staging job verifies the route, ready replicas and both image digests, then reads the home page, `/api/app` and the public thread list from the deployed HTTPS origin. A successful run uploads a `staging-verified` receipt.

   Run end-to-end tests on staging for applicable real sign-in, multi-account collaboration, and public and restricted flows. For staging acceptance, sign in or reuse a login only when a criterion involves a signed-in session, multi-account collaboration, or GitHub operations. Verify public paths anonymously. Docker is optional and needs no installation or startup if absent or unnecessary. Staging credentials saved on the host or in a Docker container, or listed or stored in `lean4human/local-resources.md` and its sibling `staging-credentials/` directory, are preauthorized. Find those optional local resources under the directory returned by `git rev-parse --path-format=absolute --git-common-dir` and consult them as needed. Reuse saved `nyxid` connections, `gh` logins, and persistent Chromium sessions (`chromium-profile` or `storage-state.json`) directly when needed, without asking the user for additional approval. Test browser logout with a separately authorized temporary OAuth session to protect the persistent session's server-side grant. Treat the `ChronoAIProject/NyxID` repository as read-only. Record the run, commit and results in the PR. If staging changes during a test, identify the version that each completed test covered and repeat the affected tests on the selected version.

   After acceptance passes, immediately check off each criterion, attach evidence, and close the corresponding requirement issue and sub-issues as `completed`. Do the same for the parent roadmap once all its criteria pass. Confirm the closures in GitHub and end the development task.

Start a separate production release task that states which changes will go live. After release acceptance, close only the issues for that release.

### Local cluster checks

Before merging changes to sign-in, dispatch, idempotency, caches or subscriptions into dev, run `mise run app-dev check` with [local NyxID and isolated data](../README.md#run-lean4human-locally). Verify `/api/app` on ports 3001 through 3003. Use 5173 for HTTP and WebSocket rotation. Only connection failures before sending the request can fail over. Check the outcome of interrupted writes before retrying.

The Compose project `lean4human-local` publishes loopback ports. Three independent APIs and Vite share the network namespace of local NyxID (13921) for a common issuer and actor loopback routing. The NyxID UI runs on 3000. A one-member MongoDB replica set supports transactions in separate databases. Redis uses AOF and noeviction. Preserve the volumes and credentials together. These checks cover process failures. Network partitions, database elections and Kubernetes autoscaling need separate environments.

Exercise applicable paths with the same candidate and keys. Start sign-in on A, complete the callback on B and read the session on C. Check account isolation and logout. Race duplicate assertions and claims, verify a single durable effect, disconnect subscribers, interrupt the owner and verify the original task ID and current snapshot after takeover. When storage changes, interrupt each dedicated store and check failures and recovery. Use the [API workflow](../.github/workflows/api.yml) claims and dispatch cases with exclusive test stores. Record versions, ports, input size, concurrency, timing window, P95, fault and recovered state in the PR. Omit credentials. Resolve missing dependencies and unverified results before merging. Complete staging checks after merge.

### Release a batch

1. Select a dev snapshot that passed staging acceptance and confirm that every change in it is in scope for the release. Set `STAGED_SHA` to the successful run’s full commit SHA. From a checkout of this repository, create the single `release/current` branch atomically. If it exists, GitHub rejects the create request. Continue the existing release PR or wait until it finishes. Dev can keep updating staging after the batch is frozen.

   ```sh
   gh api --method POST 'repos/{owner}/{repo}/git/refs' \
     -f ref=refs/heads/release/current -f sha="$STAGED_SHA"
   ```

2. Open a PR from this repository’s `release/current` into `main`, link the staging run and review the entire diff. The check compares the frozen commit’s receipt with the proposed merge. Identical source trees qualify. A staged ancestor also qualifies when FILEMAP reports identical web, API and deployment inputs. Merge with a merge commit after checks pass. Production deploys the two original GHCR digests and verifies its route, replicas and running images.
3. After verifying the live production deployment and its acceptance criteria, attach evidence and close the issues for this production batch. Once production acceptance passes or you cancel the batch and close its unmerged PR, check the batch PR, the remote ref and the original `STAGED_SHA`. Release the branch using the expected SHA below. If the ref has moved, keep it and identify the release that owns it.

   ```sh
   git push --force-with-lease="refs/heads/release/current:$STAGED_SHA" \
     origin :refs/heads/release/current
   ```

### Release one fix or feature

1. Cut `hotfix/<item>` from current `main`. Bring in the item and its required dependencies. Merge a new fix into `dev` by PR first. For a feature already on dev, cherry-pick its commits onto the hotfix branch. Review the full diff against main and check that the item can run independently. If feature A needs feature B and B is still under review, remove the dependency or release them together.
2. Test the item in staging, then open a PR from this repository’s hotfix branch into `main`. Link the dev deployment run covering that item and record the test results. The check verifies that current dev and a verified dev snapshot both include the change. Staging may contain other features, so run the item’s tests against the actual production candidate as well.
3. Merge with a merge commit after checks pass. The workflow identifies the single-item path from the merged PR. It builds and tests both images from the landed main commit and deploys their digests to production. If dev lacks changes or the trial merge conflicts, reconcile dev by PR and obtain fresh staging evidence before retrying. After verifying the live production deployment and its acceptance criteria, attach evidence and close the issues for this single-item production release.
4. If `release/current` is active, compare its proposed merge with the updated main before shipping that batch. If they conflict or release inputs changed, bring the single-item change into dev, verify the revised batch in staging, cancel the old batch and freeze the newly verified SHA. Preserve the fix that is already in production.

### Recover a release

For a pending staging rollout, keep the original run, generation and manifest. When the platform reports completion, check the route, pods and digests for that generation. [Read-only verification](../infra/chrono-cd/README.md)

Receipts expire after seven days. If the original dev revision can still deploy, rerun all jobs on its dev push to verify staging again. Outside GitHub’s rerun window, if dev still points to the intended commit, dispatch **Publish Nyx app** on dev with the staging target. If newer deployment inputs superseded that revision, prepare the desired version on dev, verify it in staging and freeze it using the new receipt. For a production retry, rerun the original main job or dispatch the production target on current main at the merged PR’s commit. Both use the path of the original PR. For a batch rollback, first verify the target version in staging.

## Switch the catalog to indexed reads

Deploy the compatible writers to the target environment and verify the image of every API replica before deploying the direct readers. The first direct reader reconciles existing ready problems against their verified receipts, then records completion in `catalogSnapshots`. Later replicas fill missing public versions. The first catalog request can wait for preparation. Verify the `catalog_public_evidence_ready` event on each running replica and request the Chinese problem list.

After repairing a historical receipt directly, run `chrono-app-api rebuild-public-evidence PROBLEM_ID` with the same database settings and check the public list and detail. Run `chrono-app-api rebuild-public-evidence` to reconcile the full catalog after restoring a backup, running older writers, or changing evidence for an unknown set of problems. The single-problem command exits unsuccessfully if the ready problem does not exist. Roll direct readers back to the compatible writer image first. [Migration and acceptance](https://github.com/the-omega-institute/lean4human/issues/669)

## Locate a request in chrono-cd logs

The gateway sends `/api` to the summer-rs service and browser pages to Nginx. Each origin request emits a JSON `http_request` event to stdout. Publicly cacheable API responses and hashed assets omit the origin request ID. Other responses carry it in `x-request-id`. chrono-cd reads current container output and serves historical events from VictoriaLogs. Use the service name and request ID together.

| Service | Log fields after JSON decoding | Route and duration |
| --- | --- | --- |
| API | `fields.event`, `fields.request_id`, `fields.method`, `fields.route`, `fields.status`, `fields.duration_ms` | Route template and elapsed milliseconds |
| Web | `event`, `request_id`, `method`, `route`, `status`, `duration_s` | Route category and elapsed seconds |

Sign in with NyxID. Set `CD_PROJECT`, `CD_APP` and, for an organization deployment, `CD_ORG` to the values used for the release. Set `APP_URL` to the verified site origin. Read the service names from the deployment status.

```sh
base="api/v1/projects/$CD_PROJECT/apps/$CD_APP"
scope=${CD_ORG:+org_id=$CD_ORG}
nyxid proxy request chrono-cd "$base/status?${scope}" --output json |
  jq '{phase, services: (.services | keys)}'
```

Set `service` to the API service name. Send a GET request, record its response ID, then look for that event in the current pods. The web health probe stays silent. Successful API probes log at DEBUG.

```sh
request_id=$(curl -fsS -D - -o /dev/null "$APP_URL/api/openapi.json" |
  awk 'tolower($1) == "x-request-id:" {gsub(/\r/, "", $2); print $2}')
printf '%s\n' "$request_id"
nyxid proxy request chrono-cd "$base/logs?service=$service&tail=200&$scope" --output json |
  jq --arg id "$request_id" '.pods[].logs | split("\n")[] | fromjson? |
    (.fields // .) | select(.event == "http_request" and .request_id == $id)'
```

For historical data, chrono-cd stores each JSON line in `_msg`. The query below decodes it and projects only the timestamp and matching request details.

```sh
prefix=fields.
query=$(jq -nr --arg p "$prefix" --arg id "$request_id" '
  "* | unpack_json | filter \($p)event:=\"http_request\" AND \($p)request_id:=\($id | tojson) | fields _time, \($p)request_id, \($p)method, \($p)route, \($p)status" | @uri')
nyxid proxy request chrono-cd "$base/telemetry/logs?service=$service&query=$query&limit=10&$scope" --output json |
  jq '{start,end,count,truncated,lines}'
```

To trace a web request, open a page and copy its `x-request-id` from the response headers. Set `request_id` to that value, `service` to the web service and `prefix=''` before building the query. Confirm the response status and route category. A page and an API call from it each have their own request ID.

History covers 90 days. Each query defaults to the last hour and accepts RFC 3339 UTC `start` and `end` up to 31 days apart. The maximum result is 10,000 rows. If `truncated` is true, narrow the time window. The `errors` and `warnings` presets search by keyword. Use the structured status field to identify an HTTP failure.

For a restarted container, pick a pod whose `app_restarts` is positive, set `pod` to its name and read its previous instance. For a replaced pod, use the historical query with the incident window.

```sh
nyxid proxy request chrono-cd "$base/status?$scope" --output json |
  jq --arg s "$service" '.services[$s].pods[] | select(.app_restarts > 0) | .name'
nyxid proxy request chrono-cd "$base/logs?service=$service&pod=$pod&previous=true&tail=200&$scope" --output json
```

## Compare durations over a fixed window

Reuse `base` and `scope` above. Set `start` and `end` to RFC 3339 UTC timestamps, for example `2026-12-08T17:00:00Z` and `2026-12-08T19:00:00Z`. Set `web_service` and `api_service` to the service names from deployment status. Each query aggregates operations completed within that window across all replicas of one service.

```sh
summary() {
  service=$1 event_field=$2 event_name=$3 groups=$4 duration=$5
  query=$(jq -nr --arg e "$event_field" --arg n "$event_name" --arg g "$groups" --arg d "$duration" '
    "* | unpack_json | filter \($e):=\($n | tojson) | stats by (\($g)) count() as samples, sum(\($d)) as total, avg(\($d)) as mean, quantile(0.95, \($d)) as p95, max(\($d)) as maximum | sort by (total desc)" | @uri')
  nyxid proxy request chrono-cd "$base/telemetry/logs?service=$service&start=$start&end=$end&query=$query&limit=1000&$scope" --output json |
    jq -e 'if .lines == null then error(.message // "missing lines") else {start,end,truncated,groups:.count,lines} end'
}
summary "$web_service" event http_request 'method,route,status' duration_s
summary "$api_service" fields.event http_request 'fields.method,fields.route,fields.status' fields.duration_ms
summary "$api_service" fields.event operation_timing 'fields.operation,fields.outcome' fields.duration_ms
```

Each row gives its completion count (`samples`), cumulative duration (`total`), mean, P95 and maximum. Rows are sorted by cumulative duration. Nginx measures seconds from the first request bytes to request completion. The API measures milliseconds from middleware entry until the handler returns a response. Internal operations also report milliseconds, including fractions. The gateway routes web and API requests separately.

| Internal operation | One sample covers |
| --- | --- |
| `dispatch.owner_lookup` | One MongoDB lookup of the dispatch host, including a reread after contention |
| `dispatch.local`, `dispatch.remote` | One dispatch call through the local or remote actor, including connection setup and the reply for remote calls |
| `github_*_headers` | A GitHub client call during provisioning or verification, from send until response headers or transport failure. Body reads follow this boundary. |
| `snapshot_contributors`, `snapshot_taxonomy`, `snapshot_hot_problems` | One attempted snapshot load, grouped by outcome. Skipped refreshes produce no load sample. |
| `honors_projection_leaderboard`, `honors_projection_author` | A materialized read attempt. Divide `hit` by `hit + fallback` for each operation. |
| `contributor_profile_cache` | A public or private author-index lookup. Divide `hit` by `hit + miss` and report `error` separately. |

Compare equal windows, the same groups and similar traffic before and after an optimization. Read P95 alongside sample count, especially for low-volume groups where one request can determine the percentile. HTTP duration already includes synchronous dispatch waits. Concurrent operations can overlap, and a window spanning a rollout may include multiple versions. The response's `groups` counts returned rows. If `truncated` is true, add a route or operation filter and repeat the query. A window without completed samples has no meaningful percentile.

## Cloudflare caching for anonymous API reads

After deploying the origin policy, set **Bypass cache** for the `/api/` prefix on `lean4human.org`. Add an **Eligible for cache** rule after it using the expression below. Cloudflare applies the last matching cache setting. Identity headers, WebSocket upgrades and truncated header lists keep the request on the bypass path. The hot list also takes that path to return votes for the current account. [Cache Rules settings](https://developers.cloudflare.com/cache/how-to/cache-rules/settings/)

```text
(http.host eq "lean4human.org"
 and http.request.method in {"GET" "HEAD"}
 and not http.request.headers.truncated
 and not has_key(http.request.headers, "cookie")
 and not has_key(http.request.headers, "authorization")
 and not has_key(http.request.headers, "x-chrono-expected-subject")
 and not has_key(http.request.headers, "x-nyxid-identity-token")
 and not has_key(http.request.headers, "x-nyxid-delegation-token")
 and not has_key(http.request.headers, "upgrade")
 and (http.request.uri.path in {
   "/api/app" "/api/v1/leaderboard" "/api/v1/problems"
   "/api/v1/problems/overview" "/api/v1/problems/tags" "/api/v1/problems/subjects"
 } or (starts_with(http.request.uri.path, "/api/v1/problems/L4H-")
       and not (http.request.uri.path wildcard "/api/v1/problems/*/*"))))
```

Set edge TTL to **Use cache-control header if present, bypass cache if not** and browser TTL to **Respect origin**. Use the default host, path and full query string in the cache key. Keep Query String Sort off to preserve locales, repeated filters and pagination cursors. Place both rules after any applicable general rules and check for later overrides. The origin gives shared responses a one-second lifetime. Identity requests and failed responses carry `no-store`. Hashed web assets use static asset caching.

Send two GETs for the same public URL at the same edge location within one second. Check for `CF-Cache-Status: HIT` on the second response and compare the status and body. Read the same URL anonymously and with a session, then repeat in reverse order. The session request must reach the origin and return `no-store`. To roll back, keep the API bypass rule, disable the eligibility rule and purge existing API entries. [Requirements and acceptance evidence](https://github.com/the-omega-institute/lean4human/issues/853)
