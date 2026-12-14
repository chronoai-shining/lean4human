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

// verus-boundary 9290f47279f05847e5df57f77bfaca4963d06920350d64255839ab094a253455 Encode the original dispatch response as a bounded, anonymous claim_reply marker.
fn reply_marker(answer: &Result<Value>) -> (&'static str, &'static str) {
    use crate::runtime_policy::{claim_reply, ClaimReply};
    let value = answer.as_ref().ok();
    match claim_reply(
        value.is_some(),
        value.is_some_and(|v| {
            v["paper"].is_object() && v["assignmentId"].as_str().is_some_and(|id| !id.is_empty())
        }),
        value.is_some_and(|v| {
            v.get("assignmentId").is_none() && v.get("paper").is_some_and(Value::is_null)
        }),
        matches!(
            answer,
            Err(ApiError(
                StatusCode::FORBIDDEN,
                "paper_participation_restricted"
            ))
        ),
    ) {
        ClaimReply::Ticket => ("requests", "ticket"),
        ClaimReply::Empty => ("empty", "empty"),
        ClaimReply::Restricted => ("requests", "restricted"),
        ClaimReply::Unconfirmed => ("requests", "unconfirmed"),
    }
}

// verus-boundary 7641a7565c8d8fd1ebbb89367aa5c3497c9d5639a9c3b5f660412cebd4a806f9 Record one reply marker in the existing attempt document and return the original result.
pub(crate) async fn observe_claim(
    app: &App,
    account: &str,
    answer: Result<Value>,
) -> Result<Value> {
    let (kind, reply) = reply_marker(&answer);
    record(app, account, doc! {"kind":kind, "reply":reply}).await;
    answer
}

// verus-boundary bb4e4191f8c4cc0c161af60273f44c2761787a7af4c6959d0af2e425d4ad9c84 Append a ticket recovery observation to the original MongoDB attempt document.
pub(crate) async fn notice(app: &App, account: &str, kind: &str) {
    record(app, account, doc! {"kind":kind}).await;
}

// verus-boundary 3659b87d09222f18b7b314b0788437b090bf9db92ae8cbe9afa46fbd01fdffcd Bound the separate attempt write and record a coverage gap when MongoDB fails.
async fn record(app: &App, account: &str, mut marker: Document) {
    let requests = app.store.durable_collection(REQUESTS);
    marker.insert("at", DateTime::now());
    let event = push(marker);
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
    reply: Option<String>,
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

    // verus-boundary 57951b3b8fa6d58f12e4e6dd511ee3a58d5b55c7ada99de42b722568a1946a73 Serialize anonymous event counts, distinct accounts and optional BSON timestamps.
    fn fields(&self, names: &[&str]) -> Result<(Value, Value)> {
        let mut fields = json!({});
        let mut latest = json!({});
        for name in names {
            let n = self.counts.get(*name);
            latest[*name] = json!(n
                .and_then(|c| c.last_at)
                .map(|at| DateTime::from_millis(at).try_to_rfc3339_string())
                .transpose()
                .map_err(|_| DATA)?);
            fields[*name] = json!({
                "events": n.map_or(0, |c| c.events),
                "accounts": n.map_or(0, |c| c.accounts.len())
            });
        }
        Ok((fields, latest))
    }
}

struct Summary {
    now: i64,
    truncated: bool,
    tasks: HashMap<String, Totals>,
}

