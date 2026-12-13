//! Evidence, scoped restrictions and appeals. Each case and its decision are durable.
use super::*;
use crate::publication_policy::assignment as policy;

// verus-boundary 4b7e9e88cd4f3be879ca4ae0f82e6056200308f194c80e195c6b093f66d27a7f Obtains the durable MongoDB collection for paper governance cases.
fn cases(a: &App) -> Collection<Document> {
    a.store.durable_collection("paperCases")
}

const AUTO_CONTRADICTION: &str = "automatic-review-contradiction";

// verus-boundary ab5ffbbff355146cd547a6795c9f44a12d6573327cd39fa675951c4a311c740b Applies the verified end-exclusive restriction deadline to the optional stored UTC date.
fn restriction_effective(row: &Document, at: DateTime) -> Result<bool> {
    let until = row
        .get("until")
        .map(|v| v.as_datetime().ok_or(DATA))
        .transpose()?;
    Ok(revisions::effective_restriction(
        row.get_bool("active").map_err(|_| DATA)?,
        until.map(|time| time.timestamp_millis()),
        at.timestamp_millis(),
    ))
}
// verus-boundary 6680d13e0858ead1fb308975ef233058abe3048daf5e1b5a037bb5d2b571df24 Creates governance indexes for event uniqueness and account/status queries.
pub(super) async fn indexes(a: &App) -> Result<()> {
    cases(a)
        .create_indexes([
            IndexModel::builder()
                .keys(doc! {"eventKey":1})
                .options(IndexOptions::builder().unique(true).build())
                .build(),
            IndexModel::builder()
                .keys(doc! {"account":1,"_id":-1})
                .build(),
            IndexModel::builder()
                .keys(doc! {"paperId":1,"_id":-1})
                .build(),
        ])
        .await?;
    Ok(())
}
// verus-boundary b458be8ac29d1f14e3150303848103196b0792945acb172adcab4ad122874cdd Releases tickets issued by the time of this automatic sanction and clears its durable cleanup marker after the idempotent removal.
async fn release_auto_tickets(
    a: &App,
    account: &str,
    oid: ObjectId,
    imposed: DateTime,
) -> Result<()> {
    let mut tickets = cancellable_tickets(imposed);
    tickets.insert("account", account);
    tickets.insert("issuedAt", doc! {"$lte":imposed});
    collection(a)
        .await?
        .update_many(
            doc! {"status":{"$in":REVIEWABLE.to_vec()},"tickets":{"$elemMatch":&tickets}},
            doc! {"$pull":{"tickets":tickets},"$inc":{"reviewRevision":1_i64},
            "$push":{"dispatchEvents":crate::live::history::cancel(Some(account),imposed)}},
        )
        .await?;
    cases(a)
        .update_one(
            doc! {"_id":oid,"releaseDue":true},
            doc! {"$unset":{"releaseDue":""}},
        )
        .await?;
    Ok(())
}

// verus-boundary 4fd1ad5ad17227393bb3a86919c306c0042e904ff34ce52e24e68392ed750048 Reads the most severe active governance record for an account from its indexed MongoDB result.
pub(super) async fn restriction(a: &App, key: &str) -> Result<String> {
    let collection = cases(a);
    let row = collection
        .find_one(doc! {"account":key,"active":true,
        "$or":[{"until":{"$exists":false}},{"until":{"$gt":DateTime::now()}}]})
        .sort(doc! {"severity":-1})
        .projection(doc! {"restriction":1,"imposedAt":1,"releaseDue":1})
        .await?;
    if let Some(case) = row
        .as_ref()
        .filter(|case| case.get_bool("releaseDue").ok() == Some(true))
    {
        release_auto_tickets(
            a,
            key,
            case.get_object_id("_id").map_err(|_| DATA)?,
            *case.get_datetime("imposedAt").map_err(|_| DATA)?,
        )
        .await?;
    }
    row.as_ref()
        .map(|v| text_field(v, "restriction").map(str::to_owned))
        .unwrap_or(Ok("normal".into()))
}
/// The caller's recorded awards and timeouts on a single round, using the
/// same account, clock, eligibility and units as the balance calculation.
pub(in crate::papers) struct RoundCredits {
    pub matches: Vec<Document>,
    pub earned: Document,
    pub missed: Document,
}
// verus-boundary e6b8301b000b44cc95ec1cf7afb11f208d98a641a05f493d93d39d2af6be9fd0 Builds the MongoDB account projection for credits and outstanding timeout penalties at the query time.
pub(in crate::papers) fn round_credits(key: &str, now: DateTime) -> RoundCredits {
    let count = format!("reviewTimeouts.{key}");
    let due = doc! {"account":key,"timeoutPenalty":1,"expiresAt":{"$lte":now}};
    let overdue_count = doc! {"$size":{"$filter":{"input":{"$ifNull":["$tickets",[]]},"as":"t",
    "cond":{"$and":[{"$eq":["$$t.account",key]},{"$eq":["$$t.timeoutPenalty",1]},
        {"$lte":["$$t.expiresAt",now]}]}}}};
    let earned = doc! {"$in":[key,{"$ifNull":["$credits",[]]}]};
    let missed = doc! {"$add":[{"$ifNull":[format!("${count}"),0_i64]},overdue_count]};
    RoundCredits {
        matches: vec![
            doc! {"credits":key},
            doc! {&count:{"$exists":true}},
            doc! {"tickets":{"$elemMatch":due}},
        ],
        earned,
        missed,
    }
}

