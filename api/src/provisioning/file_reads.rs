//! The installation mailbox coalesces pinned GETs and briefly retains successful
//! small files. The caller holding a ticket uses its own installation token.
use super::github::{Failure, FailureCode};
use crate::{
    file_routing::{FileOwner, FileRoutes},
    repository_policy::{body_fits, reusable_pinned_file},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use kameo::prelude::*;
use ring::digest::{self, SHA256};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    time::Duration,
};
use tokio::{
    task::{AbortHandle, JoinSet},
    time::Instant,
};
use uuid::Uuid;

const MAX_FILES: usize = 128;
const MAX_WAITERS: usize = 16;
// Covers the provider's eight-second GET and allows its caller to report the result.
const TICKET_LIFETIME: Duration = Duration::from_secs(20);
const COMPLETED_LIFETIME: Duration = Duration::from_secs(300);
const MAX_COMPLETED_FILES: usize = 2_048;
const MAX_COMPLETED_BYTES: usize = 16 * 1024 * 1024;
const MAX_COMPLETED_FILE: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) enum ReadScope {
    Generate,
    Evidence(u64),
    Target(u64),
    Proof(u64),
}

impl ReadScope {
    // verus-boundary 8a1d9f2f1f5d269afc274ec1242267208f224890e32c8eadf91e23ba7738907b Converts scoped installation token variants to the repository identity consumed by file_read_scope.
    pub(super) fn covers(self, repository: u64) -> bool {
        crate::publication_policy::file_read_scope(
            repository,
            match self {
                Self::Generate => None,
                Self::Evidence(id) | Self::Target(id) | Self::Proof(id) => Some(id),
            },
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) struct FileKey {
    pub app: String,
    pub installation: String,
    pub scope: ReadScope,
    pub repository: u64,
    pub revision: String,
    pub path: String,
}

impl FileKey {
    // verus-boundary 4cb76672dc3c03766456150ce22d739ce385e2b522ea314e42b5acb03608ca14 Emits the failing read stage and the immutable GitHub file coordinates through tracing.
    fn record_read_failure(&self, stage: &str) {
        summer::tracing::warn!(
            event = "github_pinned_file_read_failed",
            stage,
            scope = ?self.scope,
            installation_id = %self.installation,
            repository_id = self.repository,
            revision = %self.revision,
            path = %self.path,
            request_id = crate::logging::http_request_id().try_get().ok().map(summer::tracing::field::display),
        );
    }
}

const REDIS_LIFETIME_SECONDS: u64 = 3600;
const CHECKSUM_BYTES: usize = 32;

pub(super) struct RedisFile<'a> {
    redis: &'a crate::stats_redis::SiteRedis,
    key: String,
}

impl<'a> RedisFile<'a> {
    // verus-boundary 8fd2ee0a291cae2835f111c96494666769db09826b02719b0b45f96017588685 Serialize the complete scoped key and hash its versioned, deployment-local Redis identity.
    pub(super) fn new(redis: &'a crate::stats_redis::SiteRedis, file: &impl Serialize) -> Self {
        let serialized = serde_json::to_vec(file).expect("serializable scoped GitHub file key");
        let id = URL_SAFE_NO_PAD.encode(digest::digest(&SHA256, &serialized));
        Self {
            redis,
            key: format!("{}:{id}", redis.file_prefix),
        }
    }

    // verus-boundary 06c4ea7991696aa79a5cf4d2b566bb0c0124fd2e1f3523e9a275db03637a99bf Bind the stored bytes to their complete scoped key with a SHA-256 checksum.
    fn checksum(&self, bytes: &[u8]) -> digest::Digest {
        let mut hash = digest::Context::new(&SHA256);
        hash.update(self.key.as_bytes());
        hash.update(bytes);
        hash.finish()
    }

