//! Submit the reviewed native paper artifacts from the publisher installation.
use super::*;
use crate::proofs::{source_review_head, SourceReviewHead};
use crate::publishing::SourceReview;
use crate::repository_policy::FailedReviewPull;
use reqwest::Method;
use std::future::Future;

const MAINTENANCE_JOB: &str = "Paper contribution checks";
const EXTRACT_TARGET: &str = "Extract target statements for maintenance validation";
const SELECT_TARGET: &str = "Read candidate Git objects and select the target";
const PRESERVE_INPUTS: &str = "Preserve actual inputs and receipts";
const PUBLISH_RESULT: &str = "Publish the result for this proof revision";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FailedReviewEvidence {
    pub repository: String,
    repository_id: u64,
    pub pull_request: u64,
    pull_id: u64,
    pub base: String,
    pub head: String,
    pub run_id: u64,
    run_attempt: u64,
    workflow_id: u64,
    job_id: u64,
    harness_revision: String,
    workflow_digest: String,
    // Preserve the log digest on reservations made before CI status became the gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    log_digest: Option<String>,
}

const PROPOSAL: &str = "lean/preparation/proposition/proposal.json";
const AUDIT: &str = "lean/preparation/proposition/audit.json";
const REVIEW_HEAD_FILES: [&str; 4] = [PROPOSAL, AUDIT, TARGET_LEAN, REGISTRY];

// The first proof arrives after admission. Its two supported paths must be
// registered in the base tree before the contributor creates any Lean files.
// verus-boundary 71f2871b4b8f116a98aa9f2aebe9f7b96e960741c778fde949ab2ecc31782dbf Edits the template's raw JSON without reserializing unrelated entries and registers the two reserved proof paths.
fn review_filemap(original: &[u8]) -> Result<Option<String>, Failure> {
    let file_rows = register_paths(original, &[PROPOSAL, AUDIT])?;
    let text = match file_rows.as_deref() {
        Some(updated) => updated,
        None => std::str::from_utf8(original).map_err(|_| WORKSPACE)?,
    };
    let fields: std::collections::BTreeMap<String, &RawValue> =
        serde_json::from_str(text).map_err(|_| WORKSPACE)?;
    let array = fields.get("reserved_files").map(|raw| raw.get());
    let existing: Vec<Value> =
        serde_json::from_str(array.unwrap_or("[]")).map_err(|_| WORKSPACE)?;
    let mut missing = Vec::new();
    for selector in [
        json!({"path": format!("lean/proofs/{TARGET_ID}/Solution.lean")}),
        json!({"directory": format!("lean/proofs/{TARGET_ID}/Modules"), "suffix": ".lean"}),
    ] {
        let row = json!({
            "selector": selector, "owner": "verification", "surface": "product", "cost": "unmeasured",
            "verification": {"role": "data", "roots": []},
            "edges": [{"kind": "runtime-input", "to": format!("file:{PROOF_WORKFLOW}")}],
        });
        let mut matches = existing
            .iter()
            .filter(|entry| entry["selector"] == selector);
        match matches.next() {
            None => missing.push(row.to_string()),
            Some(entry) => require(*entry == row && matches.next().is_none(), WORKSPACE)?,
        }
    }
    if missing.is_empty() {
        return Ok(file_rows);
    }
    let mut updated = text.to_owned();
    let additions = missing.join(",\n    ");
    // Insert into the original JSON so other template-owned entries keep their bytes.
    if let Some(array) = array {
        let end = array.as_ptr() as usize - text.as_ptr() as usize + array.len() - 1;
        let comma = if existing.is_empty() { "" } else { "," };
        updated.insert_str(end, &format!("{comma}\n    {additions}\n  "));
    } else {
        let start = text.find('{').ok_or(WORKSPACE)? + 1;
        updated.insert_str(
            start,
            &format!("\n  \"reserved_files\": [\n    {additions}\n  ],"),
        );
    }
    Ok(Some(updated))
}

// verus-boundary dad199bfe897a7baa1a9f5e064b897e22973a189e9a16c6382891b209caabde1 Serializes pretty JSON plus its trailing line ending for the immutable review digest.
fn bytes(value: &Value) -> Result<Vec<u8>, Failure> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|_| ADMISSION)?;
    bytes.push(b'\n');
    Ok(bytes)
}

// verus-boundary 6eb9534505df9cc5efbcb179363ac49755ac72bb90450402ecf81d1fcd78189f Constructs the Git branch name from the digest of serialized review audit bytes.
pub(in crate::provisioning) fn source_review_branch(
    review: &SourceReview,
) -> Result<String, Failure> {
    Ok(format!(
        "feat/source-review-{}",
        sha256(&bytes(&review.audit)?)
    ))
}

pub(super) struct ReviewSource {
    commit: Value,
    generated_actor: Option<u64>,
}

// verus-boundary 21741187a81fa385d97dc174733aff6f6f84a350e36fb14bacdc3bdcf81bc994 Reads the registered source SHA and resolves its signed portal input before checking the PR.
pub(super) async fn verify_site_pull(
    reader: &ReadSession<'_>,
    repo: &Repository,
    pull: &Value,
    review: &SourceReview,
) -> Result<ReviewSource, Failure> {
    let commit =
        repository_json(reader, repo, &format!("commits/{}", review.source_revision)).await?;
    let generated_actor =
        problem_input::generated_review_actor(reader, repo, &commit, &review.source_revision)
            .await?;
    let source = ReviewSource {
        commit,
        generated_actor,
    };
    check_site_pull(&source, repo, pull, review)?;
    Ok(source)
}

// verus-boundary 4efd4c4c54984bc23556095cd65157dc6318fe675cb7424b70b18e12ca3e9b2d Binds PR and merger observations to the verified source or repository-specific portal actor with site_review_pull.
fn check_site_pull(
    evidence: &ReviewSource,
    repo: &Repository,
    pull: &Value,
    review: &SourceReview,
) -> Result<(), Failure> {
    let source = &evidence.commit;
    let actor = evidence
        .generated_actor
        .unwrap_or(positive(&source["author"]["id"])?);
    let is_author = |user: &Value| {
        user["id"] == actor
            && (evidence.generated_actor.is_none() || problem_input::portal_author(repo, user))
    };
    require(
        crate::repository_policy::site_review_pull(crate::repository_policy::SiteReviewPull {
            commit: source["sha"] == review.source_revision,
            signed_bot: source["author"]["type"] == "Bot",
            verified: source["commit"]["verification"]["verified"] == true,
            head_repository: pull["head"]["repo"]["id"] == repo.id,
            head_ref: pull["head"]["ref"] == source_review_branch(review)?,
            base_repository: pull["base"]["repo"]["id"] == repo.id,
            base_ref: pull["base"]["ref"] == repo.default_branch,
            pull_bot: pull["user"]["type"] == "Bot",
            same_author: is_author(&pull["user"]),
            merged: pull["merged"] == true,
            merge_bot: pull["merged_by"]["type"] == "Bot",
            same_merger: is_author(&pull["merged_by"]),
        }),
        ADMISSION,
    )
}