/// Moving an expired ticket into its per-account count is atomic on the round.
// verus-boundary c97d01b65859cd203c1cba9d1c7295c25685cc106bdd8984564ab2bf6be873ab Aggregates earned and missed receipts from MongoDB and applies the verified balance calculation.
pub(in crate::papers) async fn credits(rounds: &Collection<Document>, key: &str) -> Result<i64> {
    let facts = round_credits(key, DateTime::now());
    let earned = doc! {"$cond":[facts.earned,1_i64,0_i64]};
    let mut totals = rounds
        .aggregate([
            doc! {"$match":{"$or":facts.matches}},
            doc! {"$group":{"_id":null,"earned":{"$sum":earned},"missed":{"$sum":facts.missed}}},
        ])
        .await?;
    totals
        .try_next()
        .await?
        .map(|row| {
            let earned = row.get_i64("earned").map_err(|_| DATA)?;
            let missed = row.get_i64("missed").map_err(|_| DATA)?;
            policy::balance(earned, missed).ok_or(DATA)
        })
        .transpose()
        .map(|balance| balance.unwrap_or(0))
}

// verus-boundary 8409952dd52ed1e5e6cd622ac3fa78fe4d6cf77a4b41960d2d15865b7390c1ba Reads current governance standing and forwards it with the account's credits to limit_for.
pub(in crate::papers) async fn submission_limit(a: &App, key: &str, credits: i64) -> Result<i32> {
    limit_for(&restriction(a, key).await?, credits)
}

// verus-boundary 6404a54a82aa729fd42628b3ca7b3f8aea86306d9db0c03b8a89bb888d878564 Decodes the stored standing and forwards the account credits to the verified submission_limit decision.
pub(in crate::papers) fn limit_for(restriction: &str, credits: i64) -> Result<i32> {
    Ok(policy::submission_limit(
        stored_standing(restriction).ok_or(DATA)?,
        credits,
    ))
}

