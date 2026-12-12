use super::*;

const PENDING: &str = "sourceCorrection.changes";
use crate::provisioning::FailedReviewEvidence;
use crate::provisioning::SOURCE_CORRECTION_WRITING;
pub(crate) const CONFLICT: ApiError = ApiError(StatusCode::CONFLICT, "source_correction_conflict");
const INVALID: ApiError = ApiError(StatusCode::BAD_REQUEST, "invalid_source_correction");

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Submission {
    revision: i64,
    source_revision: String,
    target_digest: String,
    changes: Changes,
}

/// These coordinates identify the already-reviewed Git objects. The protected
/// maintenance check reads their bytes before the App can authorize a merge.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct TitleErratum {
    revision: i64,
    source_revision: String,
    target_digest: String,
    pull_request: i64,
    base_sha: String,
    head_sha: String,
    manuscript_digest: String,
    attestation: ReplacementAttestation,
}

// verus-boundary 498a58b7e4f64eec8139f6c8240a7557e483cab1cdb053bec1ca8d517915ae4d Binds the authenticated organization role, review and Git coordinates to may_sign_title_erratum and evidence_id, then persists or re-reads the optimistic MongoDB update.
pub(super) async fn sign_title_erratum(
    State(a): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body<TitleErratum>,
) -> Result<Response> {
    let (signer, role) =
        auth::publisher_with_role(&a, &headers, Method::POST, &permissions::REVIEW_PROBLEMS)
            .await?;
    let id = parse_id(&id)?;
    let request = input(body)?;
    let mut filter = revision_filter(id, request.revision)?;
    let row = load(&a, id).await?;
    ensure_not_deleted(&row)?;
    let review: SourceReview = bson::deserialize_from_document(
        row.get_document("sourceReview")
            .map_err(|_| NOT_PUBLISHED)?
            .clone(),
    )
    .map_err(|_| BAD_DATA)?;
    let binding = row.get_document("target").map_err(|_| NOT_PUBLISHED)?;
    let repository = row.get_document("repository").map_err(|_| NOT_PUBLISHED)?;
    let source = repository
        .get_str("publicationCommitSha")
        .map_err(|_| BAD_DATA)?;
    let target = binding.get_str("digest").map_err(|_| BAD_DATA)?;
    let allowed = crate::repository_policy::may_sign_title_erratum(
        role.as_deref() == Some("admin"),
        matches!(
            request.attestation,
            ReplacementAttestation::VerifiedIndependentContentReview
        ),
        row.get_str("stage").ok() == Some("ready"),
        source == request.source_revision && source == review.source_revision,
        target == request.target_digest && target == review.target_digest,
    );
    if !allowed {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "title_erratum_not_authorized",
        ));
    }
    if request.pull_request <= 0
        || !crate::proofs::sha(&request.base_sha)
        || !crate::proofs::sha(&request.head_sha)
        || request.base_sha == request.head_sha
        || !crate::proofs::evidence_id(
            crate::proofs::EvidenceId::Digest,
            &request.manuscript_digest,
        )
    {
        return Err(INVALID);
    }
    let translations = row.get_document("translations").map_err(|_| BAD_DATA)?;
    let title = |locale: &str| {
        translations
            .get_document(locale)
            .and_then(|d| d.get_str("title"))
            .map_err(|_| BAD_DATA)
    };
    let mut signed = document(&request)?;
    // Early publications can store their English display title only at the top level.
    signed.insert(
        "en",
        title("en").or_else(|_| row.get_str("title").map_err(|_| BAD_DATA))?,
    );
    signed.insert("zh", title("zh")?);
    signed.insert("originalReviewer", &review.reviewer);
    signed.insert(
        "signedByOriginalReviewer",
        signer.subject == review.reviewer_subject,
    );
    signed.insert("originalReviewDigest", &review.submission_digest);
    signed.insert(
        "operation",
        review_operation(&signer.subject, id, &request.head_sha),
    );
    if row.get_document("signedTitleErratum").ok() == Some(&signed) {
        return Ok(Json(json!({"status":"signed","review": signed})).into_response());
    }
    // A competing protected merge may already hold authority for an older
    // head. Do not replace its signature while its outcome is unknown.
    filter.extend(doc! {
        "stage": "ready",
        "sourceReview.submissionDigest": &review.submission_digest,
        "repository.publicationCommitSha": source,
        "target.digest": target,
        "proofMerge": {"$exists": false},
    });
    let update = a
        .store
        .problems()
        .await?
        .update_one(
            filter,
            doc! {
                "$set": {"signedTitleErratum": &signed}, "$inc": {"revision": 1_i64}
            },
        )
        .await?;
    if update.matched_count != 1
        && load(&a, id).await?.get_document("signedTitleErratum").ok() != Some(&signed)
    {
        return Err(REVISION_CONFLICT);
    }
    Ok(Json(json!({"status":"signed","review":signed})).into_response())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Changes {
    #[serde(skip_serializing_if = "Option::is_none")]
    en: Option<ManuscriptText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    zh: Option<ManuscriptText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attribution: Option<Attribution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lean_statement: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManuscriptText {
    #[serde(
        default,
        deserialize_with = "present_text",
        skip_serializing_if = "Option::is_none"
    )]
    title: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_text",
        skip_serializing_if = "Option::is_none"
    )]
    statement: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_text",
        skip_serializing_if = "Option::is_none"
    )]
    assumptions: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_text",
        skip_serializing_if = "Option::is_none"
    )]
    source: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_text",
        skip_serializing_if = "Option::is_none"
    )]
    value: Option<String>,
}

