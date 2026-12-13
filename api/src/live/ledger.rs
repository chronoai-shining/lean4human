//! One account document owns private delivery progress. Business receipts (including
//! review tickets) remain in their original collections.
use crate::{runtime_policy, ApiError, App, Result};
use axum::http::StatusCode;
use mongodb::bson::{
    deserialize_from_document, doc, oid::ObjectId, serialize_to_document, DateTime,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const COLLECTION: &str = "researchDeliveries";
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
}

// Only project the matching receipt. An account's full history never crosses the wire.
// verus-boundary 3416f982d890242eeeb2b87b35e023a246e33b881f40105f4e8f837475697551 Read one account with MongoDB majority concern and project the request receipt or recent event keys together with server time.
async fn read(app: &App, account: &str, request: Option<&str>) -> Result<Option<Snapshot>> {
    let mut fields = doc! {"version":1, "delivery":1, "now":"$$NOW"};
    if let Some(id) = request {
        fields.insert("receipts", doc! {"$elemMatch":{"request":id}});
    } else {
        fields.insert("recent", 1);
        fields.insert("last", 1);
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

// verus-boundary 43333d4f5244fcec762c7a8d0f59926fdde99d55024c05382784a673472f9603 Apply research_rank to the caller's eligible choices and conditionally write one versioned MongoDB delivery with a database-clock deadline.
pub(crate) async fn offer(
    app: &App,
    account: &str,
    choices: &[Candidate],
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
    let candidate = choices
        .iter()
        .filter(|c| !row.as_ref().is_some_and(|s| s.recent.contains(&c.event_id)))
        .filter_map(|c| {
            order
                .iter()
                .position(|t| *t == c.task)
                .map(|i| (runtime_policy::research_rank(i, previous), c))
        })
        .min_by_key(|(rank, _)| *rank);
    let Some((_, candidate)) = candidate else {
        return Ok(None);
    };
    let mut guard = doc! {"_id":account};
    if let Some(old) = &row {
        guard.insert("version", old.version);
    } else {
        guard.insert("version", doc! {"$exists":false});
    }
    let delivery = doc! {
        "candidate":{"$literal":serialize_to_document(candidate).map_err(|_| DATA)?},
        "deliveryId":Uuid::new_v4().to_string(), "state":"offered",
        "expiresAt":{"$add":[7200_i64,{"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000]}}]}
    };
    let update = vec![doc! {"$set":{"delivery":delivery,"version":ObjectId::new()}}];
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

// verus-boundary feec2c1f8c10d394a3eec931f712586d561cc9bf605a270de7cb9caca7add343 Reconcile a stored request receipt or atomically write the research_transition result and receipt under MongoDB version and time guards.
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
        let scope = [item("discovery", "20000")];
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
}