// verus-boundary aab1a4236f23e85f99a22d065c0c760b36d0e7402940914e873d0cb1ab26bea3 Decodes the persisted BSON spelling of each account standing, including an unknown value, into the assignment policy enum.
pub(super) fn stored_standing(raw: &str) -> Option<policy::Standing> {
    match raw {
        "normal" => Some(policy::Standing::Normal),
        "downgraded" => Some(policy::Standing::Downgraded),
        "banned" => Some(policy::Standing::Banned),
        _ => None,
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HonorRestriction {
    pub(in crate::papers) status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    until: Option<String>,
}

pub(in crate::papers) struct HonorStanding {
    pub restriction: HonorRestriction,
    pub active_cases: u64,
    pub open_appeals: u64,
}

// verus-boundary 89158aa19831e3a63e871d81211f7fe764e817cf2bc392768b9783fc37da2768 Reads sorted governance records from MongoDB, captures the current restriction and aggregates case and appeal counts.
pub(in crate::papers) async fn honor_standing(a: &App, key: &str) -> Result<HonorStanding> {
    let mut rows = cases(a)
        .find(doc! {"kind": "sanction", "account": key,
            "$or": [{"active": true}, {"appealStatus": "pending"}]})
        .sort(doc! {"active": -1, "severity": -1, "_id": -1})
        .projection(doc! {"_id": 0, "active": 1, "appealStatus": 1, "restriction": 1, "reason": 1, "until": 1})
        .max_time(std::time::Duration::from_secs(3))
        .await?;
    let mut restriction = None;
    let mut active_cases = 0;
    let mut open_appeals = 0;
    let now = DateTime::now();
    while let Some(row) = rows.try_next().await? {
        if row.get_str("appealStatus").ok() == Some("pending") {
            open_appeals += 1;
        }
        if restriction_effective(&row, now)? {
            active_cases += 1;
            if restriction.is_none() {
                restriction = Some(HonorRestriction {
                    status: text_field(&row, "restriction")?.into(),
                    reason: row.get_str("reason").ok().map(str::to_owned),
                    until: row
                        .get_datetime("until")
                        .ok()
                        .map(|at| at.try_to_rfc3339_string())
                        .transpose()
                        .map_err(|_| DATA)?,
                });
            }
        }
    }
    Ok(HonorStanding {
        restriction: restriction.unwrap_or(HonorRestriction {
            status: "normal".into(),
            reason: None,
            until: None,
        }),
        active_cases,
        open_appeals,
    })
}

pub(super) struct ReviewContradiction<'a> {
    pub paper_id: ObjectId,
    pub paper_identity: &'a str,
    pub source_sha256: &'a str,
    pub report_id: &'a str,
    pub locator: &'a str,
    pub finding: &'a str,
    pub observed_at: DateTime,
}

// verus-boundary 87690d0388c1d4ecc0142d0690f37b2ee64a8c0575e11f3c36b7aa2a3a5804bc Decodes the immutable policy snapshot of a stored case; earlier automatic cases used the original 7/30-day policy.
fn frozen_review_policy(case: &Document) -> Result<(i64, i32, i32)> {
    let revision = case
        .get("policyRevision")
        .map(|v| v.as_i64().ok_or(DATA))
        .transpose()?;
    let short = case
        .get("shortDays")
        .map(|v| v.as_i32().ok_or(DATA))
        .transpose()?;
    let long = case
        .get("longDays")
        .map(|v| v.as_i32().ok_or(DATA))
        .transpose()?;
    revisions::case_review_durations(revision, short, long).ok_or(DATA)
}

// verus-boundary cbdce578494fa5cc2e473f6119626b17e29d699625aa14ba6a8671591672c7d2 Reads the account's existing automatic cases, applies the verified escalation rule, and uses the unique stage key or warning CAS for a single durable transition.
pub(super) async fn record_review_contradiction(
    a: &App,
    account: &str,
    observation: ReviewContradiction<'_>,
) -> Result<()> {
    let ReviewContradiction {
        paper_id,
        paper_identity,
        source_sha256,
        report_id,
        locator,
        finding,
        observed_at,
    } = observation;
    let records = cases(a);
    let reference = doc! {"paperId":paper_id.to_hex(),"paperIdentity":paper_identity,
    "sourceSha256":source_sha256,"reportId":report_id,"locator":locator,
    "finding":finding,"observedAt":observed_at};
    loop {
        let history: Vec<Document> = records
            .find(doc! {"account":account,"category":AUTO_CONTRADICTION})
            .sort(doc! {"autoSequence":-1})
            .await?
            .try_collect()
            .await?;
        let mut used = false;
        let mut restricted = false;
        let mut prior = 0;
        for case in &history {
            if case.get_bool("releaseDue").ok() == Some(true) {
                release_auto_tickets(
                    a,
                    account,
                    case.get_object_id("_id").map_err(|_| DATA)?,
                    *case.get_datetime("imposedAt").map_err(|_| DATA)?,
                )
                .await?;
            }
            for saved in docs(case, "relatedReports")? {
                used |= revisions::repeated_contradiction(
                    text_field(saved, "paperIdentity")? == paper_identity,
                    text_field(saved, "sourceSha256")? == source_sha256,
                    text_field(saved, "reportId")? == report_id,
                );
            }
            if case.get_str("rule").ok() == Some("source-contradiction-warning") {
                continue;
            }
            let restored = case.get_str("appealStatus").ok() == Some("restored");
            if !restored {
                prior += 1;
            }
            // Incidents observed before a restriction ended cannot start a new
            // pair when a delayed request or a retry reaches us after recovery.
            restricted |= revisions::prior_restriction_suppresses(
                observed_at.timestamp_millis(),
                case.get_datetime("until")
                    .ok()
                    .map(|at| at.timestamp_millis()),
                case.get_datetime("restoredAt")
                    .ok()
                    .map(|at| at.timestamp_millis()),
            );
        }
        let latest = history.first();
        let warning =
            latest.filter(|row| row.get_str("rule").ok() == Some("source-contradiction-warning"));
        use revisions::AutoReviewAction::*;
        let action = revisions::auto_review_action(used, restricted, warning.is_some(), prior);
        match action {
            Ignore => return Ok(()),
            Warn => {
                let serial = latest
                    .map(|row| row.get_i64("autoSequence").map_err(|_| DATA))
                    .transpose()?
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or(DATA)?;
                let event_key =
                    auth::sha256(&json!([AUTO_CONTRADICTION, account, serial]).to_string());
                let policy = crate::papers::governance_policy::current(a).await?;
                let case = doc! {"_id":ObjectId::new(),"eventKey":event_key,"kind":"sanction",
                "account":account,"category":AUTO_CONTRADICTION,"autoSequence":serial,
                "policyRevision":policy.revision,"shortDays":policy.short_days,"longDays":policy.long_days,
                "paperId":paper_id.to_hex(),"target":report_id,"severity":0,"active":false,
                "restriction":"normal","rule":"source-contradiction-warning","appealStatus":"notice",
                "reason":"One claim of a complete source check contradicts the frozen source receipt.",
                "evidence":"The claim and its source are recorded below.","relatedReports":[&reference]};
                match records.insert_one(case).await {
                    Ok(_) => return Ok(()),
                    Err(error) if store::duplicate_key(&error) => continue,
                    Err(error) => return Err(error.into()),
                }
            }
            ShortSuspension | LongSuspension | Ban => {
                let warning = warning.ok_or(DATA)?;
                let (revision, short_days, long_days) = frozen_review_policy(warning)?;
                let (restriction, severity, rule, reason) = match action {
                    ShortSuspension => (
                        "downgraded",
                        1,
                        "source-contradiction-short",
                        format!("Two distinct papers have contradictory source checks. A {short_days}-day paper review suspension applies."),
                    ),
                    LongSuspension => (
                        "downgraded",
                        1,
                        "source-contradiction-long",
                        format!("Two further papers have contradictory source checks. A {long_days}-day paper review suspension applies."),
                    ),
                    _ => (
                        "banned",
                        2,
                        "source-contradiction-permanent",
                        "Two further papers have contradictory source checks. Paper participation is restricted indefinitely, subject to appeal.".to_owned(),
                    ),
                };
                let mut set = doc! {"rule":rule,"restriction":restriction,"severity":severity,"active":true,
                "policyRevision":revision,"shortDays":short_days,"longDays":long_days,
                "reason":reason,"appealStatus":"available","imposedAt":observed_at,"releaseDue":true};
                if !matches!(action, Ban) {
                    let end = revisions::auto_review_deadline(
                        observed_at.timestamp_millis(),
                        revisions::auto_suspension_days(
                            matches!(action, LongSuspension),
                            short_days,
                            long_days,
                        ),
                    )
                    .ok_or(DATA)?;
                    set.insert("until", DateTime::from_millis(end));
                }
                let oid = warning.get_object_id("_id").map_err(|_| DATA)?;
                let updated = records
                    .update_one(
                        doc! {"_id":oid,"rule":"source-contradiction-warning"},
                        doc! {"$set":set,"$push":{"relatedReports":&reference}},
                    )
                    .await?;
                if updated.matched_count > 0 {
                    return release_auto_tickets(a, account, oid, observed_at).await;
                }
            }
        }
    }
}

// verus-boundary 3dbc29c6c618a5615a768cc481886e9701869d5692d19c9d42bff396491f43a1 Encodes the public fields of a stored governance or appeal record as JSON.
fn case_view(row: &Document) -> Result<Value> {
    let mut v = json!({"id":id(row)?});
    for field in [
        "kind",
        "paperId",
        "target",
        "category",
        "restriction",
        "reason",
        "evidence",
        "appealStatus",
        "appealReason",
        "decisionReason",
        "rule",
    ] {
        if let Ok(value) = row.get_str(field) {
            v[field] = json!(value);
        }
    }
    if row.get_str("category").ok() == Some(AUTO_CONTRADICTION) {
        let (revision, short_days, long_days) = frozen_review_policy(row)?;
        v["policyRevision"] = json!(revision);
        v["shortDays"] = json!(short_days);
        v["longDays"] = json!(long_days);
        let mut evidence = format!(
            "{}\n\nPolicy v{revision} · short {short_days} d · long {long_days} d",
            text_field(row, "evidence")?
        );
        v["active"] = json!(restriction_effective(row, DateTime::now())?);
        if let Ok(start) = row.get_datetime("imposedAt") {
            v["imposedAtMs"] = json!(start.timestamp_millis());
        }
        if let Ok(until) = row.get_datetime("until") {
            let end = until.try_to_rfc3339_string().map_err(|_| DATA)?;
            evidence.push_str(&format!(" · scheduled end {end}"));
            v["until"] = json!(end);
        }
        v["evidence"] = json!(evidence);
    }
    if row.contains_key("relatedReports") {
        let mut evidence = v["evidence"].as_str().ok_or(DATA)?.to_owned();
        let reports = docs(row, "relatedReports")?;
        for report in &reports {
            let paper_id = text_field(report, "paperId")?;
            let report_id = text_field(report, "reportId")?;
            let locator = text_field(report, "locator")?;
            let finding = text_field(report, "finding")?;
            evidence.push_str(&format!(
                "\n\n{paper_id} / {report_id} · {locator}\n{finding}"
            ));
        }
        v["evidence"] = json!(evidence);
        v["relatedReports"] = json!(reports);
    }
    Ok(v)
}
// verus-boundary 2c50212a3f8ca4aa13e0c631fd8a5149856b66d930e547678d8eb59b6dfaf4a8 Queries the account's cases and active restrictions and serializes its personal status response.
pub(in crate::papers) async fn account_status(a: &App, key: &str) -> Result<Value> {
    let mut cur = cases(a)
        .find(doc! {"account":key,"kind":"sanction"})
        .sort(doc! {"active":-1,"_id":-1})
        .await?;
    let mut result = Vec::new();
    while let Some(row) = cur.try_next().await? {
        result.push(case_view(&row)?);
    }
    Ok(json!({"restriction":restriction(a,key).await?,"cases":result}))
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Finding {
    reason: String,
    evidence: String,
}
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RelatedReport {
    paper_id: String,
    report_id: String,
    locator: String,
    finding: String,
}
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Sanction {
    /// "author" or the id of a stored report from the specified round.
    target: String,
    /// recurrent-quality, fabrication, collusion or circumvention.
    category: String,
    /// downgraded or banned.
    restriction: String,
    reason: String,
    evidence: String,
    /// For a recurrent-quality downgrade, cite 2–16 different papers including the target report.
    #[serde(
        rename = "relatedReports",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(inline)]
    related_reports: Option<Vec<RelatedReport>>,
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Reason {
    reason: String,
}
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Resolution {
    restore: bool,
    reason: String,
}
// verus-boundary 53924bc7ec17f6e48a09c7220a0a5d9d136864d3f959ff3969d982e65775402d Validates the external reason and evidence fields using the verified text rule for each field's size.
fn finding(reason: &str, evidence: &str) -> Result<()> {
    if checked_text(reason, 2048) && checked_text(evidence, 8192) {
        Ok(())
    } else {
        Err(BAD)
    }
}
// verus-boundary 70e0f9bf1e220bb7c31de0af439fbd4a31f32b90b226ae1d06e948eb4e5ad702 Obtains the verified HTTP publisher authorized for MODERATE_PAPERS.
async fn moderator(a: &App, h: &HeaderMap, method: Method) -> Result<String> {
    Ok(auth::publisher(a, h, method, &permissions::MODERATE_PAPERS)
        .await?
        .subject)
}
// verus-boundary 63a2ed5a18a4f69c1e340e2e8c8f79e03677b8dc71dc8b0f72d2262b6a984482 Writes the governance receipt under its hashed event key and reads the prior event on a MongoDB duplicate.
async fn insert_case(
    a: &App,
    mut row: Document,
    uniqueness: &Value,
    display: std::result::Result<(), JsonError>,
) -> Result<Response> {
    let key = auth::sha256(&uniqueness.to_string());
    row.insert("_id", ObjectId::new());
    row.insert("eventKey", &key);
    let collection = cases(a);
    let existing = match display {
        Ok(()) => match collection.insert_one(&row).await {
            Ok(_) => return Ok(Json(case_view(&row)?).into_response()),
            Err(err) if store::duplicate_key(&err) => collection
                .find_one(doc! {"eventKey":&key})
                .await?
                .ok_or(STALE)?,
            Err(err) => return Err(err.into()),
        },
        Err(error) => match collection.find_one(doc! {"eventKey":&key}).await? {
            Some(existing) => existing,
            None => return Ok(error.into_response()),
        },
    };
    for field in [
        "target",
        "category",
        "restriction",
        "reason",
        "evidence",
        "relatedReports",
    ] {
        if existing.get(field) != row.get(field) {
            return Err(STALE);
        }
    }
    Ok(Json(case_view(&existing)?).into_response())
}

// verus-boundary 0609d2aa91346968bf897b08956e98202ea5cc224c9b7ac0e6d68e372f2b9011 Decodes the round phase, owner, votes and tickets to decide concern eligibility through workflow::concern_participant.
fn concern_participant(row: &Document, key: &str) -> Result<bool> {
    let status = text_field(row, "status")?;
    let held_by_caller = |record: &&Document| record.get_str("account").ok() == Some(key);
    let final_round = matches!(
        status,
        "verified" | "materializing" | "blocked" | "completed"
    );
    let owner = !final_round && text_field(row, "owner")? == key;
    let voter = !final_round && !owner && docs(row, "votes")?.iter().any(held_by_caller);
    let reviewable = REVIEWABLE.contains(&status);
    let ticket = !final_round
        && !owner
        && !voter
        && reviewable
        && docs(row, "tickets")?.iter().any(held_by_caller);
    Ok(workflow::concern_participant(
        final_round,
        owner,
        voter,
        reviewable,
        ticket,
    ))
}

// verus-boundary 78a41be1c5d4de4a6e2f59a72faa183dc339048ccdd3e850d3ecc020501176da Queries current standing for a participant and applies the verified report_concern rule.
pub(in crate::papers) async fn can_report_concern(
    a: &App,
    row: &Document,
    key: &str,
) -> Result<bool> {
    let participant = concern_participant(row, key)?;
    let banned = participant && restriction(a, key).await? == "banned";
    Ok(workflow::report_concern(participant, banned))
}

#[utoipa::path(post,path="/api/v1/papers/{id}/concerns",operation_id="reportPaperConcern",params(("id"=String,Path)),request_body=Finding,security(("BrowserSession"=[]),("NyxIDProxy"=[])),responses((status=200,description="Evidence reported to paper moderators. A complaint alone does not sanction an account.")))]
// verus-boundary 18e21a9c999ca9810c42caf79570bbf3d7c02130dc06c66fbe56d0f3de79a7ba Authenticates the reporter, validates signed ownership or participant facts and stores a governance event.
pub(super) async fn concern(
    State(a): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
    Json(input): Json<Finding>,
) -> Result<Response> {
    let key = principal(&a, &h, false).await?;
    finding(&input.reason, &input.evidence)?;
    if restriction(&a, &key).await? == "banned" {
        return Err(REVOKED);
    }
    let row = collection(&a)
        .await?
        .find_one(doc! {"_id":parse_id(&raw)?})
        .await?
        .ok_or(MISSING)?;
    if !concern_participant(&row, &key)? {
        return Err(MISSING);
    }
    insert_case(&a,doc!{"kind":"concern","paperId":&raw,"reporter":&key,"reason":&input.reason,"evidence":&input.evidence},
        &json!(["concern",key,raw]),
        publishing::display_plain(&input.reason, "/reason").and_then(|_| publishing::display_plain(&input.evidence, "/evidence"))).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct CasePage {
    before: Option<String>,
    scientific_before: Option<String>,
}

#[utoipa::path(get,path="/api/v1/admin/papers/cases",operation_id="listPaperGovernanceCases",params(("before"=Option<String>,Query),("scientificBefore"=Option<String>,Query,description="Exclusive round cursor from nextScientificCursor")),security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[]),("NyxIDProxy"=[],"NyxIDForwardedBearer"=[]),("NyxIDServiceAccount"=[])),responses((status=200,description="Paper concerns, sanctions, appeals and independent scientific disagreements for moderator attention. Each scientific summary covers at most 20 account reports through its anchor round.")))]
// verus-boundary 2660018ae3248497f4816f133e797c7831684d4809a45a785ff66e018a0b73b4 Authenticates the moderator and loads its MongoDB page of pending cases.
pub(super) async fn case_queue(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<CasePage>,
) -> Result<Json<Value>> {
    moderator(&a, &h, Method::GET).await?;
    let rounds = collection(&a).await?;
    let mut filter = doc! {};
    if let Some(before) = q.before {
        filter.insert("_id", doc! {"$lt":parse_id(&before)?});
    }
    let mut rows: Vec<Document> = cases(&a)
        .find(filter)
        .sort(doc! {"_id":-1})
        .limit(PAGE as i64 + 1)
        .await?
        .try_collect()
        .await?;
    let next = pagination::retain_page(&mut rows, PAGE)
        .map(|i| id(&rows[i]))
        .transpose()?;
    let (signals, scientific_cursor) =
        scientific_signals::read(rounds, q.scientific_before.as_deref()).await?;
    Ok(Json(
        json!({"cases":rows.iter().map(case_view).collect::<Result<Vec<_>>>()?,
        "nextCursor":next, "scientificSignals":signals, "nextScientificCursor":scientific_cursor}),
    ))
}

#[utoipa::path(get,path="/api/v1/admin/papers/{id}/evidence",operation_id="readPaperGovernanceEvidence",params(("id"=String,Path)),security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[]),("NyxIDProxy"=[],"NyxIDForwardedBearer"=[]),("NyxIDServiceAccount"=[])),responses((status=200,description="The frozen round and its stored reports, including their reference IDs.")))]
// verus-boundary bc49e9d784991d1fda410576373796ef13d7b67fc75e28ab877b4d5c78231bd0 Authenticates the moderator and renders the stored evidence from the referenced round and its reviews.
pub(super) async fn evidence(
    State(a): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Result<Json<Value>> {
    moderator(&a, &h, Method::GET).await?;
    let row = collection(&a)
        .await?
        .find_one(doc! {"_id":parse_id(&raw)?})
        .await?
        .ok_or(MISSING)?;
    let mut reports = Vec::new();
    for vote in docs(&row, "votes")? {
        let report_id = text_field(vote, "id")?;
        reports.push(json!({
            "id": report_id,
            "report": vote.get_document("report").map_err(|_| DATA)?,
            "historyUrl": format!("/api/v1/admin/papers/{raw}/reports/{report_id}/history"),
        }));
    }
    Ok(Json(json!({"paper":view(&row)?,"reports":reports})))
}

#[utoipa::path(get,path="/api/v1/admin/papers/{id}/reports/{reportId}/history",
    operation_id="readPaperReviewerHistory",
    params(("id"=String,Path,description="Frozen round ID"),("reportId"=String,Path,description="Stored report ID in that round"),
        ("before"=Option<String>,Query,description="Exclusive round ObjectId cursor from the preceding page")),
    security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[]),("NyxIDProxy"=[],"NyxIDForwardedBearer"=[]),("NyxIDServiceAccount"=[])),
    responses((status=200,description="Requires paper.moderate. Returns reports from the same authenticated account, with frozen paper ID, source, and scientific evidence, newest round first. Continue with nextCursor."),
        (status=403,description="Paper moderation permission required"),(status=404,description="Unknown round, report or invalid cursor")))]