// verus-boundary c1f5b9316e15a5e866767fb893e535100c9935e8dea03641f3955ecddfb8e05d Decodes a supplied correction field as text and rejects a null value.
fn present_text<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Attribution {
    authors: Vec<String>,
    locator: String,
    prior_credit: String,
    #[serde(
        default,
        deserialize_with = "present_optional",
        skip_serializing_if = "Option::is_none"
    )]
    kind: Option<Option<String>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Correction {
    subject: String,
    digest: String,
    previous_revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    changes: Option<Changes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed_review: Option<FailedReviewEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_closed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    writing: Option<bool>,
}

impl Changes {
    // verus-boundary 8911a11bc74b5739910acd46800900b5970ccf180358ef827def1e311e2dbf3d Supplies submitted text to correction_fields, publishable_text and valid_registration_kind before normalization.
    fn validate(&mut self) -> Result<()> {
        if !crate::repository_policy::correction_fields(
            self.en.is_some(),
            self.zh.is_some(),
            self.attribution.as_ref().map(|a| a.authors.len()),
            self.lean_statement.as_ref().map(|lean| lean.trim().len()),
        ) {
            return Err(INVALID);
        }
        if let Some(lean) = &self.lean_statement {
            validate_text(lean, 64 * 1024).map_err(|_| INVALID)?;
        }
        for text in [self.en.as_mut(), self.zh.as_mut()].into_iter().flatten() {
            if text.title.as_ref().is_some_and(|title| {
                !crate::repository_policy::publishable_text(
                    title.len(),
                    320,
                    title.chars().any(char::is_control),
                )
            }) {
                return Err(INVALID);
            }
            let supplied = [
                text.title.as_mut(),
                text.statement.as_mut(),
                text.assumptions.as_mut(),
                text.source.as_mut(),
                text.value.as_mut(),
            ];
            if supplied.iter().all(Option::is_none) {
                return Err(INVALID);
            }
            for field in supplied.into_iter().flatten() {
                check_text(field)?;
            }
            if let Some(source) = &text.source {
                validate_text(source, 8192).map_err(|_| INVALID)?;
            }
        }
        if let Some(attribution) = &mut self.attribution {
            if attribution.kind.as_ref().is_some_and(|kind| {
                !crate::repository_policy::valid_registration_kind(
                    kind.as_deref().unwrap_or_default(),
                )
            }) {
                return Err(INVALID);
            }
            for text in attribution
                .authors
                .iter_mut()
                .chain([&mut attribution.locator, &mut attribution.prior_credit])
            {
                check_text(text)?;
            }
        }
        Ok(())
    }

