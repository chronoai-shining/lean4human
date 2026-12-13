//! Pull-based random assignments and immutable, account-bound review receipts.
use super::*;
use mongodb::bson::{Bson, DateTime};

#[path = "governance.rs"]
mod governance;
#[path = "scientific_signals.rs"]
mod scientific_signals;
pub(super) use governance::{
    account_status, can_report_concern, credits, honor_standing, limit_for, round_credits,
    submission_limit,
};

pub(crate) use governance::HonorRestriction;

pub(super) const REVIEWABLE: [&str; 2] = ["pending", "adjudicating"];
const REVOKED: ApiError = ApiError(StatusCode::FORBIDDEN, "paper_participation_restricted");

// verus-boundary 060da240beba02ef884fdceabc8804277ed1904662409f8e96bf59ecce2051c8 Returns a borrowed BSON text field or reports an invalid stored paper record.
pub(super) fn text_field<'a>(row: &'a Document, key: &str) -> Result<&'a str> {
    row.get_str(key).map_err(|_| DATA)
}
// verus-boundary 0c84765ab71abf1f081c34846e5cee93af655406efb25d8ac1f20a08d7a9ce93 Decodes the optional array of BSON documents for stored review and governance fields.
pub(super) fn docs<'a>(row: &'a Document, field: &str) -> Result<Vec<&'a Document>> {
    match row.get(field) {
        None => Ok(Vec::new()),
        Some(Bson::Array(values)) => values.iter().map(|v| v.as_document().ok_or(DATA)).collect(),
        _ => Err(DATA),
    }
}
// verus-boundary 07059aea5eda15221390b69f9872c0314532960bd2de315b42d2def4e4f7fe53 Decodes the version marker and stored approval count and calls workflow::threshold.
pub(crate) fn threshold(row: &Document) -> Result<usize> {
    workflow::threshold(
        row.contains_key("decisionSlot"),
        row.get_i32("approvalThreshold").ok(),
    )
    .map(|n| n as usize)
    .ok_or(DATA)
}

// verus-boundary ea69d39f7d4801e5bc342a6748863679dcb11962ab7f214eb53da2f4610bce61 Follows stored parent version references, reads the persisted author lists and detects cycles in those MongoDB references.
pub(super) async fn authors(rounds: &Collection<Document>, row: &Document) -> Result<Vec<String>> {
    let mut authors = HashSet::from([text_field(row, "owner")?.to_owned()]);
    let mut seen = HashSet::new();
    let mut previous = std::borrow::Cow::Borrowed(row);
    loop {
        if let Ok(saved) = previous.get_array("reviewAuthors") {
            for author in saved {
                authors.insert(author.as_str().ok_or(DATA)?.to_owned());
            }
            break;
        }
        let Ok(prior) = previous.get_str("supersedes") else {
            break;
        };
        if !seen.insert(prior.to_owned()) {
            return Err(DATA);
        }
        previous = std::borrow::Cow::Owned(
            rounds
                .find_one(doc! {"_id":parse_id(prior)?})
                .projection(doc! {"owner":1,"supersedes":1,"reviewAuthors":1})
                .await?
                .ok_or(DATA)?,
        );
        authors.insert(text_field(&previous, "owner")?.to_owned());
    }
    let mut result: Vec<_> = authors.into_iter().collect();
    result.sort();
    Ok(result)
}

// verus-boundary e71bcf40a3b8da228160e4397d7b8a32f77911d48aa8d341f52a2358c8ac9cae Builds a MongoDB comparison filter from the stored revision and version fields.
pub(super) fn revision(row: &Document) -> Result<Document> {
    let mut filter =
        doc! {"_id":row.get_object_id("_id").map_err(|_|DATA)?, "status":text_field(row,"status")?};
    filter.insert("decisionWork", doc! {"$ne":"select"});
    filter.insert(
        "reviewRevision",
        row.get("reviewRevision")
            .cloned()
            .unwrap_or_else(|| Bson::Document(doc! {"$exists":false})),
    );
    Ok(filter)
}
/// Cancellation releases live tickets. A marked ticket already due is retained until
/// dispatch transfers its debit to the round's per-account count in one atomic write.
// verus-boundary c6ac9820feb7751b5ef12df0b4928aef43d172b9747a7f054aae860830156042 Builds the MongoDB filter for removing future-expiring tickets when closing a round.
pub(super) fn cancellable_tickets(now: DateTime) -> Document {
    doc! {"$or":[{"timeoutPenalty":{"$ne":1}},{"expiresAt":{"$gt":now}}]}
}