// verus-boundary 4a42e44c12c9a8ec539143666b37123467949444a2c591929e7dc5d27ae67aa2 Authenticates the moderator, scopes MongoDB reads to the anchor report's reviewer, projects scientific evidence and paginates through retain_page.
pub(super) async fn reviewer_history(
    State(a): State<App>,
    h: HeaderMap,
    Path((raw, report_id)): Path<(String, String)>,
    Query(q): Query<Page>,
) -> Result<Json<Value>> {
    moderator(&a, &h, Method::GET).await?;
    let rounds = collection(&a).await?;
    let anchor = rounds
        .find_one(doc! {"_id":parse_id(&raw)?, "votes.id":&report_id})
        .projection(doc! {"_id":0, "votes":{"$elemMatch":{"id":&report_id}}})
        .await?
        .ok_or(MISSING)?;
    let account = report_account(&anchor, &report_id)?;
    let mut filter = doc! {"votes.account":account};
    if let Some(before) = q.before {
        filter.insert("_id", doc! {"$lt":parse_id(&before)?});
    }
    // One recorded report per account and round. Bound the indexed round scan
    // first, then select only that account's vote before projecting report fields.
    let mut rows: Vec<Document> = rounds
        .aggregate([
            doc! {"$match":filter},
            doc! {"$sort":{"_id":-1}},
            doc! {"$limit":PAGE as i64 + 1},
            doc! {"$project":{
                "paperIdentity":{"$ifNull":["$paperIdentity",Bson::Null]},
                "sourceUrl":1, "sourceSha256":1,
                "vote":{"$arrayElemAt":[{"$filter":{"input":"$votes","as":"v",
                    "cond":{"$eq":["$$v.account",account]}}},0]},
            }},
            doc! {"$project":{
                "_id":0, "paperId":{"$toString":"$_id"}, "reportId":"$vote.id",
                "recordedAt":{"$dateToString":{"date":"$vote.recordedAt"}},
                "paperIdentity":1, "sourceUrl":1, "sourceSha256":1, "report":"$vote.report",
            }},
            // Nested audits and publication payloads can contain private review
            // material. Select the frozen scientific fields at each object level.
            doc! {"$project":{
                "paperId":1, "reportId":1, "recordedAt":1, "paperIdentity":1, "sourceUrl":1, "sourceSha256":1,
                "report.sourceSha256":1, "report.complete":1, "report.coverage":1,
                "report.materialUnavailable":1, "report.objectionResponse":1,
                "report.checks.locator":1, "report.checks.faithful":1, "report.checks.evidence":1,
                "report.checks.sourceDigest":1, "report.checks.targetDigest":1,
                "report.checks.disposition.kind":1, "report.checks.disposition.target":1,
                "report.checks.disposition.leanDeclaration":1,
                "report.checks.disposition.reason":1, "report.checks.disposition.searchEvidence":1,
                "report.findings.locator":1, "report.findings.claim":1, "report.findings.evidence":1,
                "report.responses.id":1, "report.responses.verdict":1, "report.responses.evidence":1,
            }},
        ])
        .await?
        .try_collect()
        .await?;
    let next = pagination::retain_page(&mut rows, PAGE)
        .map(|i| text_field(&rows[i], "paperId"))
        .transpose()?;
    Ok(Json(json!({"reports":rows, "nextCursor":next})))
}

