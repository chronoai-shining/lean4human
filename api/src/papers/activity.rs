//! Account-scoped projection of paper rounds, current assignments and durable receipts.
use super::{community::text_field, *};
use crate::{
    catalog_policy::{milestone_evidence_policy, MilestoneKind, MilestoneTargetKind},
    honors::{HonorEvidenceRef, HonorMilestone},
};
use mongodb::bson::DateTime;

// verus-boundary 85b1b5340e1ae305c3729cf72f02114fb070c7258e628442633e605b888b94dc Converts a stored BSON datetime to the timestamp representation of the activity API.
fn timestamp(value: DateTime) -> Result<String> {
    value.try_to_rfc3339_string().map_err(|_| DATA)
}

// verus-boundary 7db43e40872964db6c4c37638f95bf1b22e8da21f2db6e6b76bbc4b0c1fdc68d Decodes the two optional BSON ticket markers for the verified ticket_terms decision.
fn ticket_terms(ticket: &Document) -> (bool, u8) {
    publication_policy::assignment::ticket_terms(
        ticket.get_bool("claimed").ok(),
        ticket.get_i32("timeoutPenalty").ok(),
    )
}

// verus-boundary 277d76bfcc0b2dc6540c6007243e662eeae7389bc6892fc3d5509e99a321ad90 Builds account JSON from scoped MongoDB rows and applies activity_context before rendering private review and assignment fields.
fn entry(row: &Document, account: &str) -> Result<Value> {
    let owner = row.get_bool("isOwner").map_err(|_| DATA)?;
    let readable = round_readable(row, owner)?;
    let earned = row.get_bool("earnedCredit").map_err(|_| DATA)?;
    let correction = row.get_bool("creditedCorrection").map_err(|_| DATA)?;
    let missed = row.get_i64("missedAssignments").map_err(|_| DATA)?;
    if !has_activity_context(row, readable) {
        return Ok(json!({
            "id":id(row)?, "balanceOnly":true, "receipts":[],
            "earnedCredit":earned, "creditedCorrection":correction, "missedAssignments":missed,
        }));
    }
    let mut item = summary(row)?;
    let review = row
        .get_document("vote")
        .ok()
        .map(|v| {
            let report = v.get_document("report").map_err(|_| DATA)?;
            let mut review = json!({
                "approved":v.get_bool("approved").ok(),
                "at":v.get_datetime("recordedAt").ok().copied().map(timestamp).transpose()?,
                "coverage":report.get_str("coverage").map_err(|_| DATA)?,
                "objectionResponse":report.get_str("objectionResponse").ok()
            });
            if community::finding_protocol(row)? {
                review["materialOnly"] = json!(v.get_bool("materialOnly").unwrap_or(false));
                let mut findings = Vec::new();
                for finding in row.get_array("myFindings").map_err(|_| DATA)? {
                    let finding = finding.as_document().ok_or(DATA)?;
                    let mut item = corrections::finding_result(finding)?;
                    item["role"] = json!(if text_field(finding, "raisedBy")? == account {
                        "raised"
                    } else {
                        "reviewed"
                    });
                    findings.push(item);
                }
                review["findings"] = json!(findings);
            } else {
                let (_, confirmed) = publication_policy::review_honors(
                    false,
                    corrections::revision_requested(row),
                    earned,
                    v.get_bool("approved").ok() == Some(false),
                    None,
                );
                if confirmed {
                    review["confirmedObjection"] = json!(true);
                }
            }
            Ok::<_, ApiError>(review)
        })
        .transpose()?;
    let assignment = row
        .get_document("ticket")
        .ok()
        .map(|t| {
            let (claimed, penalty) = ticket_terms(t);
            Ok::<_, ApiError>(json!({
                "at":t.get_datetime("issuedAt").ok().copied().map(timestamp).transpose()?,
                "expiresAt":timestamp(*t.get_datetime("expiresAt").map_err(|_| DATA)?)?,
                "claimed":claimed, "timeoutPenalty":penalty,
            }))
        })
        .transpose()?;
    let receipts = row
        .get_array("receipts")
        .map_err(|_| DATA)?
        .iter()
        .map(|result| {
            let r = result.as_document().ok_or(DATA)?;
            Ok(
                json!({"kind":"create","locator":r.get_str("locator").map_err(|_| DATA)?,
            "problemId":r.get_str("problemId").map_err(|_| DATA)?,
            "publicationStage":r.get_str("publicationStage").map_err(|_| DATA)?}),
            )
        })
        .collect::<Result<Vec<_>>>()?;
    item["canReadPaper"] = json!(readable);
    item["earnedCredit"] = json!(earned);
    item["creditedCorrection"] = json!(correction);
    item["missedAssignments"] = json!(missed);
    item["createdAt"] = json!(submitted_at(row)?);
    item["submission"] = json!(owner.then(
        || json!({"attribution":match row.get_str("submissionChannel") {
            Ok("proxy") => "proxy", Ok("browser") => "browser", _ => "account",
        }})
    ));
    item["assignment"] = json!(assignment);
    item["review"] = json!(review);
    item["receipts"] = json!(receipts);
    Ok(item)
}