    // verus-boundary c729ab7a67bd150da889b75605ff2e05405a721bdc148c0cc522726258e5930a Read at most one byte past the envelope bound without modifying its Redis expiry and verify the key-bound digest.
    pub(super) async fn load(&self) -> redis::RedisResult<Option<Vec<u8>>> {
        let bytes: Vec<u8> = self
            .redis
            .execute_as(
                "cache",
                redis::cmd("GETRANGE")
                    .arg(&self.key)
                    .arg(0)
                    .arg(MAX_COMPLETED_FILE + CHECKSUM_BYTES),
            )
            .await?;
        let Some((checksum, body)) = bytes.split_at_checked(CHECKSUM_BYTES) else {
            return Ok(None);
        };
        Ok(crate::repository_policy::cached_file_valid(
            body.len(),
            MAX_COMPLETED_FILE,
            self.checksum(body).as_ref() == checksum,
        )
        .then(|| body.to_vec()))
    }

    // verus-boundary 7a7b8297ce3811b641a4ea76ff6cf7e5bc6e9609aedbfd88ed1b97f259d18d05 Store only bounded validated bytes with a fixed Redis TTL and a conditional first writer.
    pub(super) async fn fill(&self, body: &[u8]) {
        self.store(body, false).await;
    }

    // verus-boundary c8f056d95df6e3f8e5dfa227b7ef86ec3860a34a958734373e5fee1cfc64fa2b Write checked bytes with an expiry, replacing only mutable branch validators.
    pub(super) async fn store(&self, body: &[u8], replace: bool) {
        if body_fits(0, body.len(), MAX_COMPLETED_FILE) {
            let checksum = self.checksum(body);
            let value = [checksum.as_ref(), body].concat();
            let mut command = redis::cmd("SET");
            command.arg(&self.key).arg(value);
            if !replace {
                command.arg("NX");
            }
            let _: redis::RedisResult<Option<String>> = self
                .redis
                .execute_as("cache", command.arg("EX").arg(REDIS_LIFETIME_SECONDS))
                .await;
        }
    }
}

impl FileRoutes {
    // verus-boundary ec84e2077696dfe9af1cd2245dc7ae970f85f91abb2da7b22e5c177db78c8bb8 Routes the installation-only pinned reader without any named target capability.
    pub(super) async fn read<F: Future<Output = Contents>>(
        &self,
        key: FileKey,
        fetch: F,
    ) -> Contents {
        self.read_target(key, None, fetch).await
    }

    // verus-boundary 5e8009b402f1fbc2f1f36f3f0306de9bdc9afbf1e603fe6ac3087f132a3bb23a Reads scoped Redis once, then directs a delegated miss to its caller without sharing a mailbox or cache fill.
    pub(super) async fn read_target<F: Future<Output = Contents>>(
        &self,
        key: FileKey,
        target: Option<super::github::delegate::PublicFile>,
        fetch: F,
    ) -> Contents {
        let mut cache = self.cache.as_ref().map(|redis| RedisFile::new(redis, &key));
        if let Some(entry) = &cache {
            let lookup = entry.load().await;
            crate::telemetry::cache_lookup(
                "pinned_file",
                match &lookup {
                    Ok(Some(_)) => "hit",
                    Ok(None) => "miss",
                    Err(_) => "error",
                },
            );
            match lookup {
                Ok(Some(bytes)) => {
                    summer::tracing::info!(event="github_pinned_file_read", source="redis", scope=?key.scope, repository_id=key.repository);
                    return Ok(bytes);
                }
                Err(_) => cache = None,
                Ok(None) => {}
            }
        } else {
            crate::telemetry::cache_lookup("pinned_file", "bypass");
        }
        if let Some(target) = target {
            let (isolated, fetch) = target.route(fetch).await;
            if isolated {
                return fetch.await;
            }
            return Box::pin(self.installation_miss(key, cache, fetch)).await;
        }
        Box::pin(self.installation_miss(key, cache, fetch)).await
    }

