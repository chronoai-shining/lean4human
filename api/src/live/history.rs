//! Bounded, private dispatch measurements. A delivery or ticket transition and
//! its marker share a single guarded document update. Attempts have no such
//! document and are measured separately, with a short best-effort deadline.
use crate::{runtime_policy::history_window, ApiError, App, Result};
use axum::http::StatusCode;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, DateTime, Document},
    options::IndexOptions,
    IndexModel,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

pub(crate) const LIMIT: i32 = 512;
const REQUESTS: &str = "researchRequests";
const DAY: i64 = 86_400_000;
// A two-hour offer issued before the reporting window may expire inside it.
const LOOKBACK: i64 = DAY + 7_200_000;
const DATA: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "dispatch_history_unavailable",
);

// verus-boundary 53089cc15cefc7b590690da0301c44ec8727802888c5566e4c87563418258182 Create MongoDB history, active delivery and request expiry indexes and a durable coverage marker.
pub(crate) async fn prepare(app: &App) -> Result<()> {
    for name in [super::ledger::COLLECTION, "papers", REQUESTS] {
        app.store
            .durable_collection(name)
            .create_index(
                IndexModel::builder()
                    .keys(doc! {"dispatchEvents.at":1})
                    .options(IndexOptions::builder().sparse(true).build())
                    .build(),
            )
            .await?;
    }
    // The scheduler index starts with the event ID. The monitor reads all events.
    app.store
        .durable_collection(super::ledger::COLLECTION)
        .create_index(
            IndexModel::builder()
                .keys(doc! {"delivery.state":1,"delivery.candidate.task":1,"delivery.expiresAt":1})
                .build(),
        )
        .await?;
    let requests = app.store.durable_collection(REQUESTS);
    requests
        .create_index(
            IndexModel::builder()
                .keys(doc! {"lastAttempt":1})
                .options(
                    IndexOptions::builder()
                        .expire_after(Duration::from_secs(86_400))
                        .build(),
                )
                .build(),
        )
        .await?;
    requests
        .update_one(
            doc! {"_id":"coverage"},
            vec![doc! {"$set":{"since":{"$ifNull":["$since","$$NOW"]}}}],
        )
        .upsert(true)
        .await?;
    Ok(())
}

// verus-boundary fb2b7c1bd08c934dbd956d53b57279070663b223372a335218baa5718bd1cc36 Serialize a capped MongoDB append for the guarded document update.
pub(crate) fn push(event: Document) -> Document {
    doc! {"$each":[event],"$slice":-LIMIT}
}

// verus-boundary 0dfce507027f8a317e239d30dc3feb9809e31c0b0e236dfa4a950047e44dd4cc Encode a scoped ticket retirement marker in the cancellation update.
pub(crate) fn cancel(account: Option<&str>, at: DateTime) -> Document {
    push(doc! {"kind":"cancel","at":at,"account":account})
}

// verus-boundary 0eb123dc4d891ca49cbd3fb0f96aa7c8bf52936999b014c965829a8318ded4ef Bound the separate attempt write and record a coverage gap when MongoDB fails.
pub(crate) async fn notice(app: &App, account: &str, kind: &str) {
    let requests = app.store.durable_collection(REQUESTS);
    let event = push(doc! {"at":DateTime::now(),"kind":kind});
    let record = requests
        .update_one(
            doc! {"_id":account},
            doc! {"$push":{"dispatchEvents":event},"$currentDate":{"lastAttempt":true}},
        )
        .upsert(true);
    if !matches!(
        tokio::time::timeout(Duration::from_millis(150), record).await,
        Ok(Ok(_))
    ) {
        summer::tracing::warn!(event = "research_request_observation_failed");
        let mark = requests.update_one(doc! {"_id":"coverage"}, doc! {"$currentDate":{"gap":true}});
        let _ = tokio::time::timeout(Duration::from_millis(50), mark).await;
    }
}

#[derive(Deserialize)]
struct Row {
    account: Option<String>,
    truncated: bool,
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Event {
    kind: String,
    at: DateTime,
    task: Option<String>,
    account: Option<String>,
    id: Option<String>,
    due: Option<i64>,
    close: Option<bool>,
}

#[derive(Default)]
struct Count {
    events: usize,
    accounts: HashSet<String>,
    last_at: Option<i64>,
}

#[derive(Default)]
struct Totals {
    counts: HashMap<String, Count>,
    accepted_offers: usize,
}

impl Totals {
    // verus-boundary c97ec25c5bed45527e8eafd01ba7467aa9421c296ac8905141b1c95486b87a1b Aggregate the observed count, distinct accounts and maximum event time in the local map.
    fn count(&mut self, kind: &str, account: &str, at: i64) {
        let c = self.counts.entry(kind.to_owned()).or_default();
        c.events += 1;
        c.accounts.insert(account.to_owned());
        c.last_at = c.last_at.max(Some(at));
    }