    // verus-boundary fbf74bc094c4d013e35e6c131c56d93b2cda2ab27b720bb923a9c05a5c21904d Supplies frozen text and title visibility to correction_title_differs and correction_differs.
    fn changes_source(&self, old: &Frozen) -> Result<bool> {
        let registration = old.target_registration.as_ref().ok_or(CONFLICT)?;
        let reading_title = |locale| {
            registration
                .reading
                .get(locale)
                .and_then(|reading| reading["title"].as_str())
                .map(str::as_bytes)
        };
        let shows_chinese_title = old
            .manuscript
            .as_ref()
            .is_some_and(|source| source.show_chinese_title);
        let old_chinese_assumptions = old
            .manuscript
            .as_ref()
            .and_then(|source| source.chinese_assumptions.as_deref());
        let old_chinese_source = old
            .manuscript
            .as_ref()
            .and_then(|source| source.chinese_source.as_deref());
        Ok(crate::repository_policy::correction_differs(
            self.en.as_ref().is_some_and(|text| {
                text.title.as_deref().is_some_and(|title| {
                    crate::repository_policy::correction_title_differs(
                        title.as_bytes(),
                        reading_title("en"),
                        old.title == title,
                    )
                }) || text.statement.as_deref().is_some_and(|statement| {
                    old.statement != statement
                        || registration
                            .reading
                            .get("en")
                            .and_then(|reading| reading["statement"].as_str())
                            != Some(statement)
                }) || text
                    .assumptions
                    .as_ref()
                    .is_some_and(|field| field != &old.assumptions)
                    || text
                        .source
                        .as_ref()
                        .is_some_and(|field| field != &old.source)
                    || text.value.as_ref().is_some_and(|field| {
                        registration.registration.value.get("en") != Some(field)
                    })
            }),
            self.zh.as_ref().is_some_and(|text| {
                text.title.as_deref().is_some_and(|title| {
                    crate::repository_policy::correction_title_differs(
                        title.as_bytes(),
                        reading_title("zh"),
                        shows_chinese_title,
                    )
                }) || text.statement.as_deref().is_some_and(|statement| {
                    registration
                        .reading
                        .get("zh")
                        .and_then(|reading| reading["statement"].as_str())
                        != Some(statement)
                }) || text
                    .assumptions
                    .as_deref()
                    .is_some_and(|field| old_chinese_assumptions != Some(field))
                    || text
                        .source
                        .as_deref()
                        .is_some_and(|field| old_chinese_source != Some(field))
                    || text.value.as_ref().is_some_and(|field| {
                        registration.registration.value.get("zh") != Some(field)
                    })
            }),
            self.attribution.as_ref().is_some_and(|attribution| {
                let old = &registration.registration;
                old.authors != attribution.authors
                    || old.locator != attribution.locator
                    || old.prior_credit != attribution.prior_credit
                    || crate::repository_policy::changed_registration_kind(
                        &old.kind,
                        attribution.kind.as_ref().and_then(Option::as_deref),
                    )
                    .is_some()
            }),
            self.lean_statement
                .as_ref()
                .is_some_and(|lean| lean != &old.lean_statement),
        ))
    }

    // verus-boundary 73de0182dd9f442b484ea5c61596f0f8f03ef2952a7b62cfb62f9cb9ef5962d5 Copies corrected titles, text and attribution into the frozen and display BSON using changed_registration_kind for the category.
    fn apply(&self, old: &Frozen, previous_revision: &str) -> Result<(Frozen, Document)> {
        let mut corrected = old.clone();
        let frozen_registration = corrected.target_registration.as_mut().ok_or(CONFLICT)?;
        let mut fields = Document::new();
        if let Some(lean) = &self.lean_statement {
            corrected.lean_statement.clone_from(lean);
            fields.insert("leanStatement", lean);
        }
        let mut show_registration_kind = old
            .manuscript
            .as_ref()
            .is_some_and(|manuscript| manuscript.show_registration_kind);
        let mut show_values = old
            .manuscript
            .as_ref()
            .is_some_and(|manuscript| manuscript.show_values);
        let mut registration_changed = false;
        for (locale, text) in [("en", &self.en), ("zh", &self.zh)] {
            if let Some(text) = text {
                let reading = frozen_registration
                    .reading
                    .get_mut(locale)
                    .ok_or(BAD_DATA)?;
                if let Some(title) = &text.title {
                    reading["title"] = json!(title);
                }
                if let Some(statement) = &text.statement {
                    reading["statement"] = json!(statement);
                }
                if let Some(value) = &text.value {
                    reading["value"] = json!(value);
                    frozen_registration
                        .registration
                        .value
                        .insert(locale.to_owned(), value.clone());
                    registration_changed = true;
                    show_values = true;
                }
                for (field, value) in [
                    ("title", &text.title),
                    ("statement", &text.statement),
                    ("assumptions", &text.assumptions),
                    ("source", &text.source),
                ] {
                    if let Some(value) = value {
                        fields.insert(format!("translations.{locale}.{field}"), value);
                    }
                }
            }
        }
        if let Some(text) = &self.en {
            for (field, frozen, value) in [
                ("title", &mut corrected.title, &text.title),
                ("statement", &mut corrected.statement, &text.statement),
                ("assumptions", &mut corrected.assumptions, &text.assumptions),
                ("source", &mut corrected.source, &text.source),
            ] {
                if let Some(value) = value {
                    frozen.clone_from(value);
                    fields.insert(field, value);
                }
            }
        }
        if let Some(attribution) = &self.attribution {
            let registration = &mut frozen_registration.registration;
            if let Some(kind) = crate::repository_policy::changed_registration_kind(
                &registration.kind,
                attribution.kind.as_ref().and_then(Option::as_deref),
            ) {
                registration.kind = kind.to_owned();
                show_registration_kind = true;
            }
            registration.authors.clone_from(&attribution.authors);
            registration.locator.clone_from(&attribution.locator);
            registration
                .prior_credit
                .clone_from(&attribution.prior_credit);
            registration_changed = true;
        }
        if registration_changed {
            fields.insert(
                "targetRegistration",
                document(&frozen_registration.registration)?,
            );
        }
        let chinese_assumptions = self
            .zh
            .as_ref()
            .and_then(|text| text.assumptions.clone())
            .or_else(|| old.manuscript.as_ref()?.chinese_assumptions.clone());
        let chinese_source = self
            .zh
            .as_ref()
            .and_then(|text| text.source.clone())
            .or_else(|| old.manuscript.as_ref()?.chinese_source.clone());
        let show_chinese_title = self.zh.as_ref().is_some_and(|text| text.title.is_some())
            || old
                .manuscript
                .as_ref()
                .is_some_and(|source| source.show_chinese_title);
        corrected.manuscript = Some(RevisedManuscript {
            previous_revision: previous_revision.to_owned(),
            chinese_assumptions,
            chinese_source,
            show_chinese_title,
            show_registration_kind,
            show_values,
        });
        Ok((corrected, fields))
    }
}

