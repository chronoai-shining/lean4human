use super::*;
use provisioning::github::Failure;

const CONFLICT: ApiError = ApiError(StatusCode::CONFLICT, "repository_archive_conflict");
const SUBMISSION: ApiError = ApiError(StatusCode::CONFLICT, "repository_has_submissions");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ArchiveRequest {
    revision: i64,
    repository_id: String,
    archived: bool,
    template_failure: Option<provisioning::github::TemplateFailure>,
}

// verus-boundary d625a4e1238936b6a5d74eb8990fea35d31b0b1ef6eaaa977268be8e6b7d0fe0 Maps provider failures to the HTTP archive diagnostics.
fn provider(error: Failure) -> ApiError {
    tracing::warn!(event = "repository_archive_failed", code = ?error.code);
    if matches!(
        error.code,
        provisioning::github::FailureCode::RepositoryConflict
    ) {
        CONFLICT
    } else {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "repository_check_unavailable",
        )
    }
}

// verus-boundary 75d9b6bdd2335201023a1b793c546951ce604854c17aa5f5eab620e108dfa68f Checks durable MongoDB proof citations, verification attempts and pending pull work by repository ID.
async fn submissions(a: &App, repository: &str, blocked: bool) -> Result<bool> {
    let records = a.store.proof_records().await?.clone_with_type::<Document>();
    // store_attempt also persists unrelated successful workflow notifications.
    // Ignore only the bare intake shape. Unknown fields still block retirement.
    let bare = doc! {
        "required":["workflowId","runId","runAttempt"],
        "properties":{
            "_id":{}, "problemId":{}, "repositoryId":{}, "installationId":{},
            "targetId":{}, "targetDigest":{}, "baselineSha":{},
            "workflowId":{"bsonType":"string"}, "runId":{"bsonType":"string"},
            "runAttempt":{"bsonType":["int","long"]}, "receivedAt":{}, "expiresAt":{}
        },
        "additionalProperties":false,
    };
    let mut attempts = doc! {"repositoryId":repository,"$nor":[{"$jsonSchema":bare}]};
    if blocked {
        attempts.insert(
            "$or",
            bson::bson!([
                {"receiptStatus":{"$ne":"unverified"}},
                {"receiptDueAt":{"$exists":true}},
                {"verifiedReceipt":{"$exists":true}}
            ]),
        );
    }
    Ok(records
        .find_one(doc! {"repositoryId":repository})
        .projection(doc! {"_id":1})
        .await?
        .is_some()
        || a.store
            .proof_attempts()
            .await?
            .find_one(attempts)
            .projection(doc! {"_id":1})
            .await?
            .is_some()
        || a.store
            .pull_work()
            .await?
            .find_one(doc! {"_id.repositoryId":repository})
            .await?
            .is_some())
}