// verus-boundary b64ec7e3a03a7be4bf47292e05be7dbee1b726ab825b4b625e01e51ca958b39b Decodes the GitHub lookup response, projecting HTTP 404 to a missing object.
async fn optional(request: RequestBuilder) -> Result<Option<Value>, Failure> {
    let response = send(request, READ).await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    decode(response, StatusCode::OK, READ).await.map(Some)
}

// verus-boundary bcefc26150b96e6f51cb8d0c141a7f028c2efbaa135de0608d4027932f40949e Decodes a GitHub creation response using the target-initialization failure code.
async fn create(request: RequestBuilder) -> Result<Value, Failure> {
    read(
        request,
        StatusCode::CREATED,
        FailureCode::TargetInitializationUnconfirmed,
    )
    .await
}

// verus-boundary 699e6ee702596ae409e637a59cfc8e814093e3bd575fc76c1db686e0e04a9bec Fetches the latest maintenance run for the same branch and immutable head through the scoped reader.
async fn maintenance_run(
    reader: &ReadSession<'_>,
    repo: &Repository,
    head: &str,
    branch: &str,
) -> Result<Option<Value>, Failure> {
    let runs = provider_json(
        reader
            .target_read(repo, "actions/workflows/paper-proof.yml/runs")
            .query(&[
                ("head_sha", head),
                ("branch", branch),
                ("event", "pull_request_target"),
                ("per_page", "1"),
            ]),
    )
    .await?;
    Ok(runs["workflow_runs"]
        .as_array()
        .ok_or(ADMISSION)?
        .first()
        .cloned())
}

// verus-boundary 2161e849519d5fd102a7b00e597536e8150ac03ea903413bdec3c1e9bd5d5b6b Decodes shared repository, workflow, head and event identity for maintenance admission and failure checks.
fn maintenance_run_matches(run: &Value, repo: &Repository, head: &str, branch: &str) -> bool {
    crate::repository_policy::maintenance_run_matches(
        run["repository"]["id"] == repo.id,
        run["head_repository"]["id"] == repo.id,
        run["path"] == PROOF_WORKFLOW,
        run["head_sha"] == head,
        run["head_branch"] == branch,
        run["event"] == "pull_request_target",
    )
}

// verus-boundary eacd53979326aff0f96bb2cfe81c9cd6897506d64b74c0616410eaf874f913cd Reads the attempt jobs for the repository-scoped workflow run used by both admission and failed review recovery.
async fn maintenance_jobs(
    reader: &ReadSession<'_>,
    repo: &Repository,
    id: u64,
    attempt: u64,
) -> Result<Value, Failure> {
    repository_json(
        reader,
        repo,
        &format!("actions/runs/{id}/attempts/{attempt}/jobs?per_page=100"),
    )
    .await
}

// verus-boundary f97b10547721dae589e768f4e2b6312ebbd74bb64e604a31c4321c2b1b276fc3 Reads the attempt's workflow jobs and applies successful_job to the required maintenance steps.
async fn maintenance_checked(
    reader: &ReadSession<'_>,
    repo: &Repository,
    head: &str,
    branch: &str,
) -> Result<bool, Failure> {
    let Some(run) = maintenance_run(reader, repo, head, branch).await? else {
        return Ok(false);
    };
    require(maintenance_run_matches(&run, repo, head, branch), ADMISSION)?;
    if run["status"] != "completed" || run["conclusion"] == "skipped" {
        return Ok(false);
    }
    require(run["conclusion"] == "success", ADMISSION)?;
    let id = positive(&run["id"])?;
    let attempt = positive(&run["run_attempt"])?;
    let jobs = maintenance_jobs(reader, repo, id, attempt).await?;
    require(
        successful_job(
            &jobs,
            MAINTENANCE_JOB,
            &[
                (SELECT_TARGET, "success"),
                (EXTRACT_TARGET, "success"),
                (PRESERVE_INPUTS, "success"),
                (PUBLISH_RESULT, "success"),
            ],
        ),
        ADMISSION,
    )?;
    Ok(true)
}

pub(in crate::provisioning) enum ReviewDelivery {
    Settled,
    AwaitingPull,
    AwaitingMaintenance {
        number: u64,
        base: String,
        head: String,
    },
}

