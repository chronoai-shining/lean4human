//! Read-only observations for the deployment administrator.
use super::{coordinator::OWNER, dispatch::TASKS, history, ledger::COLLECTION, observation};
use crate::{
    publication_policy::assignment::{dispatch_offset, DISPATCH_PAGE_SIZE},
    runtime_policy::{research_intake, ResearchIntake},
    ApiError, App, Result, StatusCode,
};
use futures_util::TryStreamExt;
use mongodb::bson::{doc, DateTime};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, future::Future, time::Duration};
use utoipa::ToSchema;

const UNAVAILABLE: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "research_monitor_unavailable",
);
const STATES: [&str; 6] = [
    "waiting", "offered", "received", "accepted", "lost", "unknown",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Filters {
    page: Option<u32>,
    task: Option<String>,
    state: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Sample {
    /// Authenticated administrator, for browser account pinning.
    subject: String,
    observed_at: String,
    page: u32,
    page_size: i64,
    redispatch_enabled: bool,
    /// Self-declared sessions across both transports. Never infer an anonymous count by subtraction.
    presence: Option<Value>,
    /// Live authenticated subscriber counts by task, including overlapping subscriptions.
    subscribers: Option<Value>,
    /// Filtered, short-lived aliases. No account, session, ticket or delivery identifiers.
    subscriptions: Option<Subscriptions>,
    /// Global public candidates by task. Discovery is a single UTC daily batch.
    candidates: Option<Value>,
    /// Unexpired offered, received and accepted counts by task, including offline owners.
    deliveries: Option<Value>,
    /// Research scheduler lease as observed in MongoDB, independent of the review actor.
    scheduler: Option<Value>,
    /// Formal assignment actor and its owner-checked load.
    review_actor: Option<Value>,
    /// Active formal tasks and distinct holders.
    review: Option<Value>,
    /// Rolling 24 hour event and distinct-account counts. Incomplete coverage is explicitly marked.
    history: Option<Value>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct Subscriptions {
    observed_at: String,
    /// Global across filters. Only present when the Redis sample was read.
    intake: &'static str,
    state_counts: BTreeMap<&'static str, usize>,
    waiting_reasons: BTreeMap<String, usize>,
    online: usize,
    lost: usize,
    total: usize,
    rows: Vec<Session>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct Session {
    alias: String,
    tasks: Vec<String>,
    state: String,
    reason: String,
    heartbeat_at: Option<String>,
    decided_at: Option<String>,
    expires_at: Option<String>,
    task: Option<String>,
}

// verus-boundary c23fbb4b737945ca8198d1de49d29277587c7b9828d8797da9980c2a7a4fb783 Encode nullable Redis observation timestamps with the BSON RFC 3339 formatter.
fn stamp(seconds: Option<i64>) -> Option<String> {
    DateTime::from_millis(seconds?.checked_mul(1000)?)
        .try_to_rfc3339_string()
        .ok()
}

// verus-boundary 0684125a51c245d78feb67d587b115e2a04116248adb3455ee70938873cd6817 Convert the redacted Redis projection to global counts and research_intake before applying the requested page.
fn sessions(
    mut rows: Vec<observation::Row>,
    filters: &Filters,
    offset: usize,
) -> Result<(Value, Subscriptions)> {
    let mut counts = json!({});
    for task in TASKS {
        counts[task] = json!(rows
            .iter()
            .filter(|r| !matches!(r.state.as_str(), "lost" | "unknown")
                && r.tasks.iter().any(|t| t == task))
            .count());
    }
    let mut state_counts = BTreeMap::from(STATES.map(|state| (state, 0_usize)));
    let mut waiting_reasons = BTreeMap::new();
    for row in &rows {
        *state_counts
            .get_mut(row.state.as_str())
            .ok_or(UNAVAILABLE)? += 1;
        if row.state == "waiting" {
            *waiting_reasons.entry(row.reason.clone()).or_default() += 1;
        }
    }
    let lost = state_counts["lost"];
    let unknown = state_counts["unknown"];
    let online = rows.len() - lost - unknown;
    let intake = match research_intake(online, unknown, lost) {
        ResearchIntake::Online => "online",
        ResearchIntake::Unknown => "unknown",
        ResearchIntake::Lost => "lost",
        ResearchIntake::None => "none",
    };
    rows.retain(|r| {
        filters.state.as_ref().is_none_or(|s| s == &r.state)
            && filters.task.as_ref().is_none_or(|t| r.tasks.contains(t))
    });
    let total = rows.len();
    rows.sort_unstable_by(|a, b| a.alias.cmp(&b.alias));
    let rows = rows
        .into_iter()
        .skip(offset)
        .take(DISPATCH_PAGE_SIZE as usize)
        .map(|r| Session {
            alias: r.alias,
            tasks: r.tasks,
            state: r.state,
            reason: r.reason,
            task: r.task,
            heartbeat_at: stamp(r.heartbeat_at),
            decided_at: stamp(r.decided_at),
            expires_at: stamp(r.expires_at),
        })
        .collect();
    Ok((
        counts,
        Subscriptions {
            intake,
            state_counts,
            waiting_reasons,
            observed_at: DateTime::now()
                .try_to_rfc3339_string()
                .map_err(|_| UNAVAILABLE)?,
            online,
            lost,
            total,
            rows,
        },
    ))
}

// verus-boundary 1ea0742ac54bd835bf343e04e298d9cc54f6aeab610d0970f0951a165992c859 Count the candidate arrays returned by the shared public MongoDB snapshot.
async fn candidates(app: &App) -> Result<Value> {
    let (frame, _) = super::research_snapshot(app).await?;
    let count = |key: &str| frame[key].as_array().map(Vec::len).ok_or(UNAVAILABLE);
    Ok(
        json!({"review":count("papers")?,"revision":count("revisions")?,"proof":count("problems")?,"discovery":1}),
    )
}

// verus-boundary e520d5bc4f02d430384afed51bea11c164ecb60a5cb824daeb211f43a9789eaf Aggregate unexpired in-flight deliveries per session in MongoDB using the database clock.
async fn deliveries(app: &App) -> Result<Value> {
    let mut summary = json!({});
    for task in TASKS {
        summary[task] = json!({"offered":0,"received":0,"accepted":0});
    }
    let mut cursor = app.store.durable_collection(COLLECTION).aggregate([
        doc!{"$match":{"delivery.state":{"$in":["offered","received","accepted"]}}},
        doc!{"$unwind":"$delivery"},
        doc!{"$match":{"delivery.state":{"$in":["offered","received","accepted"]},
          "delivery.candidate.task":{"$in":TASKS.to_vec()},
          "$expr":{"$gt":["$delivery.expiresAt",{"$divide":[{"$toLong":"$$NOW"},1000]}]}}},
        doc!{"$group":{"_id":{"task":"$delivery.candidate.task","state":"$delivery.state"},"count":{"$sum":1_i64}}}
    ]).max_time(Duration::from_secs(3)).await?;
    while let Some(row) = cursor.try_next().await? {
        let id = row.get_document("_id").map_err(|_| UNAVAILABLE)?;
        let task = id.get_str("task").map_err(|_| UNAVAILABLE)?;
        let state = id.get_str("state").map_err(|_| UNAVAILABLE)?;
        summary[task][state] = json!(row.get_i64("count").map_err(|_| UNAVAILABLE)?);
    }
    Ok(summary)
}

// verus-boundary 4ee794e94fc7eb2c2e037f7e6eab72db96cf2a882e3f921ac4ba77dccb852099 Read the existing scheduler lease against MongoDB time without acquiring it.
async fn scheduler(app: &App) -> Result<Value> {
    let owner = app
        .store
        .durable_collection("researchDispatch")
        .find_one(doc! {"_id":OWNER})
        .projection(doc! {"until":1,"active":{"$gt":["$until","$$NOW"]}})
        .await?;
    let Some(owner) = owner else {
        return Ok(json!({"state":"unassigned","leaseUntil":null}));
    };
    let leased = owner.get_bool("active").map_err(|_| UNAVAILABLE)?;
    let until = owner
        .get_datetime("until")
        .map_err(|_| UNAVAILABLE)?
        .try_to_rfc3339_string()
        .map_err(|_| UNAVAILABLE)?;
    Ok(json!({"state":if leased{"leased"}else{"expired"},"leaseUntil":until}))
}

// verus-boundary 06567ee5fa62db23ab4cd5147c628486ef7df5f184c80310976a934f53e563b6 Bound the individual source read with Tokio and retain missing evidence as None.
async fn observe<T>(source: impl Future<Output = Result<T>>) -> Option<T> {
    tokio::time::timeout(Duration::from_secs(4), source)
        .await
        .ok()?
        .ok()
}

// verus-boundary 8ff7967637de02d4afbdea8e65dbffe4b9f62fb517b01acc676d89adae12e574 Join independent read-only samples and serialize available sources under the verified page offset.
pub(crate) async fn sample(
    app: &App,
    subject: String,
    filters: Filters,
    workload: impl Future<Output = Result<Value>>,
) -> Result<Sample> {
    let page = filters.page.unwrap_or(1);
    let invalid = crate::invalid("invalid_query");
    let offset = dispatch_offset(page).ok_or(invalid)?;
    if filters.task.as_deref().is_some_and(|v| !TASKS.contains(&v))
        || filters
            .state
            .as_deref()
            .is_some_and(|v| !STATES.contains(&v))
    {
        return Err(invalid);
    }
    let presence = async {
        let p = app
            .public_stats
            .redis()
            .ok_or(UNAVAILABLE)?
            .research_presence()
            .await
            .map_err(|_| UNAVAILABLE)?;
        Ok(
            json!({"online":p.online,"working":p.working,"waiting":p.waiting,"observedAt":p.observed_at}),
        )
    };
    let connections =
        async { sessions(observation::snapshot(app).await?, &filters, offset as usize) };
    let (presence, connections, candidates, deliveries, scheduler, review_actor, review, history) = tokio::join!(
        observe(presence),
        observe(connections),
        observe(candidates(app)),
        observe(deliveries(app)),
        observe(scheduler(app)),
        observe(crate::paper_dispatch::snapshot(app)),
        observe(workload),
        observe(history::read(app))
    );
    let (subscribers, subscriptions) = connections.unzip();
    if subscriptions.is_none()
        && [
            &presence,
            &candidates,
            &deliveries,
            &scheduler,
            &review_actor,
            &review,
            &history,
        ]
        .iter()
        .all(|s| s.is_none())
    {
        return Err(UNAVAILABLE);
    }
    Ok(Sample {
        subject,
        observed_at: DateTime::now()
            .try_to_rfc3339_string()
            .map_err(|_| UNAVAILABLE)?,
        page,
        page_size: DISPATCH_PAGE_SIZE,
        redispatch_enabled: observation::enabled(),
        presence,
        subscribers,
        subscriptions,
        candidates,
        deliveries,
        scheduler,
        review_actor,
        review,
        history,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_then_page_without_changing_account_totals() {
        let rows = (0..25)
            .rev()
            .map(|i| observation::Row {
                alias: format!("anon-{i:02}"),
                tasks: if i == 0 {
                    vec!["review".into()]
                } else {
                    vec!["review".into(), "proof".into()]
                },
                state: match i {
                    1 => "lost",
                    2 => "unknown",
                    3 => "received",
                    _ => "waiting",
                }
                .into(),
                reason: "recent".into(),
                heartbeat_at: Some(86400),
                decided_at: None,
                expires_at: None,
                task: None,
            })
            .collect();
        let filters = Filters {
            page: Some(2),
            task: Some("proof".into()),
            state: Some("waiting".into()),
        };
        let (counts, page) = sessions(rows, &filters, 20).unwrap();
        assert_eq!(
            counts,
            json!({"proof":22,"review":23,"revision":0,"discovery":0})
        );
        assert_eq!(
            (page.online, page.lost, page.total, page.rows.len()),
            (23, 1, 21, 1)
        );
        assert_eq!(page.rows[0].alias, "anon-24");
        let snapshot = serde_json::to_value(&page).unwrap();
        assert_eq!(snapshot["intake"], "online");
        assert_eq!(
            snapshot["stateCounts"],
            json!({
                "waiting":22,"lost":1,"unknown":1,"received":1,"offered":0,"accepted":0
            })
        );
        assert_eq!(snapshot["waitingReasons"], json!({"recent":22}));
        assert_eq!(
            page.rows[0].heartbeat_at.as_deref(),
            Some("1970-01-02T00:00:00Z")
        );
        assert!(page.rows[0].expires_at.is_none());
    }

    #[test]
    fn distinguish_unknown_from_confirmed_loss_and_no_observation() {
        let filters = Filters {
            page: None,
            task: None,
            state: None,
        };
        for (count, intake) in ["none", "lost", "unknown", "online"]
            .into_iter()
            .enumerate()
        {
            let rows = ["lost", "unknown", "offered"]
                .into_iter()
                .take(count)
                .map(|state| observation::Row {
                    alias: "anon".into(),
                    tasks: vec!["proof".into()],
                    state: state.into(),
                    reason: "unknown".into(),
                    heartbeat_at: None,
                    decided_at: None,
                    expires_at: None,
                    task: None,
                })
                .collect();
            let (_, sample) = sessions(rows, &filters, 0).unwrap();
            let value = serde_json::to_value(sample).unwrap();
            assert_eq!(value["intake"], intake);
            assert_eq!(value["waitingReasons"], json!({}));
        }
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn active_totals_exclude_terminal_and_expired_work_without_revealing_identifiers() {
        let (env, db) = crate::auth::tests::mongo_fixture().await;
        let app = crate::Application::new(crate::auth::tests::defaults(), &env)
            .await
            .unwrap();
        let rows = app.store.durable_collection(COLLECTION);
        let now = DateTime::now().timestamp_millis() / 1000;
        for (n, (state, expiration)) in [
            ("accepted", now + 10),
            ("received", now + 20),
            ("offered", now - 1),
            ("completed", now + 10),
            ("skipped", now + 10),
        ]
        .into_iter()
        .enumerate()
        {
            rows.insert_one(doc!{"_id":format!("hidden-{n}"),"delivery":{"deliveryId":"secret","state":state,"expiresAt":expiration,"candidate":{"task":"proof","id":"hidden"}}}).await.unwrap();
        }
        let summary = deliveries(&app).await.unwrap();
        assert_eq!(
            summary["proof"],
            json!({"offered":0,"received":1,"accepted":1})
        );
        assert!(!summary.to_string().contains("hidden"));
        assert!(!summary.to_string().contains("secret"));
        assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 5);
        db.drop().await.unwrap();
    }
}