// verus-boundary 1933bf006b6d1a1afdaaa71578e07a9c064d123ae60b2a4e049861427fbe1106 Maps the publication text validator and complete_text result to the correction endpoint's error.
fn check_text(text: &mut String) -> Result<()> {
    normalize_translation(text, 30_000).map_err(|_| INVALID)?;
    if !complete_text(text) {
        return Err(INVALID);
    }
    Ok(())
}

// verus-boundary ffc16b44895f2f54203fee77416994e10649210eb7f28a9b0df4e0c66860e166 Reads the presence of the nested changes field in a MongoDB correction record.
pub(super) fn pending(row: &Document) -> bool {
    row.get_document("sourceCorrection")
        .is_ok_and(|record| record.contains_key("changes"))
}

// verus-boundary af3ef7f939ef7a923a55e27481655da5a366fbc7dab0cf5e51c6c0583c220a47 Constructs the MongoDB field-absence predicate used in concurrent publication writes.
pub(crate) fn idle() -> Document {
    doc! {PENDING: {"$exists": false}}
}

// verus-boundary 394723a9dab419c85c48ea00dd1bc4761131b0697c1394f46ec95c9dee199486 Deserializes the persisted sourceCorrection BSON record for replay.
fn recorded(row: &Document) -> Result<Option<Correction>> {
    row.get_document("sourceCorrection")
        .ok()
        .map(|record| bson::deserialize_from_document(record.clone()).map_err(|_| BAD_DATA))
        .transpose()
}

// verus-boundary 6fe1673817a4357ec1faca6f8668580f9252ea149bb8aab0f3c7a846b5cece96 Reads a publication by MongoDB id under the admin filter and checks the deleted marker.
async fn read(a: &App, id: ObjectId) -> Result<Document> {
    let mut filter = admin_filter();
    filter.insert("_id", id);
    let row = a
        .store
        .problems_with_decisions()
        .find_one(filter)
        .await?
        .ok_or(MISSING)?;
    ensure_not_deleted(&row)?;
    Ok(row)
}

// verus-boundary 859e4ebcd8be79f1a11f9a7d99f525edd2d051ed6fe415000daca1e704e08ff8 Decodes a publication's frozen BSON payload into the revision used by the correction.
fn frozen(row: &Document) -> Result<Frozen> {
    let doc = row.get_document("frozen").map_err(|_| CONFLICT)?;
    bson::deserialize_from_document(doc.clone()).map_err(|_| BAD_DATA)
}

// verus-boundary a07d19bc85dccccdac91fdf3b75bd0c68cf1c222f7c21bfbf0004735cbe6788e Retrieves the publication commit SHA from the nested repository BSON record.
fn source_revision(row: &Document) -> Result<&str> {
    row.get_document("repository")
        .and_then(|repository| repository.get_str("publicationCommitSha"))
        .map_err(|_| CONFLICT)
}