/// A wait is created only after the source PR contains the bound registry at the checked head.
// verus-boundary 79856a6bafdb45703f7aadb62e1604b3672292acf6fcf609a230e53ce78af286 Uses the authenticated commit result for freshly written review files. For recovered reviews reads the pinned comparison and files before the guarded merge.
pub(in crate::provisioning) async fn deliver_source_review(
    session: &Session<'_>,
    reader: &ReadSession<'_>,
    repo: &Repository,
    workspace: &Workspace,
    review: &SourceReview,
    wakeup_head: Option<&str>,
    authorize_merge: impl Future<Output = Result<(), Failure>>,
) -> Result<ReviewDelivery, Failure> {
    require(supports_site_review(&workspace.registry), ADMISSION)?;
    let row = &workspace.registry["targets"][TARGET_ID];
    if row["state"] == "ready" {
        return Ok(ReviewDelivery::Settled);
    }
    let proposal = &review.proposal;
    let audit = &review.audit;
    let proposal_bytes = bytes(proposal)?;
    let audit_bytes = bytes(audit)?;
    require(
        row["state"] == "preparing"
            && row["target_digest"] == review.target_digest
            && row["source"]["revision"] == review.source_revision
            && row["source"] == proposal["source"]
            && workspace.registry["environment"] == proposal["environment"]
            && row["kind"] == proposal["kind"]
            && proposal["repository"] == repo.full_name
            && proposal["target_id"] == TARGET_ID
            && proposal["target"]["target_digest"] == review.target_digest
            && proposal["review_scope"]["reviewer"] == review.reviewer
            && audit["reviewer_operation"] == review.reviewer
            && audit["disposition"] == "supported"
            && audit["proposal_digest"] == sha256(&proposal_bytes),
        ADMISSION,
    )?;
    require(
        file(reader, repo, TARGET_LEAN, &workspace.head).await?
            == proposal["target"]["lean"]
                .as_str()
                .ok_or(ADMISSION)?
                .as_bytes(),
        ADMISSION,
    )?;
    let branch = source_review_branch(review)?;
    let base = &workspace.head;
    let token = session.source_review_token(repo).await?;
    let request = |method, path: &str| session.review_request(repo, &token, method, path);
    let ref_path = format!("git/ref/heads/{branch}");
    let read_head = || async {
        let Some(reference) = optional(request(Method::GET, &ref_path)).await? else {
            return Ok::<_, Failure>(None);
        };
        require(
            reference["ref"] == format!("refs/heads/{branch}")
                && reference["object"]["type"] == "commit",
            ADMISSION,
        )?;
        Ok(Some(commit_sha(&reference["object"]["sha"])?.to_owned()))
    };
    let reference = read_head().await?;
    let head = if let Some(expected) = wakeup_head {
        if matches!(
            source_review_head(reference.as_deref() == Some(expected), false),
            SourceReviewHead::Obsolete
        ) {
            return Ok(ReviewDelivery::Settled);
        }
        expected.to_owned()
    } else if let Some(head) = reference {
        head
    } else {
        create(
            request(Method::POST, "git/refs")
                .json(&json!({"ref":format!("refs/heads/{branch}"),"sha":base})),
        )
        .await?;
        base.clone()
    };
    // A lost ref creation response can leave the branch at an older main commit.
    let mut wrote_from_current_base = false;
    let branch_head = if wakeup_head.is_none() && ancestor(reader, repo, &head, base).await? {
        let commit = provider_json(reader.target_read(repo, &format!("commits/{head}"))).await?;
        require(commit["sha"] == head, WORKSPACE)?;
        let tree = git_tree(reader, repo, commit_sha(&commit["commit"]["tree"]["sha"])?).await?;
        require(
            tree.regular_blob_oid(PROPOSAL)?.is_none() && tree.regular_blob_oid(AUDIT)?.is_none(),
            ADMISSION,
        )?;
        let mut changes = vec![
            addition(PROPOSAL, &proposal_bytes),
            addition(AUDIT, &audit_bytes),
        ];
        if tree.regular_blob_oid(FILEMAP)?.is_some() {
            let original = file(reader, repo, FILEMAP, &head).await?;
            if let Some(updated) = review_filemap(&original)? {
                changes.push(addition(FILEMAP, updated.as_bytes()));
            }
        }
        wrote_from_current_base = &head == base;
        session
            .commit_review_files(
                repo,
                &branch,
                &head,
                changes,
                "Record the independent source review",
            )
            .await?
    } else {
        head
    };
    let pulls = provider_json(request(Method::GET, "pulls").query(&[
        ("state", "all"),
        ("base", repo.default_branch.as_str()),
        ("head", &format!("{}:{branch}", repo.owner.login)),
    ]))
    .await?;
    let rows = pulls.as_array().ok_or(ADMISSION)?;
    let pull = match rows.as_slice() {
        [] if wakeup_head.is_some() => return Ok(ReviewDelivery::AwaitingPull),
        [] => {
            let body = format!(
                "Lean4Human received an independent review of the frozen proposition at commit `{}`.\n\nThe proposal and audit bind the source to target digest `{}`. This PR registers those records for Mathesis maintenance validation.",
                review.source_revision, review.target_digest
            );
            create(request(Method::POST, "pulls").json(&json!({
                "base": repo.default_branch,
                "head": branch,
                "draft": true,
                "title": "feat(source): admit the reviewed frozen proposition",
                "body": body,
            })))
            .await?
        }
        [listed] => {
            let number = positive(&listed["number"])?;
            let detail = provider_json(request(Method::GET, &format!("pulls/{number}"))).await?;
            require(detail["number"] == number, ADMISSION)?;
            detail
        }
        _ => return Err(ADMISSION.into()),
    };
    let number = positive(&pull["number"])?;
    let path = format!("pulls/{number}");
    let source = verify_site_pull(reader, repo, &pull, review).await?;
    if wakeup_head.is_some() && pull["state"] == "closed" {
        return Ok(ReviewDelivery::Settled);
    }
    require(
        pull["state"] == "open" && pull["base"]["sha"] == *base,
        ADMISSION,
    )?;
    let head = commit_sha(&pull["head"]["sha"])?;
    if head != branch_head {
        return Ok(
            match source_review_head(wakeup_head == Some(branch_head.as_str()), false) {
                SourceReviewHead::AwaitingPull => ReviewDelivery::AwaitingPull,
                _ => ReviewDelivery::Settled,
            },
        );
    }
    let ready = ready_registry(workspace, review, number, &proposal_bytes, &audit_bytes);
    // The acknowledged commit was written against this exact base and is still the PR head.
    let needs_binding = if wrote_from_current_base {
        true
    } else {
        let batch = FileBatch::new(REVIEW_HEAD_FILES);
        let pull_file = |path| file_with_batch(reader, repo, path, head, Some(&batch));
        let range = format!("compare/{base}...{head}?per_page=1");
        let (stored_proposal, stored_audit, stored_target, manifest, comparison) = tokio::try_join!(
            pull_file(PROPOSAL),
            pull_file(AUDIT),
            pull_file(TARGET_LEAN),
            pull_file(REGISTRY),
            repository_json(reader, repo, &range)
        )?;
        require(
            stored_proposal == proposal_bytes
                && stored_audit == audit_bytes
                && sha256(&stored_target) == review.target_digest,
            ADMISSION,
        )?;
        let files = comparison["files"].as_array().ok_or(ADMISSION)?;
        require(
            pull["changed_files"] == files.len()
                && files.iter().all(|f| {
                    matches!(
                        f["filename"].as_str(),
                        Some(PROPOSAL | AUDIT | FILEMAP | REGISTRY)
                    ) && matches!(f["status"].as_str(), Some("added" | "modified"))
                }),
            ADMISSION,
        )?;
        let changed = |path: &str| files.iter().any(|f| f["filename"] == path);
        require(changed(PROPOSAL) && changed(AUDIT), ADMISSION)?;
        let read_base_map = async {
            let request = reader
                .target_read(repo, &format!("contents/{FILEMAP}"))
                .query(&[("ref", base)]);
            let response = send(request, READ).await?;
            if response.status() == StatusCode::NOT_FOUND {
                return Err(Failure::response(READ, &response));
            }
            file_bytes(&decode(response, StatusCode::OK, READ).await?, FILEMAP)
        };
        let expected = match read_pinned(reader, repo, base, FILEMAP, true, read_base_map).await {
            Ok(original) => review_filemap(&original)?,
            Err(error) if error.http_status() == Some(StatusCode::NOT_FOUND) => None,
            Err(error) => return Err(error),
        };
        let map_change = files.iter().find(|change| change["filename"] == FILEMAP);
        match (expected, map_change) {
            (None, None) => (),
            (Some(updated), Some(change)) => {
                require(change["sha"] == git_blob_oid(updated.as_bytes()), ADMISSION)?
            }
            _ => return Err(ADMISSION.into()),
        }
        let current: Value = serde_json::from_slice(&manifest).map_err(|_| ADMISSION)?;
        if current == workspace.registry {
            true
        } else {
            require(current == ready && changed(REGISTRY), ADMISSION)?;
            false
        }
    };
    let bound_head;
    let updated;
    let (pull, head) = if needs_binding {
        if wakeup_head.is_some() {
            return Ok(ReviewDelivery::Settled);
        }
        bound_head = session
            .commit_review_files(
                repo,
                &branch,
                head,
                vec![addition(REGISTRY, &bytes(&ready)?)],
                "Bind the source review to its admission PR",
            )
            .await?;
        // The Git ref can advance before GitHub updates the pull request that
        // supplies the head for the ready_for_review event.
        updated = provider_json(request(Method::GET, &path)).await?;
        if commit_sha(&updated["head"]["sha"])? != bound_head {
            return Ok(ReviewDelivery::Settled);
        }
        check_site_pull(&source, repo, &updated, review)?;
        require(
            updated["state"] == "open" && updated["base"]["sha"] == *base,
            ADMISSION,
        )?;
        (&updated, bound_head.as_str())
    } else {
        (&pull, head)
    };
    let checker = workspace.registry["harness_revision"]
        .as_str()
        .and_then(paper_policy)
        .ok_or(ADMISSION)?;
    require(
        sha256(&file(reader, repo, PROOF_WORKFLOW, base).await?) == checker.proof_digest,
        ADMISSION,
    )?;
    if pull["draft"].as_bool().ok_or(ADMISSION)? {
        let node = pull["node_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or(ADMISSION)?;
        // The files were read at an immutable head. Recheck the mutable ref before
        // the GraphQL operation, which accepts a PR node ID and returns its head.
        if wakeup_head.is_some()
            && !matches!(
                source_review_head(read_head().await?.as_deref() == wakeup_head, true),
                SourceReviewHead::Current
            )
        {
            return Ok(ReviewDelivery::Settled);
        }
        session.ready_source_review(&token, node, head).await?;
        return Ok(ReviewDelivery::AwaitingMaintenance {
            number,
            base: base.clone(),
            head: head.to_owned(),
        });
    }
    if wakeup_head.is_some() || !maintenance_checked(reader, repo, head, &branch).await? {
        return Ok(ReviewDelivery::AwaitingMaintenance {
            number,
            base: base.clone(),
            head: head.to_owned(),
        });
    }
    authorize_merge.await?;
    session.protect_review_merge(repo, base).await?;
    let request = request(Method::PUT, &format!("{path}/merge"))
        .json(&json!({"sha":head,"merge_method":"merge"}));
    let response = send(request, FailureCode::TargetInitializationUnconfirmed).await?;
    let diagnostic = ResponseDiagnostics::new(ADMISSION, &response);
    let merged: Value = match decode(response, StatusCode::OK, ADMISSION).await {
        Err(error) if error.http_status() == Some(StatusCode::METHOD_NOT_ALLOWED) => {
            // Another caller may have merged the same PR while the checked write was in flight.
            // A readback can confirm that outcome without submitting another merge.
            let confirmation = async {
                let landed =
                    provider_json(session.review_request(repo, &token, Method::GET, &path)).await?;
                require(
                    crate::repository_policy::source_review_merge_readback(
                        landed["number"] == number
                            && landed["id"]
                                .as_u64()
                                .is_some_and(|id| id > 0 && pull["id"] == id),
                        landed["head"]["sha"] == head,
                        landed["state"] == "closed" && landed["merged"] == true,
                        landed["merge_commit_sha"].as_str().is_some_and(valid_sha),
                    ),
                    ADMISSION,
                )?;
                check_site_pull(&source, repo, &landed, review)
            };
            confirmation.await.map_err(|_| error)?;
            return Ok(ReviewDelivery::Settled);
        }
        result => result?,
    };
    if merged["merged"] != true || !merged["sha"].as_str().is_some_and(valid_sha) {
        diagnostic.log(StatusCode::OK, None, "merge_unconfirmed", None);
        return Err(ADMISSION.into());
    }
    Ok(ReviewDelivery::Settled)
}

// verus-boundary 44a70897d2bd64f9519ea8275e3e08d0225eee89b76ce7d4464e8259a2ad6e9c Renders the same admission registry for delivery and comparison with a failed PR.
fn ready_registry(
    workspace: &Workspace,
    review: &SourceReview,
    number: u64,
    proposal: &[u8],
    audit: &[u8],
) -> Value {
    let mut ready = workspace.registry.clone();
    let target = &mut ready["targets"][TARGET_ID];
    target["state"] = json!("ready");
    target["review"] = review.proposal["review_scope"].clone();
    target["review"]["evidence"] = json!({
        "owner_pull_request": number,
        "proposal_sha256": sha256(proposal),
        "audit_sha256": sha256(audit),
    });
    ready
}

// verus-boundary 818444f7411dc545876c09dbc7ab04b2107e8bc0fc675db1e9d664490c29e77a Reads the pinned PR and files and binds the recorded maintenance failure to that candidate.
pub(super) async fn failed_review(
    reader: &ReadSession<'_>,
    repo: &Repository,
    workspace: &Workspace,
    review: &SourceReview,
) -> Result<FailedReviewEvidence, Failure> {
    let branch = source_review_branch(review)?;
    let pulls = provider_json(reader.target_read(repo, "pulls").query(&[
        ("state", "all"),
        ("base", repo.default_branch.as_str()),
        ("head", &format!("{}:{branch}", repo.owner.login)),
    ]))
    .await?;
    let [candidate] = pulls.as_array().ok_or(ADMISSION)?.as_slice() else {
        return Err(ADMISSION.into());
    };
    let number = positive(&candidate["number"])?;
    let pull = repository_json(reader, repo, &format!("pulls/{number}")).await?;
    verify_site_pull(reader, repo, &pull, review).await?;
    let head = commit_sha(&pull["head"]["sha"])?;
    let base = &workspace.head;
    let pull_id = positive(&pull["id"])?;
    require(
        candidate["id"] == pull_id
            && pull["number"] == number
            && pull["merged"] == false
            && pull["draft"] == false
            && matches!(pull["state"].as_str(), Some("open" | "closed"))
            && pull["base"]["sha"] == *base,
        ADMISSION,
    )?;
    let policy = workspace.registry["harness_revision"]
        .as_str()
        .and_then(paper_policy)
        .ok_or(ADMISSION)?;
    let batch = FileBatch::new(REVIEW_HEAD_FILES);
    let pull_file = |path| file_with_batch(reader, repo, path, head, Some(&batch));
    let (workflow, target, proposal, audit, registry) = tokio::try_join!(
        file(reader, repo, PROOF_WORKFLOW, base),
        pull_file(TARGET_LEAN),
        pull_file(PROPOSAL),
        pull_file(AUDIT),
        pull_file(REGISTRY),
    )?;
    require(
        sha256(&workflow) == policy.proof_digest
            && workspace.registry["targets"][TARGET_ID]["source"]["revision"]
                == review.source_revision
            && workspace.registry["targets"][TARGET_ID]["target_digest"] == review.target_digest
            && sha256(&target) == review.target_digest
            && proposal == bytes(&review.proposal)?
            && audit == bytes(&review.audit)?
            && serde_json::from_slice::<Value>(&registry).map_err(|_| ADMISSION)?
                == ready_registry(workspace, review, number, &proposal, &audit),
        ADMISSION,
    )?;
    let mut evidence = FailedReviewEvidence {
        repository: repo.full_name.clone(),
        repository_id: repo.id,
        pull_request: number,
        pull_id,
        base: base.clone(),
        head: head.to_owned(),
        run_id: 0,
        run_attempt: 0,
        workflow_id: 0,
        job_id: 0,
        harness_revision: policy.checker.into(),
        workflow_digest: policy.proof_digest.into(),
        log_digest: None,
    };
    let (run_id, attempt, workflow_id, job_id) =
        failed_maintenance(reader, repo, &branch, &evidence)
            .await?
            .ok_or(ADMISSION)?;
    evidence.run_id = run_id;
    evidence.run_attempt = attempt;
    evidence.workflow_id = workflow_id;
    evidence.job_id = job_id;
    Ok(evidence)
}

// verus-boundary 04f5af50a72a679fd3040a6d9ab3f65692979b83f11c6c2ecbe18e93a95ca1ea Reads the newest relevant attempt and its CI status or reuses its reserved job identity.
async fn failed_maintenance(
    reader: &ReadSession<'_>,
    repo: &Repository,
    branch: &str,
    evidence: &FailedReviewEvidence,
) -> Result<Option<(u64, u64, u64, u64)>, Failure> {
    let head = &evidence.head;
    for page in 1..=10 {
        let response = send(
            reader
                .target_read(repo, "actions/workflows/paper-proof.yml/runs")
                .query(&[
                    ("head_sha", head.as_str()),
                    ("branch", branch),
                    ("event", "pull_request_target"),
                    ("per_page", "100"),
                    ("page", &page.to_string()),
                ]),
            READ,
        )
        .await?;
        let next = response
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|link| link.to_str().ok())
            .is_some_and(|link| link.contains("rel=\"next\""));
        let runs: Value = decode(response, StatusCode::OK, READ).await?;
        for run in runs["workflow_runs"].as_array().ok_or(READ)? {
            require(maintenance_run_matches(run, repo, head, branch), ADMISSION)?;
            match run["status"].as_str() {
                Some("completed") => {}
                Some("queued" | "requested" | "waiting" | "pending" | "in_progress") => {
                    return Ok(None);
                }
                _ => return Err(READ.into()),
            }
            let id = positive(&run["id"])?;
            let attempt = positive(&run["run_attempt"])?;
            let workflow = positive(&run["workflow_id"])?;
            let matches_pull = |run: &Value| {
                let Some([pr]) = run["pull_requests"].as_array().map(Vec::as_slice) else {
                    return false;
                };
                pr["id"] == evidence.pull_id
                    && pr["number"] == evidence.pull_request
                    && pr["head"]["repo"]["id"] == repo.id
                    && pr["base"]["repo"]["id"] == repo.id
                    && pr["head"]["sha"] == *head
                    && pr["head"]["ref"] == branch
                    && pr["base"]["sha"] == evidence.base
                    && pr["base"]["ref"] == repo.default_branch
            };
            // A first attempt has a single run snapshot. Resolve a rerun or a
            // sparse list entry through the exact attempt endpoint.
            let detail;
            let recorded = if attempt == 1 && matches_pull(run) && run["conclusion"].is_string() {
                run
            } else {
                detail = repository_json(
                    reader,
                    repo,
                    &format!("actions/runs/{id}/attempts/{attempt}"),
                )
                .await?;
                &detail
            };
            let exact_pull = matches_pull(recorded);
            let exact_run = maintenance_run_matches(recorded, repo, head, branch)
                && recorded["id"] == id
                && recorded["run_attempt"] == attempt
                && recorded["workflow_id"] == workflow
                && recorded["status"] == "completed";
            require(exact_run && exact_pull, ADMISSION)?;
            let failed = crate::repository_policy::failed_review_run(
                exact_run,
                exact_pull,
                recorded["conclusion"] == "failure",
            );
            // The saved job identity belongs to this exact completed attempt.
            // A new attempt must establish its own status before correction.
            if failed
                && evidence.repository_id == repo.id
                && evidence.repository == repo.full_name
                && evidence.run_id == id
                && evidence.run_attempt == attempt
                && evidence.workflow_id == workflow
                && evidence.job_id != 0
            {
                return Ok(Some((id, attempt, workflow, evidence.job_id)));
            }
            let jobs = maintenance_jobs(reader, repo, id, attempt).await?;
            let mut named = jobs["jobs"]
                .as_array()
                .ok_or(ADMISSION)?
                .iter()
                .filter(|job| job["name"] == MAINTENANCE_JOB);
            let noop = named.next().is_some_and(|job| {
                crate::repository_policy::maintenance_noop(
                    named.next().is_none()
                        && job["run_id"] == id
                        && job["head_sha"] == *head
                        && job["status"] == "completed",
                    job["conclusion"] == "skipped",
                    job["steps"].as_array().is_some_and(Vec::is_empty),
                )
            });
            if noop {
                continue;
            }
            if !failed {
                return Ok(None);
            }
            let job = failed_maintenance_job(&jobs, id, head)?;
            return Ok(Some((id, attempt, workflow, job)));
        }
        if !next {
            return Err(ADMISSION.into());
        }
    }
    Err(READ.into())
}