    // verus-boundary b0c4031bff248132ecae4ab29c0c0a2102961810685067ef7f74fdf8e7d1e3f9 Exchanges installation-only bytes through the placement mailbox and fills Redis only for a successful origin fetch.
    async fn installation_miss(
        &self,
        key: FileKey,
        cache: Option<RedisFile<'_>>,
        fetch: impl Future<Output = Contents>,
    ) -> Contents {
        let mut fetched = false;
        let result = {
            let origin = async {
                fetched = true;
                summer::tracing::info!(event="github_pinned_file_read", source="origin", scope=?key.scope, repository_id=key.repository);
                fetch.await
            };
            match self.owner().await {
                Ok(owner) => read(owner, key.clone(), origin).await,
                Err(stage) => {
                    key.record_read_failure(stage);
                    if matches!(key.scope, ReadScope::Proof(_)) {
                        origin.await
                    } else {
                        Err(FailureCode::TargetReadUnavailable.into())
                    }
                }
            }
        };
        if let (true, Some(entry), Ok(bytes)) = (fetched, cache, &result) {
            entry.fill(bytes).await;
        }
        result
    }
}

type Contents = Result<Vec<u8>, Failure>;

#[derive(Serialize, Deserialize)]
struct Begin(FileKey);

#[derive(Debug, Serialize, Deserialize)]
enum ReadReply {
    Fetch(Uuid),
    Finished(Contents),
}

type Reply = Result<ReadReply, ()>;

#[derive(Serialize, Deserialize)]
struct Complete {
    key: FileKey,
    ticket: Uuid,
    result: Contents,
}

#[derive(Serialize, Deserialize)]
struct OfferFile(FileKey, Uuid);

struct Expire(FileKey, Uuid);

struct Pending {
    ticket: Uuid,
    waiters: Vec<ReplySender<Reply>>,
    expiry: AbortHandle,
}

struct CompletedFile {
    key: FileKey,
    bytes: Vec<u8>,
    expires: Instant,
}

#[derive(Default)]
struct CompletedFiles {
    entries: VecDeque<CompletedFile>,
    bytes: usize,
}

impl CompletedFiles {
    // verus-boundary b1f6641d5424f92d31de195933bb2d2e60167e2bc4505f5248d336e87a6e97ae Removes a VecDeque entry and balances the actor's byte accounting.
    fn evict_oldest(&mut self) {
        if let Some(file) = self.entries.pop_front() {
            self.bytes -= file.bytes.len();
        }
    }

    // verus-boundary 3835c2f8522d7c97301c61e69a02655e9d36e78f6e51d50705c209f62b2bc710 Removes expired entries in insertion order using the actor's monotonic clock.
    fn expire(&mut self, now: Instant) {
        while self.entries.front().is_some_and(|file| file.expires <= now) {
            self.evict_oldest();
        }
    }

    // verus-boundary c8fbaa13da608dc941bb252dfad1f57b9a3357a5d8730cdb40f829fa13258f24 Applies reusable_pinned_file to the existing key and monotonic clock, then clones the Vec bytes.
    fn read(&mut self, key: &FileKey, now: Instant) -> Option<Vec<u8>> {
        self.expire(now);
        self.entries
            .iter()
            .find(|file| reusable_pinned_file(&file.key == key, now < file.expires))
            .map(|file| file.bytes.clone())
    }

    // verus-boundary d839718a7bf507ab66520c1bd6504ebbb15b26ad6189b2e85555586d6b366ca9 Applies body_fits to single-file, total-size and entry limits while updating the actor-owned VecDeque.
    fn store(&mut self, key: &FileKey, bytes: &[u8], now: Instant) {
        if !body_fits(0, bytes.len(), MAX_COMPLETED_FILE) {
            return;
        }
        self.expire(now);
        while !body_fits(self.entries.len(), 1, MAX_COMPLETED_FILES)
            || !body_fits(self.bytes, bytes.len(), MAX_COMPLETED_BYTES)
        {
            self.evict_oldest();
        }
        self.entries.push_back(CompletedFile {
            key: key.clone(),
            bytes: bytes.to_vec(),
            expires: now + COMPLETED_LIFETIME,
        });
        self.bytes += bytes.len();
    }
}

#[derive(RemoteActor, Default)]
pub(crate) struct FileActor {
    pending: HashMap<FileKey, Pending>,
    timers: JoinSet<()>,
    completed: CompletedFiles,
}

impl Actor for FileActor {
    type Args = ();
    type Error = std::convert::Infallible;