// verus-boundary 2deb7158286e8828614d0a23a05e36fcb7f7c18314d8141de19a770f0dcbca0e Authenticates a publisher, compares the frozen base with correction_base and conditionally records the request in MongoDB.
pub(super) async fn submit(
    State(a): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body<Submission>,
) -> Result<Response> {
    let actor = auth::publisher(&a, &headers, Method::POST, &permissions::PUBLISH_PROBLEMS).await?;
    let id = parse_id(&id)?;
    let mut request = input(body)?;
    let mut filter = revision_filter(id, request.revision)?;
    request.changes.validate()?;
    let digest = auth::sha256(&serde_json::to_string(&request).map_err(|_| BAD_DATA)?);
    let row = read(&a, id).await?;
    if let Some(saved) = recorded(&row)? {
        if crate::repository_policy::correction_replay(
            saved.subject == actor.subject,
            saved.digest == digest,
        ) {
            return resume(&a, id, row, saved).await;
        }
        if saved.changes.is_some() {
            return Err(CONFLICT);
        }
    }
    if let Err(error) = display_fields(&request.changes, "/changes", true) {
        return Ok(error.into_response());
    }
    let old = frozen(&row)?;
    let after_review = row.contains_key("sourceReview");
    let paper_review = row.contains_key("paperPreReview");
    let admitted = row.contains_key("target");
    let status = row.get_document("provisioning").map_err(|_| CONFLICT)?;
    let failed_admission = row.get_str("stage").ok() == Some("failed")
        && status.get_str("step").ok() == Some("awaiting_target")
        && status
            .get_document("error")
            .and_then(|error| error.get_str("code"))
            .ok()
            == Some("target_admission_conflict");
    let replacing_lean = request.changes.lean_statement.as_ref().is_some_and(|lean| {
        crate::repository_policy::target_replaced(old.lean_statement.as_bytes(), lean.as_bytes())
    });
    if !crate::repository_policy::correction_open(paper_review, after_review, admitted)
        && !crate::repository_policy::failed_review_correction(
            paper_review,
            after_review,
            admitted,
            failed_admission,
            replacing_lean,
        )
    {
        return Err(CONFLICT);
    }
    if !crate::repository_policy::correction_base(
        row.get_i64("revision").ok() == Some(request.revision),
        source_revision(&row)? == request.source_revision,
        mathesis_verifier::digest(&provisioning::lean_file(&old)) == request.target_digest,
    ) {
        return Err(CONFLICT);
    }

    if !request.changes.changes_source(&old)? {
        return Err(INVALID);
    }
    let (corrected, _) = request.changes.apply(&old, &request.source_revision)?;
    let lean_check = request
        .changes
        .lean_statement
        .as_ref()
        .map(|_| validate_frozen_target(&corrected, "/changes/leanStatement"))
        .transpose();
    if let Err(error) = lean_check {
        return Ok(error.into_response());
    }
    // Check the already registered preparing target before reserving a write.
    filter.extend(provisioning::source_correction_filter(after_review));
    filter.extend(idle());
    filter.insert("repository.publicationCommitSha", &request.source_revision);
    bind_snapshot(&mut filter, &row, after_review)?;
    let mut saved = Correction {
        subject: actor.subject,
        digest,
        previous_revision: request.source_revision,
        changes: Some(request.changes),
        failed_review: None,
        review_closed: None,
        writing: None,
    };
    match a
        .problem_provisioner
        .check_source_correction(filter.clone())
        .await
    {
        Ok(evidence) if evidence.is_some() == after_review => saved.failed_review = evidence,
        Ok(_) => return Err(CONFLICT),
        Err(error) => {
            let row = read(&a, id).await?;
            if same_request(&row, &saved).is_ok() {
                let saved = recorded(&row)?.ok_or(CONFLICT)?;
                return resume(&a, id, row, saved).await;
            }
            return Err(error);
        }
    }
    let updated = a
        .store
        .problems_with_decisions()
        .find_one_and_update(
            filter,
            doc! {
                "$set": {"sourceCorrection": document(&saved)?},
                "$inc": {"revision": 1_i64, "provisioning.revision": 1_i64},
            },
        )
        .return_document(ReturnDocument::After)
        .await?;
    if let Some(row) = updated {
        return resume(&a, id, row, saved).await;
    }
    let row = read(&a, id).await?;
    same_request(&row, &saved)?;
    let saved = recorded(&row)?.ok_or(CONFLICT)?;
    resume(&a, id, row, saved).await
}

// verus-boundary 728498c3863e15fb1cd31085812f4305f4c12065de6f9f65ca3d165a32b95ceb Reads the durable correction request and resumes the GitHub and MongoDB steps.
pub(super) async fn recover(a: &App, id: ObjectId) -> Result<Response> {
    let row = read(a, id).await?;
    let saved = recorded(&row)?.ok_or(CONFLICT)?;
    resume(a, id, row, saved).await
}