// verus-boundary bc916f31a26e1f03b82ed23fc26d463cc335c570b627662496bdd65f56b4c664 Rechecks the PR and the reserved job identity before writing a revision.
pub(super) async fn failed_review_current(
    reader: &ReadSession<'_>,
    repo: &Repository,
    review: &SourceReview,
    evidence: &FailedReviewEvidence,
) -> Result<FailedReviewPull, Failure> {
    let branch = source_review_branch(review)?;
    let found = failed_maintenance(reader, repo, &branch, evidence).await;
    let state = failed_pull_state(reader, repo, review, evidence).await?;
    if !matches!(state, FailedReviewPull::Eligible) {
        return Ok(state);
    }
    let expected = (
        evidence.run_id,
        evidence.run_attempt,
        evidence.workflow_id,
        evidence.job_id,
    );
    Ok(if found? == Some(expected) {
        state
    } else {
        FailedReviewPull::Changed
    })
}

// verus-boundary 4adabad26236f3cbf2ac2d96b9b09e918a558da5562c8bc9d99ba737b0a6bccd Reads the exact maintenance job and its final CI conclusion.
fn failed_maintenance_job(jobs: &Value, run: u64, head: &str) -> Result<u64, Failure> {
    let mut named = jobs["jobs"]
        .as_array()
        .ok_or(ADMISSION)?
        .iter()
        .filter(|job| job["name"] == MAINTENANCE_JOB);
    let job = named.next().ok_or(ADMISSION)?;
    let exact_job = named.next().is_none()
        && job["run_id"] == run
        && job["head_sha"] == head
        && job["status"] == "completed";
    require(
        crate::repository_policy::failed_review_job(exact_job, job["conclusion"] == "failure"),
        ADMISSION,
    )?;
    positive(&job["id"])
}

