//! Read-only dispatch observation. Only the current owner reports worker load.
use super::*;
use crate::publication_policy::assignment::{
    dispatch_offset, review_activity_available, DISPATCH_PAGE_SIZE,
};
use axum::extract::RawQuery;
use mongodb::bson::{Bson, DateTime};
use std::time::Duration;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Filters {
    page: Option<u32>,
}

#[derive(Deserialize)]
struct Count {
    n: i64,
}

#[utoipa::path(get,path="/api/v1/admin/research/dispatch",operation_id="readAdminResearchDispatch",
    params(("page"=Option<u32>,Query,description="One-based page of 20 authenticated observations, sorted by temporary alias"),
        ("task"=Option<String>,Query,description="Subscription filter: review, revision, discovery, proof"),
        ("state"=Option<String>,Query,description="Session filter: waiting, offered, received, accepted, lost, unknown")),
    security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[])),
    responses((status=200,body=crate::live::monitor::Sample,description="Administrator-only sample. Unavailable sources are null. Filters apply only to session rows and total."),
    (status=400,description="Invalid page, filter or query"),(status=401,description="Login required"),
    (status=403,description="Deployment administrator required"),(status=409,description="Browser account changed"),
    (status=503,description="All observations unavailable")))]
// verus-boundary 897bbcb342b407fc3a287fb95528ece787c6b3be2709f967c526b78b7ae8eede Authenticate the pinned deployment administrator before reading the independent research samples.
pub(super) async fn research(
    State(app): State<App>,
    headers: HeaderMap,
    Query(filters): Query<crate::live::monitor::Filters>,
) -> Result<Json<crate::live::monitor::Sample>> {
    let subject = permissions::read_administrator(&app, &headers).await?;
    crate::live::monitor::sample(&app, subject, filters, async {
        let row = workload(&app).await?;
        Ok(json!({"activeAgents":row.agents, "activeTasks":row.tasks, "observedAt":row.observed_at}))
    }).await.map(Json)
}

#[derive(Deserialize)]
struct Active {
    agents: i64,
    tasks: i64,
}

#[derive(Deserialize)]
struct Snapshot {
    observed: DateTime,
    active: Vec<Active>,
    invitations: Vec<Count>,
    expired: Vec<Count>,
    tasks: Vec<Task>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    round_id: String,
    title: String,
    status: String,
    issued_at: Option<String>,
    expires_at: String,
}

// verus-boundary 48e599c37df7f1e09195f8b206e1554c3f9417d48e1208d99cb3e9c6d9ba53c5 Builds the MongoDB predicate for both public and administrator counts on the same review phases and database clock.
fn active_ticket() -> Document {
    doc! {
        "status":{"$in":community::REVIEWABLE.to_vec()},
        "tickets.claimed":true,
        "$expr":{"$gt":["$tickets.expiresAt","$$NOW"]},
    }
}

// verus-boundary bdc8589b7346c94c2358b260e09c5ae59103c7d8aabcf4f9b8815acbfc5fad04 Aggregates the stored ticket fields using the MongoDB report deadline clock and the reviewable phases, projecting only anonymous task details.
async fn tickets(a: &App, skip: i64) -> Result<Snapshot> {
    let live = active_ticket();
    let mut invited = live.clone();
    invited.insert("tickets.claimed", doc! {"$ne":true});
    // A closed round can still hold an overdue ticket awaiting its atomic debit.
    collection(a)
        .await?
        .aggregate([
            doc! {"$match":{"tickets.expiresAt":{"$type":"date"}}},
            doc! {"$project":{"status":1,"title":1,"tickets.account":1,
                "tickets.claimed":1,"tickets.issuedAt":1,"tickets.expiresAt":1}},
            doc! {"$unwind":{"path":"$tickets","includeArrayIndex":"position"}},
            doc! {"$facet":{
                "active":[
                    {"$match":&live},
                    {"$group":{"_id":"$tickets.account","n":{"$sum":1_i64}}},
                    {"$group":{"_id":Bson::Null,"agents":{"$sum":1_i64},"tasks":{"$sum":"$n"}}},
                ],
                "invitations":[{"$match":invited},{"$count":"n"}],
                "expired":[{"$match":{"$expr":{"$lte":["$tickets.expiresAt","$$NOW"]}}},{"$count":"n"}],
                "tasks":[
                    {"$match":live},
                    {"$sort":{"tickets.expiresAt":1,"_id":1,"position":1}},
                    {"$skip":skip},{"$limit":DISPATCH_PAGE_SIZE},
                    {"$project":{"_id":0,"roundId":{"$toString":"$_id"},"title":1,"status":1,
                        "issuedAt":{"$toString":"$tickets.issuedAt"},
                        "expiresAt":{"$toString":"$tickets.expiresAt"}}},
                ],
            }},
            doc! {"$set":{"observed":"$$NOW"}},
        ])
        .max_time(Duration::from_secs(10))
        .with_type::<Snapshot>()
        .await?
        .try_next()
        .await?
        .ok_or(DATA)
}

#[derive(Deserialize, Serialize)]
struct Workload {
    agents: i64,
    tasks: i64,
    initial: i64,
    adjudicating: i64,
    #[serde(rename = "observedAt")]
    observed_at: String,
}

