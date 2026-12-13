use super::*;
use provisioning::github::Failure;

const CONFLICT: ApiError = ApiError(StatusCode::CONFLICT, "repository_replacement_conflict");
const SUBMISSION: ApiError = ApiError(StatusCode::CONFLICT, "repository_has_submissions");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Replacement {
    revision: i64,
    repository_id: String,
}

// verus-boundary f907a4052261bb85ba27b4cbb736b47d5742e43d89299c30b5a4f765dad7ea0a Maps provider failures to the HTTP replacement diagnostics.
fn provider(error: Failure) -> ApiError {
    tracing::warn!(event = "repository_replacement_failed", code = ?error.code);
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

// verus-boundary 95fb4b4d375d73e1e02c361a468c3a6eff18c487bb3751e74988f428e6678f4e Checks durable MongoDB proof citations, verification attempts and pending pull work by repository ID.
async fn submissions(a: &App, repository: &str) -> Result<bool> {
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
    Ok(records
        .find_one(doc! {"repositoryId":repository})
        .projection(doc! {"_id":1})
        .await?
        .is_some()
        || a.store
            .proof_attempts()
            .await?
            .find_one(doc! {"repositoryId":repository,"$nor":[{"$jsonSchema":bare}]})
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

// verus-boundary b5488e65473828b3fb855bb9c43b1533702a045adc02d950c1cd8c6d27db43ec Applies may_replace_repository to the authorized request, reserves the MongoDB revision and coordinates GitHub retirement, restoration and provisioning.
pub(super) async fn submit(
    State(a): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body<Replacement>,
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
    ensure_not_deleted(&row)?;
    let old = &request.repository_id;
    if let Ok(history) = row.get_document("retiredRepository") {
        if history.get_str("id").ok() == Some(old)
            && history.get_i64("revision").ok() == Some(request.revision)
        {
            return Ok(view(row)?.into_response());
        }
        return Err(CONFLICT);
    }
    let stage = row.get_str("stage").map_err(|_| BAD_DATA)?;
    let resuming = stage == "replacing";
    let repo = row.get_document("repository").map_err(|_| CONFLICT)?;
    if !crate::repository_policy::may_replace_repository(
        administrator,
        stage == "ready" || resuming,
        row.get_i64("revision").ok() == Some(request.revision),
        repo.get_str("id").ok() == Some(old) && publication_repository_url(&row, repo).is_some(),
        row.contains_key("retiredRepository"),
    ) {
        return Err(CONFLICT);
    }
    let target = row.get_document("target").map_err(|_| CONFLICT)?;
    let admission = target
        .get_i64("admissionPullRequest")
        .ok()
        .and_then(|n| u64::try_from(n).ok())
        .filter(|n| *n > 0)
        .ok_or(CONFLICT)?;
    let status = row.get_document("provisioning").map_err(|_| CONFLICT)?;
    let next =
        crate::repository_policy::next_revision(status.get_i64("revision").map_err(|_| BAD_DATA)?)
            .ok_or(CONFLICT)?;
    let frozen: Frozen =
        bson::deserialize_from_document(row.get_document("frozen").map_err(|_| BAD_DATA)?.clone())
            .map_err(|_| BAD_DATA)?;
    if target.get_str("digest").ok()
        != Some(&mathesis_verifier::digest(&provisioning::lean_file(
            &frozen,
        )))
    {
        return Err(CONFLICT);
    }
    guard.extend(source_correction_idle());
    guard.extend(doc! {
        "stage":stage, "repository":repo, "target":target, "provisioning":status,
        "retiredRepository":{"$exists":false}, "problemInput":{"$exists":false},
        "publishedRevision":{"$type":"long"}, "problemId":problem_id(&row).ok_or(CONFLICT)?,
    });
    for key in [
        "acceptedSolution",
        "proofDecision",
        "proofMerge",
        "signedTitleErratum",
        "titleErratum",
    ] {
        if row.contains_key(key) {
            return Err(CONFLICT);
        }
        guard.insert(key, doc! {"$exists":false});
    }
    if !resuming && submissions(&a, old).await? {
        return Err(SUBMISSION);
    }
    let retirement = a
        .problem_provisioner
        .retirement(&row, admission, resuming)
        .await
        .map_err(provider)?;
    if !resuming && !retirement.only_admission().await.map_err(provider)? {
        return Err(SUBMISSION);
    }

    let problems = a.store.problems().await?;
    let claim = ObjectId::new();
    let now = DateTime::now();
    guard.insert("replacementUntil", doc! {"$not":{"$gt":now}});
    let reserve = doc! {"$set":{"stage":"replacing","replacementClaim":claim,
    "replacementUntil":DateTime::from_millis(now.timestamp_millis() + 120_000)}};
    if problems
        .update_one(guard.clone(), reserve)
        .await?
        .matched_count
        != 1
    {
        return Err(CONFLICT);
    }
    a.public_stats.catalog_changed().await;
    guard.remove("replacementUntil");
    guard.insert("stage", "replacing");
    guard.insert("replacementClaim", claim);

    let outcome: Result<bool> = async {
        if !row.contains_key("restoreRepository") {
            retirement.retire().await.map_err(provider)?;
            if retirement.only_admission().await.map_err(provider)? && !submissions(&a, old).await?
            {
                return Ok(true);
            }
            if problems
                .update_one(guard.clone(), doc! {"$set":{"restoreRepository":true}})
                .await?
                .matched_count
                != 1
            {
                return Err(CONFLICT);
            }
        }
        let saved = problems.find_one(guard.clone()).await?.ok_or(CONFLICT)?;
        let current = a
            .problem_provisioner
            .retirement(&saved, admission, true)
            .await
            .map_err(provider)?;
        current.restore().await.map_err(provider)?;
        Ok(false)
    }
    .await;
    let unlock = doc! {"replacementClaim":"","replacementUntil":""};
    if !matches!(outcome, Ok(true)) {
        let mut update = doc! {"$unset":unlock};
        if outcome.is_ok() {
            update
                .get_document_mut("$unset")
                .map_err(|_| BAD_DATA)?
                .insert("restoreRepository", "");
            update.insert("$set", doc! {"stage":"ready"});
        }
        if problems.update_one(guard, update).await?.matched_count != 1 {
            return Err(CONFLICT);
        }
        a.public_stats.catalog_changed().await;
        return Err(outcome.err().unwrap_or(SUBMISSION));
    }

    let mut history = doc! {
        "id":old,"revision":request.revision,"retiredAt":DateTime::now(),"retiredBy":actor.subject,
        "url":format!("https://github.com/{}/{}",provisioning::repository_owner(), retirement.archive),
    };
    let mut unset = unlock;
    if let Some(replacement) = frozen.target_replacement {
        history.insert("targetReplacement", document(&replacement)?);
    }
    for field in [
        "repository",
        "target",
        "provisioning",
        "sourceReview",
        "sourceReviewMergeAuthorized",
        "sourceCorrection",
        "problemGeneration",
        "pendingPublisherRuns",
        "publicEvidence",
        "publicEvidenceFence",
    ] {
        if let Some(value) = row.get(field) {
            history.insert(field, value.clone());
            if field != "provisioning" {
                unset.insert(field, "");
            }
        }
    }
    let replacement = problems
        .find_one_and_update(
            guard,
            doc! {
                "$set":{"stage":"provisioning","retiredRepository":history,
                    "provisioning":{"step":"preparing_replacement","revision":next}},
                "$inc":{"revision":1_i64},"$unset":unset,
            },
        )
        .return_document(ReturnDocument::After)
        .await?
        .ok_or(CONFLICT)?;
    provision(&a, id, replacement).await
}