// verus-boundary 2ffda9b1c1e878e7ae08e5a7011ea45ff8c8a89775ad91cf0ff95d18685e7b1f Decodes the stored request and uses correction_replay to match its subject and content digest.
fn same_request(row: &Document, saved: &Correction) -> Result<()> {
    if recorded(row)?.is_some_and(|other| {
        crate::repository_policy::correction_replay(
            other.subject == saved.subject,
            other.digest == saved.digest,
        )
    }) {
        Ok(())
    } else {
        Err(CONFLICT)
    }
}

// verus-boundary 3a2ffa167b9419e7712f4d7252ae25dc1a30ac44b9bbe65d705996fe61387723 Binds the MongoDB selector to the exact provisioning revision, repository and accepted review.
fn bind_snapshot(filter: &mut Document, row: &Document, after_review: bool) -> Result<()> {
    let status = row.get_document("provisioning").map_err(|_| CONFLICT)?;
    let repository = row.get_document("repository").map_err(|_| CONFLICT)?;
    filter.insert(
        "provisioning.revision",
        status.get_i64("revision").map_err(|_| CONFLICT)?,
    );
    for field in ["id", "installationId"] {
        filter.insert(
            format!("repository.{field}"),
            repository.get_str(field).map_err(|_| CONFLICT)?,
        );
    }
    if after_review {
        filter.insert(
            "sourceReview",
            row.get_document("sourceReview")
                .map_err(|_| CONFLICT)?
                .clone(),
        );
    }
    Ok(())
}

// verus-boundary dc7f352d5fa0925eb87b989dc7221f385b926e7a5a026657ab52af0fb95397d3 Forwards the reserved MongoDB correction to the existing publication writer.
async fn resume(a: &App, id: ObjectId, row: Document, saved: Correction) -> Result<Response> {
    finish(a, id, row, saved, None).await
}

// verus-boundary 95472cd32f6b6c9a231a36d95a58b50422fedc36118dcb3e8065cb17349c101d Decodes a pending correction from MongoDB and applies the recorded field changes.
pub(crate) fn correction_input(row: &Document) -> Result<Frozen> {
    let saved = recorded(row)?.ok_or(CONFLICT)?;
    let changes = saved.changes.as_ref().ok_or(CONFLICT)?;
    Ok(changes.apply(&frozen(row)?, &saved.previous_revision)?.0)
}

// verus-boundary f30031a70cf451c4af170ba7a8d560c8d55cc001689fe2aab14b8a8f170e11e3 Commits an already verified generation receipt through the same correction compare-and-set.
pub(crate) async fn confirm_generated_correction(
    a: &App,
    id: ObjectId,
    row: Document,
    manuscript: String,
    receipt: Document,
) -> Result<()> {
    let saved = recorded(&row)?.ok_or(CONFLICT)?;
    let response = finish(a, id, row, saved, Some((manuscript, receipt))).await?;
    if response.status() != StatusCode::OK {
        return Err(CONFLICT);
    }
    Ok(())
}