    // verus-boundary 89b41a40170d05f6eca97c50b85c6c6d79cfd6651bb068df405dbef9917de682 Serialize anonymous event and distinct-account totals as JSON.
    fn fields(&self, names: &[&str]) -> Value {
        let mut fields = json!({});
        for name in names {
            let n = self.counts.get(*name);
            fields[*name] = json!({
                "events": n.map_or(0, |c| c.events),
                "accounts": n.map_or(0, |c| c.accounts.len())
            });
        }
        fields
    }
}

struct Summary {
    now: i64,
    complete: bool,
    tasks: HashMap<String, Totals>,
}

impl Summary {
    // A document is one delivery account, one paper round or one HTTP account.
    // Markers are kept in commit order even when calls had overlapping start times.
    // verus-boundary a7a3d7056267ec5e39fae6f8d2bc1732c08998850c5609c2731b8d077fd27ae9 Decode commit-ordered MongoDB markers, applying history_window to events, acceptance cohorts and unclosed deadlines.
    fn fold(&mut self, row: Row) -> Result<()> {
        let now = self.now;
        let within = |at| history_window(now - DAY, at, now);
        self.complete &= !row.truncated;
        let mut open = HashMap::<&str, (&str, &str, i64, i64)>::new();
        for event in &row.events {
            let at = event.at.timestamp_millis();
            if at > now {
                continue;
            }
            let task = event.task.as_deref().unwrap_or("tickets");
            let account = event.account.as_deref().or(row.account.as_deref());
            let totals = self.tasks.entry(task.to_owned()).or_default();
            if event.kind != "cancel" && within(at) {
                totals.count(&event.kind, account.ok_or(DATA)?, at);
                if event.kind == "empty" {
                    totals.count("requests", account.ok_or(DATA)?, at);
                }
            }
            match event.kind.as_str() {
                "offered" | "issued" => {
                    open.insert(
                        event.id.as_deref().ok_or(DATA)?,
                        (task, account.ok_or(DATA)?, at, event.due.ok_or(DATA)?),
                    );
                }
                "accepted" if within(at) => {
                    if open
                        .get(event.id.as_deref().ok_or(DATA)?)
                        .is_some_and(|(_, _, issued, _)| within(*issued))
                    {
                        totals.accepted_offers += 1;
                    }
                }
                "completed" | "skipped" | "reports" => {
                    open.remove(event.id.as_deref().ok_or(DATA)?);
                }
                _ => (),
            }
            if event.kind == "cancel" || event.close == Some(true) {
                // Closing a round retires every other live ticket. A sanction
                // retires only the affected account. Past deadlines still count.
                open.retain(|_, (_, owner, _, due)| {
                    if *due <= at
                        || (event.kind == "cancel" && account.is_some_and(|k| k != *owner))
                    {
                        return true;
                    }
                    if within(at) {
                        totals.count("cancelled", owner, at);
                    }
                    false
                });
            }
        }
        for (_, (task, account, _, due)) in open {
            if within(due) {
                self.tasks
                    .entry(task.to_owned())
                    .or_default()
                    .count("expired", account, due);
            }
        }
        Ok(())
    }