    // verus-boundary 14fb13f7a50bac4db34aec15005c51ed8a4f001188b2c9c395c04080b2f92ac3 Constructs the empty Kameo pending-read table and Tokio timer set.
    async fn on_start(_: (), _: ActorRef<Self>) -> Result<Self, Self::Error> {
        Ok(Self::default())
    }

    // verus-boundary b9b9094c63b461bebb2963626bdbec30087c75d3d5b5bc866f459b3dc16d7da1 Cancels Tokio timers and sends failure replies to outstanding Kameo callers.
    async fn on_stop(
        &mut self,
        _: WeakActorRef<Self>,
        _: ActorStopReason,
    ) -> Result<(), Self::Error> {
        self.timers.shutdown().await;
        for (_, pending) in self.pending.drain() {
            for reply in pending.waiters {
                reply.send(Err(()));
            }
        }
        Ok(())
    }
}

#[remote_message]
impl Message<Begin> for FileActor {
    type Reply = DelegatedReply<Reply>;

    // verus-boundary a25ef9d3480671b5dd3a25be153d673bf9cdad19830835bd2bd718cad233c135 Replies with a validated cached file or creates a bounded actor ticket and Tokio timer.
    async fn handle(
        &mut self,
        Begin(key): Begin,
        ctx: &mut Context<Self, Self::Reply>,
    ) -> Self::Reply {
        let (delegated, reply) = ctx.reply_sender();
        let Some(reply) = reply else { return delegated };
        while self.timers.try_join_next().is_some() {}
        if let Some(bytes) = self.completed.read(&key, Instant::now()) {
            reply.send(Ok(ReadReply::Finished(Ok(bytes))));
        } else if let Some(active) = self.pending.get_mut(&key) {
            if active.waiters.len() < MAX_WAITERS {
                active.waiters.push(reply);
                summer::tracing::debug!(event = "github_pinned_file_joined");
            } else {
                reply.send(Err(()));
            }
        } else if self.pending.len() >= MAX_FILES {
            reply.send(Err(()));
        } else {
            let ticket = Uuid::new_v4();
            let expire = Expire(key.clone(), ticket);
            let weak = ctx.actor_ref().downgrade();
            let expiry = self.timers.spawn(async move {
                tokio::time::sleep(TICKET_LIFETIME).await;
                if let Some(actor) = weak.upgrade() {
                    let _ = actor.tell(expire).await;
                }
            });
            self.pending.insert(
                key,
                Pending {
                    ticket,
                    waiters: Vec::new(),
                    expiry,
                },
            );
            reply.send(Ok(ReadReply::Fetch(ticket)));
        }
        delegated
    }
}

impl FileActor {
    // verus-boundary 8036a234286d9dcd6a8daa7a19013e6f2b6e08af58a6d1fd67daff369699156c Removes the matching UUID ticket, cancels its timer, stores successful bytes and replies to waiting callers.
    fn finish(&mut self, key: &FileKey, ticket: Uuid, result: Option<Contents>) {
        let Some(active) = self.pending.get(key) else {
            return;
        };
        if active.ticket != ticket {
            return;
        }
        let active = self.pending.remove(key).expect("matched pending ticket");
        active.expiry.abort();
        if let Some(Ok(bytes)) = &result {
            self.completed.store(key, bytes, Instant::now());
        }
        for reply in active.waiters {
            reply.send(
                result
                    .as_ref()
                    .map(|value| ReadReply::Finished(value.clone()))
                    .ok_or(()),
            );
        }
    }
}

// Close an uncontended large-file ticket before the reader sends its bytes
// across the network. Small successes are sent for retention.
#[remote_message]
impl Message<OfferFile> for FileActor {
    type Reply = bool;

    // verus-boundary 4067cff539cd62cd369a29ee15666fa5e7b0f550a7be3a636ff68f91a6f25df6 Uses share_file_read to decide whether the owner needs the fetched bytes for waiting callers.
    async fn handle(
        &mut self,
        OfferFile(key, ticket): OfferFile,
        _: &mut Context<Self, bool>,
    ) -> bool {
        if self.pending.get(&key).is_some_and(|active| {
            crate::repository_policy::share_file_read(active.ticket == ticket, active.waiters.len())
        }) {
            return true;
        }
        self.finish(&key, ticket, None);
        false
    }
}

#[remote_message]
impl Message<Complete> for FileActor {
    type Reply = ();