// verus-boundary 078480defb4823e21ee9f1581e3a03b990fe8e9056ad07a23e1a52e60f5b977d Creates the community's MongoDB indexes and initializes the corrections and governance collections.
pub(super) async fn indexes(a: &App, rounds: &Collection<Document>) -> Result<()> {
    a.store
        .durable_collection("paperTreeReviewDrafts")
        .create_index(
            IndexModel::builder()
                .keys(doc! {"expiresAt":1})
                .options(
                    IndexOptions::builder()
                        .expire_after(std::time::Duration::ZERO)
                        .build(),
                )
                .build(),
        )
        .await?;
    rounds
        .create_indexes([
            IndexModel::builder()
                .keys(doc! {"findings.status":1, "_id":-1})
                .options(
                    IndexOptions::builder()
                        .partial_filter_expression(doc! {"findings.status":{"$exists":true}})
                        .build(),
                )
                .build(),
            IndexModel::builder()
                .keys(doc! {"archiveSweepComplete":1,"status":1})
                .options(
                    IndexOptions::builder()
                        .partial_filter_expression(decision::incomplete_archive())
                        .build(),
                )
                .build(),
            IndexModel::builder()
                .keys(doc! {"decisionSlot":1,"status":1})
                .build(),
            IndexModel::builder()
                .keys(doc! {"decisionWork":1})
                .options(IndexOptions::builder().sparse(true).build())
                .build(),
        ])
        .await?;
    rounds.create_index(IndexModel::builder().keys(doc!{"tickets.account":1}).options(
        IndexOptions::builder().unique(true).partial_filter_expression(doc!{"tickets.account":{"$exists":true},"status":{"$in":REVIEWABLE.to_vec()}}).build()
    ).build()).await?;
    rounds
        .create_index(
            IndexModel::builder()
                .keys(doc! {"tickets.expiresAt":1})
                .build(),
        )
        .await?;
    rounds
        .create_index(
            IndexModel::builder()
                .keys(doc! {"reviewTimeouts.$**":1})
                .build(),
        )
        .await?;
    governance::indexes(a).await
}

// verus-boundary 91db10fe42faecd5c08f77f85564875b8aec9769ed8146e1d8c9dba6b864170b Authenticates the HTTP request and maps its issuer and subject to the scoped paper account key.
async fn principal(a: &App, h: &HeaderMap, agent_only: bool) -> Result<String> {
    let (issuer, sub, _) = auth::paper_principal(a, h, &Method::POST, agent_only).await?;
    Ok(account_key(&issuer, &sub))
}

// verus-boundary c6ca82b415fe9c94434c35bdbb903754e89585b2232d88a320f95c8530066958 Resolves the current MongoDB governance standing, then applies may_review to authorize the dispatch request.
pub(super) async fn check_reviewer(a: &App, account: &str) -> Result<()> {
    if workflow::may_review(governance::stored_standing(
        &governance::restriction(a, account).await?,
    )) {
        Ok(())
    } else {
        Err(REVOKED)
    }
}

#[derive(Deserialize)]
struct ClaimOptions {
    #[serde(default)]
    trees: bool,
}

#[utoipa::path(post,path="/api/v1/papers/review-task",operation_id="claimIndependentPaperReview",params(("trees"=Option<bool>,Query,description="Set true to also review frozen Paper tree nodes. Check the node, its direct children and every point. A tree report must include the assigned reviewDigest.")),security(("NyxIDProxy"=[])),responses((status=200,description="Return the caller's active assignment or assign this caller a random eligible round for two hours. A null paper means no eligible round was available.")))]
// verus-boundary 6ac5835489b120aabf3f3227e2f55e2735727fd67b6910ed0e10e49da958aa48 Authenticates a reader and forwards tree_access to the existing assignment actor.
async fn claim(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<ClaimOptions>,
) -> Result<Json<Value>> {
    let account = principal(&a, &h, true).await?;
    let result = if publication_policy::paper_tree::tree_access(a.paper_trees_paused, q.trees) {
        crate::paper_dispatch::claim_with_options(&a, &account, true).await?
    } else {
        crate::paper_dispatch::claim(&a, &account).await?
    };
    crate::presence::observe_review_agent(&a, &account).await;
    Ok(Json(result))
}