    // verus-boundary 111eabf6fbbe9fda07794e2de8c14f1a8b4edc9adc0c030fd4806d12febf327f Serialize the coverage marker, four task summaries and ticket counts without account identifiers.
    fn render(mut self, since: Option<DateTime>) -> Result<Value> {
        let mut tasks = vec![];
        for task in ["review", "revision", "discovery", "proof"] {
            let totals = self.tasks.remove(task).unwrap_or_default();
            let mut summary = totals.fields(&[
                "offered",
                "received",
                "accepted",
                "completed",
                "skipped",
                "expired",
            ]);
            let issued = totals.counts.get("offered").map_or(0, |c| c.events);
            summary["task"] = json!(task);
            summary["acceptedOffers"] = json!(totals.accepted_offers);
            summary["acceptanceRate"] =
                json!((issued > 0).then(|| totals.accepted_offers as f64 / issued as f64));
            tasks.push(summary);
        }
        let tickets = self.tasks.remove("tickets").unwrap_or_default();
        let review = tickets.fields(&[
            "requests",
            "empty",
            "issued",
            "resumed",
            "reports",
            "expired",
            "cancelled",
        ]);
        let mut latest = json!({});
        for name in ["requests", "empty", "issued", "resumed", "reports"] {
            latest[name] = json!(tickets
                .counts
                .get(name)
                .and_then(|c| c.last_at)
                .map(|at| DateTime::from_millis(at).try_to_rfc3339_string())
                .transpose()
                .map_err(|_| DATA)?);
        }
        Ok(json!({
            "lastReviewAt":latest,
            "since": since.map(|d|d.try_to_rfc3339_string()).transpose().map_err(|_|DATA)?,
            "observedAt": DateTime::from_millis(self.now).try_to_rfc3339_string().map_err(|_|DATA)?,
            "windowSeconds": DAY / 1000, "complete":self.complete, "tasks":tasks,"review":review
        }))
    }
}

// verus-boundary 85c6db5678457612cd9e99066ee45d4154367a95896992379a44e61d5632d10f Read projected MongoDB events and coverage data with an indexed horizon and an operation deadline.
pub(crate) async fn read(app: &App) -> Result<Value> {
    let meta = app
        .store
        .durable_collection(REQUESTS)
        .find_one(doc! {"_id":"coverage"})
        .projection(doc! {"observed":"$$NOW","since":1,"gap":1})
        .await?;
    let meta = meta.unwrap_or_default();
    let now = meta
        .get_datetime("observed")
        .copied()
        .unwrap_or_else(|_| DateTime::now())
        .timestamp_millis();
    let since = meta.get_datetime("since").copied().ok();
    let mut summary = Summary {
        now,
        complete: since.is_some_and(|d| d.timestamp_millis() <= now - LOOKBACK)
            && !meta
                .get_datetime("gap")
                .is_ok_and(|d| d.timestamp_millis() > now - DAY),
        tasks: HashMap::new(),
    };
    for name in [super::ledger::COLLECTION, "papers", REQUESTS] {
        let start = DateTime::from_millis(now - LOOKBACK);
        let mut cursor = app.store.durable_collection(name)
            .clone_with_type::<Row>()
            .find(doc!{"dispatchEvents.at":{"$gte":start}})
            .projection(doc!{
                "_id":0,"account":if name=="papers" {mongodb::bson::Bson::Null} else {"$_id".into()},
                "truncated":{"$and":[{"$gte":[{"$size":"$dispatchEvents"},LIMIT]},
                    {"$gte":[{"$first":"$dispatchEvents.at"},start]}]},
                "events":{"$filter":{"input":"$dispatchEvents","as":"e","cond":{"$gte":["$$e.at",start]}}}
            })
            .max_time(Duration::from_secs(2))
            .await?;
        while let Some(row) = cursor.try_next().await? {
            summary.fold(row)?;
        }
    }
    summary.render(since)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::tests::{defaults, mongo_fixture};
    use crate::live::ledger;
    use crate::Application;
    use mongodb::bson::{deserialize_from_document, oid::ObjectId};

    #[test]
    fn cross_window_accepts_are_not_new_offers_and_timeouts_need_no_sweep() {
        let now = 2 * DAY;
        let date = DateTime::from_millis;
        let mut summary = Summary {
            now,
            complete: true,
            tasks: HashMap::new(),
        };
        let events = vec![
            doc! {"kind":"offered","task":"revision","at":date(DAY-5),"id":"old","due":DAY+1},
            doc! {"kind":"offered","task":"proof","at":date(DAY),"id":"previous","due":DAY+5},
            doc! {"kind":"accepted","task":"proof","at":date(DAY+1),"id":"previous"},
            doc! {"kind":"completed","task":"proof","at":date(DAY+2),"id":"previous"},
            doc! {"kind":"offered","task":"proof","at":date(DAY+3),"id":"x","due":DAY+8},
            doc! {"kind":"accepted","task":"proof","at":date(DAY+4),"id":"x"},
            doc! {"kind":"offered","task":"proof","at":date(DAY+9),"id":"y","due":now},
        ];
        summary
            .fold(Row {
                account: Some("a".into()),
                truncated: false,
                events: events
                    .into_iter()
                    .map(|e| deserialize_from_document(e).unwrap())
                    .collect(),
            })
            .unwrap();
        let formal = vec![
            doc! {"kind":"issued","account":"a","at":date(DAY+1),"id":"a","due":DAY+2},
            doc! {"kind":"issued","account":"b","at":date(DAY+1),"id":"b","due":DAY+4},
            doc! {"kind":"issued","account":"c","at":date(DAY+1),"id":"c","due":DAY+5},
            doc! {"kind":"reports","account":"c","at":date(DAY+3),"id":"c","close":true},
        ];
        summary
            .fold(Row {
                account: None,
                truncated: true,
                events: formal
                    .into_iter()
                    .map(|e| deserialize_from_document(e).unwrap())
                    .collect(),
            })
            .unwrap();
        for at in [now, DAY + 2, DAY, now + 1] {
            summary
                .fold(Row {
                    account: Some("private".into()),
                    truncated: false,
                    events: vec![
                        deserialize_from_document(doc! {"kind":"empty","at":date(at)}).unwrap(),
                    ],
                })
                .unwrap();
        }
        let value = summary.render(None).unwrap();
        assert_eq!(value["review"]["empty"]["events"], 2);
        assert_eq!(
            value["lastReviewAt"]["requests"],
            date(now).try_to_rfc3339_string().unwrap()
        );
        assert_eq!(
            value["lastReviewAt"]["empty"],
            value["lastReviewAt"]["requests"]
        );
        assert_eq!(
            value["lastReviewAt"]["reports"],
            date(DAY + 3).try_to_rfc3339_string().unwrap()
        );
        assert!(value["lastReviewAt"]["resumed"].is_null());
        assert!(!value.to_string().contains("private"));
        let proof = &value["tasks"][3];
        assert_eq!(proof["accepted"], json!({"events":2,"accounts":1}));
        assert_eq!(proof["acceptedOffers"], 1);
        assert_eq!(proof["acceptanceRate"], 0.5);
        assert_eq!(proof["expired"]["events"], 2);
        assert_eq!(value["tasks"][1]["offered"]["events"], 0);
        assert_eq!(value["tasks"][1]["expired"]["events"], 1);
        assert!(value["tasks"][0]["acceptanceRate"].is_null());
        for key in ["cancelled", "expired", "reports"] {
            assert_eq!(value["review"][key], json!({"events":1,"accounts":1}));
        }
        assert_eq!(value["complete"], false);
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn committed_transitions_survive_replay_and_claim_recovery() {
        let (env, db) = mongo_fixture().await;
        let a = Application::new(defaults(), &env).await.unwrap();
        let b = Application::new(defaults(), &env).await.unwrap();
        prepare(&a).await.unwrap();
        let proof = ledger::Candidate {
            task: "proof".into(),
            id: "p".into(),
            event_id: "proof:p".into(),
        };
        let offer = ledger::offer(&a, "alice", &[proof]).await.unwrap().unwrap();
        for action in ["received", "accept", "complete"] {
            for app in [&a, &b] {
                ledger::apply(app, "alice", action, &offer.delivery_id, action)
                    .await
                    .unwrap()
                    .unwrap();
            }
        }
        let (_, first) = tokio::join!(prepare(&b), read(&a));
        let first = first.unwrap();
        assert!(first["since"].is_string());
        assert_eq!(first["complete"], false);
        for field in ["offered", "received", "accepted", "completed"] {
            assert_eq!(first["tasks"][3][field], json!({"events":1,"accounts":1}));
        }
        assert_eq!(first["tasks"][3]["acceptanceRate"], 1.0);
        let id = ObjectId::new();
        let rounds = db.collection::<Document>("papers");
        rounds.insert_one(doc!{"_id":id,"title":"Test round","owner":"writer",
            "pointCount":0,"points":[],"sourceUrl":"https://example.org/test","sourceSha256":"a".repeat(64),
            "status":"pending","decisionSlot":"test","approvalThreshold":1,"reviewAuthors":["writer"]}).await.unwrap();
        for account in ["alice", "alice", "writer"] {
            crate::paper_dispatch::claim(&a, account).await.unwrap();
        }
        let result = read(&b).await.unwrap();
        assert_eq!(first["since"], result["since"]);
        assert_eq!(
            result["review"]["requests"],
            json!({"events":3,"accounts":2})
        );
        for field in ["issued", "resumed", "empty"] {
            assert_eq!(result["review"][field], json!({"events":1,"accounts":1}));
        }
        assert!(!result.to_string().contains("alice"));
        db.drop().await.unwrap();
    }
}
