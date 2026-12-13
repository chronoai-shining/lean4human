//! A signed NyxID identity opens one short-lived private research connection.

use crate::{auth, auth_policy, identity, stats_redis::SiteRedis, ApiError, App, Result};
use axum::{
    extract::{ws::WebSocketUpgrade, RawQuery, State},
    http::{HeaderMap, Method, StatusCode},
    response::Response,
    Json,
};
use uuid::Uuid;

const UNAVAILABLE: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "dispatch_unavailable");
const BAD_TICKET: ApiError = ApiError(StatusCode::UNAUTHORIZED, "invalid_dispatch_ticket");
const TICKET_SECONDS: u32 = 30;
const CONNECTION_SECONDS: u32 = 900;

#[derive(serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResearchAccess {
    version: u32,
    subject: String,
    service_id: String,
    ticket: String,
    expires_in: u32,
}

pub(crate) struct Binding {
    pub(crate) account: String,
    pub(super) redis: SiteRedis,
    pub(super) generation: String,
}

// Keep only the digest. A later issue supersedes any unspent ticket without
// disrupting the active socket until the new ticket is actually redeemed.
const ISSUE: &str = r#"
redis.call('SET', KEYS[1], ARGV[1], 'EX', ARGV[3])
redis.call('SET', KEYS[2], ARGV[2], 'EX', ARGV[3])
return 1
"#;
const REDEEM: &str = r#"
if redis.call('GET', KEYS[1]) ~= ARGV[1] or redis.call('GET', KEYS[2]) ~= ARGV[2] then return 0 end
redis.call('DEL', KEYS[1], KEYS[2])
redis.call('SET', KEYS[3], ARGV[3], 'EX', ARGV[4])
-- Invalidate the old observation before the new socket can subscribe.
-- A broken monitoring key must not invalidate the credential exchange.
local account = ARGV[1]
redis.pcall('HDEL', KEYS[4], account)
redis.pcall('ZREM', KEYS[5], account)
redis.pcall('ZREM', KEYS[6], account)
return 1
"#;
const RELEASE: &str = r#"
if redis.call('GET', KEYS[1]) == ARGV[1] then return redis.call('DEL', KEYS[1]) end
return 0
"#;

// verus-boundary 8a4900501c3008a90094d3a7218f1d6ec5dc65d298ecd24dae14e9f9ef513cc5 Generate a UUID and persist its digest and signed account association in Redis under the short ticket TTL.
async fn issue(redis: &SiteRedis, account: &str) -> Result<String> {
    let ticket = Uuid::new_v4().to_string();
    let digest = auth::sha256(&ticket);
    redis
        .execute::<()>(
            redis::cmd("EVAL")
                .arg(ISSUE)
                .arg(2)
                .arg(redis.dispatch_key("ticket", &digest))
                .arg(redis.dispatch_key("pending", account))
                .arg(account)
                .arg(digest)
                .arg(TICKET_SECONDS),
        )
        .await
        .map_err(|_| UNAVAILABLE)?;
    Ok(ticket)
}

/// Issue one short-lived WebSocket credential to the verified individual.
#[utoipa::path(get, path="/api/v1/research/access", operation_id="getResearchAccess",
    security(("NyxIDProxy"=[])),
    responses((status=200,description="One-use bearer for the private research WebSocket, never put it in a URL",body=ResearchAccess),
    (status=401,description="Invalid assertion"),(status=403,description="Individual account required"),
    (status=503,description="Identity or dispatch unavailable")))]