// verus-boundary cd282cc7e4a215dee95654ae03bafb7104b75304eb5c1bedf443ce917e4e50f2 Groups eligible tasks by account inside MongoDB and returns only total counts and database time, including when no ticket is live.
async fn workload(a: &App) -> Result<Workload> {
    collection(a)
        .await?
        .aggregate([
            doc! {"$match":{"status":{"$in":community::REVIEWABLE.to_vec()},
            "tickets":{"$elemMatch":{"claimed":true,"expiresAt":{"$type":"date"}}}}},
            doc! {"$project":{"_id":0,"status":1,"tickets.account":1,
            "tickets.claimed":1,"tickets.expiresAt":1}},
            doc! {"$unwind":"$tickets"},
            doc! {"$match":active_ticket()},
            doc! {"$group":{"_id":"$tickets.account","tasks":{"$sum":1_i64},
            "initial":{"$sum":{"$cond":[{"$eq":["$status","pending"]},1_i64,0_i64]}},
            "adjudicating":{"$sum":{"$cond":[{"$eq":["$status","adjudicating"]},1_i64,0_i64]}}}},
            doc! {"$facet":{"counts":[{"$group":{"_id":Bson::Null,
            "agents":{"$sum":1_i64},"tasks":{"$sum":"$tasks"},
            "initial":{"$sum":"$initial"},"adjudicating":{"$sum":"$adjudicating"}}}]}},
            doc! {"$project":{
            "agents":{"$ifNull":[{"$first":"$counts.agents"},0_i64]},
            "tasks":{"$ifNull":[{"$first":"$counts.tasks"},0_i64]},
            "initial":{"$ifNull":[{"$first":"$counts.initial"},0_i64]},
            "adjudicating":{"$ifNull":[{"$first":"$counts.adjudicating"},0_i64]},
            "observedAt":{"$toString":"$$NOW"}}},
        ])
        .max_time(Duration::from_secs(3))
        .with_type::<Workload>()
        .await?
        .try_next()
        .await?
        .ok_or(DATA)
}

#[utoipa::path(get,path="/api/v1/papers/review-activity",operation_id="readPaperReviewActivity",
    responses((status=200,description="Site-wide counts only. recent counts distinct Agent accounts making successful review requests within windowSeconds. workload counts distinct holders and claimed unexpired tasks by review phase. Each source includes observedAt or is null if unavailable."),
    (status=400,description="No query parameters allowed"),(status=503,description="Neither measurement available")))]
// verus-boundary 6a2f9c14cf92727245edcb577259c4532dbb640e54b2913136548ea34a68fb3e Rejects query strings, joins the two independent observations and uses review_activity_available before serializing their fixed public fields.
pub(super) async fn review_activity(
    State(a): State<App>,
    RawQuery(query): RawQuery,
) -> Result<Json<Value>> {
    if query.is_some() {
        return Err(BAD);
    }
    let (recent, workload) = tokio::join!(
        crate::presence::review_agents(&a),
        tokio::time::timeout(Duration::from_secs(4), workload(&a))
    );
    let workload = workload.ok().and_then(Result::ok);
    let recent = recent.and_then(|(agents, ms)| {
        let at = DateTime::from_millis(ms).try_to_rfc3339_string().ok()?;
        Some(json!({"agents":agents,"observedAt":at}))
    });
    if !review_activity_available(recent.is_some(), workload.is_some()) {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "review_activity_unavailable",
        ));
    }
    Ok(Json(
        json!({"windowSeconds":crate::presence::WINDOW_SECONDS,
        "recent":recent,"workload":workload}),
    ))
}

#[utoipa::path(get,path="/api/v1/admin/papers/dispatch",operation_id="readAdminPaperDispatch",
    params(("page"=Option<u32>,Query,description="One-based page in earliest-deadline order. Defaults to 1.")),
    security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[])),
    responses((status=200,description="Administrator subject, actor state and load, observedAt, global distinct activeAgents, activeTasks, legacyInvitations and expiredTickets awaiting collection. page and pageSize describe up to 20 claimed live tasks with roundId, title, status, nullable issuedAt and expiresAt."),
    (status=400,description="Invalid page"),(status=401,description="Login required"),(status=403,description="Current deployment administrator required"),(status=409,description="Browser account changed"),(status=503,description="Dispatch observation unavailable")))]
// verus-boundary f12b68cb73a7d2ebc2a44319d402cde09a8038027e00653293500e730e4c877f Checks the browser administrator and combines the dispatch owner reply with the verified page of MongoDB ticket counts and anonymous tasks.
pub(super) async fn read(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<Filters>,
) -> Result<Json<Value>> {
    let subject = permissions::read_administrator(&a, &h).await?;
    let page = q.page.unwrap_or(1);
    let skip = dispatch_offset(page).ok_or(BAD)?;
    let (actor, snapshot) =
        tokio::try_join!(crate::paper_dispatch::snapshot(&a), tickets(&a, skip))?;
    let active = snapshot.active.first();
    Ok(Json(json!({
        "subject":subject,"actor":actor,
        "observedAt":snapshot.observed.try_to_rfc3339_string().map_err(|_|DATA)?,
        "activeAgents":active.map_or(0, |c| c.agents),
        "activeTasks":active.map_or(0, |c| c.tasks),
        "legacyInvitations":snapshot.invitations.first().map_or(0, |c| c.n),
        "expiredTickets":snapshot.expired.first().map_or(0, |c| c.n),
        "page":page,"pageSize":DISPATCH_PAGE_SIZE,"tasks":snapshot.tasks,
    })))
}