// verus-boundary 295fc895c3ea57cfdef29e860ef2e75ee245a16a7f3649c47b0794fd00b6b081 Updates frozen fields and submission history in one conditional MongoDB update after verifying the manuscript.
async fn finish(
    a: &App,
    id: ObjectId,
    row: Document,
    saved: Correction,
    generated: Option<(String, Document)>,
) -> Result<Response> {
    use crate::provisioning::CorrectionOutcome;
    let Some(changes) = &saved.changes else {
        return Ok(view(row)?.into_response());
    };
    let old = frozen(&row)?;
    let (mut corrected, mut fields) = changes.apply(&old, &saved.previous_revision)?;
    let mut filter = provisioning::source_correction_filter(saved.failed_review.is_some());
    bind_snapshot(&mut filter, &row, saved.failed_review.is_some())?;
    filter.extend(doc! {
        "_id": id, PENDING: {"$exists": true},
        "sourceCorrection.digest": &saved.digest,
        "sourceCorrection.subject": &saved.subject,
        "repository.publicationCommitSha": &saved.previous_revision,
    });
    let armed = saved.writing == Some(true) || saved.review_closed == Some(true);
    let outcome = if let Some((source, receipt)) = generated {
        filter.insert(
            "problemInput",
            row.get_document("problemInput")
                .map_err(|_| CONFLICT)?
                .clone(),
        );
        fields.insert("problemGeneration", receipt);
        Ok(CorrectionOutcome::Published(source))
    } else {
        a.problem_provisioner
            .apply_source_correction(
                filter.clone(),
                &corrected,
                &saved.digest,
                saved.failed_review.as_ref(),
                armed,
            )
            .await
    };
    if let Ok(CorrectionOutcome::Pending) = outcome {
        return Ok((StatusCode::ACCEPTED, view(row)?).into_response());
    }
    if let Ok(CorrectionOutcome::Cancelled) = outcome {
        if !armed {
            filter.insert(SOURCE_CORRECTION_WRITING, doc! {"$exists": false});
        }
        let mut update = doc! {"$unset": {"sourceCorrection": ""}};
        if saved.review_closed == Some(true) {
            update.insert(
                "$push",
                doc! {"cancelledSourceCorrections": {
                    "previousRevision": &saved.previous_revision,
                    "digest": &saved.digest,
                    "failure": document(saved.failed_review.as_ref().ok_or(BAD_DATA)?)?,
                    "reviewClosed": true,
                }},
            );
        }
        if a.store
            .problems_with_decisions()
            .update_one(filter, update)
            .await?
            .matched_count
            == 1
        {
            return Err(CONFLICT);
        }
        let current = read(a, id).await?;
        same_request(&current, &saved)?;
        if !pending(&current) {
            return Ok(view(current)?.into_response());
        }
        return Err(CONFLICT);
    }
    if let Ok(CorrectionOutcome::Published(source)) = &outcome {
        let lean = provisioning::lean_file(&corrected);
        if crate::repository_policy::target_replaced(
            provisioning::lean_file(&old).as_bytes(),
            lean.as_bytes(),
        ) {
            corrected.target_replacement = Some(TargetReplacement {
                subject: saved.subject.clone(),
                source_revision: source.clone(),
                target_digest: mathesis_verifier::digest(&lean),
            });
        } else if let Some(replacement) = &mut corrected.target_replacement {
            // A manuscript-only correction moves the review coordinates for the same Lean bytes.
            replacement.source_revision.clone_from(source);
        }
        fields.insert("frozen", document(&corrected)?);
        fields.insert("repository.publicationCommitSha", source);
        fields.insert("stage", "provisioning");
        let mut update = doc! {
            "$set": fields,
            "$unset": {PENDING: "", "provisioning.error": "", "problemInput":""},
            "$inc": {"revision": 1_i64},
        };
        if let Some(evidence) = &saved.failed_review {
            update
                .get_document_mut("$unset")
                .map_err(|_| BAD_DATA)?
                .insert("sourceReview", "");
            update.insert(
                "$push",
                doc! {"supersededSourceReviews": {
                    "review": row.get_document("sourceReview").map_err(|_| CONFLICT)?.clone(),
                    "failure": document(evidence)?,
                    "replacementSourceRevision": source,
                }},
            );
        }
        let updated = a
            .store
            .problems_with_decisions()
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .await?;
        if let Some(row) = updated {
            return Ok(view(row)?.into_response());
        }
    }
    let row = read(a, id).await?;
    same_request(&row, &saved)?;
    if !pending(&row) {
        return Ok(view(row)?.into_response());
    }
    match outcome {
        Err(failure) => Ok((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "error": "source_correction_unavailable",
                "provider": failure,
            })),
        )
            .into_response()),
        Ok(_) => Err(CONFLICT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_reading_correction_updates_the_manuscript_and_registry() {
        let original: Frozen = serde_json::from_value(json!({
            "title": "Open problem",
            "statement": "Original target statement",
            "source": "Original English source",
            "assumptions": "Original assumptions",
            "leanStatement": "def wishpool_target_prop : Prop := True",
            "targetRegistration": {
                "registration": {"value": {"en": "Old value", "zh": "旧价值"}},
                "reading": {
                    "en": {"statement": "Original target statement", "value": "Old value"},
                    "zh": {"statement": "原题面", "value": "旧价值"}
                }
            }
        }))
        .unwrap();
        let mut correction: Changes = serde_json::from_value(json!({
            "en": {"source": "A condition on $P_j$.", "value": "The bound applies to integers."},
            "zh": {"source": "关于 $P_j$ 的条件。", "value": "该界适用于整数。"}
        }))
        .unwrap();
        assert!(correction.validate().is_ok());
        assert!(correction.changes_source(&original).unwrap());
        let (edited, fields) = correction.apply(&original, "previous").unwrap();
        assert_eq!(
            provisioning::lean_file(&edited),
            provisioning::lean_file(&original)
        );
        assert_eq!(edited.statement, original.statement);
        assert_eq!(edited.assumptions, original.assumptions);
        assert!(!correction.changes_source(&edited).unwrap());
        assert_eq!(fields.get_str("source").unwrap(), "A condition on $P_j$.");
        assert_eq!(
            fields.get_str("translations.zh.source").unwrap(),
            "关于 $P_j$ 的条件。"
        );
        assert!(!fields.contains_key("translations.zh.statement"));
        let registration = edited.target_registration.as_ref().unwrap();
        assert_eq!(
            registration.reading["en"]["value"],
            "The bound applies to integers."
        );
        assert_eq!(registration.reading["zh"]["value"], "该界适用于整数。");
        let display = fields
            .get_document("targetRegistration")
            .unwrap()
            .get_document("value")
            .unwrap();
        assert_eq!(display.get_str("zh").unwrap(), "该界适用于整数。");

        let original_readme =
            String::from_utf8(provisioning::publication_manuscript(&original, b"")).unwrap();
        let corrected_readme =
            String::from_utf8(provisioning::publication_manuscript(&edited, b"")).unwrap();
        assert!(!original_readme.contains("## Mathematical value"));
        assert!(corrected_readme.contains("## Source or original work\n\nA condition on $P_j$."));
        assert!(corrected_readme.contains("## 中文来源说明\n\n关于 $P_j$ 的条件。"));
        assert!(
            corrected_readme.contains("## Mathematical value\n\nThe bound applies to integers.")
        );
        assert!(corrected_readme.contains("## 中文价值说明\n\n该界适用于整数。"));
    }

    #[test]
    fn partial_reading_correction_requires_supplied_text() {
        let mut empty: Changes = serde_json::from_value(json!({"en": {}})).unwrap();
        assert!(empty.validate().is_err());
        let mut placeholder: Changes =
            serde_json::from_value(json!({"zh": {"value": "todo"}})).unwrap();
        assert!(placeholder.validate().is_err());
        let mut oversized: Changes =
            serde_json::from_value(json!({"en": {"source": "a".repeat(8193)}})).unwrap();
        assert!(oversized.validate().is_err());
        assert!(serde_json::from_value::<Changes>(json!({"en": {"source": null}})).is_err());
    }

    #[test]
    fn title_correction_preserves_omitted_titles_and_updates_display_fields() {
        let original: Frozen = serde_json::from_value(json!({
            "title": "Counterexample to the conjecture",
            "statement": "Original statement",
            "source": "Original source",
            "assumptions": "Original assumptions",
            "leanStatement": "def wishpool_target_prop : Prop := True",
            "targetRegistration": {
                "registration": {},
                "reading": {
                    "en": {"title": "Counterexample to the conjecture"},
                    "zh": {"title": "原猜想"}
                }
            },
            "manuscript": {"previousRevision": "older"}
        }))
        .unwrap();
        let mut chinese: Changes =
            serde_json::from_value(json!({"zh": {"title": " 原猜想 "}})).unwrap();
        chinese.validate().unwrap();
        assert!(chinese.changes_source(&original).unwrap());
        let (corrected, fields) = chinese.apply(&original, "previous").unwrap();
        assert_eq!(fields, doc! {"translations.zh.title": "原猜想"});
        assert!(!chinese.changes_source(&corrected).unwrap());

        let english: Changes =
            serde_json::from_value(json!({"en": {"title": "The original conjecture"}})).unwrap();
        let (corrected, fields) = english.apply(&corrected, "next").unwrap();
        assert_eq!(
            fields,
            doc! {"translations.en.title": "The original conjecture", "title": "The original conjecture"}
        );
        assert_eq!(
            corrected.target_registration.as_ref().unwrap().reading["en"]["title"],
            "The original conjecture"
        );
        let readme =
            String::from_utf8(provisioning::publication_manuscript(&corrected, b"")).unwrap();
        assert!(readme.starts_with("# The original conjecture\n"));
        assert!(readme.contains("## 中文题名\n\n原猜想\n"));
    }

    #[test]
    fn corrected_title_requires_nonempty_single_line_text_within_the_byte_limit() {
        for title in ["  ".to_owned(), "line\nbreak".to_owned(), "题".repeat(107)] {
            let mut changes: Changes =
                serde_json::from_value(json!({"en": {"title": title}})).unwrap();
            assert!(changes.validate().is_err());
        }
        let mut limit: Changes =
            serde_json::from_value(json!({"zh": {"title": format!("{}ab", "题".repeat(106))}}))
                .unwrap();
        limit.validate().unwrap();
        assert!(serde_json::from_value::<Changes>(json!({"zh": {"title": null}})).is_err());
    }
}