    // verus-boundary 0ef241726781698b709a9fa006482db9ee4e90ffcc5f18c7ee72949683a8e222 Forwards a Kameo completion and its ticket to the pending-read owner.
    async fn handle(&mut self, message: Complete, _: &mut Context<Self, ()>) {
        self.finish(&message.key, message.ticket, Some(message.result));
    }
}

impl Message<Expire> for FileActor {
    type Reply = ();

    // verus-boundary f7446e1f625490fa978adbeda9b2d380f1e293ea3bbae354d2c798f3501bd2c8 Delivers a Tokio expiry message to the matching actor ticket.
    async fn handle(&mut self, Expire(key, ticket): Expire, _: &mut Context<Self, ()>) {
        self.finish(&key, ticket, None);
    }
}

// verus-boundary 85fc94b79b8eba440bf98d85188cdf5aebf2dabe2f2505d7fcadc803db168b6a Races an HTTP fetch against a Tokio deadline and retains the observed provider retry time.
async fn fetch_before(
    key: &FileKey,
    deadline: Instant,
    fetch: impl Future<Output = Contents>,
) -> Contents {
    let expired = || {
        key.record_read_failure("read_ticket_expired");
        let mut failure = Failure::from(FailureCode::TargetReadUnavailable);
        failure.retry_at = super::publisher_retry_at();
        failure
    };
    if Instant::now() >= deadline {
        return Err(expired());
    }
    tokio::select! {
        biased;
        _ = tokio::time::sleep_until(deadline) => Err(expired()),
        result = fetch => result,
    }
}

// verus-boundary 7bdd8ccf527771ab94716cb07acd581032724cb1a6cbfd2c4e57d9b2174bd5f0 Exchanges Begin, OfferFile and Complete messages with a local or remote Kameo actor around the pinned fetch.
pub(super) async fn read<F: Future<Output = Contents>>(
    owner: FileOwner,
    key: FileKey,
    fetch: F,
) -> Contents {
    // The owner's lifetime starts when it handles Begin. Starting this clock
    // before sending Begin makes the caller's deadline conservative across hosts.
    let deadline = Instant::now() + TICKET_LIFETIME;
    let begin = Begin(key.clone());
    let reply = match &owner {
        FileOwner::Local(actor) => actor
            .ask(begin)
            .await
            .map_err(|error| !matches!(error, kameo::error::SendError::HandlerError(_))),
        FileOwner::Remote(actor) => actor
            .ask(&begin)
            .await
            .map_err(|error| !matches!(error, kameo::error::RemoteSendError::HandlerError(_))),
    };
    let reply = match reply {
        Ok(reply) => reply,
        Err(transport) => {
            key.record_read_failure(if transport {
                "begin_transport"
            } else {
                "begin_handler"
            });
            if transport && matches!(key.scope, ReadScope::Proof(_)) {
                return fetch_before(&key, deadline, fetch).await;
            }
            return Err(FailureCode::TargetReadUnavailable.into());
        }
    };
    match reply {
        ReadReply::Finished(result) => {
            if let Some(deadline) = result.as_ref().err().and_then(|e| e.retry_at) {
                super::note_publisher_rate_limit(deadline);
            }
            result
        }
        ReadReply::Fetch(ticket) => {
            let result = fetch_before(&key, deadline, fetch).await;
            // A lost completion acknowledgement cannot invalidate our verified GET.
            // The waiters either received these bytes or expire with the old ticket.
            if let (Ok(bytes), FileOwner::Remote(actor)) = (&result, &owner) {
                if bytes.len() > MAX_COMPLETED_FILE
                    && !matches!(actor.ask(&OfferFile(key.clone(), ticket)).await, Ok(true))
                {
                    return result;
                }
            }
            let done = Complete {
                key,
                ticket,
                result: result.clone(),
            };
            match &owner {
                FileOwner::Local(actor) => {
                    let _ = actor.ask(done).await;
                }
                FileOwner::Remote(actor) => {
                    let _ = actor.ask(&done).await;
                }
            }
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_key(path: String) -> FileKey {
        FileKey {
            app: "app".into(),
            installation: "install".into(),
            scope: ReadScope::Target(7),
            repository: 7,
            revision: "a".repeat(40),
            path,
        }
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL and TEST_MONGODB_URI"]
    async fn scoped_files_recover_from_redis_and_keep_the_first_expiry() {
        use crate::{actor_network::ActorNetwork, stats_redis::SiteRedis};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let db_name = format!("test_scoped_files_{}", mongodb::bson::oid::ObjectId::new());
        let db = mongodb::Client::with_uri_str(std::env::var("TEST_MONGODB_URI").unwrap())
            .await
            .unwrap()
            .database(&db_name);
        let redis_url = std::env::var("TEST_REDIS_URL").unwrap();
        let ca = std::env::var("TEST_REDIS_CA_FILE").ok();
        let redis = SiteRedis::new(&redis_url, &db_name, ca.as_deref()).unwrap();
        let routes = |redis| {
            FileRoutes::new(
                "app",
                "install",
                db.collection("owners"),
                ActorNetwork::new(db.collection("swarm")),
                Some(redis),
            )
        };
        let first = routes(redis.clone());
        let next = routes(SiteRedis::new(&redis_url, &db_name, ca.as_deref()).unwrap());
        let key = file_key("Target.lean".into());
        let stored = RedisFile::new(&redis, &key);
        let calls = AtomicUsize::new(0);
        let origin = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(b"verified".to_vec())
        };
        assert_eq!(
            first.read(key.clone(), origin()).await.unwrap(),
            b"verified"
        );
        first.shutdown().await.unwrap();
        let ttl: i64 = redis
            .execute(redis::cmd("PTTL").arg(&stored.key))
            .await
            .unwrap();
        assert!((1..=3_600_000).contains(&ttl));
        let _: bool = redis
            .execute(redis::cmd("PEXPIRE").arg(&stored.key).arg(30_000))
            .await
            .unwrap();
        let expiry = || async {
            redis
                .execute::<i64>(redis::cmd("PEXPIRETIME").arg(&stored.key))
                .await
                .unwrap()
        };
        let before = expiry().await;
        assert_eq!(next.read(key.clone(), origin()).await.unwrap(), b"verified");
        stored.fill(b"later competing result").await;
        assert_eq!(before, expiry().await);
        assert_eq!(stored.load().await.unwrap().unwrap(), b"verified");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        for other in [
            FileKey {
                scope: ReadScope::Proof(7),
                ..key.clone()
            },
            FileKey {
                revision: "b".repeat(40),
                ..key.clone()
            },
            FileKey {
                installation: "other".into(),
                ..key.clone()
            },
            FileKey {
                repository: 8,
                ..key.clone()
            },
            FileKey {
                app: "other".into(),
                ..key.clone()
            },
            file_key("other".into()),
        ] {
            assert!(RedisFile::new(&redis, &other)
                .load()
                .await
                .unwrap()
                .is_none());
        }
        // Expiring the Redis entry forces the previously warm second replica to refetch.
        let _: bool = redis
            .execute(redis::cmd("PEXPIRE").arg(&stored.key).arg(0))
            .await
            .unwrap();
        assert_eq!(next.read(key.clone(), origin()).await.unwrap(), b"verified");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(stored.load().await.unwrap().unwrap(), b"verified");

        let large = vec![7u8; MAX_COMPLETED_FILE + 1];
        let large_key = file_key("large".into());
        assert_eq!(
            next.read(large_key.clone(), async { Ok(large.clone()) })
                .await
                .unwrap(),
            large
        );
        assert!(RedisFile::new(&redis, &large_key)
            .load()
            .await
            .unwrap()
            .is_none());
        let error_key = file_key("failed".into());
        assert!(next
            .read(error_key.clone(), async {
                Err(FailureCode::TargetReadUnavailable.into())
            })
            .await
            .is_err());
        assert!(RedisFile::new(&redis, &error_key)
            .load()
            .await
            .unwrap()
            .is_none());
        // Malformed or copied payloads must never supply bytes for another key.
        let copied: Vec<u8> = redis
            .execute(redis::cmd("GET").arg(&stored.key))
            .await
            .unwrap();
        let other = RedisFile::new(&redis, &file_key("alien".into()));
        for invalid in [copied, vec![1u8; MAX_COMPLETED_FILE + CHECKSUM_BYTES + 1]] {
            redis
                .execute::<()>(
                    redis::cmd("SET")
                        .arg(&other.key)
                        .arg(invalid)
                        .arg("EX")
                        .arg(30),
                )
                .await
                .unwrap();
            assert!(other.load().await.unwrap().is_none());
        }
        // A Redis wrong-type response follows the same optional transport-error fallback.
        redis
            .execute::<()>(redis::cmd("DEL").arg(&stored.key))
            .await
            .unwrap();
        redis
            .execute::<usize>(redis::cmd("LPUSH").arg(&stored.key).arg("wrong type"))
            .await
            .unwrap();
        redis
            .execute::<bool>(redis::cmd("EXPIRE").arg(&stored.key).arg(30))
            .await
            .unwrap();
        let restarted = routes(redis.clone());
        assert_eq!(
            restarted.read(key.clone(), origin()).await.unwrap(),
            b"verified"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        restarted.shutdown().await.unwrap();
        next.shutdown().await.unwrap();
        db.drop().await.unwrap();
    }

    #[test]
    fn completed_files_expire_without_extending_lifetime_on_hit() {
        let mut cache = CompletedFiles::default();
        let key = file_key("Target.lean".into());
        let start = Instant::now();
        cache.store(&key, b"target", start);
        let before = start + COMPLETED_LIFETIME - Duration::from_secs(1);
        assert_eq!(cache.read(&key, before).as_deref(), Some(&b"target"[..]));
        assert_eq!(cache.read(&key, start + COMPLETED_LIFETIME), None);
        assert_eq!(cache.bytes, 0);
    }

    #[test]
    fn completed_files_enforce_entry_and_total_bounds() {
        let start = Instant::now();
        let mut cache = CompletedFiles::default();
        let oldest = file_key("oldest".into());
        cache.store(&oldest, &vec![0; MAX_COMPLETED_FILE + 1], start);
        assert!(cache.entries.is_empty());
        cache.store(&oldest, &[], start);
        for index in 0..MAX_COMPLETED_FILES {
            cache.store(&file_key(index.to_string()), &[], start);
        }
        assert_eq!(cache.entries.len(), MAX_COMPLETED_FILES);
        assert_eq!(cache.read(&oldest, start), None);

        let mut cache = CompletedFiles::default();
        let bytes = vec![1; MAX_COMPLETED_FILE];
        cache.store(&oldest, &bytes, start);
        for index in 0..(MAX_COMPLETED_BYTES / bytes.len()) {
            cache.store(&file_key(index.to_string()), &bytes, start);
        }
        assert_eq!(cache.bytes, MAX_COMPLETED_BYTES);
        assert_eq!(cache.read(&oldest, start), None);
        assert_eq!(cache.read(&file_key("0".into()), start), Some(bytes));
    }

    #[tokio::test]
    async fn expired_ticket_cannot_start_or_resume_a_github_read() {
        let already_late = async { panic!("expired permit started a GET") };
        let key = file_key("timeout".into());
        assert!(fetch_before(&key, Instant::now(), already_late)
            .await
            .is_err());

        let (permit, admitted) = tokio::sync::oneshot::channel::<()>();
        let waiting = async {
            admitted.await.unwrap();
            panic!("expired permit resumed a GET");
        };
        let result = fetch_before(&key, Instant::now() + Duration::from_millis(5), waiting).await;
        assert!(matches!(
            result,
            Err(Failure {
                code: FailureCode::TargetReadUnavailable,
                ..
            })
        ));
        assert!(permit.send(()).is_err());
    }
}