// verus-boundary 07549da113998fe97b623cca6455f297d12c235bcf41c625c8ed2773be69d9de Verify the delegated NyxID identity, apply paper_account and serialize the one-use ticket.
pub(crate) async fn access(
    State(app): State<App>,
    method: Method,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Result<Json<ResearchAccess>> {
    if method != Method::GET || query.is_some() {
        return Err(crate::invalid("invalid_access_request"));
    }
    let c = auth::account_assertion(&app, &headers).await?;
    if !auth_policy::paper_account(true, c["sa"] == true, true) {
        return Err(crate::DENIED);
    }
    let issuer = c["iss"].as_str().ok_or(crate::LOGIN)?;
    let subject = c["sub"].as_str().ok_or(crate::LOGIN)?;
    let service_id = c["nyx_service_id"].as_str().ok_or(crate::LOGIN)?;
    let account = auth::account_key(issuer, subject);
    let redis = app.public_stats.redis().ok_or(UNAVAILABLE)?;
    Ok(Json(ResearchAccess {
        version: 1,
        subject: subject.into(),
        service_id: service_id.into(),
        ticket: issue(&redis, &account).await?,
        expires_in: TICKET_SECONDS,
    }))
}

// verus-boundary ea27cbcd3d5448d5472310ec209499cb64627c3c444d50522d9d2935d71d1d41 Decode the unique HTTP authorization field and canonical UUIDv4 with the UUID parser.
fn bearer(headers: &HeaderMap) -> Result<&str> {
    let token = identity::one(headers, "authorization")?
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(BAD_TICKET)?;
    let id = Uuid::parse_str(token).map_err(|_| BAD_TICKET)?;
    if id.get_version_num() != 4
        || id.get_variant() != uuid::Variant::RFC4122
        || id.to_string() != token
    {
        return Err(BAD_TICKET);
    }
    Ok(token)
}

// verus-boundary e7f9c28e37624a68f947e7ae40b93d041a0dab80ae6e046b45a8661314539c48 Redeem a ticket using generation-fenced Lua and clear the replaced socket's observation.
async fn redeem(redis: &SiteRedis, ticket: &str) -> Result<Binding> {
    let digest = auth::sha256(ticket);
    let key = redis.dispatch_key("ticket", &digest);
    // The first read discovers the other keys. The script rechecks everything
    // on the same Redis shard before publishing the new connection generation.
    let account = redis
        .execute::<Option<String>>(redis::cmd("GET").arg(&key))
        .await
        .map_err(|_| UNAVAILABLE)?
        .ok_or(BAD_TICKET)?;
    let generation = Uuid::new_v4().to_string();
    let won = redis
        .execute::<bool>(
            redis::cmd("EVAL")
                .arg(REDEEM)
                .arg(6)
                .arg(key)
                .arg(redis.dispatch_key("pending", &account))
                .arg(redis.dispatch_key("active", &account))
                .arg(&super::observation::keys(redis)[..])
                .arg(&account)
                .arg(digest)
                .arg(&generation)
                .arg(CONNECTION_SECONDS),
        )
        .await
        .map_err(|_| UNAVAILABLE)?;
    if !won {
        return Err(BAD_TICKET);
    }
    Ok(Binding {
        account,
        redis: redis.clone(),
        generation,
    })
}

// verus-boundary 3368d943889e8da4a3cf525a6e76c179eb3412d1e624bda2b0b040f5c42a47d3 Pass an authenticated binding from the Redis redemption operation to the Axum WebSocket upgrade.
pub(crate) async fn upgrade(
    State(app): State<App>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response> {
    if query.is_some() {
        return Err(crate::invalid("invalid_query"));
    }
    let ticket = bearer(&headers)?;
    let redis = app.public_stats.redis().ok_or(UNAVAILABLE)?;
    let binding = redeem(&redis, ticket).await?;
    super::open_research(app, upgrade, Some(binding))
}

impl Binding {
    // verus-boundary a393823cab866cbad67ec0d74b1529f9877d299cbe45663b572b5615f2bcbb26 Read the active Redis generation, distinguishing missing evidence from a verified takeover.
    pub(crate) async fn valid(&self) -> Option<bool> {
        let key = self.redis.dispatch_key("active", &self.account);
        self.redis
            .execute::<Option<String>>(redis::cmd("GET").arg(key))
            .await
            .ok()
            .flatten()
            .map(|current| current == self.generation)
    }

    // verus-boundary 749c819a02ca6a4aa83c0a138828cac67eb254f9e47817d3d8522c5b1a896d01 Execute the owner-conditional Redis deletion at socket shutdown.
    pub(crate) async fn release(&self) {
        let _ = self
            .redis
            .execute::<()>(
                redis::cmd("EVAL")
                    .arg(RELEASE)
                    .arg(1)
                    .arg(self.redis.dispatch_key("active", &self.account))
                    .arg(&self.generation),
            )
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL and TEST_MONGODB_URI"]
    async fn monitor_pages_preserve_active_totals_and_survive_observation_failure() {
        use super::super::{history, ledger, monitor, observation};
        use crate::auth::tests::{defaults, mongo_fixture};
        use futures_util::TryStreamExt;
        use mongodb::bson::{doc, DateTime};
        use serde_json::json;
        use std::time::Instant;
        let (mut env, db) = mongo_fixture().await;
        crate::test_http::public_stats::enable_redis(&mut env);
        let app = crate::Application::new(defaults(), &env).await.unwrap();
        let redis = app.public_stats.redis().unwrap();
        history::prepare(&app).await.unwrap();
        ledger::prepare(&app).await.unwrap();
        crate::papers::collection(&app).await.unwrap();
        app.public_problems
            .evidence_collection(&app.store)
            .await
            .unwrap();
        let tasks = vec![String::from("proof")];
        let start = Instant::now();
        for i in 0..100 {
            let account = auth::account_key("issuer", &format!("user-{i}"));
            let binding = redeem(&redis, &issue(&redis, &account).await.unwrap())
                .await
                .unwrap();
            let choice = ledger::Candidate {
                task: "proof".into(),
                id: format!("p{i}"),
                event_id: format!("proof:p{i}"),
            };
            let delivery = ledger::offer(&app, &account, &[choice])
                .await
                .unwrap()
                .unwrap();
            observation::Tracker::new()
                .write(&binding, &tasks, Some(&delivery), "decision")
                .await;
        }
        println!(
            "100 sequential bindings, offers and observations: {:?}",
            start.elapsed()
        );
        let sample = |page| {
            monitor::sample(
                &app,
                "admin".into(),
                serde_json::from_value(json!({"page":page})).unwrap(),
                async { Ok(json!({})) },
            )
        };
        let mut aliases = std::collections::HashSet::new();
        for page in [1, 5] {
            let start = Instant::now();
            let data = serde_json::to_value(sample(page).await.unwrap()).unwrap();
            println!(
                "monitor page {page}: {:?}, {} bytes",
                start.elapsed(),
                data.to_string().len()
            );
            assert_eq!(data["subscriptions"]["total"], 100);
            assert_eq!(data["deliveries"]["proof"]["offered"], 100);
            assert_eq!(
                data["history"]["tasks"][3]["offered"],
                json!({"events":100,"accounts":100})
            );
            let rows = data["subscriptions"]["rows"].as_array().unwrap();
            assert_eq!(rows.len(), 20);
            for row in rows {
                assert!(aliases.insert(row["alias"].as_str().unwrap().to_owned()));
            }
        }
        let rows = app.store.durable_collection(ledger::COLLECTION);
        let bytes = rows.aggregate([doc!{"$group":{"_id":null,"extra":{"$sum":{"$subtract":[
            {"$bsonSize":"$$ROOT"},{"$bsonSize":{"$unsetField":{"field":"dispatchEvents","input":"$$ROOT"}}}
        ]}}}}]).await.unwrap().try_next().await.unwrap().unwrap();
        println!("100 offers, incremental BSON bytes: {bytes}");
        for filter in [
            doc! {"dispatchEvents.at":{"$gte":DateTime::from_millis(DateTime::now().timestamp_millis() - 93_600_000)}},
            doc! {"delivery.state":{"$in":["offered","received","accepted"]},
            "delivery.candidate.task":{"$in":super::super::dispatch::TASKS.to_vec()},
            "$expr":{"$gt":["$delivery.expiresAt",{"$divide":[{"$toLong":"$$NOW"},1000]}]}},
        ] {
            let plan = db.run_command(doc!{"explain":{"find":ledger::COLLECTION,"filter":filter},"verbosity":"executionStats"}).await.unwrap();
            let stats = plan.get_document("executionStats").unwrap();
            println!(
                "monitor index scan {}, documents {}, keys {}",
                stats.to_string().contains("IXSCAN"),
                stats.get_i32("totalDocsExamined").unwrap(),
                stats.get_i32("totalKeysExamined").unwrap()
            );
        }
        let first = auth::account_key("issuer", "user-0");
        let before = ledger::current(&app, &first).await.unwrap().unwrap();
        let key = &observation::keys(&redis)[0];
        redis
            .execute::<String>(redis::cmd("SET").arg(key).arg("invalid").arg("EX").arg(60))
            .await
            .unwrap();
        let partial = serde_json::to_value(sample(1).await.unwrap()).unwrap();
        assert!(partial["subscriptions"].is_null());
        assert_eq!(partial["deliveries"]["proof"]["offered"], 100);
        assert_eq!(
            ledger::offer(&app, &first, &[]).await.unwrap(),
            Some(before)
        );
        db.drop().await.unwrap();
    }

    async fn age_heartbeat(redis: &SiteRedis, account: &str) {
        const LOST: &str = r#"
            local row = cjson.decode(redis.call('HGET',KEYS[1],ARGV[1]))
            row[4] = row[4] - 120000
            redis.call('HSET',KEYS[1],ARGV[1],cjson.encode(row))
            redis.call('ZADD',KEYS[3],'XX',row[4],ARGV[1])
            return 1
        "#;
        redis
            .execute::<bool>(
                redis::cmd("EVAL")
                    .arg(LOST)
                    .arg(3)
                    .arg(&super::super::observation::keys(redis)[..])
                    .arg(account),
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL and TEST_MONGODB_URI"]
    async fn confirmed_loss_changes_ranking_but_reconnect_keeps_original_delivery() {
        use super::super::{
            ledger::{offer, Candidate},
            observation::{inactive_deliveries, Tracker},
        };
        use crate::auth::tests::{defaults, mongo_fixture};
        let (mut env, db) = mongo_fixture().await;
        crate::test_http::public_stats::enable_redis(&mut env);
        let app = crate::Application::new(defaults(), &env).await.unwrap();
        let redis = app.public_stats.redis().unwrap();
        let account = auth::account_key("issuer", "first");
        let binding = redeem(&redis, &issue(&redis, &account).await.unwrap())
            .await
            .unwrap();
        let candidates = ["a", "b"].map(|id| Candidate {
            task: "proof".into(),
            id: id.into(),
            event_id: format!("proof:{id}"),
        });
        let original = offer(&app, &account, &candidates).await.unwrap().unwrap();
        let tracker = Tracker::new();
        let tasks = vec!["proof".to_string()];
        tracker
            .write(&binding, &tasks, Some(&original), "decision")
            .await;
        tracker
            .write(&binding, &tasks, Some(&original), "pong")
            .await;
        assert_eq!(original.candidate.id, "a");
        assert!(inactive_deliveries(&app).await.is_empty());
        assert_eq!(
            offer(&app, "second", &candidates)
                .await
                .unwrap()
                .unwrap()
                .candidate
                .id,
            "b"
        );
        tracker
            .write(&binding, &tasks, Some(&original), "timed_out")
            .await;
        age_heartbeat(&redis, &account).await;
        assert_eq!(
            inactive_deliveries(&app).await,
            vec![original.delivery_id.clone()]
        );
        // With the original loss, [b,a] chooses a despite b appearing first.
        let reversed = [candidates[1].clone(), candidates[0].clone()];
        let other = offer(&app, "third", &reversed).await.unwrap().unwrap();
        assert_eq!(other.candidate.id, "a");
        assert_ne!(other.delivery_id, original.delivery_id);
        let replacement = redeem(&redis, &issue(&redis, &account).await.unwrap())
            .await
            .unwrap();
        assert!(inactive_deliveries(&app).await.is_empty());
        assert_eq!(
            offer(&app, &account, &candidates).await.unwrap().unwrap(),
            original
        );
        assert_eq!(
            offer(&app, "fourth", &candidates)
                .await
                .unwrap()
                .unwrap()
                .candidate
                .id,
            "b"
        );
        replacement.release().await;
        db.drop().await.unwrap();
    }

    #[test]
    fn only_one_canonical_bearer_is_accepted() {
        let ticket = Uuid::new_v4().to_string();
        let mut h = HeaderMap::new();
        assert!(bearer(&h).is_err());
        for invalid in [
            ticket.clone(),
            format!("Bearer {}", ticket.replace('-', "")),
            "Bearer 00000000-0000-0000-0000-000000000000".into(),
            "Bearer user-id".into(),
        ] {
            h.insert("authorization", invalid.parse().unwrap());
            assert!(bearer(&h).is_err());
        }
        let value = format!("Bearer {ticket}");
        h.insert("authorization", value.parse().unwrap());
        assert_eq!(bearer(&h).unwrap(), ticket);
        h.append("authorization", value.parse().unwrap());
        assert!(bearer(&h).is_err());
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn redis_observation_only_releases_confirmed_lost_delivery_for_current_generation() {
        use super::super::{
            ledger::{Candidate, Delivery},
            observation::{read, Tracker},
        };
        let db = Uuid::new_v4().to_string();
        let url = std::env::var("TEST_REDIS_URL").unwrap();
        let ca = std::env::var("TEST_REDIS_CA_FILE").ok();
        let a = SiteRedis::new(&url, &db, ca.as_deref()).unwrap();
        let b = SiteRedis::new(&url, &db, ca.as_deref()).unwrap();
        let account = auth::account_key("issuer", "subscriber");
        let binding = redeem(&b, &issue(&a, &account).await.unwrap())
            .await
            .unwrap();
        let mut tracker = Tracker::new();
        tracker.reason = "ineligible";
        let tasks = vec!["review".to_string(), "proof".to_string()];
        tracker.write(&binding, &tasks, None, "decision").await;
        let row = read(&a, "all").await.unwrap().pop().unwrap().0;
        assert_eq!(row.tasks, tasks);
        assert_eq!(row.state, "waiting");
        assert_eq!(row.reason, "ineligible");
        assert_eq!(row.heartbeat_at, None);
        let mut delivery = Delivery {
            delivery_id: Uuid::new_v4().to_string(),
            candidate: Candidate {
                task: "proof".into(),
                id: "a".into(),
                event_id: "proof:a".into(),
            },
            expires_at: crate::identity::now() as i64 + 7200,
            state: "accepted".into(),
        };
        tracker
            .write(&binding, &tasks, Some(&delivery), "decision")
            .await;
        tracker
            .write(&binding, &tasks, Some(&delivery), "pong")
            .await;
        let row = read(&a, "all").await.unwrap().pop().unwrap().0;
        assert!(row.heartbeat_at.is_some());
        assert_eq!(row.state, "accepted");
        for secret in [&account, &binding.generation, &delivery.delivery_id] {
            assert!(!serde_json::to_string(&row).unwrap().contains(secret));
        }
        tracker
            .write(&binding, &tasks, Some(&delivery), "timed_out")
            .await;
        // Move just the verified heartbeat back with the same Redis clock.
        age_heartbeat(&a, &account).await;
        let row = read(&a, "inactive").await.unwrap().pop().unwrap();
        assert_eq!(row.0.reason, "released");
        assert_eq!(row.1.as_ref(), Some(&delivery.delivery_id));
        delivery.delivery_id = Uuid::new_v4().to_string();
        tracker
            .write(&binding, &tasks, Some(&delivery), "decision")
            .await;
        assert!(read(&a, "inactive").await.unwrap().is_empty());
        tracker
            .write(&binding, &tasks, Some(&delivery), "disconnected")
            .await;
        assert_eq!(read(&a, "all").await.unwrap()[0].0.reason, "disconnected");
        let successor = redeem(&a, &issue(&b, &account).await.unwrap())
            .await
            .unwrap();
        tracker
            .write(&binding, &tasks, Some(&delivery), "pong")
            .await;
        assert!(read(&b, "all").await.unwrap().is_empty());
        tracker
            .write(&successor, &tasks, Some(&delivery), "decision")
            .await;
        tracker
            .write(&binding, &tasks, Some(&delivery), "pong")
            .await;
        binding.release().await;
        let latest = read(&b, "all").await.unwrap().pop().unwrap();
        assert_eq!(latest.0.state, "accepted");
        assert_eq!(latest.0.heartbeat_at, None);
        assert_eq!(latest.1, None);
        successor.release().await;
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn tickets_are_single_use_and_takeover_fences_stale_connections() {
        let url = std::env::var("TEST_REDIS_URL").unwrap();
        let ca = std::env::var("TEST_REDIS_CA_FILE").ok();
        let database = Uuid::new_v4().to_string();
        let replica = |name: &str| SiteRedis::new(&url, name, ca.as_deref()).unwrap();
        let a = replica(&database);
        let b = replica(&database);
        let other = replica(&format!("{database}-other"));
        let alice = auth::account_key("issuer", "alice");
        let bob = auth::account_key("issuer", "bob");
        let stale = issue(&a, &alice).await.unwrap();
        let ticket = issue(&a, &alice).await.unwrap();
        assert!(redeem(&b, &stale).await.is_err());
        assert!(redeem(&other, &ticket).await.is_err());
        let (left, right) = tokio::join!(redeem(&a, &ticket), redeem(&b, &ticket));
        assert_ne!(left.is_ok(), right.is_ok());
        let old = left.or(right).unwrap();
        assert_eq!(old.account, alice);
        assert_eq!(old.valid().await, Some(true));
        let different = redeem(&a, &issue(&b, &bob).await.unwrap()).await.unwrap();
        assert_eq!(different.account, bob);
        let next = issue(&b, &alice).await.unwrap();
        assert_eq!(old.valid().await, Some(true));
        let active = redeem(&a, &next).await.unwrap();
        assert_eq!(old.valid().await, Some(false));
        old.release().await;
        assert_eq!(active.valid().await, Some(true));
        assert_eq!(different.valid().await, Some(true));
        let timed_out = issue(&b, &alice).await.unwrap();
        let key = a.dispatch_key("ticket", &auth::sha256(&timed_out));
        let ttl = a
            .execute::<i64>(redis::cmd("PTTL").arg(&key))
            .await
            .unwrap();
        assert!((1..=30_000).contains(&ttl));
        a.execute::<()>(redis::cmd("PEXPIRE").arg(&key).arg(0))
            .await
            .unwrap();
        assert!(redeem(&a, &timed_out).await.is_err());
        active.release().await;
        assert_eq!(active.valid().await, None);
        assert_eq!(different.valid().await, Some(true));
        different.release().await;
    }
}