// verus-boundary 8f30a70229de2efe8a07a96f8ebb9049a68f9f37f54eb59568bd07502cd17b33 Decodes the optional BSON protocol and rejects unknown formats through the verified protocol selection.
pub(super) fn finding_protocol(row: &Document) -> Result<bool> {
    workflow::finding_protocol(
        row.contains_key("reviewProtocol"),
        row.get_str("reviewProtocol").ok() == Some(FINDINGS_PROTOCOL),
    )
    .ok_or(DATA)
}

struct ReviewedFindings {
    ballot: workflow::FindingBallot,
    records: Vec<Document>,
    credits: Vec<String>,
}

// verus-boundary 0103f69962eb45cd37b38f621a1ca3630f8290c7f535264290ed6c18fb37ca33 Matches responses against stored round-scoped IDs, decodes evidence and material ownership, and assembles the BSON records for the verified ballot.
fn review_findings(
    row: &Document,
    report: &PaperReport,
    reviewer: &str,
    digest_matches: bool,
) -> Result<ReviewedFindings> {
    let material = report.material_unavailable == Some(true);
    let supports = if material {
        if !workflow::material_handback(
            report.complete,
            report.checks.len(),
            report.findings.len(),
            checked_text(&report.coverage, 8192),
            report.source_sha256.as_deref().is_none_or(sha256),
        ) {
            return Err(BAD);
        }
        false
    } else {
        if !digest_matches {
            return Err(BAD);
        }
        approves(true, report, row, reviewer, digest_matches)?
    };
    let mut replies = BTreeMap::new();
    for reply in &report.responses {
        if replies.insert(reply.id.as_str(), reply).is_some() {
            return Err(BAD);
        }
    }
    let mut records = Vec::new();
    let mut credits = HashSet::new();
    let mut pending = false;
    let mut assigned_count = 0;
    let mut resolved = false;
    for stored in docs(row, "findings")? {
        let mut record = stored.clone();
        if !matches!(
            text_field(stored, "status")?,
            "pending" | "dismissed" | "confirmed"
        ) {
            return Err(DATA);
        }
        if text_field(stored, "status")? == "pending" {
            assigned_count += 1;
            let id = text_field(stored, "id")?;
            let raised_by = text_field(stored, "raisedBy")?;
            let reply = replies.remove(id).ok_or(BAD)?;
            let decision = workflow::finding_response(
                raised_by,
                reviewer,
                raised_by != reviewer,
                reply.id == id,
                checked_text(&reply.evidence, 2048),
                material,
                reply.verdict,
            );
            let status = match decision {
                workflow::Resolution::Invalid => return Err(BAD),
                workflow::Resolution::Pending => {
                    pending = true;
                    None
                }
                workflow::Resolution::Dismissed => Some("dismissed"),
                workflow::Resolution::Award(origin, witness) => {
                    credits.insert(origin.to_owned());
                    credits.insert(witness.to_owned());
                    Some("confirmed")
                }
            };
            if let Some(status) = status {
                resolved = true;
                record.extend(doc! {"status":status,"resolvedBy":reviewer,"resolutionEvidence":&reply.evidence});
            }
        }
        records.push(record);
    }
    if (text_field(row, "status")? == "adjudicating") != (assigned_count > 0) {
        return Err(DATA);
    }
    if !replies.is_empty() {
        return Err(BAD);
    }
    let mut claims = HashSet::new();
    for finding in &report.findings {
        if !checked_text(&finding.locator, 512)
            || !checked_text(&finding.claim, 2048)
            || !checked_text(&finding.evidence, 2048)
            || !claims.insert((&finding.locator, &finding.claim))
        {
            return Err(BAD);
        }
        pending = true;
        records.push(doc! {"id":uuid::Uuid::new_v4().to_string(),"locator":&finding.locator,
            "claim":&finding.claim,"evidence":&finding.evidence,"raisedBy":reviewer,"status":"pending"});
    }
    let material =
        workflow::material_only(material, assigned_count, resolved, report.findings.len());
    let ballot =
        workflow::finding_ballot(material, !credits.is_empty(), pending, supports).ok_or(BAD)?;
    let mut credits: Vec<_> = credits.into_iter().collect();
    credits.sort_unstable();
    Ok(ReviewedFindings {
        ballot,
        records,
        credits,
    })
}

