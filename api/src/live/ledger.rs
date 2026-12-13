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
struct Snapshot {
    version: ObjectId,
    delivery: Delivery,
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
// verus-boundary aa420e12de98ae7243388d4d3683e093198b871d2412ee2659d45bf958245ccd Read one account with MongoDB majority concern and project the request receipt or recent event keys and per-task cursor together with server time.
async fn read(app: &App, account: &str, request: Option<&str>) -> Result<Option<Snapshot>> {
    let mut fields = doc! {"version":1, "delivery":1, "now":"$$NOW"};
    if let Some(id) = request {
        fields.insert("receipts", doc! {"$elemMatch":{"request":id}});
    } else {
        fields.insert("recent", 1);
        fields.insert("last", 1);
        fields.insert("cursor", 1);
    }
    let row = app
        .store
        .durable_collection(COLLECTION)
        .find_one(doc! {"_id":account})
        .projection(fields)
        .await?;
    row.map(|value| deserialize_from_document(value).map_err(|_| DATA))
        .transpose()
}

// verus-boundary 81cfe1f9381885fbb7b532dcd1011d4af2da19902dbed0d5e7d766719d1bb922 Decode the nonterminal delivery at the database observation time for a reconnecting account.
pub(crate) async fn current(app: &App, account: &str) -> Result<Option<Delivery>> {
    let row = read(app, account, None).await?;
    Ok(row
        .filter(|row| {
            row.delivery.expires_at > row.now.timestamp_millis() / 1000
                && matches!(
                    row.delivery.state.as_str(),
                    "offered" | "received" | "accepted"
                )
        })
        .map(|row| row.delivery))
}

// verus-boundary c9443bd0e34a59117e3307672fbf4281598c32d56fcac79a25beb0a1fd39e759 Decode the accepted round and phase from the account's live MongoDB delivery.
pub(crate) async fn preferred_review(app: &App, account: &str) -> Result<Option<(String, String)>> {
    let Some(d) = current(app, account).await? else {
        return Ok(None);
    };
    if d.state != "accepted" || d.candidate.task != "review" {
        return Ok(None);
    }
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

// verus-boundary b9338bbe413107e1af7d3ba3fc1ebd59e8fe66a195ced716c29470e6bb0e5d97 Group MongoDB delivery counts by candidate at the database observation time.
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
pub(crate) async fn offer(
    app: &App,
    account: &str,
    choices: &[Candidate],
) -> Result<Option<Delivery>> {
    fenced_offer(app, account, choices, DateTime::MAX).await
}

// verus-boundary 8940260b249503d834a6b31314ac74c67e0ef852c8db705731c16f87d629b633 Apply research_rank and research_position to the eligible choices and store one MongoDB delivery under owner deadline and account version guards.
pub(crate) async fn fenced_offer(
    app: &App,
    account: &str,
    choices: &[Candidate],
    until: DateTime,
) -> Result<Option<Delivery>> {
    let rows = app.store.durable_collection(COLLECTION);
    let row = read(app, account, None).await?;
    if let Some(existing) = &row {
        if existing.delivery.expires_at > existing.now.timestamp_millis() / 1000
            && matches!(
                existing.delivery.state.as_str(),
                "offered" | "received" | "accepted"
            )
        {
            return Ok(Some(existing.delivery.clone()));
        }
    }
    let order = ["review", "revision", "discovery", "proof"];
    let last = row.as_ref().and_then(|s| s.last.as_deref());
    let previous = order.iter().position(|t| Some(*t) == last).unwrap_or(3);
    let mut tasks = [0, 1, 2, 3];
    tasks.sort_by_key(|&i| runtime_policy::research_rank(i, previous));
    let eligible = |c: &Candidate| {
        !row.as_ref().is_some_and(|s| {
            s.recent.contains(&c.event_id)
                || (c.task == "discovery"
                    && (s.cursor.get("discovery") == Some(&c.event_id)
                        || s.delivery.candidate.event_id == c.event_id))
        })
    };
    let Some(task) = tasks
        .into_iter()
        .map(|i| order[i])
        .find(|task| choices.iter().any(|c| c.task == *task && eligible(c)))
    else {
        return Ok(None);
    };
    let last = row.as_ref().and_then(|s| s.cursor.get(task));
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
            runtime_policy::research_position(loads.get(&c.event_id).copied().unwrap_or(0), *i, at)
        })
        .ok_or(DATA)?;
    let mut guard = doc! {"_id":account};
    if let Some(old) = &row {
        guard.insert("version", old.version);
    } else {
        guard.insert("version", doc! {"$exists":false});
    }
    let delivery_id = Uuid::new_v4().to_string();
    let expires = doc! {"$add":[7200_i64,{"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000]}}]};
    let delivery = doc! {
        "candidate":{"$literal":serialize_to_document(candidate).map_err(|_| DATA)?},
        "deliveryId":&delivery_id, "state":"offered", "expiresAt":&expires
    };
    let offered = doc! {"id":delivery_id, "task":&candidate.task, "kind":"offered",
    "at":"$$NOW", "due":{"$multiply":[expires,1000_i64]}};
    // An upsert cannot put $expr in its filter. Require an object replacement
    // even for the initial insert: a stale lease aborts the entire write.
    let update = vec![doc! {"$replaceWith":{"$cond":[
        {"$lt":["$$NOW",until]},
        {"$mergeObjects":["$$ROOT",{"delivery":delivery,"version":ObjectId::new(),
            "dispatchEvents":{"$slice":[{"$concatArrays":[
                {"$ifNull":["$dispatchEvents",[]]}, [offered]]},-super::history::LIMIT]},
            "cursor":{"$mergeObjects":["$cursor",{task:{"$literal":&candidate.event_id}}]}}]},
        null
    ]}}];
    let result = rows
        .find_one_and_update(guard, update)
        .upsert(row.is_none())
        .return_document(mongodb::options::ReturnDocument::After)
        .projection(doc! {"delivery":1})
        .await;
    match result {
        Ok(Some(row)) => Ok(Some(
            deserialize_from_document(row.get_document("delivery").map_err(|_| DATA)?.clone())
                .map_err(|_| DATA)?,
        )),
        Ok(None) => current(app, account).await,
        Err(error) if crate::store::duplicate_key(&error) => current(app, account).await,
        Err(error) => Err(error.into()),
    }
}

// verus-boundary fc71669f048ff82ac72e973651b3e7251cf31a93b0f9ef52f402d8469c8e189f Reconcile a stored request receipt or atomically write the research_transition result and receipt under MongoDB version and time guards.
pub(crate) async fn apply(
    app: &App,
    account: &str,
    request: &str,
    delivery: &str,
    action: &str,
) -> Result<std::result::Result<Delivery, &'static str>> {
    let rows = app.store.durable_collection(COLLECTION);
    // A lost compare-and-swap is a definite non-write. Reconcile the winner once.
    for _ in 0..2 {
        let Some(row) = read(app, account, Some(request)).await? else {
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
        let mut result = row.delivery;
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
        let receipt = doc! {"request":request,"action":action,"result":serialize_to_document(&result).map_err(|_| DATA)?};
        let mut set = doc! {"delivery.state":&result.state,"version":ObjectId::new()};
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
        let guard = doc! {"_id":account,"version":row.version,
        "$expr":{"$lt":["$$NOW", DateTime::from_millis(result.expires_at.checked_mul(1000).ok_or(DATA)?)]}};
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
        assert_eq!(
            apply(&a, "owner", "one", id, "accept").await.unwrap(),
            Err("invalid_state")
        );
        assert_eq!(current(&b, "owner").await.unwrap(), Some(first.clone()));
        assert_eq!(current(&a, "other").await.unwrap(), None);
        assert_eq!(
            apply(&b, "other", "one", id, "received").await.unwrap(),
            Err("unknown_delivery")
        );
        let got = apply(&a, "owner", "one", id, "received")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got.state, "received");
        assert_eq!(
            apply(&b, "owner", "one", id, "skip").await.unwrap(),
            Err("request_conflict")
        );
        assert_eq!(
            apply(&b, "owner", "two", id, "complete").await.unwrap(),
            Err("invalid_state")
        );
        let accepted = apply(&a, "owner", "two", id, "accept")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(accepted.state, "accepted");
        let (complete, skip) = tokio::join!(
            apply(&a, "owner", "three", id, "complete"),
            apply(&b, "owner", "four", id, "skip")
        );
        match (complete.unwrap(), skip.unwrap()) {
            (Ok(r), Err("invalid_state")) => assert_eq!(r.state, "completed"),
            (Err("invalid_state"), Ok(r)) => assert_eq!(r.state, "skipped"),
            conflict => panic!("unexpected competing terminal actions {conflict:?}"),
        }
        assert_eq!(current(&b, "owner").await.unwrap(), None);
        let next = offer(&b, "owner", &choices).await.unwrap().unwrap();
        assert_eq!(next.candidate, choices[0]);
        assert_eq!(
            apply(&b, "owner", "one", id, "received").await.unwrap(),
            Ok(got)
        );
        assert_eq!(
            apply(&b, "owner", "two", &next.delivery_id, "accept")
                .await
                .unwrap(),
            Err("request_conflict")
        );
        assert_eq!(current(&a, "owner").await.unwrap(), Some(next));
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn expiry_and_recent_skips_are_distinct_from_empty_or_unknown_work() {
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let scope = [item("revision", "test")];
        let original = offer(&app, "a", &scope).await.unwrap().unwrap();
        db.collection::<mongodb::bson::Document>(COLLECTION)
            .update_one(doc! {"_id":"a"}, doc! {"$set":{"delivery.expiresAt":0_i64}})
            .await
            .unwrap();
        assert_eq!(current(&app, "a").await.unwrap(), None);
        assert_eq!(
            apply(&app, "a", "one", &original.delivery_id, "received")
                .await
                .unwrap(),
            Err("expired")
        );
        let next = offer(&app, "a", &scope).await.unwrap().unwrap();
        assert_ne!(original.delivery_id, next.delivery_id);
        let id = &next.delivery_id;
        assert_eq!(
            apply(&app, "a", "r", id, "received")
                .await
                .unwrap()
                .unwrap()
                .state,
            "received"
        );
        assert_eq!(
            apply(&app, "a", "s", id, "skip")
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
        for (i, expected) in choices.iter().enumerate() {
            let app = if i % 2 == 0 { &a } else { &b };
            let delivery = offer(app, "a", &choices).await.unwrap().unwrap();
            assert_eq!(&delivery.candidate, expected);
            if i == 0 {
                rows.update_one(doc! {"_id":"a"}, doc! {"$unset":{"cursor":1}})
                    .await
                    .unwrap();
                assert_eq!(current(&b, "a").await.unwrap(), Some(delivery.clone()));
            }
            for action in ["received", "skip"] {
                apply(
                    app,
                    "a",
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
        assert!(fenced_offer(&app, "a", &scope, expired).await.is_err());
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
        rows.update_one(doc! {"_id":"a"}, doc! {"$set":{"delivery.expiresAt":0_i64}})
            .await
            .unwrap();
        assert_eq!(offer(&app, "a", &scope).await.unwrap(), None);
        let next = [item("discovery", "20001")];
        assert!(fenced_offer(&app, "a", &next, expired).await.is_err());
        assert_eq!(current(&app, "a").await.unwrap(), None);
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
        assert_eq!(first.candidate, reviews[0]);
        assert_eq!(
            offer(&app, "b", &reviews).await.unwrap().unwrap().candidate,
            reviews[1]
        );
        assert_eq!(preferred_review(&app, "a").await.unwrap(), None);
        for action in ["received", "accept"] {
            apply(&app, "a", action, &first.delivery_id, action)
                .await
                .unwrap()
                .unwrap();
        }
        assert_eq!(
            preferred_review(&app, "a").await.unwrap(),
            Some(("first".into(), "adjudicating".into()))
        );
        apply(&app, "a", "s", &first.delivery_id, "skip")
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