// verus-boundary d2b6be89e962c9d84146f174580165147e4f872f8db3cc02206771ea255c7ce3 Decodes the round's stored phase and comment visibility for the verified round_readable decision.
fn round_readable(row: &Document, owner: bool) -> Result<bool> {
    let public = !owner
        && !row.contains_key("treeScope")
        && PUBLIC_STATES.contains(&text_field(row, "status")?);
    Ok(workflow::round_readable(
        owner,
        public,
        corrections::comments_public(row),
    ))
}

// verus-boundary adc223bd58f50d2f821f9d7cacdf2a32f7c36b0d5169165264ba7b517f988cd8 Passes decoded MongoDB ticket and vote facts to the verified activity_context rule.
fn has_activity_context(row: &Document, readable: bool) -> bool {
    publication_policy::activity_context(
        readable,
        row.get_document("vote").is_ok(),
        row.get_document("ticket").is_ok(),
    )
}

struct ActivityProjection {
    filter: Document,
    live_tickets: Document,
    owner: Document,
    vote: Document,
    ticket: Document,
    earned: Document,
    credited_correction: Document,
    missed: Document,
    my_findings: Document,
}

// verus-boundary 1094f1c029b66f25fd6eb022c6fcdbb76f8d2a7393b34e058773f4b5a80a4b05 Builds MongoDB query and projection expressions scoped to the current account and timestamp.
fn activity_projection(key: &str, now: DateTime) -> ActivityProjection {
    let facts = community::round_credits(key, now);
    let mut matches = facts.matches;
    let live_tickets = doc! {"status":{"$in":community::REVIEWABLE.to_vec()},
    "tickets":{"$elemMatch":{"account":key,"expiresAt":{"$gt":now}}}};
    matches.extend([
        doc! {"owner":key},
        doc! {"votes.account":key},
        live_tickets.clone(),
    ]);
    let owner = doc! {"$eq":["$owner",key]};
    let vote =
        doc! {"$first":{"$filter":{"input":"$votes","as":"v","cond":{"$eq":["$$v.account",key]}}}};
    let ticket = doc! {"$first":{"$filter":{"input":"$tickets","as":"t","cond":{"$and":[
        {"$in":["$status",community::REVIEWABLE.to_vec()]},{"$eq":["$$t.account",key]},{"$gt":["$$t.expiresAt",now]}
    ]}}}};
    let credited_correction =
        doc! {"$and":[&facts.earned, {"$in":[key,{"$ifNull":["$commentAuthors",[]]}]}]};
    ActivityProjection {
        filter: doc! {"$or":matches},
        live_tickets,
        owner,
        vote,
        ticket,
        earned: facts.earned,
        credited_correction,
        missed: facts.missed,
        my_findings: doc! {"$filter":{"input":{"$ifNull":["$findings",[]]},"as":"f",
        "cond":{"$or":[{"$eq":["$$f.raisedBy",key]},{"$eq":["$$f.resolvedBy",key]}]}}},
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PaperHonors {
    submitted_rounds: u64,
    accepted_rounds: u64,
    credited_corrections: u64,
    independent_reviews: u64,
    confirmed_objections: u64,
    active_assignments: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    next_assignment_expires_at: Option<String>,
    credits: i64,
    pending_limit: i32,
    restriction: HonorRestriction,
    active_cases: u64,
    open_appeals: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    latest_evidence: Option<PaperLatestEvidence>,
    charted_edges: PaperEdgeCounts,
}

#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PaperHonorRole {
    Curator,
    Corrector,
    Reviewer,
    Objector,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PaperLatestEvidence {
    target_kind: MilestoneTargetKind,
    round_id: String,
    role: PaperHonorRole,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    locator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    at: Option<String>,
}

#[derive(Clone)]
struct PaperReceipt {
    evidence: HonorEvidenceRef,
    role: PaperHonorRole,
    at: Option<DateTime>,
    context: bool,
}

// verus-boundary f83ebd2443744b4dc966c9b601153bdb13da4cca25ec686e6ff43cbaa5aa54a0 Encodes scoped BSON values after milestone_evidence_policy decides where the pointer may link and which fields it may show.
fn paper_receipt(
    row: &Document,
    kind: MilestoneKind,
    role: PaperHonorRole,
    at: Option<DateTime>,
    context: bool,
    locator: Option<&str>,
) -> Result<PaperReceipt> {
    let status = text_field(row, "status")?;
    let public = !row.contains_key("treeScope")
        && publication_policy::round_in_public_directory(
            PUBLIC_STATES.contains(&status),
            status == "changes-requested",
            row.get_str("decisionSlot").is_ok(),
        );
    let (target_kind, include_title) = milestone_evidence_policy(kind, context, public);
    let title = row
        .get_str("title")
        .ok()
        .and_then(publishing::readable_plain);
    Ok(PaperReceipt {
        evidence: HonorEvidenceRef {
            target_kind,
            target_id: id(row)?,
            title: title.filter(|_| include_title).map(str::to_owned),
            locator: locator.filter(|_| include_title).map(str::to_owned),
            pull_request_number: None,
            proof_sha: None,
            verdict: None,
        },
        role,
        at,
        context,
    })
}

// verus-boundary 071f1a46cba104ad7475849c87c036ccd2dec64a85f348c3de931da230005b97 Compares stored timestamps and round IDs for the verified evidence selection.
fn prefer_receipt(current: Option<&PaperReceipt>, candidate: &PaperReceipt, latest: bool) -> bool {
    let Some(current) = current else {
        return true;
    };
    let (candidate_id, current_id) = (&candidate.evidence.target_id, &current.evidence.target_id);
    publication_policy::prefer_paper_evidence(
        latest,
        candidate.at.map(|v| v.timestamp_millis()),
        current.at.map(|v| v.timestamp_millis()),
        if latest {
            candidate_id >= current_id
        } else {
            candidate_id < current_id
        },
    )
}

#[derive(Default)]
struct FirstReceipt {
    count: u64,
    at: Option<DateTime>,
    evidence: Option<PaperReceipt>,
}

impl FirstReceipt {
    // verus-boundary 59fc34074cb6389f49423d760c40f6e065945f2aec2f8461d733c58f5f11c1cd Converts MongoDB datetimes to milliseconds for earliest_receipt, stores the selected time and increments the count from the current query.
    fn observe(&mut self, receipt: PaperReceipt, latest: &mut Option<PaperReceipt>) {
        self.at = workflow::earliest_receipt(
            self.count == 0,
            self.at.map(|v| v.timestamp_millis()),
            receipt
                .at
                .filter(|_| receipt.context)
                .map(|v| v.timestamp_millis()),
        )
        .map(DateTime::from_millis);
        self.count += 1;
        if prefer_receipt(latest.as_ref(), &receipt, true) {
            *latest = Some(receipt.clone());
        }
        if prefer_receipt(self.evidence.as_ref(), &receipt, false) {
            self.evidence = Some(receipt);
        }
    }
}

// verus-boundary d4389d0e1d6cd5d0ffb233c2388114540ef72e28bef02dc7da9a1ab8d8238943 Sums projected BSON counts from qualifying rounds and returns an error if the total is unrepresentable.
pub(super) fn accumulate_edges(total: &mut PaperEdgeCounts, counts: PaperEdgeCounts) -> Result<()> {
    let result = PaperEdgeCounts {
        create: total.create.checked_add(counts.create).ok_or(DATA)?,
        local: total.local.checked_add(counts.local).ok_or(DATA)?,
        external: total.external.checked_add(counts.external).ok_or(DATA)?,
        derived: total.derived.checked_add(counts.derived).ok_or(DATA)?,
    };
    publication_policy::edge_counts_summary(
        result.create,
        result.local,
        result.external,
        result.derived,
    )
    .ok_or(DATA)?;
    *total = result;
    Ok(())
}

// verus-boundary af3a2d97498a9490fb3bd24f5d1270552706c95a3a9671094e124ff7e8ecb118 Reads recorded event statuses and dates from the BSON history and obtains the minimum timestamp for the specified statuses.
fn first_transition(row: &Document, states: &[&str]) -> Option<DateTime> {
    row.get_array("milestones")
        .ok()?
        .iter()
        .filter_map(|event| event.as_document())
        .filter(|event| text_field(event, "status").is_ok_and(|value| states.contains(&value)))
        .filter_map(|event| event.get_datetime("at").ok().copied())
        .min()
}

// verus-boundary 2af8598a7f907e47a955fd25a09240f15a682bd76c0b086888bfb3208c877557 Reads account-scoped MongoDB projections, applies activity_context, ticket_terms, review_honors and earliest_receipt, then encodes the honors and governance response.
pub(crate) async fn honors(
    a: &App,
    issuer: &str,
    subject: &str,
) -> Result<(PaperHonors, Vec<HonorMilestone>)> {
    let key = account_key(issuer, subject);
    let rounds = a.store.durable_collection("papers");
    let projection = activity_projection(&key, DateTime::now());
    let mut rows = rounds.aggregate([
        doc! {"$match": projection.filter},
        doc! {"$project": {
            "status": 1, "title":1, "decisionSlot": 1, "milestones": 1, "treeScope.node":1,
            "edgeCounts":{"$cond":[&projection.owner,edge_counts_projection(),"$$REMOVE"]},
            "reviewProtocol":1, "myFindings":projection.my_findings,
            "isOwner": projection.owner, "vote": projection.vote, "ticket": projection.ticket,
            "earnedCredit": projection.earned, "creditedCorrection": projection.credited_correction,
            "missedAssignments": projection.missed,
        }},
        doc! {"$project": {
            "status": 1, "title":1, "edgeCounts":1, "decisionSlot": 1, "treeScope.node":1,
            "milestones.status": 1, "milestones.at": 1, "milestones.from": 1,
            "isOwner": 1, "vote.approved": 1, "vote.recordedAt": 1, "ticket.expiresAt": 1, "ticket.claimed":1,
            "reviewProtocol":1, "myFindings.status":1, "myFindings.locator":1, "vote.materialOnly":1,
            "earnedCredit": 1, "creditedCorrection": 1, "missedAssignments": 1,
        }},
    ]).max_time(std::time::Duration::from_secs(3)).await?;
    let (mut submitted, mut active_assignments) = (0, 0);
    let (mut earned, mut missed) = (0_i64, 0_i64);
    let mut next_expires: Option<DateTime> = None;
    let [mut accepted, mut corrected, mut reviewed, mut objected] =
        std::array::from_fn(|_| FirstReceipt::default());
    let mut latest = None;
    let mut charted_edges = PaperEdgeCounts::default();
    use MilestoneKind::*;
    use PaperHonorRole::*;
    while let Some(row) = rows.try_next().await? {
        let owner = row.get_bool("isOwner").map_err(|_| DATA)?;
        let has_credit = row.get_bool("earnedCredit").map_err(|_| DATA)?;
        earned = earned.checked_add(i64::from(has_credit)).ok_or(DATA)?;
        missed = missed
            .checked_add(row.get_i64("missedAssignments").map_err(|_| DATA)?)
            .ok_or(DATA)?;
        let context = has_activity_context(&row, round_readable(&row, owner)?);
        let accepted_at = first_transition(&row, &["verified", "accepted"]);
        if row.get_bool("creditedCorrection").map_err(|_| DATA)? {
            corrected.observe(
                paper_receipt(
                    &row,
                    FirstCreditedCorrection,
                    Corrector,
                    accepted_at,
                    context,
                    None,
                )?,
                &mut latest,
            );
        }
        if !context {
            continue;
        }
        let status = text_field(&row, "status")?;
        if owner {
            submitted += 1;
        }
        if publication_policy::counts_toward_paper_honors(
            owner,
            matches!(
                status,
                "accepted" | "verified" | "materializing" | "completed" | "blocked"
            ),
        ) {
            accepted.observe(
                paper_receipt(
                    &row,
                    FirstAcceptedPaper,
                    Curator,
                    accepted_at,
                    context,
                    None,
                )?,
                &mut latest,
            );
            if let Some(counts) = projected_edge_counts(&row)? {
                accumulate_edges(&mut charted_edges, counts)?;
            }
        }
        if let Ok(vote) = row.get_document("vote") {
            let confirmed_findings = if community::finding_protocol(&row)? {
                Some(
                    row.get_array("myFindings")
                        .map_err(|_| DATA)?
                        .iter()
                        .filter_map(bson::Bson::as_document)
                        .filter(|finding| finding.get_str("status").ok() == Some("confirmed")),
                )
            } else {
                None
            };
            let (scientific, confirmed) = publication_policy::review_honors(
                vote.get_bool("materialOnly").unwrap_or(false),
                corrections::revision_requested(&row),
                has_credit,
                vote.get_bool("approved").ok() == Some(false),
                confirmed_findings
                    .clone()
                    .map(|mut findings| findings.next().is_some()),
            );
            if scientific {
                reviewed.observe(
                    paper_receipt(
                        &row,
                        FirstIndependentReview,
                        Reviewer,
                        vote.get_datetime("recordedAt").ok().copied(),
                        context,
                        None,
                    )?,
                    &mut latest,
                );
            }
            if confirmed {
                let locator = confirmed_findings
                    .into_iter()
                    .flatten()
                    .find_map(|finding| finding.get_str("locator").ok());
                objected.observe(
                    paper_receipt(
                        &row,
                        FirstConfirmedObjection,
                        Objector,
                        first_transition(&row, &["changes-requested"]),
                        context,
                        locator,
                    )?,
                    &mut latest,
                );
            }
        }
        if let Some(ticket) = row
            .get_document("ticket")
            .ok()
            .filter(|t| ticket_terms(t).0)
        {
            active_assignments += 1;
            let expires = *ticket.get_datetime("expiresAt").map_err(|_| DATA)?;
            next_expires = Some(next_expires.map_or(expires, |old| old.min(expires)));
        }
    }
    let credits = publication_policy::assignment::balance(earned, missed).ok_or(DATA)?;
    let standing = community::honor_standing(a, &key).await?;
    let pending_limit = community::limit_for(&standing.restriction.status, credits)?;
    let mut milestones = Vec::new();
    for (kind, receipt) in [
        (FirstAcceptedPaper, &accepted),
        (FirstCreditedCorrection, &corrected),
        (FirstIndependentReview, &reviewed),
        (FirstConfirmedObjection, &objected),
    ] {
        if receipt.count > 0 {
            milestones.push(HonorMilestone::new(
                kind,
                receipt.at,
                receipt.evidence.as_ref().map(|r| r.evidence.clone()),
            )?);
        }
    }
    let latest_evidence = latest
        .map(|receipt| {
            Ok::<_, ApiError>(PaperLatestEvidence {
                target_kind: receipt.evidence.target_kind,
                round_id: receipt.evidence.target_id,
                title: receipt.evidence.title,
                locator: receipt.evidence.locator,
                role: receipt.role,
                at: receipt.at.map(timestamp).transpose()?,
            })
        })
        .transpose()?;
    Ok((
        PaperHonors {
            submitted_rounds: submitted,
            accepted_rounds: accepted.count,
            credited_corrections: corrected.count,
            independent_reviews: reviewed.count,
            confirmed_objections: objected.count,
            active_assignments,
            next_assignment_expires_at: next_expires.map(timestamp).transpose()?,
            credits,
            pending_limit,
            restriction: standing.restriction,
            active_cases: standing.active_cases,
            open_appeals: standing.open_appeals,
            latest_evidence,
            charted_edges,
        },
        milestones,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AssignmentQuery {
    watch: Option<String>,
}

#[utoipa::path(get,path="/api/v1/account/paper-assignments",operation_id="readMyPaperAssignments",
    params(("watch"=Option<String>,Query,description="Previously displayed round ID. Returns only the caller's report and timeout counters, even after the ticket disappears.")),
    security(("BrowserSession"=[])),
    responses((status=200,description="Subject, observedAt and all current personal tasks in deadline order, including legacy invitations. claimed and timeoutPenalty describe separate ticket terms. missedAssignments is the cumulative personal debit count for this round, including outstanding overdue tickets."),
        (status=400,description="Invalid round ID"),(status=401,description="Login required"),(status=409,description="Browser account changed")))]
// verus-boundary e5ec0d7d954a1f3266a62052ba23b08c413f1dd7e592953745d676896050fd66 Authenticates the browser, reads live MongoDB tickets and own round receipts using one clock, and serializes ticket_terms.
pub(super) async fn assignments(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<AssignmentQuery>,
) -> Result<Json<Value>> {
    let (_, session) = auth::verified_browser_session(&a, &h)?;
    let key = account_key(&session.issuer, &session.subject);
    let now = DateTime::now();
    let projection = activity_projection(&key, now);
    let watch = q
        .watch
        .as_deref()
        .map(ObjectId::parse_str)
        .transpose()
        .map_err(|_| BAD)?;
    let mut filters = vec![projection.live_tickets];
    if let Some(oid) = watch {
        filters.push(doc! {"_id":oid});
    }
    // The watched round can have become private. Make an unrelated round
    // indistinguishable from a missing one and project only the caller's facts.
    let mut outcome = watch.map(|oid| {
        json!({
            "roundId":oid.to_hex(),"reviewed":false,"materialOnly":false,"missedAssignments":0
        })
    });
    let mut rows = collection(&a)
        .await?
        .aggregate([
            doc! {"$match":{"$or":filters}},
            doc! {"$project":{"title":1,"status":1,"ticket":projection.ticket,
            "vote":projection.vote,"missedAssignments":projection.missed}},
            doc! {"$project":{"title":1,"status":1,"missedAssignments":1,
            "reviewed":{"$eq":[{"$type":"$vote"},"object"]},
            "materialOnly":{"$ifNull":["$vote.materialOnly",false]},
            "ticket.issuedAt":1,"ticket.expiresAt":1,"ticket.claimed":1,"ticket.timeoutPenalty":1}},
            doc! {"$sort":{"ticket.expiresAt":1,"_id":1}},
        ])
        .max_time(std::time::Duration::from_secs(3))
        .await?;
    let mut tasks = Vec::new();
    while let Some(row) = rows.try_next().await? {
        let oid = row.get_object_id("_id").map_err(|_| DATA)?;
        let missed = row.get_i64("missedAssignments").map_err(|_| DATA)?;
        if Some(oid) == watch {
            outcome = Some(json!({"roundId":oid.to_hex(),
                "reviewed":row.get_bool("reviewed").map_err(|_| DATA)?,
                "materialOnly":row.get_bool("materialOnly").map_err(|_| DATA)?,
                "missedAssignments":missed}));
        }
        if let Ok(ticket) = row.get_document("ticket") {
            let (claimed, penalty) = ticket_terms(ticket);
            tasks.push(json!({
                "roundId":oid.to_hex(),"title":text_field(&row,"title")?,"status":text_field(&row,"status")?,
                "issuedAt":ticket.get_datetime("issuedAt").ok().copied().map(timestamp).transpose()?,
                "expiresAt":timestamp(*ticket.get_datetime("expiresAt").map_err(|_| DATA)?)?,
                "claimed":claimed,"timeoutPenalty":penalty,"missedAssignments":missed,
            }));
        }
    }
    Ok(Json(
        json!({"subject":session.subject,"observedAt":timestamp(now)?,
        "tasks":tasks,"watch":outcome}),
    ))
}

#[utoipa::path(get,path="/api/v1/account/agent-activity",operation_id="readMyAgentActivity",
    params(("before"=Option<String>,Query,description="Exclusive paper round cursor from the previous page")),
    security(("BrowserSession"=[]),("NyxIDProxy"=[])),
    responses((status=200,description="Own paper submissions, unexpired assignments, personal review outcomes, and submission delivery receipts, newest round first"),
        (status=400,description="Invalid cursor"),(status=401,description="Login required")))]
// verus-boundary ca8b379046e2bb68e476d230137ce2935a05673001c114e2bde0c0e382a21d4d Authenticates the account, executes MongoDB cursor pagination with its activity projection and serializes its entries.
pub(super) async fn read(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<Page>,
) -> Result<Json<Value>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let key = account_key(&issuer, &subject);
    let ActivityProjection {
        mut filter,
        owner: own,
        vote,
        ticket,
        earned,
        credited_correction,
        missed,
        my_findings,
        ..
    } = activity_projection(&key, DateTime::now());
    if let Some(before) = q.before {
        let cursor = ObjectId::parse_str(before)
            .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "invalid_activity_cursor"))?;
        filter.insert("_id", doc! {"$lt":cursor});
    }
    // Select the caller's evidence inside Mongo before projecting response fields.
    let receipts = doc! {"$filter":{"input":{"$ifNull":["$planResults",[]]},"as":"r",
    "cond":{"$and":[&own,{"$eq":["$$r.kind","create"]}]}}};
    let mut rows: Vec<Document> = collection(&a).await?.aggregate([
        doc! {"$match":filter}, doc! {"$sort":{"_id":-1}}, doc! {"$limit":PAGE as i64 + 1},
        doc! {"$project":{"title":1,"status":1,"decisionSlot":1,"treeScope.node":1,"pointCount":1,"isOwner":own,"submissionChannel":1,"vote":vote,"ticket":ticket,"receipts":receipts,
            "earnedCredit":earned,"creditedCorrection":credited_correction,"missedAssignments":missed,
            "milestones.status":1,"milestones.from":1,"reviewProtocol":1,"myFindings":my_findings}},
        doc! {"$project":{"title":1,"status":1,"decisionSlot":1,"treeScope.node":1,"pointCount":1,"isOwner":1,"submissionChannel":1,
            "earnedCredit":1,"creditedCorrection":1,"missedAssignments":1,"ticket.expiresAt":1,"ticket.issuedAt":1,
            "ticket.claimed":1,"ticket.timeoutPenalty":1,
            "vote.recordedAt":1,"vote.approved":1,"vote.report.coverage":1,"vote.report.objectionResponse":1,
            "milestones.status":1,"milestones.from":1,"vote.materialOnly":1,"reviewProtocol":1,"myFindings":1,
            "receipts.locator":1,"receipts.problemId":1,"receipts.publicationStage":1}}
    ]).await?.try_collect().await?;
    let next = pagination::retain_page(&mut rows, PAGE)
        .map(|i| id(&rows[i]))
        .transpose()?;
    Ok(Json(
        json!({"papers":rows.iter().map(|row| entry(row, &key)).collect::<Result<Vec<_>>>()?,"nextCursor":next}),
    ))
}

