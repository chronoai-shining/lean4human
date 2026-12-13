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
    redis: SiteRedis,
    generation: String,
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

// verus-boundary 2ea709e4c0273e6ab1db0448a436ae7bafe21f73909c17425f7b456714940e8c Resolve the namespaced Redis keys, then redeem the digest and install one account generation in a single Lua operation.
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
                .arg(3)
                .arg(key)
                .arg(redis.dispatch_key("pending", &account))
                .arg(redis.dispatch_key("active", &account))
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
