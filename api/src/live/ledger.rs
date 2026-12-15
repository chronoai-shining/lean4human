//! One account document owns private delivery progress. Business receipts (including
//! review tickets) remain in their original collections.
use crate::{runtime_policy, ApiError, App, Result};
use axum::http::StatusCode;
use futures_util::TryStreamExt;
use mongodb::bson::{
    deserialize_from_document, doc, oid::ObjectId, serialize_to_document, DateTime,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::Duration};
use uuid::Uuid;

pub(super) const COLLECTION: &str = "researchDeliveries";
const DATA: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "research_delivery_unavailable",
);
const HISTORY: i32 = 64;
const RECEIPTS: i32 = HISTORY * 3;
const MAX_ROUTES: i32 = 64;
const RETRIES: usize = 8;

/// The session is the server's account-scoped digest. A replacement connection
/// keeps it for recovery, but must acquire its own generation before writing.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Route {
    pub account: String,
    pub session: String,
    pub generation: String,
}

// verus-boundary 5a9202ca2540f4bc38ec7cc46f049ba7fae16a428247166e20ec47f9936c6e16 Check the generation and remaining Redis lease atomically before a versioned MongoDB bind.
pub(super) async fn bind(app: &App, route: &Route) -> Result<()> {
    let redis = app.public_stats.redis().ok_or(DATA)?;
    register(app, route, || async {
        redis
            .execute_as::<i64>("session",
                redis::cmd("EVAL")
                    .arg("if redis.call('GET',KEYS[1]) == ARGV[1] then return redis.call('PTTL',KEYS[1]) end return 0")
                    .arg(1)
                    .arg(redis.dispatch_key("active", &route.session))
                    .arg(&route.generation),
            )
            .await
            .map_err(|_| DATA)
    }).await
}