// verus-boundary e50a3d2661c6182050dece64a8cf131cd00e51c5c319abc27edb35213942d10e Reads the original pull by number and feeds its exact repository and PR identity and state into failed_review_pull.
pub(in crate::provisioning) async fn failed_pull_state(
    reader: &ReadSession<'_>,
    repo: &Repository,
    review: &SourceReview,
    evidence: &FailedReviewEvidence,
) -> Result<FailedReviewPull, Failure> {
    let pull = repository_json(reader, repo, &format!("pulls/{}", evidence.pull_request)).await?;
    // A concurrent merge by another actor still needs to release the reservation.
    // The binding to the source author was checked before reserving this operation.
    let same = repo.id == evidence.repository_id
        && repo.full_name == evidence.repository
        && pull["id"] == evidence.pull_id
        && pull["number"] == evidence.pull_request
        && pull["head"]["repo"]["id"] == repo.id
        && pull["base"]["repo"]["id"] == repo.id
        && pull["head"]["ref"] == source_review_branch(review)?
        && pull["base"]["ref"] == repo.default_branch;
    Ok(crate::repository_policy::failed_review_pull(
        same,
        pull["merged"].as_bool(),
        pull["head"]["sha"]
            .as_str()
            .filter(|sha| valid_sha(sha))
            .map(|sha| sha == evidence.head),
        pull["state"] == "open",
        pull["state"] == "closed",
        pull["base"]["sha"]
            .as_str()
            .filter(|sha| valid_sha(sha))
            .map(|sha| sha == evidence.base),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn original_failed_reviews_use_the_exact_ci_attempt_status() {
        use crate::provisioning::{file_reads::ReadScope, github::GitHub};
        use axum::{extract::Request, response::IntoResponse, Json, Router};
        use std::sync::Arc;
        use tokio::sync::Mutex;

        let samples: Vec<Value> = serde_json::from_str(include_str!(
            "../../tests/fixtures/failed-source-reviews.json"
        ))
        .unwrap();
        assert_eq!(samples.len(), 2);
        for (sample, expected_run) in samples.into_iter().zip([48268028143_u64, 48270510843]) {
            let state = &sample["state"];
            let id = sample["run"]["repository"]["id"].as_u64().unwrap();
            let repository: Repository = serde_json::from_value(json!({
                "id":id, "owner":{"id":42,"login":"lean4human"}, "private":false,
                "full_name":sample["identity"]["repository"], "default_branch":"main",
            }))
            .unwrap();
            let workspace = Workspace {
                head: sample["identity"]["base"].as_str().unwrap().into(),
                publication_commit: state["source"].as_str().unwrap().into(),
                registry: sample["registryBase"].clone(),
            };
            let proposal: Value =
                serde_json::from_str(sample["proposal"].as_str().unwrap()).unwrap();
            let audit: Value = serde_json::from_str(sample["audit"].as_str().unwrap()).unwrap();
            let review = SourceReview {
                reviewer_subject: "original-reviewer".into(),
                replacement_attestation: None,
                submission_digest: String::new(),
                reviewer: proposal["review_scope"]["reviewer"]
                    .as_str()
                    .unwrap()
                    .into(),
                source_revision: workspace.publication_commit.clone(),
                target_digest: state["target"].as_str().unwrap().into(),
                proposal,
                audit,
            };
            let fixture = Arc::new(Mutex::new(sample.clone()));
            let routes = Router::new().fallback(|axum::extract::State(fixture): axum::extract::State<Arc<Mutex<Value>>>, request: Request| async move {
                assert_eq!(request.headers()["authorization"], "Bearer fixture");
                let mut data = fixture.lock().await;
                let path = request.uri().path();
                let prefix = format!("/repos/{}/", data["identity"]["repository"].as_str().unwrap());
                if path == "/graphql" {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                let by_id = format!("/repositories/{}/", data["run"]["repository"]["id"]);
                let resource = path.strip_prefix(&prefix).or_else(|| path.strip_prefix(&by_id)).unwrap();
                if let Some(file) = resource.strip_prefix("contents/") {
                    let reference = url::form_urlencoded::parse(request.uri().query().unwrap().as_bytes())
                        .find(|(name, _)| name == "ref").unwrap().1;
                    let bytes = match file {
                        PROOF_WORKFLOW => {
                            assert_eq!(reference.as_ref(), data["identity"]["base"].as_str().unwrap());
                            include_bytes!("../../tests/fixtures/mathesis/failed-review-paper-proof.yml").to_vec()
                        },
                        _ => {
                            assert_eq!(reference.as_ref(), data["identity"]["head"].as_str().unwrap());
                            match file {
                                PROPOSAL => data["proposal"].as_str().unwrap().as_bytes().to_vec(),
                                AUDIT => data["audit"].as_str().unwrap().as_bytes().to_vec(),
                                REGISTRY => serde_json::to_vec(&data["registryHead"]).unwrap(),
                                TARGET_LEAN => {
                                    let proposal: Value = serde_json::from_str(data["proposal"].as_str().unwrap()).unwrap();
                                    proposal["target"]["lean"].as_str().unwrap().as_bytes().to_vec()
                                }
                                _ => panic!("unexpected pinned file {file}"),
                            }
                        }
                    };
                    return Json(json!({"path":file,"type":"file","encoding":"base64","size":bytes.len(),"content":STANDARD.encode(bytes)})).into_response();
                }
                if let Some(requests) = data["recheckRequests"].as_array_mut() {
                    requests.push(json!(resource));
                }
                let newer_id = 9001;
                let mut newer = data["run"].clone();
                newer["id"] = json!(newer_id);
                let newer_kind = data["newer"].as_str().unwrap_or_default();
                newer["status"] = json!(if newer_kind == "running" { "in_progress" } else { "completed" });
                newer["conclusion"] = json!(if newer_kind == "cancelled" { "cancelled" } else { "success" });
                if !newer_kind.is_empty() && resource == "actions/workflows/paper-proof.yml/runs" {
                    let params: std::collections::BTreeMap<_, _> = url::form_urlencoded::parse(
                        request.uri().query().unwrap().as_bytes()
                    ).collect();
                    assert_eq!(params["head_sha"], data["identity"]["head"].as_str().unwrap());
                    assert_eq!(params["per_page"], "100");
                    return match params["page"].as_ref() {
                        "1" if newer_kind == "missing" => Json(json!({"workflow_runs":[]})).into_response(),
                        "1" if newer_kind == "only_skipped" => Json(json!({"workflow_runs":[newer]})).into_response(),
                        "1" => ([("link", "<https://api.github.com/unused?page=2>; rel=\"next\"")],
                            Json(json!({"workflow_runs":[newer]}))).into_response(),
                        "2" => Json(json!({"workflow_runs":[data["run"]]})).into_response(),
                        page => panic!("unexpected workflow page {page}"),
                    };
                }
                let attempt = positive(&newer["run_attempt"]).unwrap();
                if resource == format!("actions/runs/{newer_id}/attempts/{attempt}") {
                    assert_ne!(newer_kind, "running");
                    return Json(newer).into_response();
                }
                if resource == format!("actions/runs/{newer_id}/attempts/{attempt}/jobs") {
                    let skipped = matches!(newer_kind, "skip" | "only_skipped");
                    return Json(json!({"jobs":[{
                        "id":9002, "run_id":newer_id, "head_sha":newer["head_sha"],
                        "name":MAINTENANCE_JOB, "status":"completed",
                        "conclusion":if skipped {"skipped"} else {"success"},
                        "steps":if skipped {vec![]} else {vec![json!({"name":EXTRACT_TARGET,"conclusion":"success"})]},
                    }]})).into_response();
                }
                let run = data["run"]["id"].as_u64().unwrap();
                let listed = data.get("listedRun").unwrap_or(&data["run"]);
                let attempt_path = format!("actions/runs/{run}/attempts/{}", data["run"]["run_attempt"]);
                let record = match resource {
                    "pulls" => json!([data["pull"]]),
                    "pulls/1" => data["pull"].clone(),
                    "actions/workflows/paper-proof.yml/runs" => json!({"workflow_runs":[listed]}),
                    _ if resource == format!("commits/{}", data["state"]["source"].as_str().unwrap()) => json!({
                        "sha":data["state"]["source"],"author":data["pull"]["user"],
                        "commit":{"verification":{"verified":true}},
                    }),
                    _ if resource == attempt_path => data["run"].clone(),
                    _ if resource == format!("{attempt_path}/jobs") => json!({"jobs":[data["job"]]}),
                    _ => panic!("unexpected resource {resource}"),
                };
                Json(record).into_response()
            }).with_state(fixture.clone());
            let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let origin = format!("http://{}/", socket.local_addr().unwrap())
                .parse()
                .unwrap();
            let worker = tokio::spawn(async move { axum::serve(socket, routes).await.unwrap() });
            let mut github = GitHub::new(&crate::provisioning::tests::settings())
                .unwrap()
                .unwrap();
            github.origin = origin;
            let reader = ReadSession::new(&github, "fixture".into(), ReadScope::Evidence(id));
            assert_eq!(state["revision"], 2);
            assert_eq!(state["stage"], "failed");
            assert_eq!(state["step"]["step"], "awaiting_target");
            assert_eq!(state["step"]["errorCode"], "target_admission_conflict");
            assert_eq!(state["reviewState"], "submitted");
            fixture.lock().await["newer"] = json!("skip");
            fixture.lock().await["recheckRequests"] = json!([]);
            let proof = failed_review(&reader, &repository, &workspace, &review)
                .await
                .unwrap();
            let first_requests = fixture.lock().await["recheckRequests"].clone();
            let attempts: Vec<_> = first_requests
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .filter(|path| path.contains("/attempts/"))
                .collect();
            assert_eq!(
                attempts,
                [
                    "actions/runs/9001/attempts/1/jobs",
                    &format!("actions/runs/{expected_run}/attempts/1/jobs"),
                ]
            );
            assert_eq!(proof.run_id, expected_run);
            assert_eq!(proof.base, sample["identity"]["base"]);
            assert_eq!(proof.head, sample["identity"]["head"]);
            assert!(matches!(
                failed_pull_state(&reader, &repository, &review, &proof)
                    .await
                    .unwrap(),
                FailedReviewPull::Eligible
            ));

            assert_eq!(proof.job_id, sample["job"]["id"].as_u64().unwrap());
            for protected in ["success", "running", "cancelled", "only_skipped", "missing"] {
                fixture.lock().await["newer"] = json!(protected);
                assert!(
                    failed_review(&reader, &repository, &workspace, &review)
                        .await
                        .is_err(),
                    "{protected}"
                );
            }
            *fixture.lock().await = sample.clone();
            fixture.lock().await["recheckRequests"] = json!([]);
            assert!(matches!(
                failed_review_current(&reader, &repository, &review, &proof)
                    .await
                    .unwrap(),
                FailedReviewPull::Eligible
            ));
            let listing = "actions/workflows/paper-proof.yml/runs";
            assert_eq!(
                fixture.lock().await["recheckRequests"],
                json!([listing, "pulls/1"])
            );
            let status_evidence = mongodb::bson::serialize_to_document(&proof).unwrap();
            assert!(!status_evidence.contains_key("logDigest"));
            let mut original_evidence = status_evidence;
            original_evidence.insert("logDigest", "a".repeat(64));
            let loaded: FailedReviewEvidence =
                mongodb::bson::deserialize_from_document(original_evidence.clone()).unwrap();
            assert_eq!(
                mongodb::bson::serialize_to_document(&loaded).unwrap(),
                original_evidence
            );

            // A sparse list still resolves through the original attempt. A rerun must
            // establish its own evidence even when the PR and head match.
            for (attempt, listed_pulls) in [
                (1, Value::Null),
                (2, sample["run"]["pull_requests"].clone()),
            ] {
                {
                    let mut data = fixture.lock().await;
                    data["run"]["run_attempt"] = json!(attempt);
                    data["listedRun"] = data["run"].clone();
                    data["listedRun"]["pull_requests"] = listed_pulls;
                    data["recheckRequests"] = json!([]);
                }
                let state = failed_review_current(&reader, &repository, &review, &proof)
                    .await
                    .unwrap();
                assert!(matches!(
                    (attempt, state),
                    (1, FailedReviewPull::Eligible) | (2, FailedReviewPull::Changed)
                ));
                let path = format!("actions/runs/{expected_run}/attempts/{attempt}");
                let expected = if attempt == 1 {
                    json!([listing, path, "pulls/1"])
                } else {
                    json!([listing, path, format!("{path}/jobs"), "pulls/1"])
                };
                assert_eq!(fixture.lock().await["recheckRequests"], expected);
            }
            *fixture.lock().await = sample.clone();
            fixture.lock().await["run"]["pull_requests"][0]["base"]["sha"] = json!("f".repeat(40));
            assert!(failed_review_current(&reader, &repository, &review, &proof)
                .await
                .is_err());
            *fixture.lock().await = sample.clone();
            fixture.lock().await["pull"]["head"]["sha"] = json!("f".repeat(40));
            assert!(matches!(
                failed_review_current(&reader, &repository, &review, &proof)
                    .await
                    .unwrap(),
                FailedReviewPull::Changed
            ));
            *fixture.lock().await = sample.clone();

            fixture.lock().await["pull"]["state"] = json!("closed");
            assert!(matches!(
                failed_pull_state(&reader, &repository, &review, &proof)
                    .await
                    .unwrap(),
                FailedReviewPull::Eligible
            ));
            fixture.lock().await["pull"]["merged"] = json!(true);
            assert!(matches!(
                failed_pull_state(&reader, &repository, &review, &proof)
                    .await
                    .unwrap(),
                FailedReviewPull::Changed
            ));
            fixture.lock().await["pull"]["merged"] = Value::Null;
            assert!(matches!(
                failed_pull_state(&reader, &repository, &review, &proof)
                    .await
                    .unwrap(),
                FailedReviewPull::Unknown
            ));

            *fixture.lock().await = sample.clone();
            fixture.lock().await["pull"]["head"]["sha"] = json!("f".repeat(40));
            assert!(matches!(
                failed_pull_state(&reader, &repository, &review, &proof)
                    .await
                    .unwrap(),
                FailedReviewPull::Changed
            ));

            *fixture.lock().await = sample;
            fixture.lock().await["job"]["steps"] = json!([
                {"name":"Prepare the pinned offline environment","conclusion":"failure"}
            ]);
            let evidence = failed_review(&reader, &repository, &workspace, &review)
                .await
                .unwrap();
            assert_eq!(evidence.run_id, expected_run);
            fixture.lock().await["job"]["conclusion"] = json!("success");
            assert!(failed_review(&reader, &repository, &workspace, &review)
                .await
                .is_err());
            worker.abort();
            assert!(worker.await.unwrap_err().is_cancelled());
        }
    }

    #[test]
    fn exact_review_reservations_avoid_rewriting_the_registry() {
        let mut map: Value = serde_json::from_str(
            &review_filemap(br#"{"schema_version":2,"status":"active","files":[]}"#)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        for mut row in std::mem::take(map["files"].as_array_mut().unwrap()) {
            let fields = row.as_object_mut().unwrap();
            let path = fields.remove("path").unwrap();
            fields.insert("selector".to_owned(), json!({"path":path}));
            map["reserved_files"].as_array_mut().unwrap().push(row);
        }
        assert!(review_filemap(&serde_json::to_vec(&map).unwrap())
            .unwrap()
            .is_none());
        let mut ambiguous = map.clone();
        let duplicate = ambiguous["reserved_files"][2].clone();
        ambiguous["reserved_files"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        assert!(review_filemap(&serde_json::to_vec(&ambiguous).unwrap()).is_err());
        map["reserved_files"][2]["edges"] = json!([]);
        assert!(review_filemap(&serde_json::to_vec(&map).unwrap()).is_err());
    }

    #[test]
    fn admission_registers_proof_paths_once_and_preserves_existing_rows() {
        let map = br#"{"schema_version":2,"status":"active","files":[],"custom":1.00}"#;
        let first = review_filemap(map).unwrap().unwrap();
        assert!(first.contains(r#""custom":1.00"#));
        let mut parsed: Value = serde_json::from_str(&first).unwrap();
        let rows = parsed["reserved_files"].as_array_mut().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0]["selector"],
            json!({"path":"lean/proofs/proposition/Solution.lean"})
        );
        assert_eq!(
            rows[1]["selector"],
            json!({"directory":"lean/proofs/proposition/Modules","suffix":".lean"})
        );
        for row in rows.iter() {
            assert_eq!(row["verification"], json!({"role":"data","roots":[]}));
            assert_eq!(
                row["edges"][0]["to"],
                "file:.github/workflows/paper-proof.yml"
            );
        }
        assert!(review_filemap(first.as_bytes()).unwrap().is_none());

        let solution = rows.remove(0);
        let other = json!({"selector":{"path":"other-file"},"owner":"other"});
        rows.push(other.clone());
        let restored = review_filemap(&serde_json::to_vec(&parsed).unwrap())
            .unwrap()
            .unwrap();
        let restored: Value = serde_json::from_str(&restored).unwrap();
        assert_eq!(restored["reserved_files"][1], other);
        assert_eq!(restored["reserved_files"][2], solution);

        parsed["reserved_files"][0]["owner"] = json!("different-owner");
        assert!(review_filemap(&serde_json::to_vec(&parsed).unwrap()).is_err());
    }
}
