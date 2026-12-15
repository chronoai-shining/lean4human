# Architecture and data

**English** · [简体中文](architecture.zh.md)

Follow requests through the web app and API, then choose how your own app acknowledges writes, recovers state and serves queries.

<a id="business-design"></a>

## Redis in Lean4Human production

**Lean4Human production uses managed Redis.** The API connects through `REDIS_URL`. Statistics are scoped by deployment organization, Redis logical database and MongoDB database. The inherited first-create spec provisions MongoDB alone. Production observations recorded 258 Redis hits for files at fixed commits across two deployed revisions. [Creation spec](../infra/chrono-cd/src/release.rs) · [Statistics connection](../api/src/stats.rs) · [Production evidence](https://github.com/the-omega-institute/lean4human/issues/722#issuecomment-7590841760)

| Operation | Acknowledgement and Redis role | Recovery and acceptance |
| --- | --- | --- |
| Vote on replica A and read the hot list on replica B | MongoDB confirms the ballot. Redis coalesces changes, coordinates refresh leases, retains the versioned ranking and notifies replicas. Personal votes are read for the current account. | UTC ten-minute reconciliation covers missed notifications. Workers can refresh from MongoDB during a Redis outage. With three healthy replicas the updated ranking should be visible on another replica within ten seconds. [Coordinator](../api/src/stats.rs) · [Three-replica acceptance](https://github.com/the-omega-institute/lean4human/issues/633) |
| Read the same small GitHub file on another replica | Cached, verified content is scoped to the deployment, App, installation, permission scope, repository ID, commit and path. The first successful fill sets a one-hour expiry. Reads and competing fills preserve that deadline. | A warm hit saves a GitHub GET. On expiry, eviction or connection failure the mailbox coalesces authorized origin reads. Check cross-replica hits, the original expiry and permission changes. [Reader and failure cases](../api/src/provisioning/file_reads.rs) |

Select storage per operation. Recoverable commands have their own event-store acknowledgement policy. Redis Streams requires an explicit provider choice. [Business design workflow and demos](../.agents/skills/app-frameworks/SKILL.md)

## Runtime architecture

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

Browser requests to `/` load the web interface. Requests to `/api` reach the Rust service on the same HTTPS origin. The API uses NyxID for sign-in and organization roles and MongoDB for OAuth grants and discussions. Each voice call has its own microphone track and WebRTC connection. Hanging up releases both in the browser. [Deployment routing](../infra/chrono-cd/README.md#services) · [Identity and Assistant guide](identity.md)

### Extending the API

Derived sites compose their own navigation and product pages in `web/src/main.tsx`. Call `useAccountShell(page, locale, config)` once at the application root. Place its `menu` in the header and render `content ?? hostPage` in the page outlet. The shell provides the browser account session, title and content for `account`, `admin` and `permission-guide`. A host may add account subpages like `account/agent-activity` and render them with the same session.

The API reads `APP_CONFIG_PATH` (default `../app.config.json`) and the deployment environment into one shared `Application`. The Rust entry point registers that instance with summer-rs and mounts its Axum routes with `WebPlugin`. The public `GET /api/app` handler reads the shared settings through `Component<App>`. Add a business route to the existing router to use the same database and identity verifier. Register its organization action in `permissions::ACTIONS` when the application needs an administrator-managed grant. [Service assembly](../api/src/main.rs) · [Public configuration handler](../api/src/catalog.rs) · [Organization actions](../api/src/permissions.rs)

The host binds `PORT` (default 3001) and serves the finalized router. Bind errors propagate to the process exit. Application-specific workers can run alongside that server. Each protected operation verifies the caller with NyxID and reads the current MongoDB policy. Casbin reuses its compiled enforcer while the policy matches, so an administrator’s edit takes effect on the next request.

### Publishing and proof recovery

Each Lean4Human API replica binds the configured `PORT` and serves the router assembled by summer-web. The same Tokio process also runs the pending publication and proof handlers. All three use the application created at startup, including its MongoDB connection, identity verifier, policy cache and provisioner. New business actions belong in the action registry and in the handler that owns the resource. Browser, Agent Key and service-account requests retain their separate NyxID and Casbin checks. [Process entry point](../api/src/main.rs) · [Registered actions and authorization](../api/src/permissions.rs)

Every API replica uses the same managed MongoDB database for browser sessions, OAuth grants, and durable jobs. Proof receipts are claimed by a conditional lease. Paper inventories advance a durable cursor and use unique statement and target keys to recover a draft after interruption. Publisher completion matches the repository, revision, workflow run and stored event before clearing the inbox entry. A replica that takes over can continue from these records. [Proof receipts](../api/src/proofs.rs) · [Paper delivery](../api/src/papers/execution.rs) · [Publication recovery](../api/src/provisioning.rs)

A reviewer can request a paper from any API replica. The replica reads the dispatcher host and address from shared MongoDB and sends the authenticated caller’s command to the same Kameo mailbox. The mailbox coalesces requests from the same account and reserves candidate seats in memory. Up to four workers check eligibility, write tickets and return durable results independently. A write with an unknown outcome keeps its original ticket and round revision for recovery. The host renews its lease using MongoDB time. Issuing a ticket also compares the lease expiry and the round revision in the database. A unique account index spans the active rounds. After host loss, a subsequent request can take over an expired lease and return the caller’s original assignment. API replicas require private TCP connectivity to the advertised listener. [Dispatcher and takeover](../api/src/paper_dispatch.rs) · [Review eligibility and receipts](../api/src/papers/community.rs)

Competing inventories for one paper share a publication decision. A Kameo actor handles proposals that have met their frozen review threshold. The actor uses chrono-kameo-es to append the selected version to a durable event stream. Two API replicas racing to append at the same revision follow the committed event and recover the same winner. The existing problem publisher uses its stable item key to continue interrupted delivery. [Paper review and delivery](paper-inventories.zh.md)

### ReplayGuard

After signature, audience and time validation, the API atomically claims the assertion ID in its scope. Different IDs can be claimed concurrently. Redis uses independent expiring keys and AOF acknowledgement. MongoDB uses unique keys and majority journaled writes. A restarted replica uses the same durable store. The original stream participates in dual claims during migration. [Claim implementation](../api/src/replay.rs) · [Upgrade and rollback](../api/README.md#assertion-recovery)

Each verifier publishes an immutable JWKS snapshot. Requests using a known key in a fresh snapshot can verify signatures while a separate refresh lock coalesces network reads. A snapshot reaches its hard expiry at 300 seconds. Missing keys and failed requests share a refresh cooldown. [Key cache](../api/src/identity.rs)

### GitHub App installation limits and file reads

Publication, source review, manual recovery and proof verification share the installation's GitHub API budget. Before sending an installation request, each replica checks the committed pause for that installation and resource. The quota actor uses persist-first commands to record GitHub's deadline. Requests already in flight can still receive a rate-limit response. Publication recovers uncertain writes from its existing checkpoints and GitHub evidence. [Order example](https://github.com/ChronoAIProject/chrono-kameo-es/tree/v0.5.1/examples/order_cluster) · [Implementation and acceptance](https://github.com/the-omega-institute/lean4human/issues/529)

A private Kameo mailbox shares reads of files pinned to a commit. MongoDB records the mailbox address and lease for the installation. File reads and paper assignments share one listener per process. The mailbox uses the app, installation, permission scope, repository, commit and path for its tickets and completed reads. The ticket holder fetches with its own token and validates the returned path, encoding and size before reporting the result. The mailbox keeps successful files of up to 64 KiB in memory for five minutes after the fetch, up to 2,048 files and 16 MiB of file content. Branch references are fetched live. When Redis is configured, readers check the shared cache before requesting a mailbox ticket. Each key identifies the deployment, app, installation, token scope, numeric repository ID, full commit and path. The first successful fill sets a one-hour expiry. Reads and competing fills preserve that deadline. On a miss or Redis failure, the mailbox coordinates the authorized fetch. Proof receipts reuse their frozen registry under the proof token scope. MongoDB holds the durable inbox and verified evidence. [File reads](../api/src/provisioning/file_reads.rs) · [Host takeover](../api/src/file_routing.rs)

For a user who opted in, the API verifies the site role and looks up the grant by verified issuer and subject. Decrypted credentials stay inside the HTTP request. Workers do not inherit them. Eligible public Git and pull request GETs use the original installation gate if the grant is unavailable or personal primary quota is exhausted. A secondary throttle does not trigger a credential switch. Redis retains the personal pause until GitHub's reset. On a miss the next response supplies the headers. Separate operation counts by the `business`, `credential` and resource fields of `operation_timing`. See [authorization](../api/oauth.md) and [routing](../api/src/provisioning/github/delegate.rs).

Fixed ancestry comparisons check the local cache and then a one-hour Redis entry. Keys distinguish the deployment, App, installation, permissions, grant fingerprint, repository and ordered commits. Branch reads revalidate a matching ETag with GitHub. Only a 304 under the same credential reuses the saved commit. Without Redis, fetch from GitHub. Initialization batches the template guide with the registry and two configuration files. Admission groups target, proposal and audit evidence by commit. File validation and individual fallback still apply. MongoDB records the newly generated repository’s verified identity and when its first commit should be read. The publication worker checks the root commit by repository ID when due and can defer a temporarily empty branch. After restart, another worker can resume the same checkpoint. When the retry budget is exhausted, the recorded failure is available for manual recovery. [Design, measurements and acceptance](https://github.com/the-omega-institute/lean4human/issues/673)

Once the portal verifies the managed source-review PR, submission digest, base and head, MongoDB records that the candidate is waiting for its maintenance check. Routine paper delivery skips the GitHub read. The saved candidate waits for a signed completion or an explicit recovery request. A publisher with `problem.publish` can submit `POST /api/v1/admin/problems/{id}/recover` once for the original publication ID after the required CI succeeds. A default-branch publisher completion first requires the current head and the successful receipt-preservation step. The verifier then checks the attempt identity, workspace and admission evidence. [Source review](../api/src/provisioning/source_review.rs) · [Recovery and claims](../api/src/provisioning.rs)

Signed proof PR notices enqueue work in MongoDB. For each ready topic, duplicate pending PR numbers coalesce. A batch exceeding one page becomes a sweep of open PRs. The worker checks the current registration, protected main and first-solution owner before acting. Receipt verification follows its own queue. After download, Tokio's blocking pool decompresses proof and maintenance ZIPs and decodes their JSON. The verifier retains the original archive bytes for the receipt. [PR work queue](../api/src/proofs/pull_work.rs) · [Receipt verification](../api/src/proofs/receipt.rs)

## Choosing storage and scaling the service

Choose the point at which a command may return success, then select event storage and a query index.

| Workload | Write path | Success means | Recovery and consistency | Query path | Scale by |
| --- | --- | --- | --- | --- | --- |
| Comments, settings, forms | Conditional MongoDB update | Database acknowledged the write | Atomic document update under the chosen write concern | MongoDB compound index | Stateless API replicas |
| Temporary room or game state | `Entity::memory()` | Local state applied | Reopening starts empty, one owner per entity | Actor memory | Assign rooms or sessions to owners |
| Ordered, single-owner updates | `Entity::write_behind` or `Entity::write_behind_with_queue` + MongoDB or Redis EventStore | Local state applied and queue admission confirmed | See the queue choices below. `flush()` waits for journal and consumption confirmation | Owner memory or persisted projection | Independent streams |
| Order transitions | `Entity::open` + MongoDB | Expected revision persisted, then state applied | Competing replicas re-evaluate commands. Recover from snapshot and tail | Authoritative state or MongoDB index | Independent order, tenant or service streams |
| Ordered commands with a Redis journal | `Entity::open` + Redis Streams | Expected revision appended with configured disk acknowledgements, then state applied | MongoDB snapshot and event tail. Failover must preserve confirmed writes | Authoritative state or a read model | Independent streams |
| Filtered lists, sorting, cursor pagination | Either persistent event store + `MongoProjection` | Writer acknowledges per its mode. Projection follows | Retry and rebuild versioned documents | MongoDB compound index | Read services and projection consumers |
| Full text, relevance, search aggregations | Either persistent event store + `ElasticsearchProjection` | Writer acknowledges per its mode. Search follows index refresh | External versions protect documents from late workers | Elasticsearch index | Search nodes, index shards and consumers |

### Write-behind queues

Each write-behind stream has one writer. Choose the queue independently of the EventStore. For example, Redis Streams can feed a MongoDB journal with MongoDB snapshots. Memory-only and durable-first actors use their existing constructors.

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

| Write queue | When the command succeeds | Recovery after process exit |
| --- | --- | --- |
| Bounded memory (default) | Local state was applied and the FIFO accepted the event | Recover the persisted prefix. Pending events in memory are lost. Suitable for rebuildable counters. |
| Redis Streams | Local state was applied and XADD received AOF confirmation from the primary and configured replicas | Reopen the same dedicated stream. XDEL follows a confirmed journal append. Failover must promote a replica that contains confirmed writes. |
| Kafka (optional feature) | Local state was applied and the idempotent producer received `acks=all` | Reuse the dedicated ordered partition and stable group. Commit the offset after journal confirmation. Set replication and minimum in-sync replicas for the required durability, disable compaction and retain enough time and bytes for the longest outage and backlog. |

All three actor modes share `execute`. Write-behind rejects new commands at capacity and allows one additional in-flight write. A new owner restores the snapshot and journal, then verifies and drains outstanding deliveries before accepting commands. To change queues, stop admission, successfully `flush()` and retire the old writer before transferring ownership. Recover an uncertain enqueue or append using the original queue.

In the order example, set `ORDER_WRITE_MODE=write_behind`. Set `WRITE_QUEUE_PROVIDER` to `memory`, `redis` or `kafka`. The default is `memory`. Redis and Kafka have their own connection settings. For Kafka, enable the Cargo feature `kafka`. [Provider settings and runnable example](https://github.com/ChronoAIProject/chrono-kameo-es/tree/v0.5.1#执行一条命令)

### Discussion writes and assertion claims

Use ordinary MongoDB documents for discussions, comments and OAuth grants. The template already checks permissions against current documents. Posting a reply returns HTTP 201 after MongoDB acknowledges a conditional update that matches the thread. After an API restart, the next request reads the thread and its replies from the same MongoDB collection. Add API replicas behind the load balancer as traffic grows. Check query plans, connection counts and database capacity alongside API CPU. [Discussion spaces and storage](../api/README.md#discussion-spaces)

Use an event-sourced Kameo actor when commands for one entity require ordering or durable history. An order service can place each order in its own stream. Independent streams can run on different workers. A single stream still serializes writes.

### Publishing public statistics

Votes, public problems and verified first solutions are committed in MongoDB. Writers notify the affected feed through Redis. Redis keys and channels are scoped to the deployment organization, Redis logical database and MongoDB database name. One leased builder per feed computes a snapshot and checks its ownership at publication. Writes during a build are retained for the next refresh. API replicas subscribe and serve the latest complete result from their existing HTTP and WebSocket endpoints.

The upstream three-node demo uses Redis Pub/Sub for live notifications and a rebuildable MongoDB leaderboard projection. Lean4Human stores a versioned latest result so replicas can recover missed publications. [Three-node demo](https://github.com/ChronoAIProject/chrono-kameo-es/blob/354ff75797d43e889347b019d1fbfba66ec1b813/examples/order_cluster/live_demo.rs) · [Broadcasts](https://github.com/ChronoAIProject/chrono-kameo-es/blob/354ff75797d43e889347b019d1fbfba66ec1b813/examples/order_cluster/broadcast.rs) · [Leaderboard projection](https://github.com/ChronoAIProject/chrono-kameo-es/blob/354ff75797d43e889347b019d1fbfba66ec1b813/examples/order_cluster/leaderboard.rs)

| Readers | Data and refresh |
| --- | --- |
| Home hot problems | The unique ballot index records each account's vote once. Up to 64 changed IDs can be merged into the top 20 using absolute committed counts, including entrants from outside the ranking. Membership changes, larger batches and a missing baseline trigger a rebuild. Each ballot stores a unique per-problem sequence in the same atomic write. The highest indexed sequence supplies the total. A partial index identifies historical rows to number. A replica can install the last publication while a later build holds the lease. |
| Contributor rankings and highlights | Verified first solutions and source classifications determine the top 100 per category, the overall board, totals and three highlights. HTTP and WebSocket readers share the serialized publication. |
| Home and story ledger | The MongoDB lease holder commits all five counts, source read time and publication sequence together in `catalogSnapshots`. Multiple changes can publish within one ten-minute window. HTTP uses the existing indexed read. |
| Taxonomy filters | Publication, withdrawal and metadata changes wake the taxonomy actor on each replica. It handles selection, locale and aliases using the previous complete snapshot during background computation. |

A reconnect resynchronizes the replica. Ten-minute UTC reconciliation covers a crash between a business commit and its notification. Readers retain the last successful value during a failure. Cold views return 503 until available. An empty Redis can be rebuilt from MongoDB. Deployments without Redis use the scheduled actor paths. [Coordinator](../api/src/stats.rs) · [Redis transport](../api/src/stats_redis.rs) · [Delivery and acceptance](https://github.com/the-omega-institute/lean4human/issues/633)

Each published problem awards at most one point. The portal verifies the protected main branch's first-parent history, the original PR author and the proof or disproof receipt for the current target. It records the first solution's receipt ID and merge commit on the problem. Problem details expose the author, pull request and merge commit from this record. The anonymous `GET /api/v1/leaderboard` groups these problems by numeric GitHub ID and classifies first solutions by the original statement’s form tags. Each public snapshot ranks all contributors separately for `formalizations` and `openResolutions`, taking the top 100 positive counts in each category. The page reads both rankings from that snapshot. The v1 response also includes its existing overall ranking in `entries`. Verified updates remain visible in personal contributions and the problem's proof history.

The source collections for first solutions are `proofProblems` and `proofRecords`. The API uses chrono-kameo-es v0.5.1 `MongoProjection` to write one `honorsAcceptedSolutions` row per problem. Leaderboard refreshes and author queries read the collection’s revision record before and after loading the rows. Both observations must identify the same completed revision. Votes, logins and lease renewals can proceed throughout the read.

A full rebuild reads the accepted solutions from the source and writes them at a new revision. This revision is the lower bound for readable rows. Acceptance, attribution corrections, withdrawal and ready metadata edits update individual problems. Readers fall back to the source when a write or rebuild is incomplete, or when the publication belongs to an earlier UTC ten-minute window. Background reconciliation recovers interrupted writes and missed notifications. Invalidated rows retain their revision so late writers cannot overwrite newer data. [Projection and recovery](../api/src/honors_projection.rs)

HTTP and WebSocket leaderboard readers share the published snapshot. Public contributor profiles and private account honors share a bounded per-process index keyed by numeric GitHub ID. Different authors can load concurrently. A hit requires a live entry at the current projection revision. The index evicts one author at a time and admits only authors with a public first solution. The public route loads literature details for the requested page. Account honors rechecks the GitHub binding after the proof and paper reads. The catalog overview retains its single-writer `catalogSnapshots` lease and counts flat rows in Rust. The HTTP listener and health check run independently of index creation and backfill.

### Which pages subscribe to WebSockets

| Page and data | Browser delivery | Visibility and consistency |
| --- | --- | --- |
| Contributor leaderboard | `/api/v1/leaderboard/live` sends the latest successful snapshot and subsequent publications. | The two public category rankings share one calculation and timestamp. |
| Home and story proposition ledger | `/api/v1/problems/overview/live` delivers complete totals published in MongoDB. | The lease holder publishes; each replica delivers confirmed results to its connected readers. |
| Home hot problems | `/api/v1/problems/hot/live` delivers the localized anonymous top 20 directly. Each connection coalesces changes within five seconds. | HTTP reads and vote receipts supply the current account’s vote state. Clients jitter reconnects and fallback reads. All four public streams share 4096 connections per replica, releasing each slot on disconnect. |
| Research watcher | A signed-in NyxID user exchanges a single-use ticket for a private `/api/v1/research/dispatch` connection. The old `/api/v1/research/live` path returns 401. | Each subscribed replica refreshes eligible candidates from MongoDB every five seconds. A connection actor routes offers only to its own session. Reconnect using the same identity and session. Stop on authentication failure. Only the private claim API issues a formal review ticket. |
| Subject and tag filters, catalog pages | Fetch over HTTP when a filter opens or the query changes. | Results depend on the locale, selection and cursor. The next query reads the refreshed data. |
| Paper rounds and execution, discussions, personal contributions and service grants | Fetch according to the user’s action and identity. | Workers update durable paper state. Detail and private discussions enforce the current reader’s permissions. |
| Repository provisioning and paper assignment actors | Workers expose outcomes through their business records. | Their messages carry internal leases, identity or work assignments. |

These snapshots support readers that can skip intermediate versions. Reconnection obtains the current result. A failed refresh preserves the last successful values and time, and the HTTP read path remains available if a stream fails. The number of readers does not change the producer’s refresh schedule. [Acceptance criteria](../spec/catalog.json) · [Project roadmap #453](https://github.com/the-omega-institute/lean4human/issues/453)


### Cursor pagination and indexes

The template uses summer 0.7.2 and summer-web 0.7.3 to wire the Axum API. The MongoDB Rust driver 3.10.2 runs the discussion queries and creates their indexes. For SQL applications using MySQL, PostgreSQL or SQLite, Summer's SeaORM plugin provides `PaginationExt::page`. It accepts a page number and size, counts the matching rows, then fetches that page with SQL `LIMIT` and `OFFSET`. The MongoDB feed serves the browser's “load more” action with the last visible thread ID as its continuation. [Template dependencies](../api/Cargo.lock) · [Summer WebPlugin](https://docs.rs/summer-web/0.7.3/summer_web/struct.WebPlugin.html) · [Summer SQL pagination](https://github.com/summer-rs/summer-rs/blob/018aeee8c9b483a0f4851f14e9761c876cb544cc/summer-sea-orm/src/pagination.rs#L254) · [SeaORM query](https://github.com/SeaQL/sea-orm/blob/2.0.0-rc.38/src/executor/paginator.rs#L45)

The public feed filters on `visibility: "public"`, sorts by the immutable, unique `_id` descending and reads up to 21 documents. For a page size of 20, the 21st document tells the API to return the 20th ID as `nextCursor`. The next request sends it as `before`, keeps the same space and filters, and adds `_id < ObjectId(before)`. A page with at most 20 matches returns a null cursor. When adapting this to a non-unique sort field, add a stable unique tie-breaker and carry both fields in the cursor, range condition and index. [Thread query](../api/src/discussions.rs) · [Page boundary](../api/src/pagination.rs) · [MongoDB range pagination](https://github.com/mongodb/docs/blob/8240438911cf7b2a75f7609fb9a9f21c0034b05d/source/reference/method/cursor.skip.txt#L113)

The `public_feed` index orders keys by `{visibility: 1, _id: -1}`. The personal and organization feeds use `owner_feed` on `{ownerType: 1, ownerId: 1, _id: -1}`. In both cases equality on the leading fields lets MongoDB seek to the cursor and read the next matching keys in order. [Index definitions](../api/src/store.rs) · [MongoDB compound index ordering](https://github.com/mongodb/docs/blob/8240438911cf7b2a75f7609fb9a9f21c0034b05d/source/tutorial/equality-sort-range-guideline.txt)

To measure a deep page, set `before` in mongosh to the cursor string returned by a preceding page late in a representative public feed. For the first-page measurement, omit the `_id` condition. Keep the data, filters, projection and limit the same for both runs.

```javascript
db.discussionThreads.find(
  { visibility: "public", _id: { $lt: ObjectId(before) } },
  { comments: 0, body: 0 }
).sort({ _id: -1 }).limit(21).explain("executionStats")
```

Check the winning plan to see which index the `IXSCAN` uses and whether a separate `SORT` appears. Expect `public_feed` for this query. The index can supply this order directly. For a full page with more results, compare `totalKeysExamined` and `totalDocsExamined` with the 21 documents returned by the query. Counts close to 21 at both depths show that the server reached the page without scanning through earlier pages. Additional filters may require more candidates. For lists that compute eligibility in an aggregation, measure the complete pipeline, including lookups and filters before the limit. [MongoDB execution statistics](https://github.com/mongodb/docs/blob/8240438911cf7b2a75f7609fb9a9f21c0034b05d/source/reference/explain-results.txt)

### Query projections and autoscaling

For a separate read model, a projection worker reads a snapshot and later events and writes a versioned query document. **MongoDB** supports indexed filtering, sorting and cursor pagination. **Elasticsearch** supports tokenized text, relevance ranking and search aggregations. Both accept retryable updates and preserve newer versions when workers finish out of order. Queue jobs by stream ID, retry failed jobs and reconcile missed streams. Use authoritative state for authorization and decisions that must see a just-committed write. [Projection implementations and examples](https://github.com/ChronoAIProject/chrono-kameo-es/tree/v0.5.1#构建查询投影)

Each API replica admits up to 32 concurrent HTTP handlers. When all slots are busy, only the two GET routes for research credentials and WebSocket upgrades may wait. They share 18 waiting slots and wait at most two seconds within the original request deadline. A full queue, a wait timeout or any other request at capacity returns 503. Health probes bypass the limit. Catalog text searches and problem details share a fixed 64-request window per monotonic second. Ordinary catalog pages use the concurrency limit. Voting and authentication have separate windows of the same size. Excess requests receive 429 and `Retry-After: 1`. The three fixed-size counters reset on restart. Ordinary GET and HEAD responses have a 20-second deadline. Writes, authentication, administrator exports and reads awaiting initial catalog evidence preparation have 300 seconds. Once the evidence is ready, catalog, detail, vote and proof history reads have the ordinary read deadline. A timeout returns 504. After a write times out, consult its original receipt. Upgraded WebSockets use their existing connection limit and heartbeat. Replica counters use the route matched by Axum. A visitor IP rule requires an edge gateway that can verify that address. [Ingress acceptance](https://github.com/the-omega-institute/lean4human/issues/854)

<a id="mongo-pool-budget"></a>

Each API process creates one MongoDB client shared by HTTP requests, leaderboard updates, source review, paper delivery and proof workers. For each MongoDB server, budget the number of connected API processes times the sum of the pool limit and up to two driver monitoring connections. Add offline repairs and other clients. With a pool of 8, reserve 30 connections for three processes or 40 if four processes remain connected during a rollout. Budget each node in the topology separately. Count any worker moved to its own process. Redis hits reduce query volume. The database must still serve cache misses. [MongoDB Rust driver connection pools](https://www.mongodb.com/docs/drivers/rust/current/connect/connection-options/connection-pools/)

The chrono-cd organization account exposes its CPU HPA capability in the `autoscaling` field of `GET /api/v1/account`. Production and staging both returned `false` during the audit for #855. Each had three API replicas requesting 100m CPU each with a 500m limit. Production telemetry did not expose the MongoDB instance connection limit. Increasing the pool requires an instance budget. Enabling CPU autoscaling also requires the capability on the deployment organization and verification against actual resource settings, CPU utilization, concurrency and P95 latency. The capacity issue records the sampling window and per-replica CPU distribution. [Capacity audit](https://github.com/the-omega-institute/lean4human/issues/855) · [Kubernetes Horizontal Pod Autoscaling](https://kubernetes.io/docs/concepts/workloads/autoscaling/horizontal-pod-autoscale/)

The shared Rust library owns the event and snapshot providers and both projection implementations. The template supplies its own commands and events. [Library and runnable Kameo order example](https://github.com/ChronoAIProject/chrono-kameo-es/tree/v0.5.1)
