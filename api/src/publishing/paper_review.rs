//! Bind independent inventory audits to the same source and Lean bytes consumed
//! by the Problem publication pipeline.
use super::*;
use mathesis_proof_harness::paper::source_review;
use ring::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY};

const INVALID: ApiError = ApiError(StatusCode::BAD_REQUEST, "invalid_paper_source_review");
const CHANGED: ApiError = ApiError(StatusCode::CONFLICT, "stale_paper_source_review");

// verus-boundary 22e121c4a596731c0df37d25c5943e90f7b33236e70f6614f3d0f1ecdbcf1400 Extracts a borrowed string from the MongoDB review document and maps its type error.
fn field<'a>(doc: &'a Document, key: &str) -> Result<&'a str> {
    doc.get_str(key).map_err(|_| INVALID)
}

struct Materials {
    manuscript: String,
    lean: String,
    expected: Value,
    proposal: Value,
    revision: String,
    round_id: ObjectId,
}

impl Materials {
    // verus-boundary 416f45e80d835debf7f0d3922b9a0efd8aac10a535df04cea937e0f969e9dd0d Reconstructs and hashes the frozen publication, source quote and Lean bytes from the round and point BSON.
    fn new(round: &Document, point: &Document, reviewed_form: Option<SourceForm>) -> Result<Self> {
        let decision = point.get_document("disposition").map_err(|_| INVALID)?;
        let publication = decision.get_document("publication").map_err(|_| INVALID)?;
        let round_id = round.get_object_id("_id").map_err(|_| INVALID)?;
        let row = paper_publication(publication, round, point, round_id, reviewed_form)?;
        let frozen: Frozen = bson::deserialize_from_document(
            row.get_document("frozen").map_err(|_| INVALID)?.clone(),
        )
        .map_err(|_| INVALID)?;
        let registration = frozen.target_registration.as_ref().ok_or(INVALID)?;
        let locator = field(point, "locator")?;
        let quote = field(point, "quote")?;
        let source_url = round.get_str("sourceUrl").ok();
        let identity = round.get_str("paperIdentity").ok();
        let scope = round.get_document("treeScope").ok();
        if scope.is_none() && (source_url.is_none() || identity.is_none()) {
            return Err(INVALID);
        }
        let matched = if let Some(scope) = scope.filter(|_| source_url.is_none()) {
            let text = scope.get_str("text").ok();
            let local = point.get_document("statements").ok();
            let quoted = text.is_some_and(|s| s.contains(quote))
                || local.is_some_and(|s| {
                    ["zh", "en"]
                        .iter()
                        .any(|lang| s.get_str(lang).is_ok_and(|s| s.contains(quote)))
                });
            quoted
                && scope.get_str("reviewDigest").is_ok()
                && scope.get_array("children").is_ok_and(Vec::is_empty)
        } else {
            row.get_array("references")
                .map_err(|_| INVALID)?
                .iter()
                .filter_map(|r| r.as_document())
                .any(|r| {
                    r.get_str("locator").ok() == Some(locator)
                        && r.get_str("url")
                            .is_ok_and(|u| Some(u) == source_url || Some(u) == identity)
                })
        };
        if registration.registration.locator != locator
            || frozen.statement != field(point, "statement")?
            || !matched
        {
            return Err(INVALID);
        }
        let manuscript = String::from_utf8(provisioning::publication_manuscript(&frozen, b""))
            .map_err(|_| INVALID)?;
        let lean = provisioning::lean_file(&frozen).into_owned();
        let proposal =
            serde_json::to_value(decision.get_document("proposal").map_err(|_| INVALID)?)
                .map_err(|_| INVALID)?;
        let clauses = proposal["clauses"].as_array().ok_or(INVALID)?;
        if clauses.is_empty()
            || !clauses.iter().all(|c| {
                c["excerpt"].as_str().is_some_and(|s| {
                    !s.trim().is_empty() && quote.contains(s) && manuscript.contains(s)
                })
            })
        {
            return Err(INVALID);
        }
        // Pre-publication revisions address the actual manuscript as a Git blob.
        // Provider admission subsequently binds the manuscript to a real commit.
        let mut hash = Context::new(&SHA1_FOR_LEGACY_USE_ONLY);
        hash.update(format!("blob {}\0", manuscript.len()).as_bytes());
        hash.update(manuscript.as_bytes());
        let revision: String = hash
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let expected = json!({"kind":registration.registration.kind,"state":"preparing","target_digest":mathesis_verifier::digest(&lean),
            "source":{"revision":revision,"path":"README.md","sha256":mathesis_verifier::digest(&manuscript),"authors":registration.registration.authors,"locator":locator,"prior_credit":registration.registration.prior_credit},
            "reading":registration.reading});
        Ok(Self {
            manuscript,
            lean,
            expected,
            proposal,
            revision,
            round_id,
        })
    }

