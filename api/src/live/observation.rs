//! Short-lived, generation-fenced observations for authenticated subscriptions.
//! The MongoDB ledger alone decides whether a delivery is current.
use super::{binding::Binding, ledger::Delivery, SiteRedis};
use crate::{runtime_policy, ApiError, App, Result, StatusCode};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use uuid::Uuid;

const UNAVAILABLE: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "observations_unavailable");

// The sorted indexes bound admin reads and avoid scanning active sessions on
// every offer. Expiration is independent of the 60 second public online set.
// verus-boundary 74bc18cb352c724a711e0b4089f5fa46dbb56f4ddc3c56b0428cd62bed4199fb Build private Redis hash-slot keys for authenticated dispatch observations.
pub(super) fn keys(redis: &SiteRedis) -> [String; 3] {
    ["rows", "expiry", "eligible"].map(|k| redis.dispatch_key("observation", k))
}

// verus-boundary dbc341227fd28c4acbb551071a975581fbad5e75c15f047b94168b9f0c581688 Read the optional operational switch for collaborative recommendation weight.
pub(crate) fn enabled() -> bool {
    std::env::var("RESEARCH_REDISPATCH_DISABLED").as_deref() != Ok("1")
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Row {
    pub(crate) alias: String,
    pub(crate) tasks: Vec<String>,
    pub(crate) state: String,
    pub(crate) reason: String,
    pub(crate) heartbeat_at: Option<i64>,
    pub(crate) decided_at: Option<i64>,
    pub(crate) expires_at: Option<i64>,
    pub(crate) task: Option<String>,
}

const RECORD: &str = r#"
local account, owner, payload, delivery, expiry, mode = unpack(ARGV)
if redis.call('GET', KEYS[4]) ~= owner then return 0 end
local clock = redis.call('TIME')
local now = clock[1] * 1000 + math.floor(clock[2] / 1000)
local previous = redis.call('HGET', KEYS[1], account)
local row = {payload,delivery,now,0,false,now,owner,false}
if previous then
    local old = cjson.decode(previous)
    if old[7] == owner then
        row[4] = old[4]
        row[6] = old[6]
        if old[2] == delivery then row[5] = old[5] end
        if mode ~= 'decision' then row[3] = old[3] end
    end
end
if mode == 'pong' then
    row[4] = now
    row[5] = delivery ~= ''
end
if mode == 'unavailable' then row[5] = false end
-- Staleness alone is insufficient: an outage can hide valid heartbeats.
row[8] = mode == 'disconnected' or mode == 'timed_out'
local stale = redis.call('ZRANGEBYSCORE', KEYS[2], '-inf', now, 'LIMIT', 0, 16)
if #stale > 0 then
    redis.call('HDEL', KEYS[1], unpack(stale))
    redis.call('ZREM', KEYS[2], unpack(stale))
    redis.call('ZREM', KEYS[3], unpack(stale))
end
local deadline = math.max(now + 180000, tonumber(expiry) * 1000)
redis.call('HSET', KEYS[1], account, cjson.encode(row))
redis.call('ZADD', KEYS[2], deadline, account)
if row[5] and row[8] then
    redis.call('ZADD', KEYS[3], row[4], account)
else
    redis.call('ZREM', KEYS[3], account)
end
for i = 1, 3 do redis.call('EXPIRE', KEYS[i], 7380) end
return 1
"#;

const READ: &str = r#"
local clock = redis.call('TIME')
local now = clock[1] * 1000 + math.floor(clock[2] / 1000)
local ids
if ARGV[1] == 'inactive' then
    ids = redis.call('ZRANGEBYSCORE', KEYS[3], now - 7200000, now - 120000, 'LIMIT', 0, 8193)
else
    ids = redis.call('ZRANGEBYSCORE', KEYS[2], '(' .. now, '+inf', 'LIMIT', 0, 8193)
end
if #ids > 8192 then return redis.error_reply('observation limit') end
local rows = {}
for _,account in ipairs(ids) do
    local row = redis.call('HGET', KEYS[1], account)
    if not row then return redis.error_reply('missing observation') end
    table.insert(rows, row)
end
return {now, rows}
"#;

pub(super) struct Tracker {
    alias: String,
    pub(super) reason: &'static str,
}

impl Tracker {
    // verus-boundary a61571077e003cb9d75806ee05720a4d1e456419cdc42d4532cead22ab65bdfe Generate a short-lived random alias for a new authenticated connection.
    pub(super) fn new() -> Self {
        Self {
            alias: Uuid::new_v4().to_string(),
            reason: "unknown",
        }
    }

    // verus-boundary 1ef3f1149a8ef451627e3a1373893cb10a05001de1964d9efb1370633914dd9e Serialize a bounded observation and submit it to the session owner-conditional Lua operation with a timeout.
    pub(super) async fn write(
        &self,
        identity: &Binding,
        tasks: &[String],
        pending: Option<&Delivery>,
        mode: &str,
    ) {
        if tasks.is_empty() {
            return;
        }
        let row = Row {
            alias: self.alias.clone(),
            tasks: tasks.to_vec(),
            state: match mode {
                "unavailable" => "unknown".into(),
                "disconnected" => "lost".into(),
                _ => pending.map_or("waiting", |d| &d.state).to_owned(),
            },
            reason: match mode {
                "unavailable" | "disconnected" => mode,
                _ if pending.is_some() => "active",
                _ => self.reason,
            }
            .to_owned(),
            heartbeat_at: None,
            decided_at: None,
            expires_at: pending.map(|d| d.expires_at),
            task: pending.map(|d| d.candidate.task.clone()),
        };
        let Ok(payload) = serde_json::to_string(&row) else {
            return;
        };
        let redis = &identity.redis;
        let mut command = redis::cmd("EVAL");
        command
            .arg(RECORD)
            .arg(4)
            .arg(&keys(redis)[..])
            .arg(redis.dispatch_key("active", &identity.route))
            .arg(&identity.route)
            .arg(&identity.generation)
            .arg(payload)
            .arg(pending.map_or("", |d| d.delivery_id.as_str()))
            .arg(row.expires_at.unwrap_or_default())
            .arg(mode);
        let _ = tokio::time::timeout(
            Duration::from_millis(250),
            redis.execute_as::<bool>("session", &mut command),
        )
        .await;
    }
}

type Stored = (String, String, i64, i64, bool, i64, String, bool);

// verus-boundary 5aa4f96d724d69a410a33069db6e7a4c62649161a910eb5d32593cf5d85c06b3 Deserialize the Redis-clock observation and apply research_heartbeat before exposing any release.
fn decode(now: i64, data: Stored, allow: bool) -> Result<(Row, Option<String>)> {
    let (payload, delivery, decided, heartbeat, confirmed, start, _, ended) = data;
    let mut row: Row = serde_json::from_str(&payload).map_err(|_| UNAVAILABLE)?;
    row.heartbeat_at = (heartbeat > 0).then_some(heartbeat / 1000);
    row.decided_at = Some(decided / 1000);
    let recent = if heartbeat > 0 { heartbeat } else { start };
    let collaborative = matches!(row.task.as_deref(), Some("proof" | "revision"));
    let (lost, release) = runtime_policy::research_heartbeat(
        now.saturating_sub(recent),
        confirmed && heartbeat > 0 && ended,
        collaborative,
        allow,
    );
    if row.expires_at.is_some_and(|t| t <= now / 1000) || (lost && !ended) {
        row.state = "unknown".into();
        row.reason = "unknown".into();
    } else if lost && row.state != "unknown" {
        row.state = "lost".into();
        if release && !delivery.is_empty() {
            row.reason = "released".into();
            return Ok((row, Some(delivery)));
        }
        if row.reason != "disconnected" {
            row.reason = "heartbeat_timeout".into();
        }
    }
    Ok((row, None))
}

// verus-boundary 0f4adfbf0c2b5fb5450befa074efc9c0d07309e7fcba6602eb633d5df045c02f Read a bounded snapshot atomically without modifying the Redis lease or the ledger.
pub(super) async fn read(redis: &SiteRedis, mode: &str) -> Result<Vec<(Row, Option<String>)>> {
    let (now, data): (i64, Vec<String>) = redis
        .execute_as(
            "session",
            redis::cmd("EVAL_RO")
                .arg(READ)
                .arg(3)
                .arg(&keys(redis)[..])
                .arg(mode),
        )
        .await
        .map_err(|_| UNAVAILABLE)?;
    let allow = enabled();
    data.iter()
        .map(|raw| {
            decode(
                now,
                serde_json::from_str(raw).map_err(|_| UNAVAILABLE)?,
                allow,
            )
        })
        .collect()
}

// verus-boundary 02eb0cd3ba81256d8707b2ca50f64e363477b94816f1227494e7d085c5e20fa1 Expose only public administrator observation fields, discarding private delivery IDs.
pub(crate) async fn snapshot(app: &App) -> Result<Vec<Row>> {
    let redis = app.public_stats.redis().ok_or(UNAVAILABLE)?;
    Ok(read(&redis, "all")
        .await?
        .into_iter()
        .map(|(row, _)| row)
        .collect())
}

// verus-boundary fd68cb6815e9aaea64052756ec4f03f36d14f981f641660db050c30768e911d4 Read eligible collaborative IDs under a bounded Redis timeout, failing back to original ranking.
pub(super) async fn inactive_deliveries(app: &App) -> Vec<String> {
    let Some(redis) = app.public_stats.redis().filter(|_| enabled()) else {
        return Vec::new();
    };
    let Ok(Ok(rows)) =
        tokio::time::timeout(Duration::from_millis(100), read(&redis, "inactive")).await
    else {
        return Vec::new();
    };
    let mut ids: Vec<_> = rows.into_iter().filter_map(|(_, id)| id).collect();
    ids.sort_unstable();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_are_measured_from_the_verified_pong_and_never_extend_a_delivery() {
        let record = |kind: &str, matched| {
            let payload = Row {
                alias: "public-alias".into(),
                tasks: vec![kind.into()],
                task: Some(kind.into()),
                reason: "active".into(),
                state: "received".into(),
                heartbeat_at: None,
                decided_at: None,
                expires_at: Some(600),
            };
            (
                serde_json::to_string(&payload).unwrap(),
                "secret".into(),
                1,
                1_000,
                matched,
                0,
                "generation".into(),
                true,
            )
        };
        for (age, expected, eligible) in [
            (59_999, "received", false),
            (60_000, "lost", false),
            (119_999, "lost", false),
            (120_000, "lost", true),
            (599_000, "unknown", false),
        ] {
            let (row, id) = decode(age + 1_000, record("proof", true), true).unwrap();
            assert_eq!(row.state, expected);
            assert_eq!(id.is_some(), eligible);
            assert_eq!(row.expires_at, Some(600));
            assert_eq!(row.heartbeat_at, Some(1));
            assert!(!serde_json::to_string(&row).unwrap().contains("secret"));
        }
        for (kind, confirmed, enabled, eligible) in [
            ("review", true, true, false),
            ("discovery", true, true, false),
            ("proof", false, true, false),
            ("revision", true, false, false),
            ("revision", true, true, true),
        ] {
            let (_, id) = decode(121_000, record(kind, confirmed), enabled).unwrap();
            assert_eq!(id.is_some(), eligible);
        }
        let mut unavailable = record("proof", true);
        unavailable.7 = false;
        let (row, id) = decode(121_000, unavailable, true).unwrap();
        assert_eq!(row.state, "unknown");
        assert!(id.is_none());
    }
}