// verus-boundary 02165a68172e4c3be2c6e6b4a2c014de1ec98a2622c0bd9f7622e9a23f2c9fa8 Applies may_archive to the authorized request, reserves the MongoDB revision and coordinates GitHub archive and restoration.
pub(super) async fn submit(
    State(a): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body<ArchiveRequest>,
) -> Result<Response> {
    let (actor, role) =
        auth::publisher_with_role(&a, &headers, Method::POST, &permissions::PUBLISH_PROBLEMS)
            .await?;
    let administrator = role.as_deref() == Some("admin");
    if !administrator {
        return Err(ApiError(StatusCode::FORBIDDEN, "administrator_required"));
    }
    let id = parse_id(&id)?;
    let request = input(body)?;
    if !provisioning::github::valid_id(&request.repository_id) {
        return Err(invalid("invalid_repository_id"));
    }
    let mut guard = revision_filter(id, request.revision)?;
    let row = load(&a, id).await?;
    let repo = row.get_document("repository").map_err(|_| CONFLICT)?;
    let old = &request.repository_id;
    let same_repository =
        repo.get_str("id").ok() == Some(old) && publication_repository_url(&row, repo).is_some();
    let stage = row.get_str("stage").map_err(|_| BAD_DATA)?;
    let revision = row.get_i64("revision").map_err(|_| BAD_DATA)?;
    let closing = request.archived;
    let resuming = stage == "archiving";
    let archived = row.contains_key("archivedAt");
    if !closing && request.template_failure.is_some() {
        return Err(CONFLICT);
    }
    let evidence = request
        .template_failure
        .as_ref()
        .map(bson::serialize_to_document)
        .transpose()
        .map_err(|_| CONFLICT)?;
    let saved_failure = row.get_document("archiveTemplateFailure").ok();
    if closing && (resuming || archived) && evidence.as_ref() != saved_failure {
        return Err(CONFLICT);
    }
    let blocked = evidence.is_some() || saved_failure.is_some();
    if !resuming
        && archived == closing
        && matches!(stage, "archived" | "ready" | "provisioning" | "failed")
        && same_repository
        && (revision == request.revision || revision == request.revision + 1)
    {
        return Ok(view(row)?.into_response());
    }
    if archived == closing || (!resuming && archived != (stage == "archived")) {
        return Err(CONFLICT);
    }
    let prior = if resuming || archived {
        row.get_str("archiveFrom").map_err(|_| BAD_DATA)?
    } else {
        stage
    };
    let status = row.get_document("provisioning").map_err(|_| CONFLICT)?;
    let ready = prior == "ready";
    let failed_review = blocked
        && prior == "failed"
        && status.get_str("step").ok() == Some("awaiting_target")
        && status
            .get_document("error")
            .ok()
            .and_then(|e| e.get_str("code").ok())
            == Some("target_admission_conflict")
        && row.contains_key("sourceReview")
        && !row.contains_key("sourceReviewMergeAuthorized")
        && !row.contains_key("target");
    let awaiting_input = matches!(prior, "failed" | "provisioning")
        && !repo.contains_key("publicationCommitSha")
        && !row.contains_key("target")
        && !row.contains_key("sourceReview")
        && row.contains_key("problemInput");
    if !crate::repository_policy::may_archive(
        administrator,
        revision == request.revision,
        same_repository,
        ready,
        (awaiting_input && !blocked) || failed_review,
    ) {
        return Err(CONFLICT);
    }
    let admission = if ready {
        let target = row.get_document("target").map_err(|_| CONFLICT)?;
        guard.insert("target", target);
        Some(
            target
                .get_i64("admissionPullRequest")
                .ok()
                .and_then(|n| u64::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or(CONFLICT)?,
        )
    } else if failed_review {
        guard.extend(doc! {"target":{"$exists":false},
        "sourceReview":row.get_document("sourceReview").map_err(|_|CONFLICT)?,
        "sourceReviewMergeAuthorized":{"$exists":false}});
        None
    } else {
        guard.extend(
            doc! {"target":{"$exists":false},"sourceReview":{"$exists":false},
            "problemInput":row.get_document("problemInput").map_err(|_|CONFLICT)?},
        );
        None
    };
    guard.extend(source_correction::idle());
    guard.extend(doc! {"stage":stage,"repository":repo,"provisioning":status,
    "problemId":problem_id(&row).ok_or(CONFLICT)?});
    for field in ["acceptedSolution", "proofDecision", "proofMerge"] {
        if row.contains_key(field) {
            return Err(SUBMISSION);
        }
        guard.insert(field, doc! {"$exists":false});
    }
    if closing && !resuming && submissions(&a, old, blocked).await? {
        return Err(SUBMISSION);
    }
    let access = a
        .problem_provisioner
        .archive_access(&row, admission, resuming || archived)
        .await
        .map_err(provider)?;
    if closing
        && !resuming
        && !access
            .can_retire(request.template_failure.as_ref())
            .await
            .map_err(provider)?
    {
        return Err(SUBMISSION);
    }

    let problems = a.store.problems().await?;
    let claim = ObjectId::new();
    let now = DateTime::now();
    guard.insert("archiveUntil", doc! {"$not":{"$gt":now}});
    let mut reservation = doc! {"stage":"archiving","archiveFrom":prior,"archiveClaim":claim,
    "archiveUntil":DateTime::from_millis(now.timestamp_millis()+120_000)};
    if let Some(failure) = evidence {
        reservation.insert("archiveTemplateFailure", failure);
    }
    let reserve = doc! {"$set": reservation};
    if problems
        .update_one(guard.clone(), reserve)
        .await?
        .matched_count
        != 1
    {
        return Err(CONFLICT);
    }
    a.public_stats.catalog_changed().await;
    guard.remove("archiveUntil");
    guard.insert("stage", "archiving");
    guard.insert("archiveClaim", claim);

    // Once GitHub is read-only, an extra PR cannot appear after this check.
    let outcome: Result<bool> = async {
        if !closing {
            access.set_archived(false).await.map_err(provider)?;
            return Ok(true);
        }
        if !row.contains_key("archiveRestore") {
            access.set_archived(true).await.map_err(provider)?;
            if access
                .can_retire(request.template_failure.as_ref())
                .await
                .map_err(provider)?
                && !submissions(&a, old, blocked).await?
            {
                return Ok(true);
            }
            if problems
                .update_one(guard.clone(), doc! {"$set":{"archiveRestore":true}})
                .await?
                .matched_count
                != 1
            {
                return Err(CONFLICT);
            }
        }
        let current = a
            .problem_provisioner
            .archive_access(&row, admission, true)
            .await
            .map_err(provider)?;
        current.set_archived(false).await.map_err(provider)?;
        Ok(false)
    }
    .await;
    let mut unset = doc! {"archiveUntil":"","archiveClaim":""};
    if outcome.is_ok() && (!closing || matches!(outcome, Ok(false))) {
        unset.extend(doc! {"archiveFrom":"","archiveRestore":"","archiveTemplateFailure":""});
    }
    if outcome.is_ok() && !closing {
        unset.extend(doc! {"archivedBy":"","archivedAt":""});
    }
    let mut update = doc! {"$unset":unset};
    match &outcome {
        Ok(true) if !closing => update.extend(doc!{"$set":{"stage":prior},"$inc":{"revision":1_i64}}),
        Ok(true)=>update.extend(doc!{"$set":{"stage":"archived","archivedBy":actor.subject,"archivedAt":DateTime::now()},"$inc":{"revision":1_i64}}),
        Ok(false)=>update.extend(doc!{"$set":{"stage":prior}}),
        Err(_)=>{}
    }
    let saved = problems
        .find_one_and_update(guard, update)
        .return_document(ReturnDocument::After)
        .await?
        .ok_or(CONFLICT)?;
    a.public_stats.catalog_changed().await;
    if !outcome? {
        return Err(SUBMISSION);
    }
    Ok(view(saved)?.into_response())
}