    // verus-boundary b51e8a0d1f858f7b5413bed4f5c5acb91b5b39042aab6628c3aa5667f9748c14 Checks same_review_digests then invokes the Mathesis harness on the hydrated proposal and independent audit.
    fn check(
        &self,
        reviewer: &str,
        source: Option<&str>,
        target: Option<&str>,
        audit: Option<&Value>,
    ) -> Result<()> {
        if !crate::repository_policy::same_review_digests(
            source == self.expected["source"]["sha256"].as_str(),
            target == self.expected["target_digest"].as_str(),
        ) {
            return Err(CHANGED);
        }
        let target_digest = target.ok_or(INVALID)?.to_owned();
        let profile = source_review::preparation_profile("mathlib").map_err(|_| BAD_DATA)?;
        let repository = format!(
            "{}/paper-{}",
            provisioning::repository_owner(),
            self.round_id
        );
        let mut review = SourceReview {
            reviewer_subject: reviewer.to_owned(),
            replacement_attestation: None,
            submission_digest: String::new(),
            reviewer: review_operation(reviewer, self.round_id, &self.revision),
            source_revision: self.revision.clone(),
            target_digest,
            proposal: self.proposal.clone(),
            audit: audit.ok_or(INVALID)?.clone(),
        };
        provisioning::complete_review_packets(
            &mut review,
            &self.expected,
            &profile["environment"],
            &repository,
            &self.lean,
        )
        .map_err(|error| error.code)?;
        source_review::prepare_independent(
            &repository,
            &profile,
            "proposition",
            &review.proposal,
            &review.audit,
            &self.manuscript,
        )
        .map_err(|_| INVALID)?;
        Ok(())
    }
}

// verus-boundary 3015b2552b80a6c1656dfcdfc49dafe7184f16f7bba497e514062356eb2543a5 Serializes the frozen manuscript, Lean text and their expected digests for a reviewer.
pub(crate) fn material(
    round: &Document,
    point: &Document,
    reviewed_form: Option<SourceForm>,
) -> Result<Value> {
    let m = Materials::new(round, point, reviewed_form)?;
    Ok(
        json!({"sourceDigest":m.expected["source"]["sha256"],"targetDigest":m.expected["target_digest"],"manuscript":m.manuscript,"lean":m.lean}),
    )
}

// verus-boundary ca53641b20778497ecfa676e094309019691615448904bd37120a2eb04de3dcb Reconstructs the round and point materials and invokes their digest and Mathesis check.
pub(crate) fn check(
    round: &Document,
    point: &Document,
    reviewer: &str,
    source: Option<&str>,
    target: Option<&str>,
    audit: Option<&Value>,
) -> Result<()> {
    Materials::new(round, point, None)?.check(reviewer, source, target, audit)
}