#[utoipa::path(post,path="/api/v1/papers/reviews",operation_id="reviewPaperInventory",request_body=PaperReport,security(("NyxIDProxy"=[])),responses((status=200,description="Assigned report recorded. Answer every assigned pending finding by ID on findings-v1 rounds. Earlier rounds use objectionResponse."),(status=409,description="Expired, changed or unassigned round")))]
// verus-boundary c51bd630b5ad02492cbc843808d46f2b19a860e316da94c66aab6c8a416ad43f Authenticates a signed review, applies the verified ballot history, eligibility, budget and decision rules and atomically writes the result to MongoDB.
async fn review(
    State(a): State<App>,
    h: HeaderMap,
    Json(mut report): Json<PaperReport>,
) -> Result<Response> {
    let key = principal(&a, &h, true).await?;
    let rounds = collection(&a).await?;
    let oid = parse_id(&report.paper_id)?;
    if let Some(revision) = report.draft_revision {
        if !report.checks.is_empty() || revision < 1 {
            return Err(BAD);
        }
        check_reviewer(&a, &key).await?;
        let stored=rounds.find_one(doc!{"_id":oid,"treeScope":{"$exists":true},"votes":{
            "$elemMatch":{"id":&report.assignment_id,"account":&key,"report.draftRevision":revision}
        }}).projection(doc!{"votes.$":1}).await?;
        let saved = if let Some(row) = stored {
            docs(&row, "votes")?
                .first()
                .ok_or(DATA)?
                .get_document("report")
                .map_err(|_| DATA)?
                .clone()
        } else {
            let draft = active_draft(&a, &key, oid, &report.assignment_id)
                .await?
                .1
                .ok_or(STALE)?;
            if draft.get_i64("revision").ok() != Some(revision) {
                return Err(STALE);
            }
            draft
        };
        report.checks = bson::deserialize_from_bson(saved.get("checks").ok_or(DATA)?.clone())
            .map_err(|_| DATA)?;
    }
    let submitted = serialize_to_document(&report).map_err(|_| BAD)?;
    // Re-read after a concurrent revision. The original phase, receipt and expiry
    // decide whether an outstanding legacy or current report can still count.
    loop {
        let row = rounds.find_one(doc! {"_id":oid}).await?.ok_or(STALE)?;
        let prior = docs(&row, "votes")?;
        let history: Vec<_> = prior
            .iter()
            .map(|vote| publication_policy::PriorPaperVote {
                receipt_matches: (vote.get_str("account").ok() == Some(&key))
                    .then(|| vote.get_document("report").ok() == Some(&submitted)),
                supports: vote.get_bool("approved").ok() == Some(true),
            })
            .collect();
        let prior_approvals = match publication_policy::paper_vote_history(&history) {
            publication_policy::PaperVoteHistory::Recorded => {
                if row.get_str("decisionWork").ok() == Some("select") {
                    decision::apply(&a, oid).await?;
                }
                crate::presence::observe_review_agent(&a, &key).await;
                return Ok(Json(json!({"recorded":true})).into_response());
            }
            publication_policy::PaperVoteHistory::Conflict => return Err(STALE),
            publication_policy::PaperVoteHistory::New(count) => count,
        };
        check_reviewer(&a, &key).await?;
        let state = text_field(&row, "status")?;
        let now = DateTime::now();
        let tickets = docs(&row, "tickets")?;
        let assigned = tickets.iter().any(|t| {
            t.get_str("account").ok() == Some(&key)
                && t.get_str("id").ok() == Some(&report.assignment_id)
                && t.get_datetime("expiresAt")
                    .ok()
                    .is_some_and(|deadline| *deadline > now)
        });
        let has_slot = row.contains_key("decisionSlot");
        let is_owner = text_field(&row, "owner")? == key;
        let reviewable = REVIEWABLE.contains(&state);
        let adjudicating = state == "adjudicating";
        let structured = finding_protocol(&row)?;
        let response_allowed = if structured {
            report.objection_response.is_none()
        } else {
            report.findings.is_empty()
                && report.responses.is_empty()
                && report.material_unavailable.is_none()
                && publication_policy::paper_response_allowed(
                    adjudicating,
                    report
                        .objection_response
                        .as_deref()
                        .map(|s| checked_text(s, 2048)),
                )
        };
        // Live tickets predating stored contributor lists use the parent chain.
        let contributed = assigned
            && has_slot
            && !is_owner
            && reviewable
            && response_allowed
            && authors(rounds, &row).await?.contains(&key);
        if !publication_policy::paper_vote_eligible(reviewable, assigned, is_owner, contributed) {
            return Err(STALE);
        }
        if !response_allowed {
            return Err(BAD);
        }
        if let Ok(scope) = row.get_document("treeScope") {
            if !workflow::node_report(
                report.review_digest.as_deref() == Some(text_field(scope, "reviewDigest")?),
                report.complete,
                scope.get_bool("overlap").map_err(|_| DATA)?,
                report
                    .overlap_evidence
                    .as_deref()
                    .is_some_and(|s| checked_text(s, 2048)),
            ) {
                return Err(BAD);
            }
        } else if report.review_digest.is_some() || report.overlap_evidence.is_some() {
            return Err(BAD);
        }
        if let Err(error) = report.check_display() {
            return Ok(error.into_response());
        }
        let required = threshold(&row)?;
        let frozen = text_field(&row, "sourceSha256")?;
        let reported = report.source_sha256.as_deref();
        let digest_matches = reported == Some(frozen);
        let conflict = workflow::complete_digest_conflict(
            report.complete,
            report.material_unavailable == Some(true),
            reported.is_some_and(sha256),
            digest_matches,
        );
        // A digest discrepancy cannot mask an invalid point, attestation or reply.
        // Validate every remaining field before recording the separate observation.
        let findings = structured
            .then(|| review_findings(&row, &report, &key, digest_matches || conflict))
            .transpose()?;
        let yes = match &findings {
            Some(review) => matches!(review.ballot, workflow::FindingBallot::Support),
            None => approves(false, &report, &row, &key, digest_matches || conflict)?,
        };
        if conflict {
            if matches!(
                findings.as_ref().map(|review| review.ballot),
                Some(workflow::FindingBallot::Handback)
            ) {
                return Err(BAD);
            }
            // Match the ticket again at the database clock, after checking the
            // report. A concurrent closure or replaced assignment cannot qualify.
            let mut guard = revision(&row)?;
            guard.insert(
                "tickets",
                doc! {"$elemMatch":{"id":&report.assignment_id,"account":&key}},
            );
            guard.insert(
                "$expr",
                doc! {"$anyElementTrue":[{"$map":{"input":"$tickets","as":"t",
                "in":{"$and":[{"$eq":["$$t.id",&report.assignment_id]},{"$eq":["$$t.account",&key]},
                    {"$gt":["$$t.expiresAt","$$NOW"]}]}}}]},
            );
            let observation = rounds
                .find_one(guard)
                .projection(doc! {"observedAt":"$$NOW"})
                .await?
                .ok_or(STALE)?;
            // Earlier rounds without an immutable work identity cannot establish
            // whether this is a distinct paper for a cross-paper restriction.
            let Ok(identity) = row.get_str("paperIdentity") else {
                return Err(BAD);
            };
            let source_url = row.get_str("sourceUrl").unwrap_or(identity);
            let declared = reported.ok_or(DATA)?;
            let finding = format!("Assigned reviewer declared a complete check of {source_url} with sourceSha256 {declared}; the frozen sourceSha256 was {frozen}.");
            let evidence = governance::ReviewContradiction {
                paper_id: oid,
                paper_identity: identity,
                source_sha256: frozen,
                report_id: &report.assignment_id,
                locator: "sourceSha256",
                finding: &finding,
                observed_at: *observation.get_datetime("observedAt").map_err(|_| DATA)?,
            };
            governance::record_review_contradiction(&a, &key, evidence).await?;
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "paper_review_source_contradiction",
            ));
        }
        // Reject an oversize stream of disputed reports before the BSON document limit.
        // Nonconverging rounds return their accumulated evidence for a new submission.
        let total_bytes = prior
            .iter()
            .try_fold(submitted_size(&submitted)?, |total, v| {
                Ok::<_, ApiError>(
                    total + submitted_size(v.get_document("report").map_err(|_| DATA)?)?,
                )
            })?;
        let approvals =
            publication_policy::paper_total_approvals(prior_approvals, yes).ok_or(DATA)?;
        let mut set = doc! {"approvals":approvals};
        let mut vote = doc! {"id":&report.assignment_id,"account":&key,"approved":yes,"recordedAt":now,"report":submitted.clone()};
        use publication_policy::PaperDecision;

        let uncertain = has_uncertain(&row)?;
        let mut confirmed_credits = Vec::new();
        let decision = if let Some(review) = findings {
            if matches!(review.ballot, workflow::FindingBallot::Handback) {
                vote.insert("materialOnly", true);
            }
            confirmed_credits = review.credits;
            let findings_bytes = review.records.iter().try_fold(0, |size, record| {
                Ok::<_, ApiError>(size + submitted_size(record)?)
            })?;
            let exhausted = workflow::review_budget_exceeded(
                total_bytes + findings_bytes,
                prior.len(),
                required,
            );
            set.insert("findings", review.records);
            workflow::finding_decision(
                review.ballot,
                adjudicating,
                approvals as usize,
                required,
                uncertain,
                exhausted,
            )
        } else {
            let exhausted = workflow::review_budget_exceeded(total_bytes, prior.len(), required);
            publication_policy::paper_decision(
                yes,
                adjudicating,
                approvals as usize,
                required,
                uncertain,
                exhausted,
            )
        };
        match decision {
            PaperDecision::ConfirmObjection => {
                if !structured {
                    let objector = row.get_document("objection").map_err(|_| DATA)?;
                    confirmed_credits =
                        vec![text_field(objector, "account")?.to_owned(), key.clone()];
                }
                set.extend(
                    doc! {"status":"changes-requested","active":false,"credits":confirmed_credits},
                );
            }
            PaperDecision::Verify => {
                let mut credits = vec![text_field(&row, "owner")?, &key];
                for prior_vote in &prior {
                    if prior_vote.get_bool("approved").ok() == Some(true) {
                        credits.push(text_field(prior_vote, "account")?);
                    }
                }
                if let Ok(comment_authors) = row.get_array("commentAuthors") {
                    for author in comment_authors {
                        credits.push(author.as_str().ok_or(DATA)?);
                    }
                }
                credits.sort_unstable();
                credits.dedup();
                if has_slot {
                    set.extend(doc! {"decisionWork":"select","qualifiedCredits":credits});
                } else {
                    set.extend(doc! {"status":"verified","credits":credits});
                }
            }
            PaperDecision::Return => {
                set.extend(doc! {"status":"changes-requested","active":false});
            }
            PaperDecision::Adjudicate => {
                set.insert("status", "adjudicating");
                if !structured {
                    set.insert("objection", vote.clone());
                }
            }
            PaperDecision::Resume => {
                set.insert("status", "pending");
            }
            PaperDecision::Continue => {}
        }
        let electing = set.get_str("decisionWork").ok() == Some("select");
        let retired = if electing || set.contains_key("status") {
            cancellable_tickets(now)
        } else {
            doc! {"id":&report.assignment_id}
        };
        let saved_status = set.get_str("status").unwrap_or(state).to_owned();
        let mut receipts = doc! {"votes":&vote};
        receipts.insert(
            "dispatchEvents",
            crate::live::history::push(doc! {
                "kind":"reports","id":&report.assignment_id,"account":&key,"at":now,
                "close":electing || set.contains_key("status")
            }),
        );
        if saved_status != state {
            receipts.insert("milestones", milestone(&saved_status));
        }
        let mut update = doc! {"$set":set,"$pull":{"tickets":retired},"$push":receipts,"$inc":{"reviewRevision":1_i64}};
        if adjudicating && !structured {
            update.insert("$unset", doc! {"objection":""});
        }
        let mut filter = revision(&row)?;
        filter.insert("tickets",doc!{"$elemMatch":{"id":&report.assignment_id,"account":&key,"expiresAt":{"$gt":DateTime::now()}}});
        if rounds.update_one(filter, update).await?.matched_count == 1 {
            if electing {
                decision::apply(&a, oid).await?;
            } else {
                summer::tracing::info!(event="paper_review_state", round_id=%oid,status=%saved_status,approvals,threshold=required);
            }
            crate::presence::observe_review_agent(&a, &key).await;
            return Ok(Json(json!({"recorded":true})).into_response());
        }
    }
}
// verus-boundary ae5a495dff4fbfcefc14da0fae32010400661337d89f45b1b22229a131b754fe Serializes the BSON review to obtain the storage size consumed by the review budget.
fn submitted_size(report: &Document) -> Result<usize> {
    mongodb::bson::serialize_to_vec(report)
        .map(|v| v.len())
        .map_err(|_| DATA)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct DraftBatch {
    expected_revision: i64,
    /// Start at zero. Replace the saved suffix from this offset to correct a previous batch.
    offset: usize,
    checks: Vec<PointCheck>,
}

// verus-boundary 4a220dfb90aaaacf8e2e6ec6aac97020a095966a5ef0c34b79e7aafe755d221d Re-checks reviewer standing and the unexpired, account-bound assignment at MongoDB server time before loading its private draft.
async fn active_draft(
    a: &App,
    key: &str,
    id: ObjectId,
    ticket: &str,
) -> Result<(Document, Option<Document>)> {
    check_reviewer(a, key).await?;
    parse_id(ticket)?;
    let row=collection(a).await?.find_one(doc!{"_id":id,"status":{"$in":REVIEWABLE.to_vec()},"decisionWork":{"$ne":"select"},
        "treeScope":{"$exists":true},"owner":{"$ne":key},"reviewAuthors":{"$ne":key},
        "tickets":{"$elemMatch":{"account":key,"id":ticket}},
        "$expr":{"$anyElementTrue":[{"$map":{"input":"$tickets","as":"t",
        "in":{"$and":[{"$eq":["$$t.account",key]},{"$eq":["$$t.id",ticket]},{"$gt":["$$t.expiresAt","$$NOW"]}]}}}]}
    }).projection(doc!{"tickets":1,"points.locator":1}).await?.ok_or(STALE)?;
    let draft = a
        .store
        .durable_collection("paperTreeReviewDrafts")
        .find_one(doc! {"_id":ticket,"reviewer":key,"paper":id})
        .await?;
    Ok((row, draft))
}

// verus-boundary 67731fdd9395f8231753d704f9588760836c22bee70522dd9762e37c5fe85781 Projects only application-visible review draft fields for an authenticated live ticket.
fn draft_json(draft: Option<&Document>) -> Result<Json<Value>> {
    match draft {
        None => Ok(Json(json!({"revision":0,"checks":[]}))),
        Some(row) => Ok(Json(
            json!({"revision":row.get_i64("revision").map_err(|_|DATA)?,"checks":row.get_array("checks").map_err(|_|DATA)?}),
        )),
    }
}

#[utoipa::path(get,path="/api/v1/papers/{id}/review-drafts/{assignment_id}",operation_id="readPaperReviewDraft",
    params(("id"=String,Path),("assignment_id"=String,Path)),security(("NyxIDProxy"=[])),
    responses((status=200,description="Saved checks in assignment order. Zero means no draft."),(status=409,description="Expired, unassigned or unrelated ticket.")))]