impl Summary {
    // A document is one delivery account, one paper round or one HTTP account.
    // Markers are kept in commit order even when calls had overlapping start times.
    // verus-boundary 3de012df72ddb7c07aa28baad8dd2de91cd26ed473b9fb9835268d77b72d048b Decode commit-ordered MongoDB markers, applying history_window to events, acceptance cohorts and unclosed deadlines.
    fn fold(&mut self, row: Row) -> Result<()> {
        let now = self.now;
        let within = |at| history_window(now - DAY, at, now);
        self.truncated |= row.truncated;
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
                } else if event.kind == "requests" {
                    let reply = event
                        .reply
                        .as_deref()
                        .filter(|name| matches!(*name, "ticket" | "restricted" | "unconfirmed"))
                        .unwrap_or("unclassified");
                    totals.count(reply, account.ok_or(DATA)?, at);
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

    // verus-boundary d5d0cfbe98aab92ca7405b0aeb5a05eafd2fcc580632b8cdf73f98c4c3fc36cc Serialize four task summaries and ticket outcomes using history_complete and MongoDB coverage fields.
    fn render(mut self, since: Option<DateTime>, gap: bool) -> Result<Value> {
        let warmup = since.is_none_or(|d| d.timestamp_millis() > self.now - LOOKBACK);
        let complete = crate::runtime_policy::history_complete(warmup, gap, self.truncated);
        let mut tasks = vec![];
        for task in ["review", "revision", "discovery", "proof"] {
            let totals = self.tasks.remove(task).unwrap_or_default();
            let (mut summary, latest) = totals.fields(&[
                "offered",
                "received",
                "accepted",
                "completed",
                "skipped",
                "expired",
            ])?;
            summary["lastEventAt"] = latest;
            let issued = totals.counts.get("offered").map_or(0, |c| c.events);
            summary["task"] = json!(task);
            summary["acceptedOffers"] = json!(totals.accepted_offers);
            summary["acceptanceRate"] =
                json!((issued > 0).then(|| totals.accepted_offers as f64 / issued as f64));
            tasks.push(summary);
        }
        let tickets = self.tasks.remove("tickets").unwrap_or_default();
        let (review, latest) = tickets.fields(&[
            "requests",
            "empty",
            "issued",
            "resumed",
            "reports",
            "expired",
            "cancelled",
        ])?;
        let (mut replies, times) = tickets.fields(&[
            "ticket",
            "empty",
            "restricted",
            "unconfirmed",
            "unclassified",
        ])?;
        for (key, count) in replies.as_object_mut().ok_or(DATA)? {
            count["lastAt"] = times[key.as_str()].clone();
        }
        Ok(json!({
            "claimReplies":replies,
            "lastReviewAt":latest,
            "windowStart": DateTime::from_millis(self.now - DAY).try_to_rfc3339_string().map_err(|_|DATA)?,
            "coverage":{"warmup":warmup,"gap":gap,"truncated":self.truncated},
            "since": since.map(|d|d.try_to_rfc3339_string()).transpose().map_err(|_|DATA)?,
            "observedAt": DateTime::from_millis(self.now).try_to_rfc3339_string().map_err(|_|DATA)?,
            "windowSeconds": DAY / 1000, "complete":complete, "tasks":tasks,"review":review
        }))
    }
}

// verus-boundary f3fc8991a043dc900af325dc3cf01bc1bbd8e7d5bf163cb25bad2c21430e87fa Read projected MongoDB events and coverage data with an indexed horizon and an operation deadline.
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
        truncated: false,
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
    let gap = meta
        .get_datetime("gap")
        .is_ok_and(|d| d.timestamp_millis() > now - DAY);
    summary.render(since, gap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::tests::{defaults, mongo_fixture};
    use crate::live::ledger;
    use crate::Application;
    use mongodb::bson::{deserialize_from_document, oid::ObjectId};

    #[test]
    fn marker_only_describes_the_dispatch_reply() {
        assert_eq!(
            reply_marker(&Ok(json!({"assignmentId":"private","paper":{}}))),
            ("requests", "ticket")
        );
        assert_eq!(reply_marker(&Ok(json!({"paper":null}))), ("empty", "empty"));
        assert_eq!(reply_marker(&Ok(json!({}))), ("requests", "unconfirmed"));
        assert_eq!(
            reply_marker(&Ok(json!({"paper":null,"assignmentId":"x"}))),
            ("requests", "unconfirmed")
        );
        assert_eq!(
            reply_marker(&Err(ApiError(
                StatusCode::FORBIDDEN,
                "paper_participation_restricted"
            ))),
            ("requests", "restricted")
        );
        assert_eq!(
            reply_marker(&Err(ApiError(StatusCode::FORBIDDEN, "other"))),
            ("requests", "unconfirmed")
        );
        assert_eq!(reply_marker(&Err(DATA)), ("requests", "unconfirmed"));
    }

    #[test]
    fn claim_replies_are_per_call_and_independent_of_committed_tickets() {
        let now = 2 * DAY;
        let mut summary = Summary {
            now,
            truncated: false,
            tasks: HashMap::new(),
        };
        let dt = DateTime::from_millis;
        let events = [
            doc! {"kind":"requests","at":dt(now-1),"reply":"ticket"},
            doc! {"kind":"requests","at":dt(now-2),"reply":"ticket"},
            doc! {"kind":"empty","at":dt(now-3)},
            doc! {"kind":"requests","at":dt(now-4),"reply":"restricted"},
            doc! {"kind":"requests","at":dt(now-5),"reply":"unconfirmed"},
            doc! {"kind":"requests","at":dt(now-6)},
            doc! {"kind":"requests","at":dt(now-7),"reply":"future"},
            doc! {"kind":"requests","at":dt(DAY),"reply":"ticket"},
            doc! {"kind":"resumed","at":dt(now-2)},
            doc! {"kind":"issued","at":dt(now-3),"id":"private","due":now+1},
        ];
        summary
            .fold(Row {
                account: Some("private".into()),
                truncated: false,
                events: events
                    .into_iter()
                    .map(|e| deserialize_from_document(e).unwrap())
                    .collect(),
            })
            .unwrap();
        let v = summary.render(None, false).unwrap();
        let outcomes = &v["claimReplies"];
        assert_eq!(
            outcomes["ticket"],
            json!({
                "events":2,"accounts":1,"lastAt":dt(now-1).try_to_rfc3339_string().unwrap()
            })
        );
        for name in ["empty", "restricted", "unconfirmed"] {
            assert_eq!(outcomes[name]["events"], 1);
        }
        assert_eq!(outcomes["unclassified"]["events"], 2);
        assert_eq!(v["review"]["requests"]["events"], 7);
        assert_eq!(v["review"]["issued"]["events"], 1);
        assert_eq!(v["review"]["resumed"]["events"], 1);
        assert!(!v.to_string().contains("private"));
    }

    #[test]
    fn cross_window_accepts_are_not_new_offers_and_timeouts_need_no_sweep() {
        let now = 2 * DAY;
        let date = DateTime::from_millis;
        let mut summary = Summary {
            now,
            truncated: false,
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
        let value = summary.render(None, false).unwrap();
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
        assert_eq!(
            proof["lastEventAt"]["expired"],
            date(now).try_to_rfc3339_string().unwrap()
        );
        assert_eq!(
            proof["lastEventAt"]["accepted"],
            date(DAY + 4).try_to_rfc3339_string().unwrap()
        );
        assert_eq!(value["tasks"][1]["lastEventAt"]["offered"], Value::Null);
        assert_eq!(
            value["lastReviewAt"]["expired"],
            date(DAY + 2).try_to_rfc3339_string().unwrap()
        );
        assert_eq!(
            value["lastReviewAt"]["cancelled"],
            date(DAY + 3).try_to_rfc3339_string().unwrap()
        );
        assert_eq!(
            value["windowStart"],
            date(DAY).try_to_rfc3339_string().unwrap()
        );
        assert_eq!(value["coverage"]["truncated"], true);
        assert_eq!(value["tasks"][1]["offered"]["events"], 0);
        assert_eq!(value["tasks"][1]["expired"]["events"], 1);
        assert!(value["tasks"][0]["acceptanceRate"].is_null());
        for key in ["cancelled", "expired", "reports"] {
            assert_eq!(value["review"][key], json!({"events":1,"accounts":1}));
        }
        assert_eq!(value["complete"], false);
    }

    #[test]
    fn complete_history_needs_the_expiry_lookback_and_no_other_gaps() {
        let now = 2 * DAY;
        for (age, gap, truncated, complete) in [
            (LOOKBACK, false, false, true),
            (LOOKBACK - 1, false, false, false),
            (LOOKBACK, true, false, false),
            (LOOKBACK, false, true, false),
        ] {
            let summary = Summary {
                now,
                truncated,
                tasks: HashMap::new(),
            };
            let value = summary
                .render(Some(DateTime::from_millis(now - age)), gap)
                .unwrap();
            assert_eq!(value["complete"], complete);
            assert_eq!(
                value["coverage"],
                json!({"warmup":age < LOOKBACK,"gap":gap,"truncated":truncated})
            );
            assert_eq!(value["tasks"][0]["lastEventAt"]["completed"], Value::Null);
        }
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
        let route = ledger::test_route("alice");
        for action in ["received", "accept", "complete"] {
            for app in [&a, &b] {
                ledger::apply(app, &route, action, &offer.delivery_id, action)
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
        assert_eq!(result["claimReplies"]["ticket"]["events"], 2);
        assert_eq!(result["claimReplies"]["ticket"]["accounts"], 1);
        assert_eq!(result["claimReplies"]["empty"]["events"], 1);
        assert_eq!(result["claimReplies"]["unclassified"]["events"], 0);
        assert!(!result.to_string().contains("alice"));
        db.drop().await.unwrap();
    }
}