// Read MongoDB before Redis. A later bind changes the version, so an old process
// cannot overwrite it with an earlier Redis result. Recheck only on a known lost CAS.
// verus-boundary ce175bf96a3f2df82c0b0db7e1764dbb73b030dd492152c12413465a6724d20e Atomically replace one generation and bound the set of Redis leases in the MongoDB account document.
pub(super) async fn register<F: std::future::Future<Output = Result<i64>>>(
    app: &App,
    route: &Route,
    ttl: impl Fn() -> F,
) -> Result<()> {
    let rows = app.store.durable_collection(COLLECTION);
    for _ in 0..RETRIES {
        let mut guard = doc! {"_id": &route.account};
        let old = rows
            .find_one(guard.clone())
            .projection(doc! {"version":1})
            .await?;
        if let Some(row) = &old {
            guard.insert("version", row.get_object_id("version").map_err(|_| DATA)?);
        } else {
            guard.insert("version", doc! {"$exists":false});
        }
        let remaining = ttl().await?;
        if remaining <= 0 {
            return Err(DATA);
        }
        let siblings = doc! {"$filter":{"input":{"$ifNull":["$bindings",[]]},"as":"b",
        "cond":{"$and":[{"$gt":["$$b.until","$$NOW"]},{"$ne":["$$b.session",&route.session]}]}}};
        let binding = doc! {"session":&route.session,"generation":&route.generation,
        "until":{"$add":["$$NOW", remaining]}};
        // Preserve unexpired pre-cutover work for load accounting. No new route
        // has the empty session key, so it cannot adopt a legacy delivery.
        let delivery = doc! {"$cond":[{"$isArray":"$delivery"},"$delivery",
        {"$cond":[{"$eq":[{"$type":"$delivery"},"object"]},["$delivery"],[]]}]};
        let update = vec![doc! {"$replaceWith":{"$cond":[
            {"$lt":[{"$size":&siblings}, MAX_ROUTES]},
            {"$mergeObjects":["$$ROOT",{"version":ObjectId::new(),"delivery":delivery,
                "bindings":{"$concatArrays":[siblings,[binding]]}}]},
            "$$ROOT"
        ]}}];
        match rows.update_one(guard, update).upsert(old.is_none()).await {
            Ok(result) if result.upserted_id.is_some() || result.modified_count == 1 => {
                return Ok(())
            }
            Ok(result) if result.matched_count == 1 => return Err(DATA),
            Ok(_) => continue,
            Err(e) if crate::store::duplicate_key(&e) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(DATA)
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
pub(crate) struct Candidate {
    pub task: String,
    pub id: String,
    pub event_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Delivery {
    pub candidate: Candidate,
    pub delivery_id: String,
    pub state: String,
    pub expires_at: i64,
}

#[derive(Deserialize)]
struct Receipt {
    action: String,
    result: Delivery,
}

#[derive(Deserialize)]
struct Work {
    #[serde(default)]
    session: String,
    #[serde(flatten)]
    delivery: Delivery,
}

#[derive(Deserialize)]
struct Snapshot {
    version: ObjectId,
    delivery: Vec<Work>,
    until: DateTime,
    now: DateTime,
    #[serde(default)]
    receipts: Vec<Receipt>,
    #[serde(default)]
    recent: Vec<String>,
    last: Option<String>,
    #[serde(default)]
    cursor: HashMap<String, String>,
}

// Only project the matching receipt. An account's full history never crosses the wire.
// verus-boundary 32048ef4bcdb22ed2fe24082f9de94423e9322ae9e827a3fc4597ab88bc02438 Read one account with MongoDB majority concern and project the request receipt or recent event keys and per-task cursor together with server time.
async fn read(app: &App, route: &Route, request: Option<&str>) -> Result<Option<Snapshot>> {
    let mut fields = doc! {"version":1, "delivery":1, "now":"$$NOW",
    "until":{"$first":{"$map":{"input":{"$filter":{"input":"$bindings","as":"b","cond":{"$and":[
        {"$eq":["$$b.session", &route.session]}, {"$eq":["$$b.generation", &route.generation]}
    ]}}},"as":"b","in":"$$b.until"}}}};
    if let Some(id) = request {
        fields.insert(
            "receipts",
            doc! {"$elemMatch":{"session":&route.session,"request":id}},
        );
    } else {
        fields.insert("recent", 1);
        fields.insert("last", 1);
        fields.insert("cursor", 1);
    }
    let row = app
        .store
        .durable_collection(COLLECTION)
        .find_one(doc! {"_id":&route.account})
        .projection(fields)
        .await?;
    row.map(|value| {
        let snapshot: Snapshot = deserialize_from_document(value).map_err(|_| DATA)?;
        if snapshot.until <= snapshot.now {
            return Err(DATA);
        }
        Ok(snapshot)
    })
    .transpose()
}

// verus-boundary 0f8e1587891c742f065b8acd4194be489647a58fd8d46bc8b7688c15e7c2e6b6 Decode the nonterminal delivery at the database observation time for a reconnecting session.
pub(super) async fn current(app: &App, route: &Route) -> Result<Option<Delivery>> {
    let Some(row) = read(app, route, None).await? else {
        return Ok(None);
    };
    Ok(row
        .delivery
        .into_iter()
        .find(|work| {
            work.session == route.session
                && work.delivery.expires_at > row.now.timestamp_millis() / 1000
                && matches!(
                    work.delivery.state.as_str(),
                    "offered" | "received" | "accepted"
                )
        })
        .map(|work| work.delivery))
}

// verus-boundary 8e3172b937dbacb9cc51eb87d06ff65e837cbf8f284f65e9010ffc28052f4b6a Decode the accepted round and phase from the account's live MongoDB delivery.
pub(crate) async fn preferred_review(app: &App, account: &str) -> Result<Option<(String, String)>> {
    let mut rows = app
        .store
        .durable_collection(COLLECTION)
        .aggregate([
            doc! {"$match":{"_id":account}},
            doc! {"$unwind":"$delivery"},
            doc! {"$match":{"delivery.state":"accepted","delivery.candidate.task":"review",
            "$expr":{"$gt":["$delivery.expiresAt",{"$divide":[{"$toLong":"$$NOW"},1000]}]}}},
            doc! {"$replaceWith":"$delivery"},
        ])
        .await?;
    let Some(row) = rows.try_next().await? else {
        return Ok(None);
    };
    let d: Delivery = deserialize_from_document(row).map_err(|_| DATA)?;
    let id = d.candidate.id;
    match d.candidate.event_id.strip_prefix(&format!("review:{id}:")) {
        Some(phase @ ("pending" | "adjudicating")) => Ok(Some((id, phase.to_owned()))),
        _ => Ok(None),
    }
}

// verus-boundary 1fc17a67d500f9685a545185b4b62fb8f850bd7280b4b51a6acd7f01a81efcac Create the MongoDB index for the active delivery aggregation.
pub(crate) async fn prepare(app: &App) -> Result<()> {
    let index = mongodb::IndexModel::builder()
        .keys(doc! {
            "delivery.candidate.event_id":1, "delivery.state":1, "delivery.expiresAt":1
        })
        .build();
    app.store
        .durable_collection(COLLECTION)
        .create_index(index)
        .await?;
    Ok(())
}

// verus-boundary 82ba4ce84933b0932d42246ee5f911fa480dd2b814a0530e6d693088d23a9408 Group MongoDB delivery counts by candidate at the database observation time.
async fn active_counts(app: &App, ids: &[&str]) -> Result<HashMap<String, u64>> {
    let mut loads = HashMap::new();
    if ids.len() <= 1 {
        return Ok(loads);
    }
    let released = super::observation::inactive_deliveries(app).await;
    let mut cursor = app
        .store
        .durable_collection(COLLECTION)
        .aggregate([
            doc! {"$match":{"delivery.candidate.event_id":{"$in":ids.to_vec()}}},
            doc! {"$unwind":"$delivery"},
            doc! {"$match":{
                "delivery.candidate.event_id":{"$in":ids.to_vec()},
                "delivery.deliveryId":{"$nin":released},
                "delivery.state":{"$in":["offered","received","accepted"]},
                "$expr":{"$gt":["$delivery.expiresAt",{"$divide":[{"$toLong":"$$NOW"},1000]}]}
            }},
            doc! {"$group":{"_id":"$delivery.candidate.event_id","count":{"$sum":1_i64}}},
        ])
        .max_time(Duration::from_secs(3))
        .await?;
    while let Some(row) = cursor.try_next().await? {
        loads.insert(
            row.get_str("_id").map_err(|_| DATA)?.to_owned(),
            row.get("count")
                .and_then(|n| n.as_i64().or_else(|| n.as_i32().map(i64::from)))
                .ok_or(DATA)? as u64,
        );
    }
    Ok(loads)
}

#[cfg(test)]
pub(crate) fn test_route(account: &str) -> Route {
    Route {
        account: account.into(),
        session: "test".into(),
        generation: "first".into(),
    }
}

#[cfg(test)]
pub(crate) async fn offer(
    app: &App,
    account: &str,
    choices: &[Candidate],
) -> Result<Option<Delivery>> {
    let route = test_route(account);
    register(app, &route, async || Ok(900_000)).await?;
    fenced_offer(app, &route, choices, DateTime::MAX).await
}

// verus-boundary 64e65f2e72f235c7da9588ec877fa19031dd5c1b620ae25b3f2a512cf2638e65 Apply research_candidate_allowed, research_rank and research_position to the eligible choices and store one MongoDB delivery under owner deadline and account version guards.
pub(super) async fn fenced_offer(
    app: &App,
    route: &Route,
    choices: &[Candidate],
    until: DateTime,
) -> Result<Option<Delivery>> {
    let rows = app.store.durable_collection(COLLECTION);
    for _ in 0..RETRIES {
        let row = read(app, route, None).await?.ok_or(DATA)?;
        let active: Vec<_> = row
            .delivery
            .iter()
            .filter(|work| {
                work.delivery.expires_at > row.now.timestamp_millis() / 1000
                    && matches!(
                        work.delivery.state.as_str(),
                        "offered" | "received" | "accepted"
                    )
            })
            .collect();
        if let Some(existing) = active.iter().find(|work| work.session == route.session) {
            return Ok(Some(existing.delivery.clone()));
        }
        if active.len() >= MAX_ROUTES as usize {
            return Ok(None);
        }
        let reviewing = active
            .iter()
            .any(|work| work.delivery.candidate.task == "review");
        let order = ["review", "revision", "discovery", "proof"];
        let last = row.last.as_deref();
        let previous = order.iter().position(|t| Some(*t) == last).unwrap_or(3);
        let mut tasks = [0, 1, 2, 3];
        tasks.sort_by_key(|&i| runtime_policy::research_rank(i, previous));
        let eligible = |c: &Candidate| {
            runtime_policy::research_candidate_allowed(
                row.recent.contains(&c.event_id),
                active
                    .iter()
                    .any(|work| work.delivery.candidate.event_id == c.event_id),
                c.task == "review",
                reviewing,
                c.task == "discovery",
                row.cursor.get("discovery") == Some(&c.event_id),
            )
        };
        let Some(task) = tasks
            .into_iter()
            .map(|i| order[i])
            .find(|task| choices.iter().any(|c| c.task == *task && eligible(c)))
        else {
            return Ok(None);
        };
        let last = row.cursor.get(task);
        let at = last.and_then(|event| choices.iter().position(|c| c.event_id == *event));
        let pool: Vec<_> = choices
            .iter()
            .enumerate()
            .filter(|(_, c)| c.task == task && eligible(c))
            .collect();
        let ids: Vec<_> = pool.iter().map(|(_, c)| c.event_id.as_str()).collect();
        let loads = active_counts(app, &ids).await?;
        let (_, candidate) = pool
            .into_iter()
            .min_by_key(|(i, c)| {
                runtime_policy::research_position(
                    loads.get(&c.event_id).copied().unwrap_or(0),
                    *i,
                    at,
                )
            })
            .ok_or(DATA)?;
        let guard = doc! {"_id":&route.account,"version":row.version,
        "$expr":{"$lt":["$$NOW",until.min(row.until)]}};
        let delivery_id = Uuid::new_v4().to_string();
        let expires = doc! {"$add":[7200_i64,{"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000]}}]};
        let delivery = doc! {
            "candidate":{"$literal":serialize_to_document(candidate).map_err(|_| DATA)?},
            "session":&route.session, "deliveryId":&delivery_id, "state":"offered", "expiresAt":&expires
        };
        let offered = doc! {"id":delivery_id, "task":&candidate.task, "kind":"offered",
        "at":"$$NOW", "due":{"$multiply":[expires,1000_i64]}};
        let keep: Vec<_> = active
            .iter()
            .map(|work| work.delivery.delivery_id.as_str())
            .collect();
        let update = vec![doc! {"$set":{
                "delivery":{"$concatArrays":[{"$filter":{"input":"$delivery","as":"d",
                    "cond":{"$in":["$$d.deliveryId",keep]}}},[delivery]]},"version":ObjectId::new(),
                "dispatchEvents":{"$slice":[{"$concatArrays":[
                    {"$ifNull":["$dispatchEvents",[]]}, [offered]]},-super::history::LIMIT]},
                "cursor":{"$mergeObjects":["$cursor",{task:{"$literal":&candidate.event_id}}]}
        }}];
        if let Some(saved) = rows
            .find_one_and_update(guard, update)
            .return_document(mongodb::options::ReturnDocument::After)
            .projection(doc! {"work":{"$last":"$delivery"}})
            .await?
        {
            return Ok(Some(
                deserialize_from_document(saved.get_document("work").map_err(|_| DATA)?.clone())
                    .map_err(|_| DATA)?,
            ));
        }
        if row.now >= until {
            return Err(DATA);
        }
    }
    Err(DATA)
}

// verus-boundary d6cf327d2988f21477a84f7da6e656b9655e294d0278a5a7e7e428b7da194454 Reconcile a stored request receipt or atomically write the research_transition result and receipt under MongoDB version and time guards.
pub(crate) async fn apply(
    app: &App,
    route: &Route,
    request: &str,
    delivery: &str,
    action: &str,
) -> Result<std::result::Result<Delivery, &'static str>> {
    let rows = app.store.durable_collection(COLLECTION);
    // Only retry a definite lost compare-and-swap. Other sessions can advance
    // this account's version without changing this route's work.
    for _ in 0..RETRIES {
        let Some(row) = read(app, route, Some(request)).await? else {
            return Ok(Err("unknown_delivery"));
        };
        if let Some(saved) = row.receipts.into_iter().next() {
            return Ok(
                if saved.action == action && saved.result.delivery_id == delivery {
                    Ok(saved.result)
                } else {
                    Err("request_conflict")
                },
            );
        }
        let Some(work) = row
            .delivery
            .into_iter()
            .find(|work| work.session == route.session)
        else {
            return Ok(Err("unknown_delivery"));
        };
        let mut result = work.delivery;
        if result.delivery_id != delivery {
            return Ok(Err("unknown_delivery"));
        }
        if result.expires_at <= row.now.timestamp_millis() / 1000 {
            return Ok(Err("expired"));
        }
        if !runtime_policy::research_transition(
            result.state == "offered",
            result.state == "received",
            result.state == "accepted",
            action == "received",
            action == "accept",
            action == "skip",
            action == "complete",
        ) {
            return Ok(Err("invalid_state"));
        }
        result.state = match action {
            "received" => "received",
            "accept" => "accepted",
            "skip" => "skipped",
            "complete" => "completed",
            _ => return Ok(Err("invalid_state")),
        }
        .into();
        let receipt = doc! {"session":&route.session,"request":request,"action":action,"result":serialize_to_document(&result).map_err(|_| DATA)?};
        let mut set = doc! {"delivery.$.state":&result.state,"version":ObjectId::new()};
        let mut push = doc! {"receipts":{"$each":[receipt],"$slice":-RECEIPTS}};
        push.insert(
            "dispatchEvents",
            super::history::push(doc! {
                "id":delivery,"task":&result.candidate.task,"kind":&result.state,"at":row.now
            }),
        );
        if matches!(action, "skip" | "complete") {
            set.insert("last", &result.candidate.task);
            push.insert(
                "recent",
                doc! {"$each":[&result.candidate.event_id],"$slice":-HISTORY},
            );
        }
        let due = DateTime::from_millis(result.expires_at.checked_mul(1000).ok_or(DATA)?);
        let guard = doc! {"_id":&route.account,"version":row.version,
        "delivery":{"$elemMatch":{"session":&route.session,"deliveryId":delivery}},
        "$expr":{"$lt":["$$NOW",due.min(row.until)]}};
        let update = rows
            .update_one(guard, doc! {"$set":set,"$push":push})
            .await?;
        if update.matched_count == 1 {
            return Ok(Ok(result));
        }
    }
    Err(DATA)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::tests::{defaults, mongo_fixture};
    use crate::Application;

    fn item(task: &str, id: &str) -> Candidate {
        Candidate {
            task: task.into(),
            id: id.into(),
            event_id: format!("{task}:{id}"),
        }
    }

    #[test]
    fn a_busy_review_slot_and_seen_daily_batch_still_allow_new_proofs() {
        use runtime_policy::research_candidate_allowed as allowed;
        assert!(allowed(false, false, false, true, false, true));
        assert!(!allowed(true, false, false, false, false, false));
        assert!(!allowed(false, true, false, false, false, false));
        assert!(!allowed(false, false, true, true, false, false));
        assert!(!allowed(false, false, false, false, true, true));
        assert!(allowed(false, false, true, false, false, true));
        assert!(allowed(false, false, false, true, true, false));
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn legacy_work_stays_private_and_full_accounts_can_replace_a_route() {
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let route = test_route("same");
        let rows = app.store.durable_collection(COLLECTION);
        let choices = [item("proof", "old"), item("proof", "new")];
        let legacy = Delivery {
            delivery_id: "legacy".into(),
            state: "offered".into(),
            candidate: choices[0].clone(),
            expires_at: DateTime::now().timestamp_millis() / 1000 + 3600,
        };
        rows.insert_one(doc! {"_id":&route.account,"version":ObjectId::new(),
        "delivery":serialize_to_document(&legacy).unwrap()})
            .await
            .unwrap();
        register(&app, &route, async || Ok(900_000)).await.unwrap();
        assert!(current(&app, &route).await.unwrap().is_none());
        assert_eq!(
            apply(&app, &route, "r", "legacy", "received")
                .await
                .unwrap(),
            Err("unknown_delivery")
        );
        let next = fenced_offer(&app, &route, &choices, DateTime::MAX)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(next.candidate, choices[1]);
        let bindings: Vec<_> = (1..MAX_ROUTES)
            .map(|i| {
                doc! {
                    "session":i.to_string(), "generation":"current", "until":DateTime::MAX
                }
            })
            .collect();
        rows.update_one(
            doc! {"_id":&route.account},
            doc! {"$push":{"bindings":{"$each":bindings}}},
        )
        .await
        .unwrap();
        let extra = Route {
            session: "extra".into(),
            ..route.clone()
        };
        assert!(register(&app, &extra, async || Ok(900_000)).await.is_err());
        let replacement = Route {
            generation: "new".into(),
            ..route.clone()
        };
        assert!(register(&app, &replacement, async || Ok(0)).await.is_err());
        assert_eq!(current(&app, &route).await.unwrap(), Some(next.clone()));
        register(&app, &replacement, async || Ok(900_000))
            .await
            .unwrap();
        assert_eq!(current(&app, &replacement).await.unwrap(), Some(next));
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn sibling_routes_share_an_account_but_not_work_or_receipts() {
        let (env, db) = mongo_fixture().await;
        let a = Application::new(defaults(), &env).await.unwrap();
        let b = Application::new(defaults(), &env).await.unwrap();
        let left = test_route("same");
        let right = Route {
            session: "right".into(),
            ..left.clone()
        };
        let choices = [item("proof", "p"), item("proof", "q")];
        let (x, y) = tokio::join!(
            register(&a, &left, async || Ok(900_000)),
            register(&b, &right, async || Ok(900_000))
        );
        x.unwrap();
        y.unwrap();
        let (x, y) = tokio::join!(
            fenced_offer(&a, &left, &choices, DateTime::MAX),
            fenced_offer(&b, &right, &choices, DateTime::MAX)
        );
        let x = x.unwrap().unwrap();
        let y = y.unwrap().unwrap();
        assert_ne!(x.delivery_id, y.delivery_id);
        assert_ne!(x.candidate, y.candidate);
        assert_eq!(
            apply(&a, &left, "foreign", &y.delivery_id, "received")
                .await
                .unwrap(),
            Err("unknown_delivery")
        );
        let (one, two) = tokio::join!(
            apply(&a, &left, "same", &x.delivery_id, "received"),
            apply(&b, &right, "same", &y.delivery_id, "received")
        );
        let one = one.unwrap().unwrap();
        let two = two.unwrap().unwrap();
        assert_eq!(one.delivery_id, x.delivery_id);
        assert_eq!(two.delivery_id, y.delivery_id);
        let resumed = Route {
            generation: "replacement".into(),
            ..left.clone()
        };
        register(&b, &resumed, async || Ok(900_000)).await.unwrap();
        assert!(apply(&a, &left, "stale", &x.delivery_id, "accept")
            .await
            .is_err());
        assert!(fenced_offer(&a, &left, &choices, DateTime::MAX)
            .await
            .is_err());
        assert_eq!(
            apply(&b, &resumed, "same", &x.delivery_id, "received")
                .await
                .unwrap(),
            Ok(one.clone())
        );
        assert_eq!(current(&b, &resumed).await.unwrap(), Some(one));
        assert_eq!(current(&a, &right).await.unwrap(), Some(two));
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn review_and_daily_discovery_are_shared_by_sibling_routes() {
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let first = test_route("same");
        let sibling = Route {
            session: "second".into(),
            ..first.clone()
        };
        let third = Route {
            session: "third".into(),
            ..first.clone()
        };
        let choices = [
            item("review", "r1"),
            item("review", "r2"),
            item("discovery", "day"),
        ];
        for route in [&first, &sibling, &third] {
            register(&app, route, async || Ok(900_000)).await.unwrap();
        }
        let review = fenced_offer(&app, &first, &choices, DateTime::MAX)
            .await
            .unwrap()
            .unwrap();
        let daily = fenced_offer(&app, &sibling, &choices, DateTime::MAX)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(review.candidate, choices[0]);
        assert_eq!(daily.candidate, choices[2]);
        assert!(fenced_offer(&app, &third, &choices, DateTime::MAX)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            apply(&app, &sibling, "skip", &daily.delivery_id, "received")
                .await
                .unwrap()
                .unwrap()
                .state,
            "received"
        );
        apply(&app, &sibling, "done", &daily.delivery_id, "skip")
            .await
            .unwrap()
            .unwrap();
        assert!(fenced_offer(&app, &third, &choices, DateTime::MAX)
            .await
            .unwrap()
            .is_none());
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn one_offer_and_original_ack_survive_reconnection_and_competing_writes() {
        let (env, db) = mongo_fixture().await;
        let a = Application::new(defaults(), &env).await.unwrap();
        let b = Application::new(defaults(), &env).await.unwrap();
        let choices = [
            item("proof", "p"),
            item("revision", "r"),
            item("revision", "s"),
        ];
        let (left, right) =
            tokio::join!(offer(&a, "owner", &choices), offer(&b, "owner", &choices));
        let first = left.unwrap().unwrap();
        assert_eq!(right.unwrap().unwrap(), first);
        assert_eq!(first.state, "offered");
        assert_eq!(first.candidate, choices[1]);
        assert!(Uuid::parse_str(&first.delivery_id).is_ok());
        assert!(first.expires_at > crate::identity::now() as i64);
        let id = &first.delivery_id;
        let owner = test_route("owner");
        let other = test_route("other");
        assert_eq!(
            apply(&a, &owner, "one", id, "accept").await.unwrap(),
            Err("invalid_state")
        );
        assert_eq!(current(&b, &owner).await.unwrap(), Some(first.clone()));
        assert_eq!(current(&a, &other).await.unwrap(), None);
        assert_eq!(
            apply(&b, &other, "one", id, "received").await.unwrap(),
            Err("unknown_delivery")
        );
        let got = apply(&a, &owner, "one", id, "received")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got.state, "received");
        assert_eq!(
            apply(&b, &owner, "one", id, "skip").await.unwrap(),
            Err("request_conflict")
        );
        assert_eq!(
            apply(&b, &owner, "two", id, "complete").await.unwrap(),
            Err("invalid_state")
        );
        let accepted = apply(&a, &owner, "two", id, "accept")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(accepted.state, "accepted");
        let (complete, skip) = tokio::join!(
            apply(&a, &owner, "three", id, "complete"),
            apply(&b, &owner, "four", id, "skip")
        );
        match (complete.unwrap(), skip.unwrap()) {
            (Ok(r), Err("invalid_state")) => assert_eq!(r.state, "completed"),
            (Err("invalid_state"), Ok(r)) => assert_eq!(r.state, "skipped"),
            conflict => panic!("unexpected competing terminal actions {conflict:?}"),
        }
        assert_eq!(current(&b, &owner).await.unwrap(), None);
        let next = offer(&b, "owner", &choices).await.unwrap().unwrap();
        assert_eq!(next.candidate, choices[0]);
        assert_eq!(
            apply(&b, &owner, "one", id, "received").await.unwrap(),
            Ok(got)
        );
        assert_eq!(
            apply(&b, &owner, "two", &next.delivery_id, "accept")
                .await
                .unwrap(),
            Err("request_conflict")
        );
        assert_eq!(current(&a, &owner).await.unwrap(), Some(next));
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn expiry_and_recent_skips_are_distinct_from_empty_or_unknown_work() {
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let scope = [item("revision", "test")];
        let original = offer(&app, "a", &scope).await.unwrap().unwrap();
        let owner = test_route("a");
        db.collection::<mongodb::bson::Document>(COLLECTION)
            .update_one(
                doc! {"_id":"a"},
                doc! {"$set":{"delivery.0.expiresAt":0_i64}},
            )
            .await
            .unwrap();
        assert_eq!(current(&app, &owner).await.unwrap(), None);
        assert_eq!(
            apply(&app, &owner, "one", &original.delivery_id, "received")
                .await
                .unwrap(),
            Err("expired")
        );
        let next = offer(&app, "a", &scope).await.unwrap().unwrap();
        assert_ne!(original.delivery_id, next.delivery_id);
        let id = &next.delivery_id;
        assert_eq!(
            apply(&app, &owner, "r", id, "received")
                .await
                .unwrap()
                .unwrap()
                .state,
            "received"
        );
        assert_eq!(
            apply(&app, &owner, "s", id, "skip")
                .await
                .unwrap()
                .unwrap()
                .state,
            "skipped"
        );
        assert_eq!(offer(&app, "a", &scope).await.unwrap(), None);
        assert_eq!(
            offer(&app, "b", &scope).await.unwrap().unwrap().candidate,
            scope[0]
        );
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn spread_one_hundred_offers_and_resume_each_original() {
        let (env, db) = mongo_fixture().await;
        let a = Application::new(defaults(), &env).await.unwrap();
        let b = Application::new(defaults(), &env).await.unwrap();
        prepare(&a).await.unwrap();
        let choices: Vec<_> = (0..100).map(|i| item("proof", &i.to_string())).collect();
        let started = std::time::Instant::now();
        for (index, expected) in choices.iter().enumerate() {
            let owner = format!("owner-{index}");
            let first = offer(&a, &owner, &choices).await.unwrap().unwrap();
            assert_eq!(&first.candidate, expected);
            assert_eq!(offer(&b, &owner, &choices).await.unwrap(), Some(first));
        }
        println!(
            "proof_accounts=100 unique=100 resumed=100 elapsed_ms={}",
            started.elapsed().as_millis()
        );
        assert!(offer(&b, "collaborator", &choices).await.unwrap().is_some());
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn cursor_survives_history_eviction_and_old_documents() {
        let (env, db) = mongo_fixture().await;
        let a = Application::new(defaults(), &env).await.unwrap();
        let b = Application::new(defaults(), &env).await.unwrap();
        let choices: Vec<_> = (0..100).map(|i| item("revision", &i.to_string())).collect();
        let rows = a.store.durable_collection(COLLECTION);
        let owner = test_route("a");
        for (i, expected) in choices.iter().enumerate() {
            let app = if i % 2 == 0 { &a } else { &b };
            let delivery = offer(app, "a", &choices).await.unwrap().unwrap();
            assert_eq!(&delivery.candidate, expected);
            if i == 0 {
                rows.update_one(doc! {"_id":"a"}, doc! {"$unset":{"cursor":1}})
                    .await
                    .unwrap();
                assert_eq!(current(&b, &owner).await.unwrap(), Some(delivery.clone()));
            }
            for action in ["received", "skip"] {
                apply(
                    app,
                    &owner,
                    &format!("{i}-{action}"),
                    &delivery.delivery_id,
                    action,
                )
                .await
                .unwrap()
                .unwrap();
            }
        }
        let row = rows.find_one(doc! {"_id":"a"}).await.unwrap().unwrap();
        assert_eq!(row.get_array("recent").unwrap().len(), HISTORY as usize);
        assert_eq!(row.get_array("receipts").unwrap().len(), RECEIPTS as usize);
        assert_eq!(row.get_document("cursor").unwrap().len(), 1);
        assert_eq!(
            offer(&b, "a", &choices).await.unwrap().unwrap().candidate,
            choices[0]
        );
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn expired_dispatcher_cannot_insert_or_replace_and_discovery_is_per_day() {
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let scope = [item("discovery", "20000")];
        let rows = app.store.durable_collection(COLLECTION);
        let expired = DateTime::from_millis(0);
        let owner = test_route("a");
        assert!(fenced_offer(&app, &owner, &scope, expired).await.is_err());
        assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 0);
        for account in ["a", "b"] {
            assert_eq!(
                offer(&app, account, &scope)
                    .await
                    .unwrap()
                    .unwrap()
                    .candidate,
                scope[0]
            );
        }
        rows.update_one(
            doc! {"_id":"a"},
            doc! {"$set":{"delivery.0.expiresAt":0_i64}},
        )
        .await
        .unwrap();
        assert_eq!(offer(&app, "a", &scope).await.unwrap(), None);
        let next = [item("discovery", "20001")];
        assert!(fenced_offer(&app, &owner, &next, expired).await.is_err());
        assert_eq!(current(&app, &owner).await.unwrap(), None);
        assert_eq!(
            offer(&app, "a", &next).await.unwrap().unwrap().candidate,
            next[0]
        );
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn review_preference_requires_live_acceptance_and_matching_phase() {
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let mut reviews = [item("review", "first"), item("review", "second")];
        for c in &mut reviews {
            c.event_id.push_str(":adjudicating");
        }
        let first = offer(&app, "a", &reviews).await.unwrap().unwrap();
        let owner = test_route("a");
        assert_eq!(first.candidate, reviews[0]);
        assert_eq!(
            offer(&app, "b", &reviews).await.unwrap().unwrap().candidate,
            reviews[1]
        );
        assert_eq!(preferred_review(&app, "a").await.unwrap(), None);
        for action in ["received", "accept"] {
            apply(&app, &owner, action, &first.delivery_id, action)
                .await
                .unwrap()
                .unwrap();
        }
        assert_eq!(
            preferred_review(&app, "a").await.unwrap(),
            Some(("first".into(), "adjudicating".into()))
        );
        apply(&app, &owner, "s", &first.delivery_id, "skip")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(preferred_review(&app, "a").await.unwrap(), None);
        assert_eq!(
            offer(&app, "c", &reviews).await.unwrap().unwrap().candidate,
            reviews[0]
        );
        db.drop().await.unwrap();
    }
}