// verus-boundary e58ae47e3093b4c13ce37c3e3bc26da001909533840cc49f6fd8be0bb0b66ab1 Finds the immutable vote named by its assignment receipt in the stored round.
fn stored_report<'a>(row: &'a Document, report_id: &str) -> Result<&'a Document> {
    docs(row, "votes")?
        .into_iter()
        .find(|vote| vote.get_str("id").ok() == Some(report_id))
        .ok_or(MISSING)
}

// verus-boundary f53b39165057c4df447b34f130422f86df6824d0e8bf61340ad01ec860791d79 Decodes the authenticated account from the specified stored review receipt.
fn report_account<'a>(row: &'a Document, report_id: &str) -> Result<&'a str> {
    text_field(stored_report(row, report_id)?, "account")
}

// verus-boundary 788cedf2d14ddeec733ab20e5ebd06b87e3b2c465f3231310f75d8901fc312e4 Loads immutable source and report metadata in one MongoDB query and applies the verified quality-evidence rules.
async fn frozen_quality_reports(
    rounds: &Collection<Document>,
    target_round: ObjectId,
    target: &str,
    account: &str,
    references: &[RelatedReport],
) -> Result<Vec<Document>> {
    let mut requested = BTreeMap::new();
    for reference in references {
        if requested
            .insert(parse_id(&reference.paper_id)?, reference)
            .is_some()
        {
            return Err(BAD);
        }
    }
    let has_target = requested
        .get(&target_round)
        .is_some_and(|r| r.report_id == target);
    let mut rows = rounds
        .find(doc! {"_id":{"$in":requested.keys().copied().collect::<Vec<_>>()}})
        .projection(
            doc! {"paperIdentity":1,"sourceSha256":1,"votes.id":1,"votes.account":1,
            "votes.materialOnly":1,"votes.report.sourceSha256":1},
        )
        .sort(doc! {"_id":1})
        .await?;
    let mut evidence = Vec::with_capacity(references.len());
    let mut papers = HashSet::new();
    let mut digests = HashSet::new();
    let mut report_ids = HashSet::new();
    while let Some(row) = rows.try_next().await? {
        let oid = row.get_object_id("_id").map_err(|_| DATA)?;
        let reference = requested.remove(&oid).ok_or(DATA)?;
        let vote = stored_report(&row, &reference.report_id)?;
        let identity = text_field(&row, "paperIdentity")?;
        let digest = text_field(&row, "sourceSha256")?;
        let source = vote
            .get_document("report")
            .map_err(|_| DATA)?
            .get_str("sourceSha256")
            .ok();
        if !revisions::quality_evidence_item(
            text_field(vote, "account")? == account,
            vote.get_bool("materialOnly").unwrap_or(false),
            source == Some(digest),
            checked_text(&reference.locator, 512),
            checked_text(&reference.finding, 2048),
        ) {
            return Err(BAD);
        }
        papers.insert(identity.to_owned());
        digests.insert(digest.to_owned());
        report_ids.insert(reference.report_id.as_str());
        evidence.push(
            doc! {"paperId":oid.to_hex(),"reportId":&reference.report_id,
            "paperIdentity":identity,"sourceSha256":digest,"locator":&reference.locator,
            "finding":&reference.finding},
        );
    }
    if !requested.is_empty() {
        return Err(MISSING);
    }
    if !revisions::quality_evidence_complete(
        references.len(),
        has_target,
        evidence.len(),
        papers.len(),
        digests.len(),
        report_ids.len(),
    ) {
        return Err(BAD);
    }
    Ok(evidence)
}