#[utoipa::path(get,path="/api/v1/account/agent-activity/{roundId}/review",operation_id="readMyPaperReview",
    params(("roundId"=String,Path,description="Paper round ID from the personal activity list")),
    security(("BrowserSession"=[]),("NyxIDProxy"=[])),responses(
        (status=200,description="Exact stored report submitted by the current account"),
        (status=401,description="Login required"),(status=404,description="No report for this account and round")))]
// verus-boundary b82bc775eb549f43a46aa33c94c2e405dd56306f5fa8f2d95607ecb8c6874317 Retrieves the authenticated reviewer's scoped stored report and encodes its receipt.
pub(super) async fn review(
    State(a): State<App>,
    headers: HeaderMap,
    Path(round): Path<String>,
) -> Result<Json<Value>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &headers, &Method::GET, false).await?;
    let account = account_key(&issuer, &subject);
    let row = collection(&a)
        .await?
        .find_one(doc! {"_id":parse_id(&round)?,"votes.account":&account})
        .projection(doc! {"_id":0,"votes":{"$elemMatch":{"account":&account}}})
        .await?
        .ok_or(MISSING)?;
    let report = row
        .get_array("votes")
        .map_err(|_| DATA)?
        .first()
        .and_then(|v| v.as_document())
        .and_then(|v| v.get_document("report").ok())
        .ok_or(DATA)?;
    Ok(Json(json!({"report":report})))
}
