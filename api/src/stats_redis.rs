//! Rebuildable public statistics. One Redis hash holds each published snapshot
//! and its pending work. A second, expiring key fences the active MongoDB reader.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use futures_util::StreamExt;
use redis::{
    aio::{ConnectionManager, ConnectionManagerConfig},
    Client, RedisError, RedisResult,
};
use serde::{Deserialize, Serialize};
use std::{io, time::Duration};
use uuid::Uuid;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(1);
const LEASE: Duration = Duration::from_secs(15);
const MAX_VOTE_IDS: usize = 64;

pub(crate) const RESEARCH_FAMILIES: [&str; 5] = ["gpt", "claude", "gemini", "deepseek", "other"];

#[derive(Clone, Copy)]
pub(crate) enum ResearchLease {
    Register,
    Renew,
    Release,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResearchPresence {
    pub(crate) online: u64,
    pub(crate) working: u64,
    pub(crate) waiting: u64,
    pub(crate) observed_at: String,
    pub(crate) families_observed_at: String,
    pub(crate) families: Vec<FamilyCount>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct FamilyCount {
    pub(crate) family: String,
    pub(crate) sessions: u64,
}

// One expiring owner key per session fences replaced sockets. Renew can rebuild
// missing state after a Redis reset. A short tombstone fences delayed renewals
// even after a replacement socket has already closed.
const RESEARCH_LEASE: &str = r#"
local session, owner, action, working, family = unpack(ARGV)
local current = redis.call('GET', KEYS[1])
if action ~= 'register' and current and current ~= owner then return 0 end
local ttl = 60000
if action == 'release' then
    if not current then return 0 end
    redis.call('SET', KEYS[1], 'closed', 'PX', ttl)
    for i = 2, #KEYS do redis.call('ZREM', KEYS[i], session) end
    return 1
end
local clock = redis.call('TIME')
local now = tonumber(clock[1]) * 1000 + math.floor(tonumber(clock[2]) / 1000)
local expires = now + ttl
redis.call('SET', KEYS[1], owner, 'PX', ttl)
-- Bound the sweep independently of churn. Reads always filter by deadline.
local stale = redis.call('ZRANGEBYSCORE', KEYS[2], '-inf', now, 'LIMIT', 0, 16)
for i = 2, #KEYS do
    if #stale > 0 then redis.call('ZREM', KEYS[i], unpack(stale)) end
    if i == 2 or (i == 3 and working == '1') or (i >= 4 and ARGV[i + 2] == family) then
        redis.call('ZADD', KEYS[i], expires, session)
        redis.call('PEXPIRE', KEYS[i], ttl)
    else
        redis.call('ZREM', KEYS[i], session)
    end
end
return 1
"#;

// Numbers of online and working sessions are current. Model families use the
// first sample in each UTC minute, suppressed and rounded before caching.
const RESEARCH_SAMPLE: &str = r#"
local clock = redis.call('TIME')
local now = tonumber(clock[1]) * 1000 + math.floor(tonumber(clock[2]) / 1000)
local function count(i)
    return redis.call('ZCOUNT', KEYS[i], '(' .. now, '+inf')
end
local snapshot = redis.call('GET', KEYS[1])
local families
if snapshot then
    families = cjson.decode(snapshot)
else
    families = {now}
    for i = 4, #KEYS do
        local rounded = math.floor(count(i) / 5) * 5
        if rounded > 0 then
            table.insert(families, ARGV[i - 3])
            table.insert(families, rounded)
        end
    end
    redis.call('SET', KEYS[1], cjson.encode(families), 'PX', 60000 - now % 60000)
end
local observed = table.remove(families, 1)
local online, working = count(2), count(3)
return {online, working, online - working, now, observed, families}
"#;

pub(crate) use crate::catalog_policy::FeedKind;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) enum Notice {
    #[serde(skip)]
    Connected,
    Receipts,
    Invalidated(FeedKind),
    Published(FeedKind),
}

impl Notice {
    // verus-boundary be66915a1dc1dbd34bb5974f43b23a9ae02c4ca600f9dd6cdc0dee61b5ffcd47 Encode the fixed Redis notification using its Serde wire representation.
    fn encode(self) -> RedisResult<String> {
        serde_json::to_string(&self).map_err(|_| invalid_reply())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SharedSnapshot {
    pub epoch: String,
    pub revision: u64,
    pub failed_revision: Option<u64>,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct Ticket {
    kind: FeedKind,
    owner: String,
    epoch: String,
    pub previous: Option<SharedSnapshot>,
    pub vote_ids: Option<Vec<String>>,
}

#[derive(Debug)]
pub(crate) enum Claim {
    Current(SharedSnapshot),
    Build(Ticket),
    Busy(Duration, bool),
}

#[derive(Clone)]
pub(crate) struct SiteRedis {
    client: Client,
    commands: ConnectionManager,
    channel: String,
    pub(crate) file_prefix: String,
}

// '*' invalidates the complete view. A bounded JSON array of distinct problem IDs
// allows the hot board to reread just the committed vote totals. The pending marker
// shares a hash with the snapshot so eviction cannot lose just the invalidation.
const INVALIDATE: &str = r#"
local pending = redis.call('HGET', KEYS[1], 'pending')
if pending == '*' then return end
local next_pending = '*'
if ARGV[1] ~= '' and string.len(ARGV[1]) <= tonumber(ARGV[3]) then
    local ids = pending and cjson.decode(pending) or {}
    for _, id in ipairs(ids) do
        if id == ARGV[1] then return end
    end
    if #ids < tonumber(ARGV[2]) then
        table.insert(ids, ARGV[1])
        next_pending = cjson.encode(ids)
    end
end
redis.call('HSET', KEYS[1], 'pending', next_pending)
if not pending then redis.call('PUBLISH', ARGV[4], ARGV[5]) end
"#;

// Elect exactly one recalibration initiator per feed per UTC window. Replica restarts and Redis reconnects use invalidate for immediate recovery.
const CALIBRATE: &str = r#"
local last = redis.call('HGET', KEYS[1], 'window')
if last and tonumber(last) >= tonumber(ARGV[1]) then return 0 end
redis.call('HSET', KEYS[1], 'window', ARGV[1])
if ARGV[2] == '1' then redis.call('HSET', KEYS[1], 'pending', '*') end
redis.call('PUBLISH', ARGV[3], ARGV[4])
return 1
"#;

// 'building' survives an expired lease. Taking over abandoned work always performs
// a full rebuild because the old owner's captured vote IDs are no longer pending.
type ClaimReply = (
    String,
    u64,
    String,
    u64,
    Option<Vec<u8>>,
    Vec<String>,
    Option<u64>,
);

const CLAIM: &str = r#"
local ttl = redis.call('PTTL', KEYS[2])
local failed = redis.call('HGET', KEYS[1], 'failedRevision')
if ttl >= 0 then return {'busy', math.max(ttl,1), '', 0, false, {}, failed or false} end
local values = redis.call('HMGET', KEYS[1], 'epoch', 'revision', 'body', 'pending', 'building')
local epoch, revision, body, pending, building = unpack(values)
if body and epoch and revision and not pending and not building then
    return {'current', 0, epoch, revision, body, {}, failed or false}
end
if not epoch then
    epoch = ARGV[1]
    redis.call('HSET', KEYS[1], 'epoch', epoch)
end
redis.call('SET', KEYS[2], ARGV[1], 'PX', ARGV[2])
redis.call('HSET', KEYS[1], 'building', ARGV[1])
redis.call('HDEL', KEYS[1], 'pending')
if body and revision and pending and pending ~= '*' and not building then
    return {'build', 0, epoch, revision, body, cjson.decode(pending), failed or false}
end
return {'build', 0, epoch, revision or 0, body or false, {}, failed or false}
"#;

// Only a live build can extend its own lease. Keep this independent of pending
// writes so a new batch arriving during a slow read cannot starve it.
const RENEW: &str = r#"
if redis.call('GET', KEYS[2]) ~= ARGV[1] or
   redis.call('HGET', KEYS[1], 'building') ~= ARGV[1] or
   redis.call('HGET', KEYS[1], 'epoch') ~= ARGV[2] then return 0 end
return redis.call('PEXPIRE', KEYS[2], ARGV[3])
"#;

// Keep any new 'pending' batch, including one that arrived while this owner
// awaited MongoDB. Redis serializes the lease check, replacement and notification.
const PUBLISH: &str = r#"
if redis.call('GET', KEYS[2]) ~= ARGV[1] or
   redis.call('HGET', KEYS[1], 'building') ~= ARGV[1] or
   redis.call('HGET', KEYS[1], 'epoch') ~= ARGV[2] then return 0 end
if ARGV[6] ~= '0' then
    local revision = redis.call('HGET', KEYS[1], 'revision') or '0'
    local old = redis.call('HGET', KEYS[1], 'failedRevision')
    redis.call('HSET', KEYS[1], 'failedRevision', revision)
    redis.call('PEXPIRE', KEYS[2], ARGV[6])
    if old ~= revision then redis.call('PUBLISH', ARGV[4], ARGV[5]) end
    return 1
end
redis.call('HINCRBY', KEYS[1], 'revision', 1)
redis.call('HSET', KEYS[1], 'body', ARGV[3])
redis.call('HDEL', KEYS[1], 'building', 'failedRevision')
redis.call('DEL', KEYS[2])
redis.call('PUBLISH', ARGV[4], ARGV[5])
return 1
"#;

// verus-boundary a457419fe3ce4bf32bbc5262bcb85601fcbc84addf209330d826472b7d4ba028 Opens the configured Redis TLS client and builds a bounded, lazy connection manager shared by the site's Redis consumers.
pub(crate) fn redis_connection(
    url: &str,
    ca_file: Option<&str>,
    timeout: Duration,
) -> RedisResult<(Client, ConnectionManager)> {
    let client = match ca_file {
        Some(path) => Client::build_with_tls(
            url,
            redis::TlsCertificates {
                client_tls: None,
                root_cert: Some(std::fs::read(path)?),
            },
        )?,
        None => Client::open(url)?,
    };
    if matches!(
        client.get_connection_info().addr(),
        redis::ConnectionAddr::TcpTls { insecure: true, .. }
    ) {
        return Err((
            redis::ErrorKind::InvalidClientConfig,
            "Redis TLS certificate verification is required",
        )
            .into());
    }
    let config = ConnectionManagerConfig::new()
        .set_connection_timeout(Some(timeout))
        .set_response_timeout(Some(timeout))
        .set_number_of_retries(0);
    let commands = ConnectionManager::new_lazy_with_config(client.clone(), config)?;
    Ok((client, commands))
}

impl SiteRedis {
    // verus-boundary 0475d9a3762c53a7f4e4241c2a1bc1a73c2552ab957e7be248f25751dbf6e819 Construct the namespaced Redis client and connection manager with bounded network deadlines.
    pub(crate) fn new(url: &str, database: &str, ca_file: Option<&str>) -> RedisResult<Self> {
        let (client, commands) = redis_connection(url, ca_file, COMMAND_TIMEOUT)?;
        let index = client.get_connection_info().redis_settings().db();
        // Redis logical databases share Pub/Sub. Include both databases in the
        // channel and use a cluster hash tag to keep a feed's two keys together.
        let name = URL_SAFE_NO_PAD.encode(database);
        let channel = format!("lean4human:stats:v1:{{{index}:{name}}}");
        Ok(Self {
            client,
            commands,
            channel,
            file_prefix: format!("lean4human:github:files:v1:{index}:{name}"),
        })
    }

    // verus-boundary f4b7d4a5d4b0a46f0b68cc3a5206bc05efa98db1f2f91a102507abd0bee611d6 Build the feed hash key from the encoded database namespace and fixed feed name.
    fn key(&self, kind: FeedKind) -> String {
        format!("{}:{kind:?}", self.channel)
    }

    // verus-boundary d66ccefe3e85a0a2a40d1fc34c033f1e41a5180a7bc3fa6716f24393379677c3 Encode a private dispatch key in the site's Redis database and cluster hash slot.
    pub(crate) fn dispatch_key(&self, kind: &str, id: &str) -> String {
        format!("{}:dispatch:v2:{kind}:{id}", self.channel)
    }

    // verus-boundary ce71bff8d54b13236f93f3274d3fd72ea9450221b4a974f85770e573b0840728 Samples the existing deployment-wide browser and submission activity key.
    pub(crate) async fn presence(&self, owner: Option<&str>) -> RedisResult<(u64, i64)> {
        self.recent_accounts("presence", owner).await
    }

    // verus-boundary b9ffaab4216adaa2c4eeed105175a14c4790a0b8dc479282cb7e5f9b48417ce6 Samples the independent review-agent activity key.
    pub(crate) async fn review_presence(&self, owner: Option<&str>) -> RedisResult<(u64, i64)> {
        self.recent_accounts("review-agents", owner).await
    }

    // verus-boundary ecd4caecd7c0fbadabf2952b286fdae76d7229cc158023886f1672a32b099586 Route all per-session and aggregate keys to this deployment's existing Redis hash tag.
    fn research_command(&self, script: &str, suffix: &str) -> redis::Cmd {
        let mut cmd = redis::cmd("EVAL");
        cmd.arg(script).arg(3 + RESEARCH_FAMILIES.len());
        for key in [suffix, "online", "working"]
            .into_iter()
            .chain(RESEARCH_FAMILIES)
        {
            cmd.arg(format!("{}:research:{key}", self.channel));
        }
        cmd
    }

    // verus-boundary b03d3df53ea4dcc52218fc773456876a868fdad3fc8cab6b52aa48e009f7cfbc Encode the socket operation and invoke the atomic Redis owner check and lease update.
    pub(crate) async fn research_lease(
        &self,
        session: Uuid,
        owner: Uuid,
        action: ResearchLease,
        working: bool,
        family: &str,
    ) -> RedisResult<bool> {
        let session = session.to_string();
        self.execute_as(
            "presence",
            self.research_command(RESEARCH_LEASE, &session)
                .arg(&session)
                .arg(owner.to_string())
                .arg(match action {
                    ResearchLease::Register => "register",
                    ResearchLease::Renew => "renew",
                    ResearchLease::Release => "release",
                })
                .arg(u8::from(working))
                .arg(family)
                .arg(&RESEARCH_FAMILIES[..]),
        )
        .await
    }

    // verus-boundary 3ba0027b5ef8ea9c44d16cf9fdf35db599643971571cd851d1a400d7d6b9fa25 Decode the two Redis-clock samples into public counts and RFC3339 observation times.
    pub(crate) async fn research_presence(&self) -> RedisResult<ResearchPresence> {
        type Sample = (u64, u64, u64, i64, i64, Vec<(String, u64)>);
        let (online, working, waiting, now, sampled, families): Sample = self
            .execute_as(
                "presence",
                self.research_command(RESEARCH_SAMPLE, "families")
                    .arg(&RESEARCH_FAMILIES[..]),
            )
            .await?;
        let timestamp = |ms| {
            bson::DateTime::from_millis(ms)
                .try_to_rfc3339_string()
                .map_err(|_| invalid_reply())
        };
        Ok(ResearchPresence {
            online,
            working,
            waiting,
            observed_at: timestamp(now)?,
            families_observed_at: timestamp(sampled)?,
            families: families
                .into_iter()
                .map(|(family, sessions)| FamilyCount { family, sessions })
                .collect(),
        })
    }

    #[cfg(test)]
    pub(crate) async fn clear_review_presence(&self) {
        self.execute_as::<()>(
            "presence",
            redis::cmd("DEL").arg(format!("{}:review-agents", self.channel)),
        )
        .await
        .unwrap();
    }

    // verus-boundary 08f30d773aa4a42efb7593f21a59e2f4792673ccaa7a14c30d0fb9a3f3991c47 Runs an atomic expiry and distinct-account observation on the deployment-scoped Redis clock.
    async fn recent_accounts(&self, scope: &str, owner: Option<&str>) -> RedisResult<(u64, i64)> {
        const SAMPLE: &str = r#"
local clock = redis.call('TIME')
local now = tonumber(clock[1]) * 1000 + math.floor(tonumber(clock[2]) / 1000)
local window = tonumber(ARGV[1]) * 1000
redis.call('ZREMRANGEBYSCORE', KEYS[1], '-inf', now - window)
if ARGV[2] then
    redis.call('ZADD', KEYS[1], now, ARGV[2])
    redis.call('PEXPIRE', KEYS[1], window)
end
return {redis.call('ZCARD', KEYS[1]), now}
"#;
        let mut cmd = redis::cmd("EVAL");
        cmd.arg(SAMPLE)
            .arg(1)
            .arg(format!("{}:{scope}", self.channel))
            .arg(crate::presence::WINDOW_SECONDS);
        if let Some(member) = owner {
            cmd.arg(member);
        }
        self.execute_as("presence", &mut cmd).await
    }

    // verus-boundary 4637f90da72b52714402d11473676fed2ebb9af561788a421b397ce49dff3709 Forwards general Redis calls with a fixed operation purpose.
    pub(crate) async fn execute<T: redis::FromRedisValue>(
        &self,
        cmd: &mut redis::Cmd,
    ) -> RedisResult<T> {
        self.execute_as("other", cmd).await
    }

    // verus-boundary b0c5a5b6b9019b96bdf7866a1025fe364dbc9153cf7e12cb94182652029b8933 Run a Redis driver command through the shared connection manager under an outer deadline.
    pub(crate) async fn execute_as<T: redis::FromRedisValue>(
        &self,
        purpose: &'static str,
        cmd: &mut redis::Cmd,
    ) -> RedisResult<T> {
        use summer::tracing::Instrument as _;
        let operation = crate::telemetry::redis_command(cmd);
        let started = std::time::Instant::now();
        let result =
            tokio::time::timeout(COMMAND_TIMEOUT, cmd.query_async(&mut self.commands.clone()))
                .instrument(crate::telemetry::redis_span(operation))
                .await
                .map_err(|_| redis::RedisError::from(io::Error::from(io::ErrorKind::TimedOut)))
                .and_then(|result| result);
        crate::telemetry::redis(operation, purpose, result.is_err(), started.elapsed());
        result
    }

    // verus-boundary 67c4113764763c9f7708fe52cb500e611daf8e359a80c015a203ff5d484d97b0 Signal receipt window changes over the deployment-scoped Redis channel.
    pub(crate) async fn receipts_changed(&self) -> RedisResult<()> {
        self.execute_as::<i64>(
            "coordination",
            redis::cmd("PUBLISH")
                .arg(&self.channel)
                .arg(Notice::Receipts.encode()?),
        )
        .await
        .map(drop)
    }

    // verus-boundary 4ae89f6a28db61af91d342537f5ec6c13ef2d57a7f2051907d930f9d57f31c9f Publish the catalog notification or mark the shared feed dirty according to shared_stats_payload.
    pub(crate) async fn invalidate(&self, kind: FeedKind) -> RedisResult<()> {
        if !crate::catalog_policy::shared_stats_payload(kind) {
            let notice = Notice::Invalidated(kind).encode()?;
            return self
                .execute_as(
                    "coordination",
                    redis::cmd("PUBLISH").arg(&self.channel).arg(notice),
                )
                .await;
        }
        self.invalidate_id(kind, "").await
    }

    // verus-boundary 790ea16afb21d5b09e9e01716b59192d1004d5cc5e85755183bb7914aa480ba0 Use Redis server-side comparison to elect one refresh initiator for this feed and UTC window.
    pub(crate) async fn calibrate(&self, kind: FeedKind, window: i64) -> RedisResult<bool> {
        self.execute_as(
            "coordination",
            redis::cmd("EVAL")
                .arg(CALIBRATE)
                .arg(1)
                .arg(self.key(kind))
                .arg(window)
                .arg(u8::from(crate::catalog_policy::shared_stats_payload(kind)))
                .arg(&self.channel)
                .arg(Notice::Invalidated(kind).encode()?),
        )
        .await
    }

    // verus-boundary 56545a415f2201b80f347c4269b4f2e5b17c5995f37f30ba3eba771ef7d6595e Pass the durable vote identifier to the Redis batch for the hot board.
    pub(crate) async fn invalidate_vote(&self, problem_id: &str) -> RedisResult<()> {
        self.invalidate_id(FeedKind::Hot, problem_id).await
    }

    // verus-boundary 377cd08f859149a425e27229da102d9db7c2a38acaff20b8febaaf04fb5cf5f1 Atomically merge bounded changed IDs in Redis and signal the first dirty transition.
    async fn invalidate_id(&self, kind: FeedKind, id: &str) -> RedisResult<()> {
        self.execute_as(
            "coordination",
            redis::cmd("EVAL")
                .arg(INVALIDATE)
                .arg(1)
                .arg(self.key(kind))
                .arg(id)
                .arg(MAX_VOTE_IDS)
                .arg(crate::problem_ids::MAX_ID_BYTES)
                .arg(&self.channel)
                .arg(Notice::Invalidated(kind).encode()?),
        )
        .await
    }

    // verus-boundary b16c2b6571fda5aa73289157f17854295ca4803b5198013ca8f5286978c12423 Claim the Redis lease and decode its complete snapshot, pending work, or remaining lease duration.
    pub(crate) async fn claim(&self, kind: FeedKind) -> RedisResult<Claim> {
        let key = self.key(kind);
        let owner = Uuid::new_v4().to_string();
        let (status, wait, epoch, revision, bytes, ids, failed_revision): ClaimReply = self
            .execute_as(
                "coordination",
                redis::cmd("EVAL")
                    .arg(CLAIM)
                    .arg(2)
                    .arg(&key)
                    .arg(format!("{key}:lease"))
                    .arg(&owner)
                    .arg(LEASE.as_millis() as u64),
            )
            .await?;
        let previous = bytes.map(|bytes| SharedSnapshot {
            epoch: epoch.clone(),
            revision,
            failed_revision,
            bytes,
        });
        match status.as_str() {
            "busy" => Ok(Claim::Busy(
                Duration::from_millis(wait),
                failed_revision.is_some(),
            )),
            "current" => previous.map(Claim::Current).ok_or_else(invalid_reply),
            "build" => Ok(Claim::Build(Ticket {
                kind,
                owner,
                epoch,
                previous,
                vote_ids: (!ids.is_empty()).then_some(ids),
            })),
            _ => Err(invalid_reply()),
        }
    }

    // verus-boundary be3b631885df5bc0ff3f3d0e15f22ce1a54110372455f593bf1da7c2efd36209 Atomically extend the Redis lease for its matching active owner and epoch.
    pub(crate) async fn renew(&self, ticket: &Ticket) -> RedisResult<bool> {
        let key = self.key(ticket.kind);
        self.execute_as(
            "coordination",
            redis::cmd("EVAL")
                .arg(RENEW)
                .arg(2)
                .arg(&key)
                .arg(format!("{key}:lease"))
                .arg(&ticket.owner)
                .arg(&ticket.epoch)
                .arg(LEASE.as_millis() as u64),
        )
        .await
    }

    // verus-boundary cfb6b5c089ac7342063084c4ebbd87301902fce863d14e49d5c4e9b5790e3d0f Maintain the current lease with a bounded Redis operation until the enclosing source read completes or ownership is lost.
    pub(crate) async fn until_lease_lost(&self, ticket: &Ticket) {
        loop {
            tokio::time::sleep(LEASE / 3).await;
            if !matches!(self.renew(ticket).await, Ok(true)) {
                return;
            }
        }
    }

    // verus-boundary 442af3992f7ea139863ee93ea2832d58169047b8f7a8bd630e1ea7f1cb633e63 Atomically compare the Redis token and epoch before replacing the result, releasing the lease and notifying subscribers.
    pub(crate) async fn publish(&self, ticket: &Ticket, bytes: &[u8]) -> RedisResult<bool> {
        self.finish(ticket, bytes, 0).await
    }

    // verus-boundary 8045d29212c6d1cbbdae17c48d43e150f81109e0d72cba7477ddb6aea0ddfd73 Record a failed MongoDB read for the current owner and retain the lease through the shared retry interval.
    pub(crate) async fn failed(&self, ticket: &Ticket) -> RedisResult<bool> {
        self.finish(ticket, &[], LEASE.as_millis() as u64).await
    }

    // verus-boundary a1c0d288598836b0699cad2026522cf51bafa566b6480a22854146f9b05161d7 Commit a success or failure through the same token and epoch comparison and Redis publication channel.
    async fn finish(&self, ticket: &Ticket, bytes: &[u8], cooldown_ms: u64) -> RedisResult<bool> {
        let key = self.key(ticket.kind);
        self.execute_as(
            "coordination",
            redis::cmd("EVAL")
                .arg(PUBLISH)
                .arg(2)
                .arg(&key)
                .arg(format!("{key}:lease"))
                .arg(&ticket.owner)
                .arg(&ticket.epoch)
                .arg(bytes)
                .arg(&self.channel)
                .arg(Notice::Published(ticket.kind).encode()?)
                .arg(cooldown_ms),
        )
        .await
    }

    // verus-boundary 7fa929c50db7f5c6264670fe8ec40bd9ea75dd7526ee48f5573a2a75a808bfa4 Read the Redis hash fields in one command and validate the snapshot wire shape.
    pub(crate) async fn latest(&self, kind: FeedKind) -> RedisResult<Option<SharedSnapshot>> {
        let (epoch, revision, body, failed_revision): (
            Option<String>,
            Option<u64>,
            Option<Vec<u8>>,
            Option<u64>,
        ) = self
            .execute_as(
                "statistics",
                redis::cmd("HMGET").arg(self.key(kind)).arg(&[
                    "epoch",
                    "revision",
                    "body",
                    "failedRevision",
                ]),
            )
            .await?;
        match (epoch, revision, body) {
            (Some(epoch), Some(revision), Some(bytes)) => Ok(Some(SharedSnapshot {
                epoch,
                revision,
                failed_revision,
                bytes,
            })),
            (_, None, None) => Ok(None),
            _ => Err(invalid_reply()),
        }
    }

    // verus-boundary b9c3a48cb76b47310f945ed4c5ade0b8422e7143995942ca4a46347018d70706 Subscribe to the Redis channel with bounded connection attempts and emit decoded frames and reconnection signals.
    pub(crate) async fn listen(&self, mut notify: impl FnMut(Notice)) {
        let mut backoff = Duration::from_millis(250);
        loop {
            let opening = async {
                let mut sub = self.client.get_async_pubsub().await?;
                sub.subscribe(&self.channel).await?;
                Ok::<_, RedisError>(sub)
            };
            if let Ok(Ok(mut sub)) = tokio::time::timeout(COMMAND_TIMEOUT, opening).await {
                backoff = Duration::from_millis(250);
                notify(Notice::Connected);
                let mut messages = sub.on_message();
                while let Some(message) = messages.next().await {
                    if let Ok(notice) = serde_json::from_slice(message.get_payload_bytes()) {
                        notify(notice);
                    }
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(5));
        }
    }
}

// verus-boundary 0ea3551bbf641ea2f819fcc7c8e8f12ac118ad6022967c1f1ddf3c804b77ef70 Construct the Redis driver error for an incomplete or unsupported wire response.
fn invalid_reply() -> RedisError {
    (
        redis::ErrorKind::UnexpectedReturnType,
        "incomplete shared statistics response",
    )
        .into()
}

#[cfg(test)]
impl SiteRedis {
    pub(crate) async fn fixture_bytes(&self, kind: FeedKind) -> usize {
        self.execute(redis::cmd("MEMORY").arg("USAGE").arg(self.key(kind)))
            .await
            .unwrap()
    }

    pub(crate) async fn clear_fixture(&self, kind: FeedKind) {
        let key = self.key(kind);
        self.execute::<()>(redis::cmd("DEL").arg(&key).arg(format!("{key}:lease")))
            .await
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use std::time::Instant;
    use tokio::sync::mpsc;

    fn replicas() -> (SiteRedis, SiteRedis) {
        let url = std::env::var("TEST_REDIS_URL").expect("isolated Redis");
        let name = Uuid::new_v4().to_string();
        let ca = std::env::var("TEST_REDIS_CA_FILE").ok();
        (
            SiteRedis::new(&url, &name, ca.as_deref()).unwrap(),
            SiteRedis::new(&url, &name, ca.as_deref()).unwrap(),
        )
    }

    async fn ticket(redis: &SiteRedis, kind: FeedKind) -> Ticket {
        let Claim::Build(ticket) = redis.claim(kind).await.unwrap() else {
            panic!("expected sole producer");
        };
        ticket
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn research_session_takeover_fences_old_heartbeats_and_disconnects() {
        use ResearchLease::*;
        let (a, b) = replicas();
        let session = Uuid::new_v4();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let old = |action| a.research_lease(session, first, action, false, "gpt");
        let new = |action, working| b.research_lease(session, second, action, working, "claude");
        assert!(old(Register).await.unwrap());
        assert!(new(Register, true).await.unwrap());
        assert!(!old(Renew).await.unwrap());
        assert!(!old(Release).await.unwrap());
        let sample = a.research_presence().await.unwrap();
        assert_eq!((sample.online, sample.working, sample.waiting), (1, 1, 0));
        assert!(sample.families.is_empty());
        assert!(new(Renew, false).await.unwrap());
        let sample = a.research_presence().await.unwrap();
        assert_eq!((sample.online, sample.working, sample.waiting), (1, 0, 1));
        assert!(new(Release, false).await.unwrap());
        assert!(!old(Renew).await.unwrap());
        assert_eq!(a.research_presence().await.unwrap().online, 0);
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn research_session_loss_and_expiry_do_not_require_a_background_sweep() {
        use ResearchLease::*;
        let (a, b) = replicas();
        let session = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let write = |action| a.research_lease(session, owner, action, true, "undisclosed");
        assert!(write(Register).await.unwrap());
        let prefix = format!("{}:research", a.channel);
        let key = format!("{prefix}:{session}");
        let ttl: i64 = a.execute(redis::cmd("PTTL").arg(&key)).await.unwrap();
        assert!((1..=60_000).contains(&ttl));
        for name in ["online", "working"] {
            a.execute::<()>(
                redis::cmd("ZADD")
                    .arg(format!("{prefix}:{name}"))
                    .arg(0)
                    .arg(session.to_string()),
            )
            .await
            .unwrap();
        }
        let sample = b.research_presence().await.unwrap();
        assert_eq!((sample.online, sample.working, sample.waiting), (0, 0, 0));
        a.execute::<()>(redis::cmd("DEL").arg(&key)).await.unwrap();
        assert!(write(Renew).await.unwrap());
        assert!(!b
            .research_lease(session, Uuid::new_v4(), Renew, false, "gpt")
            .await
            .unwrap());
        assert_eq!(b.research_presence().await.unwrap().working, 1);
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn research_session_public_families_are_opt_in_thresholded_and_rounded() {
        let (a, b) = replicas();
        for (family, count) in [("gpt", 9), ("claude", 4), ("other", 5), ("undisclosed", 10)] {
            for _ in 0..count {
                assert!(a
                    .research_lease(
                        Uuid::new_v4(),
                        Uuid::new_v4(),
                        ResearchLease::Register,
                        false,
                        family
                    )
                    .await
                    .unwrap());
            }
        }
        let sample = b.research_presence().await.unwrap();
        assert_eq!(sample.online, 28);
        assert_eq!(
            serde_json::to_value(sample.families).unwrap(),
            serde_json::json!([
                {"family": "gpt", "sessions": 5}, {"family": "other", "sessions": 5}
            ])
        );
        assert_eq!(sample.families_observed_at, sample.observed_at);
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn recent_presence_drops_expired_accounts_without_waiting_for_ttl_cleanup() {
        let (writer, reader) = replicas();
        let (_, measured_at) = writer.presence(Some("closed")).await.unwrap();
        let key = format!("{}:presence", writer.channel);
        let cutoff = measured_at - i64::from(crate::presence::WINDOW_SECONDS) * 1000;
        // A disconnected account is present physically at the exact cutoff.
        writer
            .execute::<()>(redis::cmd("ZADD").arg(&key).arg(cutoff).arg("closed"))
            .await
            .unwrap();
        assert_eq!(reader.presence(None).await.unwrap().0, 0);
        writer.presence(Some("returned")).await.unwrap();
        assert_eq!(reader.presence(None).await.unwrap().0, 1);
        let ttl: i64 = reader.execute(redis::cmd("PTTL").arg(&key)).await.unwrap();
        assert!((1..=90_000).contains(&ttl));

        assert_eq!(reader.review_presence(None).await.unwrap().0, 0);
        let (_, sampled) = writer.review_presence(Some("reader")).await.unwrap();
        assert_eq!(reader.review_presence(Some("reader")).await.unwrap().0, 1);
        assert_eq!(reader.presence(None).await.unwrap().0, 1);
        let review_key = format!("{}:review-agents", writer.channel);
        let ttl: i64 = reader
            .execute(redis::cmd("PTTL").arg(&review_key))
            .await
            .unwrap();
        assert!((1..=90_000).contains(&ttl));
        writer
            .execute::<()>(
                redis::cmd("ZADD")
                    .arg(&review_key)
                    .arg(sampled - 90_000)
                    .arg("reader"),
            )
            .await
            .unwrap();
        assert_eq!(reader.review_presence(None).await.unwrap().0, 0);
    }

    #[tokio::test]
    async fn redis_statistics_tls_rejects_insecure_url_and_missing_trust_file() {
        assert!(SiteRedis::new("rediss://localhost:6379/#insecure", "test", None).is_err());
        assert!(SiteRedis::new(
            "rediss://localhost:6379/",
            "test",
            Some("/nonexistent-mount/ca.pem")
        )
        .is_err());
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn redis_statistics_fences_publishers_and_preserves_later_work() {
        let (a, b) = replicas();
        let kind = FeedKind::Hot;
        assert!(a.latest(kind).await.unwrap().is_none());
        let first = ticket(&a, kind).await;
        assert!(first.previous.is_none());
        assert!(
            matches!(b.claim(kind).await.unwrap(), Claim::Busy(d, false) if !d.is_zero() && d <= LEASE)
        );
        assert!(b.latest(kind).await.unwrap().is_none());
        a.invalidate_vote("x").await.unwrap();
        b.invalidate_vote("x").await.unwrap();
        assert!(a.publish(&first, b"first").await.unwrap());
        let next = ticket(&b, kind).await;
        assert_eq!(next.vote_ids.as_deref(), Some(&["x".to_owned()][..]));
        let previous = next.previous.as_ref().unwrap();
        assert_eq!((previous.revision, &previous.bytes[..]), (1, &b"first"[..]));
        assert!(b.publish(&next, b"second").await.unwrap());
        assert!(!a.publish(&first, b"late").await.unwrap());
        assert!(
            matches!(a.claim(kind).await.unwrap(), Claim::Current(s) if s.bytes == b"second" && s.revision == 2 && s.epoch == first.epoch)
        );

        a.invalidate_vote("y").await.unwrap();
        let abandoned = ticket(&a, kind).await;
        let lease_key = format!("{}:lease", a.key(kind));
        // Expire just this test's lease. The new owner must rebuild the work
        // captured by the crashed worker, including its removed vote IDs.
        a.execute::<()>(redis::cmd("PEXPIRE").arg(&lease_key).arg(0))
            .await
            .unwrap();
        let successor = ticket(&b, kind).await;
        assert!(!a.failed(&abandoned).await.unwrap());
        assert!(!a.renew(&abandoned).await.unwrap());
        assert!(b.renew(&successor).await.unwrap());
        assert!(successor.vote_ids.is_none());
        assert!(!a.publish(&abandoned, b"expired").await.unwrap());
        assert!(b.publish(&successor, b"recovered").await.unwrap());

        a.invalidate(kind).await.unwrap();
        let lost = ticket(&a, kind).await;
        a.clear_fixture(kind).await;
        let fresh = ticket(&b, kind).await;
        assert_ne!(lost.epoch, fresh.epoch);
        assert!(!a.failed(&lost).await.unwrap());
        assert!(b.failed(&fresh).await.unwrap());
        assert!(matches!(a.claim(kind).await.unwrap(), Claim::Busy(_, true)));
        assert!(!a.publish(&lost, b"from-old-incarnation").await.unwrap());
        assert!(b.publish(&fresh, b"original-facts").await.unwrap());
        let current = a.latest(kind).await.unwrap().unwrap();
        assert_eq!(current.revision, 1);
        assert_eq!(current.failed_revision, None);
        assert!(!b.failed(&fresh).await.unwrap());
        a.clear_fixture(kind).await;
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn redis_statistics_slow_build_renews_only_its_lease() {
        let (a, b) = replicas();
        let kind = FeedKind::Honors;
        let long_read = ticket(&a, kind).await;
        b.invalidate(kind).await.unwrap();
        tokio::select! {
            () = a.until_lease_lost(&long_read) => panic!("live owner lost its lease"),
            () = tokio::time::sleep(LEASE + Duration::from_millis(200)) => (),
        }
        assert!(matches!(b.claim(kind).await.unwrap(), Claim::Busy(_, _)));
        assert!(a.publish(&long_read, b"complete").await.unwrap());
        let followup = ticket(&b, kind).await;
        assert_eq!(followup.previous.as_ref().unwrap().bytes, b"complete");
        assert!(!a.renew(&long_read).await.unwrap());
        assert!(b.publish(&followup, b"newer").await.unwrap());
        a.clear_fixture(kind).await;
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn redis_statistics_live_disconnect_and_namespace_isolation() {
        let (producer, subscriber) = replicas();
        let (other, _) = replicas();
        let kind = FeedKind::Ledger;
        let listen = |r: SiteRedis| {
            let (tx, rx) = mpsc::unbounded_channel();
            (
                tokio::spawn(async move {
                    r.listen(|notice| {
                        let _ = tx.send(notice);
                    })
                    .await
                }),
                rx,
            )
        };
        let (first, notices) = listen(subscriber.clone());
        let next = |mut rx: mpsc::UnboundedReceiver<_>| async move {
            let value = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                .await
                .unwrap()
                .unwrap();
            (value, rx)
        };
        let (connected, rx) = next(notices).await;
        assert_eq!(connected, Notice::Connected);
        other.invalidate(FeedKind::Honors).await.unwrap();
        producer.invalidate(kind).await.unwrap();
        let (invalidated, rx) = next(rx).await;
        assert_eq!(invalidated, Notice::Invalidated(kind));
        let source = ticket(&producer, kind).await;
        assert!(producer.publish(&source, b"ledger").await.unwrap());
        let (published, _) = next(rx).await;
        assert_eq!(published, Notice::Published(kind));
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());

        producer.invalidate(kind).await.unwrap();
        let missed = ticket(&producer, kind).await;
        assert!(producer.publish(&missed, b"new ledger").await.unwrap());
        let (second, rx) = listen(subscriber.clone());
        let (connected, rx) = next(rx).await;
        assert_eq!(connected, Notice::Connected);
        assert_eq!(
            subscriber.latest(kind).await.unwrap().unwrap().bytes,
            b"new ledger"
        );
        subscriber.invalidate(FeedKind::Taxonomy).await.unwrap();
        let (new_notice, _) = next(rx).await;
        assert_eq!(new_notice, Notice::Invalidated(FeedKind::Taxonomy));
        second.abort();
        assert!(second.await.unwrap_err().is_cancelled());
        producer.clear_fixture(kind).await;
        other.clear_fixture(FeedKind::Honors).await;
    }

    #[tokio::test]
    #[ignore = "requires loopback TEST_REDIS_URL"]
    async fn redis_statistics_subscriber_reconnects_after_socket_loss() {
        use tokio::{
            io::copy_bidirectional,
            net::{TcpListener, TcpStream},
            sync::oneshot,
        };
        let mut url = url::Url::parse(&std::env::var("TEST_REDIS_URL").unwrap()).unwrap();
        let host = url.host_str().unwrap().to_owned();
        let port = url.port().unwrap_or(6379);
        let ca = std::env::var("TEST_REDIS_CA_FILE").ok();
        let namespace = Uuid::new_v4().to_string();
        let sender = SiteRedis::new(url.as_str(), &namespace, ca.as_deref()).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let (cut, trigger) = oneshot::channel();
        url.set_port(Some(listener.local_addr().unwrap().port()))
            .unwrap();
        let reader = SiteRedis::new(url.as_str(), &namespace, ca.as_deref()).unwrap();
        // Only this test subscriber is behind the proxy. Drop its first TCP
        // stream and keep the same listener for the replacement subscription.
        let forward = tokio::spawn(async move {
            let (mut down, _) = listener.accept().await.unwrap();
            let mut up = TcpStream::connect((host.as_str(), port)).await.unwrap();
            tokio::select! {
                _ = trigger => (),
                result = copy_bidirectional(&mut down, &mut up) => panic!("premature disconnect: {result:?}"),
            }
            drop((up, down));
            let (mut down, _) = listener.accept().await.unwrap();
            let mut up = TcpStream::connect((host.as_str(), port)).await.unwrap();
            copy_bidirectional(&mut down, &mut up).await.unwrap();
        });
        let (tx, mut rx) = mpsc::unbounded_channel();
        let subscription = tokio::spawn(async move {
            reader
                .listen(|n| {
                    let _ = tx.send(n);
                })
                .await
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            assert_eq!(rx.recv().await, Some(Notice::Connected));
            cut.send(()).unwrap();
            assert_eq!(rx.recv().await, Some(Notice::Connected));
            sender.invalidate(FeedKind::Taxonomy).await.unwrap();
            assert_eq!(
                rx.recv().await,
                Some(Notice::Invalidated(FeedKind::Taxonomy))
            );
        })
        .await
        .unwrap();
        subscription.abort();
        assert!(subscription.await.unwrap_err().is_cancelled());
        tokio::time::timeout(Duration::from_secs(2), forward)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn redis_statistics_pending_ids_and_snapshot_storage_remain_bounded() {
        let (a, b) = replicas();
        let kind = FeedKind::Hot;
        let initiators = tokio::try_join!(a.calibrate(kind, 2), b.calibrate(kind, 2)).unwrap();
        assert_ne!(initiators.0, initiators.1);
        assert!(!a.calibrate(kind, 1).await.unwrap());
        let initial = ticket(&a, kind).await;
        assert!(a.publish(&initial, b"bounded").await.unwrap());
        for i in 0..MAX_VOTE_IDS {
            a.invalidate_vote(&format!("id{i}")).await.unwrap();
        }
        let sparse = ticket(&b, kind).await;
        assert_eq!(sparse.vote_ids.as_ref().unwrap().len(), MAX_VOTE_IDS);
        assert!(b.publish(&sparse, b"bounded").await.unwrap());

        let mut previous_memory = None;
        for count in [1_000_usize, 10_000] {
            let started = Instant::now();
            let mut samples = stream::iter(0..count)
                .map(|i| {
                    let redis = &a;
                    async move {
                        let id = format!("id{i}");
                        let start = Instant::now();
                        redis.invalidate_vote(&id).await.unwrap();
                        start.elapsed().as_micros()
                    }
                })
                .buffer_unordered(32)
                .collect::<Vec<_>>()
                .await;
            let elapsed = started.elapsed();
            samples.sort_unstable();
            let bytes = a
                .execute::<usize>(redis::cmd("MEMORY").arg("USAGE").arg(a.key(kind)))
                .await
                .unwrap();
            let keys = a
                .execute::<usize>(
                    redis::cmd("EXISTS")
                        .arg(a.key(kind))
                        .arg(format!("{}:lease", a.key(kind))),
                )
                .await
                .unwrap();
            println!("redis votes={count} concurrency=32 elapsed_ms={} ops_per_second={:.1} p50_us={} p95_us={} p99_us={} retained_keys={keys} retained_bytes={bytes}",
                elapsed.as_millis(), count as f64 / elapsed.as_secs_f64(), samples[count/2-1], samples[count*95/100-1], samples[count*99/100-1]);
            assert_eq!(keys, 1);
            if let Some(before) = previous_memory {
                assert_eq!(bytes, before);
            }
            previous_memory = Some(bytes);
            let full = ticket(&b, kind).await;
            assert!(full.vote_ids.is_none());
            assert!(b.publish(&full, b"bounded").await.unwrap());
        }
        a.clear_fixture(kind).await;
    }
}