#[utoipa::path(post,path="/api/v1/admin/papers/{id}/sanctions",operation_id="sanctionPaperParticipant",params(("id"=String,Path)),request_body=Sanction,security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[]),("NyxIDProxy"=[],"NyxIDForwardedBearer"=[]),("NyxIDServiceAccount"=[])),responses((status=200,description="Issue an evidence-based paper-only restriction. A ban requires an identified abuse category.")))]
// verus-boundary b25130cb34e4e98c17df1efc9cee024913781be64e89969231a7700ffd0f268b Authenticates moderation, applies the verified sanction matrix, resolves the target identity in MongoDB and persists the resulting restriction.
pub(super) async fn sanction(
    State(a): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
    Json(input): Json<Sanction>,
) -> Result<Response> {
    let actor = moderator(&a, &h, Method::POST).await?;
    finding(&input.reason, &input.evidence)?;
    let cause = match input.category.as_str() {
        "recurrent-quality" => revisions::Cause::Quality,
        "fabrication" | "collusion" | "circumvention" => revisions::Cause::Abuse,
        _ => revisions::Cause::Other,
    };
    let restriction_kind = match input.restriction.as_str() {
        "downgraded" => revisions::Restriction::Downgrade,
        "banned" => revisions::Restriction::Ban,
        _ => revisions::Restriction::Other,
    };
    let severity = revisions::sanction(cause, restriction_kind).ok_or(BAD)?;
    if let Some(references) = &input.related_reports {
        if !revisions::quality_evidence_scope(
            cause,
            restriction_kind,
            input.target != "author",
            references.len(),
        ) {
            return Err(BAD);
        }
    }
    let rounds = collection(&a).await?;
    let target_round = parse_id(&raw)?;
    let row = rounds
        .find_one(doc! {"_id":target_round})
        .projection(doc! {"owner":1,"votes.id":1,"votes.account":1})
        .await?
        .ok_or(MISSING)?;
    let key = if input.target == "author" {
        text_field(&row, "owner")?
    } else {
        report_account(&row, &input.target)?
    };
    let case_paper_id = if input.related_reports.is_some() {
        target_round.to_hex()
    } else {
        raw
    };
    let mut case = doc! {"kind":"sanction","paperId":&case_paper_id,"target":&input.target,"account":key,
    "category":&input.category,"restriction":&input.restriction,"severity":severity,"active":true,
    "reason":&input.reason,"evidence":&input.evidence,"imposedBy":actor,"appealStatus":"available"};
    if let Some(references) = &input.related_reports {
        case.insert(
            "relatedReports",
            frozen_quality_reports(rounds, target_round, &input.target, key, references).await?,
        );
    }
    let display = (|| {
        publishing::display_plain(&input.reason, "/reason")?;
        publishing::display_plain(&input.evidence, "/evidence")?;
        for (index, report) in input.related_reports.iter().flatten().enumerate() {
            let path = format!("/relatedReports/{index}");
            publishing::display_plain(&report.locator, &format!("{path}/locator"))?;
            publishing::display_plain(&report.finding, &format!("{path}/finding"))?;
        }
        Ok(())
    })();
    let receipt = insert_case(
        &a,
        case,
        &json!([
            "sanction",
            case_paper_id,
            input.target,
            input.category,
            input.restriction,
            input.evidence
        ]),
        display,
    )
    .await?;
    if !receipt.status().is_success() {
        return Ok(receipt);
    }
    // Replays of a restored case must not cancel later legitimate assignments.
    if restriction(&a, key).await? != "normal" {
        let now = DateTime::now();
        let mut remove = cancellable_tickets(now);
        remove.insert("account", key);
        rounds
            .update_many(
                doc! {"status":{"$in":REVIEWABLE.to_vec()},"tickets.account":key},
                doc! {"$pull":{"tickets":remove},"$inc":{"reviewRevision":1_i64},
                "$push":{"dispatchEvents":crate::live::history::cancel(Some(key),now)}},
            )
            .await?;
    }
    Ok(receipt)
}