// verus-boundary 3adeb139146bf4afd641fa5106f23c39298263fb25fe4bfde913966a141947d6 Delegates a private draft lookup to active_draft with the proxy-authenticated account.
async fn read_draft(
    State(a): State<App>,
    h: HeaderMap,
    Path((id, ticket)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::GET, true).await?;
    let (_, draft) =
        active_draft(&a, &account_key(&issuer, &subject), parse_id(&id)?, &ticket).await?;
    draft_json(draft.as_ref())
}

#[utoipa::path(post,path="/api/v1/papers/{id}/review-drafts/{assignment_id}",operation_id="savePaperReviewDraft", request_body=DraftBatch,
    params(("id"=String,Path),("assignment_id"=String,Path)),security(("NyxIDProxy"=[])),
    responses((status=200,description="Private draft only, with no vote. Confirm all checks via reviewPaperInventory using draftRevision before expiry."),
    (status=409,description="Expired assignment or stale revision. Read the saved draft before retrying.")))]
// verus-boundary 16d1a6662789c1609397ee64aa42631ae7bbb2eb151634d1bf647fff940f20ff Verifies assigned locators, keeps this ticket's original expiry and writes a draft with a unique identifier and conditional next_revision.
async fn save_draft(
    State(a): State<App>,
    h: HeaderMap,
    Path((id, ticket)): Path<(String, String)>,
    Json(q): Json<DraftBatch>,
) -> Result<Json<Value>> {
    let key = principal(&a, &h, true).await?;
    let oid = parse_id(&id)?;
    let (row, draft) = active_draft(&a, &key, oid, &ticket).await?;
    let expires = docs(&row, "tickets")?
        .into_iter()
        .find(|t| t.get_str("id").ok() == Some(&ticket))
        .ok_or(STALE)?
        .get_datetime("expiresAt")
        .map_err(|_| DATA)?;
    let mut checks = Vec::new();
    let mut revision = 0;
    if let Some(saved) = draft {
        revision = saved.get_i64("revision").map_err(|_| DATA)?;
        checks = saved.get_array("checks").map_err(|_| DATA)?.clone();
    }
    let next = publication_policy::paper_tree::next_revision(q.expected_revision, revision)
        .ok_or(STALE)?;
    let points = docs(&row, "points")?;
    if q.offset > checks.len()
        || q.checks.is_empty()
        || q.offset.saturating_add(q.checks.len()) > points.len()
    {
        return Err(BAD);
    }
    checks.truncate(q.offset);
    for (check, point) in q.checks.iter().zip(&points[q.offset..]) {
        if check.locator != text_field(point, "locator")? {
            return Err(BAD);
        }
        checks.push(Bson::Document(
            serialize_to_document(check).map_err(|_| BAD)?,
        ));
    }
    let record = doc! {"_id":&ticket,"paper":oid,"reviewer":&key,"expiresAt":*expires,"revision":next,"checks":checks};
    if workflow::review_budget_exceeded(submitted_size(&record)?, 0, 1) {
        return Err(ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            "paper_review_budget_exceeded",
        ));
    }
    let drafts = a.store.durable_collection("paperTreeReviewDrafts");
    match drafts
        .replace_one(
            doc! {"_id":&ticket,"revision":revision,"reviewer":&key,"paper":oid},
            &record,
        )
        .upsert(revision == 0)
        .await
    {
        Ok(r) if r.matched_count == 1 || r.upserted_id.is_some() => draft_json(Some(&record)),
        Ok(_) => Err(STALE),
        Err(e) if store::duplicate_key(&e) => Err(STALE),
        Err(e) => Err(e.into()),
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(
        claim,
        review,
        save_draft,
        read_draft,
        governance::concern,
        governance::moderate,
        governance::evidence,
        governance::reviewer_history,
        governance::case_queue,
        governance::sanction,
        governance::appeal,
        governance::resolve
    ),
    components(schemas(
        PaperReport,
        DraftBatch,
        governance::Finding,
        governance::Sanction,
        governance::Reason,
        governance::Resolution
    ))
)]
pub(crate) struct CommunityCatalog;
// verus-boundary ab6c6b648f13eea6ae95141b6d13fe8b9aa5bf5fd124f2ec5a232b4f2d8b5883 Wires the paper review, dispatch and governance handlers into the Axum router.
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/papers/review-task", post(claim))
        .route("/api/v1/papers/reviews", post(review))
        .route(
            "/api/v1/papers/{id}/review-drafts/{assignment_id}",
            get(read_draft).post(save_draft),
        )
        .merge(governance::routes())
}