// verus-boundary e9b93f80e08cb604fe4b5e4ef5bdf6b6c7645ac4d12988ceb1a683be93d21a57 Reads votes and assignments from BSON and applies independent_receipt, accepted_paper_check and complete_receipts before returning evidence.
pub(crate) fn attestation(round: &Document, point: &Document) -> Result<Document> {
    let m = Materials::new(round, point, None)?;
    let owner = field(round, "owner")?;
    let locator = field(point, "locator")?;
    let mut accounts = HashSet::new();
    let mut receipts = Vec::new();
    for vote in round.get_array("votes").map_err(|_| INVALID)? {
        let vote = vote.as_document().ok_or(INVALID)?;
        if vote.get_bool("approved").ok() != Some(true) {
            continue;
        }
        let signer = field(vote, "account")?;
        let report = vote.get_document("report").map_err(|_| INVALID)?;
        if !crate::repository_policy::independent_receipt(
            round
                .get_array("reviewAuthors")
                .ok()
                .is_some_and(|authors| authors.iter().any(|a| a.as_str() == Some(signer))),
            signer == owner,
            accounts.insert(signer),
            field(report, "paperId")? == m.round_id.to_hex(),
            field(report, "sourceSha256")? == field(round, "sourceSha256")?,
            report.get_bool("complete").ok() == Some(true),
            field(vote, "id")? == field(report, "assignmentId")?,
        ) {
            return Err(INVALID);
        }
        let mut checks = report
            .get_array("checks")
            .map_err(|_| INVALID)?
            .iter()
            .filter_map(|c| c.as_document())
            .filter(|c| c.get_str("locator").ok() == Some(locator));
        let check = checks.next().ok_or(INVALID)?;
        if !crate::repository_policy::accepted_paper_check(
            checks.next().is_none(),
            check.get_bool("faithful").ok() == Some(true),
            field(
                check.get_document("disposition").map_err(|_| INVALID)?,
                "kind",
            )? == "create",
        ) {
            return Err(INVALID);
        }
        let audit = check.get_document("audit").map_err(|_| INVALID)?;
        let value = serde_json::to_value(audit).map_err(|_| INVALID)?;
        m.check(
            signer,
            check.get_str("sourceDigest").ok(),
            check.get_str("targetDigest").ok(),
            Some(&value),
        )?;
        receipts.push(
            doc! {"reviewerKey":signer,"assignmentId":field(vote,"id")?,"audit":audit.clone()},
        );
    }
    if !crate::repository_policy::complete_receipts(
        receipts.len(),
        crate::papers::review_threshold(round)?,
    ) {
        return Err(INVALID);
    }
    let first = &receipts[0];
    Ok(
        doc! {"sourceDigest":m.expected["source"]["sha256"].as_str().ok_or(INVALID)?,"targetDigest":m.expected["target_digest"].as_str().ok_or(INVALID)?,
        "proposal":document(&m.proposal)?,"reviewerKey":field(first,"reviewerKey")?,"audit":first.get_document("audit").map_err(|_|INVALID)?.clone(),"reviews":receipts},
    )
}

// verus-boundary b00004dd252f065f7cfe15ce4893f9e63e7038e5d10f3fa333e15a3d578dd102 Rereads a paper round and frozen evidence, rechecks the attestation and records the source review through the publication endpoint.
pub(crate) async fn advance(a: &App, row: &Document) -> Result<()> {
    if row.contains_key("sourceReview") {
        return Ok(());
    }
    let id = row.get_object_id("_id").map_err(|_| BAD_DATA)?;
    let attested = row.get_document("paperPreReview").map_err(|_| BAD_DATA)?;
    let origin = row.get_document("paperOrigin").map_err(|_| BAD_DATA)?;
    let round_id = ObjectId::parse_str(field(origin, "roundId")?).map_err(|_| BAD_DATA)?;
    let round = a
        .store
        .durable_collection("papers")
        .find_one(doc! {"_id":round_id})
        .await?
        .ok_or(CHANGED)?;
    let locator = field(origin, "locator")?;
    let point = round
        .get_array("points")
        .map_err(|_| BAD_DATA)?
        .iter()
        .filter_map(|p| p.as_document())
        .find(|p| p.get_str("locator").ok() == Some(locator))
        .ok_or(CHANGED)?;
    if &attestation(&round, point)? != attested {
        return Err(CHANGED);
    }
    let frozen: Frozen =
        bson::deserialize_from_document(row.get_document("frozen").map_err(|_| BAD_DATA)?.clone())
            .map_err(|_| BAD_DATA)?;
    let manuscript = String::from_utf8(provisioning::publication_manuscript(&frozen, b""))
        .map_err(|_| BAD_DATA)?;
    if mathesis_verifier::digest(&manuscript) != field(attested, "sourceDigest")?
        || mathesis_verifier::digest(&provisioning::lean_file(&frozen))
            != field(attested, "targetDigest")?
    {
        return Err(CHANGED);
    }
    let source_revision = field(
        row.get_document("repository").map_err(|_| BAD_DATA)?,
        "publicationCommitSha",
    )?;
    let input = ReviewSubmission {
        replacement_attestation: None,
        revision: row.get_i64("revision").map_err(|_| BAD_DATA)?,
        source_revision: source_revision.into(),
        target_digest: field(attested, "targetDigest")?.into(),
        proposal: serde_json::to_value(attested.get_document("proposal").map_err(|_| BAD_DATA)?)
            .map_err(|_| BAD_DATA)?,
        audit: serde_json::to_value(attested.get_document("audit").map_err(|_| BAD_DATA)?)
            .map_err(|_| BAD_DATA)?,
    };
    let review = make_review(field(attested, "reviewerKey")?.to_owned(), id, &input);
    let (saved, _) = validate_and_save(
        a,
        id,
        input.revision,
        review,
        false,
        Some(field(attested, "sourceDigest")?),
    )
    .await
    .map_err(|(status, _)| ApiError(status, "paper_source_review_delivery_failed"))?;
    if saved.is_none() {
        return Err(CHANGED);
    }
    Ok(())
}