#[utoipa::path(post,path="/api/v1/account/papers/appeals/{id}",operation_id="appealPaperRestriction",params(("id"=String,Path)),request_body=Reason,security(("BrowserSession"=[]),("NyxIDProxy"=[])),responses((status=200,description="File an appeal under the restricted account, including during a ban.")))]
// verus-boundary 7dcce6d373454fcd0eba72c6980fb4e7db52aa8b68948846712c546f2c4027bb Opens an account appeal with a guarded MongoDB update and reconciles the stored reason with repeat_appeal.
pub(super) async fn appeal(
    State(a): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
    Json(input): Json<Reason>,
) -> Result<Response> {
    let key = principal(&a, &h, false).await?;
    if !checked_text(&input.reason, 2048) {
        return Err(BAD);
    }
    collection(&a).await?;
    let c = cases(&a);
    let filter = doc! {"_id":parse_id(&raw)?,"kind":"sanction","account":key};
    if let Err(error) = publishing::display_plain(&input.reason, "/reason") {
        if let Some(row) = c.find_one(filter).await? {
            if row.get_str("appealReason").ok() == Some(input.reason.as_str()) {
                return Ok(Json(case_view(&row)?).into_response());
            }
        }
        return Ok(error.into_response());
    }
    let mut open = filter.clone();
    open.insert("appealStatus", "available");
    let saved = c
        .find_one_and_update(
            open,
            doc! {"$set":{"appealStatus":"pending","appealReason":&input.reason}},
        )
        .return_document(ReturnDocument::After)
        .await?;
    let row = match saved {
        Some(row) => row,
        None => {
            let row = c.find_one(filter).await?.ok_or(MISSING)?;
            let prior_reason = match row.get("appealReason") {
                Some(mongodb::bson::Bson::String(reason)) => Some(reason),
                _ => None,
            };
            if !workflow::repeat_appeal(prior_reason, input.reason) {
                return Err(STALE);
            }
            row
        }
    };
    Ok(Json(case_view(&row)?).into_response())
}

#[utoipa::path(post,path="/api/v1/admin/papers/appeals/{id}",operation_id="resolvePaperAppeal",params(("id"=String,Path)),request_body=Resolution,security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[]),("NyxIDProxy"=[],"NyxIDForwardedBearer"=[]),("NyxIDServiceAccount"=[])),responses((status=200,description="Decide a pending appeal. Restoring this case preserves other active restrictions.")))]
// verus-boundary 86ebc5d4e29720b2b5c1fbb02aa0122fb2a47e9b9cf7a4eeb162ac4a5d129dda Applies the verified appeal-resolution outcome to the moderator's conditional MongoDB update, then reconciles a repeated request.
pub(super) async fn resolve(
    State(a): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
    Json(input): Json<Resolution>,
) -> Result<Response> {
    let actor = moderator(&a, &h, Method::POST).await?;
    if !checked_text(&input.reason, 2048) {
        return Err(BAD);
    }
    collection(&a).await?;
    let c = cases(&a);
    let oid = parse_id(&raw)?;
    let (decision, active) = revisions::resolve_appeal(input.restore);
    let status = match decision {
        revisions::Appeal::Restored => "restored",
        revisions::Appeal::Upheld => "upheld",
    };
    if let Err(error) = publishing::display_plain(&input.reason, "/reason") {
        if let Some(row) = c.find_one(doc! {"_id":oid,"kind":"sanction","appealStatus":status,"decisionReason":&input.reason}).await? {
            return Ok(Json(case_view(&row)?).into_response());
        }
        return Ok(error.into_response());
    }
    let mut update = doc! {"$set":{"appealStatus":status,"active":active,"decisionReason":&input.reason,"decidedBy":actor}};
    if input.restore {
        update.insert("$currentDate", doc! {"restoredAt":true});
    }
    let row = c
        .find_one_and_update(
            doc! {"_id":oid,"kind":"sanction","appealStatus":"pending"},
            update,
        )
        .return_document(ReturnDocument::After)
        .await?;
    if let Some(row) = row {
        return Ok(Json(case_view(&row)?).into_response());
    }
    let prior = c
        .find_one(doc! {"_id":oid,"appealStatus":status,"decisionReason":&input.reason})
        .await?
        .ok_or(STALE)?;
    Ok(Json(case_view(&prior)?).into_response())
}

#[utoipa::path(post,path="/api/v1/admin/papers/{id}/return",operation_id="returnPaperForCorrection",params(("id"=String,Path)),request_body=Reason,security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[]),("NyxIDProxy"=[],"NyxIDForwardedBearer"=[]),("NyxIDServiceAccount"=[])),responses((status=200,description="Return a paper or pause a running plan. Created problems and associated receipts are retained.")))]
// verus-boundary bcd970cd79efd38ae35f3de08dee327928ac66866f158e1c211c4f84b29a05c7 Applies the verified moderation transition and writes the selected pause or return with its revision guard and milestone.
pub(super) async fn moderate(
    State(a): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
    Json(input): Json<Reason>,
) -> Result<Response> {
    let actor = moderator(&a, &h, Method::POST).await?;
    if !checked_text(&input.reason, 2048) {
        return Err(BAD);
    }
    let rounds = collection(&a).await?;
    let oid = parse_id(&raw)?;
    for _ in 0..3 {
        let row = rounds.find_one(doc! {"_id":oid}).await?.ok_or(MISSING)?;
        let stage = text_field(&row, "status")?;
        use revisions::Moderation;
        let action = revisions::moderation(
            Phase::from_stored(stage),
            row.get_bool("pauseRequested").ok() == Some(true),
            row.get_str("reason").ok() == Some(&input.reason),
        );
        let mut set = doc! {"reason":&input.reason,"moderatedBy":&actor};
        match action {
            Moderation::Replay => return Ok(Json(summary(&row)?).into_response()),
            Moderation::Reject => return Err(STALE),
            Moderation::Return => {
                set.extend(doc! {"status":"returned","active":false,"credits":[]})
            }
            Moderation::Pause => {
                set.insert("pauseRequested", true);
            }
        }
        if let Err(error) = publishing::display_plain(&input.reason, "/reason") {
            return Ok(error.into_response());
        }
        let mut update = doc! {"$set":set};
        if matches!(action, Moderation::Return) {
            let now = DateTime::now();
            update.insert("$pull", doc! {"tickets":cancellable_tickets(now)});
            update.insert(
                "$push",
                doc! {"milestones":milestone("returned"),
                "dispatchEvents":crate::live::history::cancel(None,now)},
            );
        }
        let mut guard = doc! {"_id":oid,"status":stage,"decisionWork":{"$ne":"select"}};
        if matches!(action, Moderation::Pause) {
            guard.insert("pauseRequested", doc! {"$ne":true});
        }
        if let Some(updated) = rounds
            .find_one_and_update(guard, update)
            .return_document(ReturnDocument::After)
            .await?
        {
            return Ok(Json(summary(&updated)?).into_response());
        }
    }
    Err(STALE)
}
// verus-boundary 3042adc0369d177c683d5b43b89102f33c11c2dff10483aedece180e6beb7a65 Registers the governance and appeal handlers on the Axum router.
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/papers/{id}/concerns", post(concern))
        .route("/api/v1/admin/papers/cases", get(case_queue))
        .route("/api/v1/admin/papers/{id}/evidence", get(evidence))
        .route(
            "/api/v1/admin/papers/{id}/reports/{reportId}/history",
            get(reviewer_history),
        )
        .route("/api/v1/admin/papers/{id}/sanctions", post(sanction))
        .route("/api/v1/admin/papers/{id}/return", post(moderate))
        .route("/api/v1/account/papers/appeals/{id}", post(appeal))
        .route("/api/v1/admin/papers/appeals/{id}", post(resolve))
}
