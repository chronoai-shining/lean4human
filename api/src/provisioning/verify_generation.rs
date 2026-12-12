use super::*;
use crate::repository_policy::{generated_commit, generation_job, problem_input_author};

const GENERATE: &str = "Generate Lean4Human manuscript";
const REGISTER: &str = "Register Lean4Human manuscript";

// verus-boundary bc1bd9a44aab6c3859c843e379d139e165b736339158d7470781bc59971a4643 Translates GitHub Actions attempt and job JSON for matches_run and generation_job.
fn generation_run(
    run: &PublisherRun<'_>,
    repository: u64,
    details: &Value,
    jobs: &Value,
) -> Result<(), Failure> {
    let [job] = jobs["jobs"].as_array().ok_or(ADMISSION)?.as_slice() else {
        return Err(ADMISSION.into());
    };
    let matched = crate::publication_policy::matches_run(
        crate::publication_policy::Run {
            id: run.id,
            attempt: i128::from(run.attempt),
            workflow: run.workflow,
            repository,
        },
        run_evidence(
            details,
            details["head_sha"] == run.head,
            details["head_branch"] == "main",
            PROBLEM_INPUT_WORKFLOW,
            details["event"] == "push" && run.event == "push",
        ),
    );
    require(
        generation_job(
            matched,
            jobs["total_count"] == 1,
            job["run_id"] == run.id && job["run_attempt"] == run.attempt,
            job["head_sha"] == run.head,
            job["status"] == "completed",
            successful_job(
                jobs,
                "Generate and register manuscript",
                &[("Generate manuscript and registry", "success")],
            ),
        ),
        ADMISSION,
    )
}

// verus-boundary 74ce0091e95c2d97340aaef2f30f29146234b2b44ae09e2b2ac838f1e077ede5 Decodes the topic organization and GitHub author JSON for problem_input_author.
pub(in crate::provisioning::target) fn portal_author(repo: &Repository, actor: &Value) -> bool {
    let owner = &repo.owner.login;
    let staging = owner.eq_ignore_ascii_case("lean4human-staging");
    let login = if staging {
        "lean4human-staging[bot]"
    } else if owner.eq_ignore_ascii_case("lean4human") {
        "lean4human[bot]"
    } else {
        return false;
    };
    problem_input_author(
        actor["id"].as_u64().unwrap_or_default(),
        actor["type"] == "Bot",
        actor["login"] == login,
        staging,
    )
}

// verus-boundary b4b65a2122c2fbc984ba85dc291813259fc0678868603eec35f1c3e07f9a9d8e Checks the repository-specific portal or Actions author and decodes the signed parent for generated_commit.
fn signed_parent<'a>(
    repo: &Repository,
    commit: &'a Value,
    sha: &str,
    message: &str,
    changes: bool,
) -> Result<&'a str, Failure> {
    let actor = &commit["author"];
    let author = if message == "Publish Lean4Human problem.json" {
        portal_author(repo, actor)
    } else {
        actions_bot(actor)
    };
    let parents = commit["parents"].as_array().ok_or(ADMISSION)?;
    require(
        generated_commit(
            commit["commit"]["verification"]["verified"] == true,
            author,
            commit["commit"]["message"] == message,
            valid_sha(sha) && commit["sha"] == sha,
            parents.len() == 1,
            changes,
        ),
        ADMISSION,
    )?;
    commit_sha(&parents[0]["sha"])
}

// verus-boundary 0eabbc4bafa45c3c6580db85140dd9f93363238e83f5af27315db6dc1e45277d Matches a single GitHub files entry against the expected path and change status.
fn single_file(commit: &Value, path: &str, status: &str) -> bool {
    matches!(commit["files"].as_array().map(Vec::as_slice),
        Some([file]) if file["filename"] == path && file["status"] == status)
}

// verus-boundary a0d0e4526b0bfb53996a5e7eaadbf94ddea72c1ca9925474ad3b84b4e0d810e8 Parses GitHub file statuses and applies generated_paths to unique output paths.
fn manuscript_changes(commit: &Value, correction: bool, registered: bool) -> bool {
    let Some(files) = commit["files"].as_array() else {
        return false;
    };
    let mut paths = HashSet::new();
    for file in files {
        let Some(path) = file["filename"].as_str() else {
            return false;
        };
        let status = match path {
            MANUSCRIPT => "modified",
            REGISTRY if !correction => "modified",
            path if !correction && ANSWERS.contains(&path) => "modified",
            TARGET_LEAN if !registered => return false,
            TARGET_LEAN | PUBLICATION_README | PUBLICATION_LEAN if correction => "modified",
            TARGET_LEAN | PUBLICATION_README | PUBLICATION_LEAN => "added",
            _ => return false,
        };
        if !paths.insert(path) || file["status"] != status {
            return false;
        }
    }
    crate::repository_policy::generated_paths(
        correction,
        registered,
        paths.contains(MANUSCRIPT),
        paths.len(),
    )
}

// verus-boundary 021020c539b70c2c7888d04fddae223a7a3103e8f825642896724f9f1dc8d607 Reads the pinned Actions attempt, organization-bound signed commit chain, recursive tree and template bytes through GitHub REST.
pub(in crate::provisioning) async fn verify_generation(
    reader: &ReadSession<'_>,
    repo: &Repository,
    verified: &VerifiedRepository,
    frozen: &Frozen,
    base: &str,
    blob: &str,
    run: &PublisherRun<'_>,
) -> Result<String, Failure> {
    let correction = frozen.manuscript.is_some();
    let registered = frozen.target_registration.is_some();
    let initial = verified.initial_commit_sha.as_str();
    require(
        verified.id == repo.id.to_string()
            && repo.default_branch == "main"
            && verified.default_branch == repo.default_branch
            && valid_sha(base)
            && valid_sha(run.head)
            && valid_sha(initial)
            && run.id > 0
            && run.attempt > 0
            && run.workflow > 0
            && blob
                == git_blob_oid(&encode(
                    &repo.full_name,
                    base,
                    &verified.initial_tree_sha,
                    frozen,
                )?)
            && if let Some(change) = &frozen.manuscript {
                registered
                    && verified.publication_commit_sha.as_deref()
                        == Some(change.previous_revision.as_str())
            } else {
                initial == base
            },
        WORKSPACE,
    )?;
    let attempt = format!("actions/runs/{}/attempts/{}", run.id, run.attempt);
    let jobs_path = format!("{attempt}/jobs?per_page=100");
    let input_path = format!("commits/{}", run.head);
    let (details, jobs, input, head) = tokio::try_join!(
        repository_json(reader, repo, &attempt),
        repository_json(reader, repo, &jobs_path),
        repository_json(reader, repo, &input_path),
        repository_json(reader, repo, "commits/refs%2Fheads%2Fmain"),
    )?;
    generation_run(run, repo.id, &details, &jobs)?;
    let status = if correction { "modified" } else { "added" };
    let input_parent = signed_parent(
        repo,
        &input,
        run.head,
        "Publish Lean4Human problem.json",
        single_file(&input, PATH, status) && input["files"][0]["sha"] == blob,
    )?;
    require(input_parent == base, WORKSPACE)?;

    let final_sha = commit_sha(&head["sha"])?;
    let source;
    let (manuscript, revision) = if registered {
        let sha = signed_parent(
            repo,
            &head,
            final_sha,
            REGISTER,
            single_file(&head, REGISTRY, "modified"),
        )?;
        source = repository_json(reader, repo, &format!("commits/{sha}")).await?;
        (&source, sha)
    } else {
        (&head, final_sha)
    };
    let previous = signed_parent(
        repo,
        manuscript,
        revision,
        GENERATE,
        manuscript_changes(manuscript, correction, registered),
    )?;
    require(previous == run.head, WORKSPACE)?;
    let tree_id = commit_sha(&head["commit"]["tree"]["sha"])?;
    let (tree, guide, original, registry) = tokio::try_join!(
        git_tree(reader, repo, tree_id),
        file(reader, repo, MANUSCRIPT, initial),
        file(reader, repo, REGISTRY, initial),
        file(reader, repo, REGISTRY, final_sha),
    )?;
    let lean = lean_file(frozen);
    let text = publication_manuscript(frozen, &guide);
    let preparation = publication_readme(frozen);
    let matches_blob = |path: &str, expected: &[u8]| -> Result<(), Failure> {
        require(
            tree.regular_blob_oid(path)? == Some(git_blob_oid(expected).as_str()),
            WORKSPACE,
        )
    };
    require(tree.regular_blob_oid(PATH)? == Some(blob), WORKSPACE)?;
    matches_blob(MANUSCRIPT, &text)?;
    matches_blob(PUBLICATION_README, preparation.as_bytes())?;
    matches_blob(PUBLICATION_LEAN, lean.as_bytes())?;
    matches_blob(REGISTRY, &registry)?;
    for path in ANSWERS {
        let bytes = file(reader, repo, path, initial).await?;
        matches_blob(path, &rebind_answers(&bytes, &repo.full_name)?)?;
    }
    let mut expected = workspace_registry(&original, TEMPLATE, "main")?;
    require(
        expected["targets"] == json!({})
            && expected.get("primary").is_none()
            && expected["auto_merge"] == false,
        WORKSPACE,
    )?;
    expected["repository"] = json!(repo.full_name);
    if registered {
        matches_blob(TARGET_LEAN, lean.as_bytes())?;
        expected["targets"][TARGET_ID] = registration_entry(revision, frozen, &lean, &text)?;
    }
    require(
        workspace_registry(&registry, &repo.full_name, "main")? == expected,
        WORKSPACE,
    )?;
    Ok(revision.to_owned())
}

// Only the source SHA already registered by the successful generation receipt
// may bridge the Actions manuscript author to a different PR actor.
// verus-boundary e7e339d66cd581bda024a4116c7a51e033eff108d863e8bf33cb2e51ed7bcdfa Resolves the registered manuscript and its signed portal parent for the verified topic organization.
pub(in crate::provisioning::target) async fn generated_review_actor(
    reader: &ReadSession<'_>,
    repo: &Repository,
    source: &Value,
    revision: &str,
) -> Result<Option<u64>, Failure> {
    let author = &source["author"];
    if !crate::repository_policy::requires_input_author(
        positive(&author["id"])?,
        author["login"] == "github-actions[bot]",
        source["commit"]["message"] == GENERATE,
    ) {
        return Ok(None);
    }
    let correction = manuscript_changes(source, true, true);
    let input_sha = signed_parent(
        repo,
        source,
        revision,
        GENERATE,
        correction || manuscript_changes(source, false, true),
    )?;
    let input = repository_json(reader, repo, &format!("commits/{input_sha}")).await?;
    let status = if correction { "modified" } else { "added" };
    signed_parent(
        repo,
        &input,
        input_sha,
        "Publish Lean4Human problem.json",
        single_file(&input, PATH, status),
    )?;
    positive(&input["author"]["id"]).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provisioning::file_reads::ReadScope;
    use axum::{extract::Request, Json, Router};
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
    };

    #[tokio::test]
    async fn generated_manuscript_requires_one_exact_run_chain_and_tree_via_rest() {
        exercise_generation(false, "lean4human").await;
        exercise_generation(false, "lean4human-staging").await;
    }

    #[tokio::test]
    async fn generated_title_correction_requires_the_previous_manuscript_and_keeps_lean() {
        exercise_generation(true, "lean4human").await;
        exercise_generation(true, "lean4human-staging").await;
    }

    async fn exercise_generation(correction: bool, owner: &'static str) {
        let production = json!({"id":363727369, "login":"lean4human[bot]", "type":"Bot"});
        let staging = json!({"id":366727284, "login":"lean4human-staging[bot]", "type":"Bot"});
        let (app, other) = if owner == "lean4human" {
            (production, staging)
        } else {
            (staging, production)
        };
        let base = "1".repeat(40);
        let previous = "6".repeat(40);
        let root = if correction {
            "7".repeat(40)
        } else {
            base.clone()
        };
        let input = "2".repeat(40);
        let source = "3".repeat(40);
        let head = "4".repeat(40);
        let tree = "5".repeat(40);
        let repo: Repository = serde_json::from_value(json!({
            "id":42, "owner":{"id":1,"login":owner}, "private":false,
            "full_name":format!("{owner}/example"), "default_branch":"main"
        }))
        .unwrap();
        let verified = VerifiedRepository {
            id: "42".to_owned(),
            installation_id: "20".to_owned(),
            url: format!("https://github.com/{owner}/example"),
            default_branch: "main".to_owned(),
            initial_commit_sha: root.clone(),
            initial_tree_sha: "a".repeat(40),
            publication_commit_sha: correction.then_some(previous.clone()),
        };
        let run = PublisherRun {
            id: 7,
            attempt: 2,
            workflow: 8,
            head: &input,
            event: "push",
        };
        let mut frozen: Frozen = serde_json::from_value(json!({
            "title":"Example","statement":"True","source":"Example","assumptions":"",
            "leanStatement":"def question : Prop := True\n",
            "targetRegistration":{"registration":{"kind":"open-question","authors":["A"],
                "locator":"p1","priorCredit":"A"},"reading":{}}
        }))
        .unwrap();
        if correction {
            frozen.title = "Updated title".to_owned();
            frozen.manuscript = Some(
                serde_json::from_value(json!({
                    "previousRevision":previous, "chineseAssumptions":null,
                    "showChineseTitle":false, "showRegistrationKind":false, "showValues":false
                }))
                .unwrap(),
            );
        }
        let blob = git_blob_oid(
            &encode(&repo.full_name, &base, &verified.initial_tree_sha, &frozen).unwrap(),
        );
        let guide = b"Template guide\n";
        let text = publication_manuscript(&frozen, guide);
        let preparation = publication_readme(&frozen);
        let answers = format!("repository: {TEMPLATE}\n");
        let initial = json!({
            "schema":"mathesis.paper-targets.v1","repository":TEMPLATE,"branch":"main",
            "harness_revision":CHECKER,"environment":{},"auto_merge":false,"targets":{}
        });
        let mut registry = initial.clone();
        registry["repository"] = json!(repo.full_name);
        registry["targets"][TARGET_ID] = json!({
            "kind":"open-question","state":"preparing","reading":{},
            "target_digest":sha256(frozen.lean_statement.as_bytes()),
            "source":{"revision":source,"path":"README.md","authors":["A"],"prior_credit":"A",
                "locator":"p1","sha256":sha256(&text)}
        });
        let mut routes = HashMap::new();
        for (path, revision, bytes) in [
            (MANUSCRIPT, &root, guide.to_vec()),
            (REGISTRY, &root, initial.to_string().into_bytes()),
            (ANSWERS[0], &root, answers.as_bytes().to_vec()),
            (ANSWERS[1], &root, answers.as_bytes().to_vec()),
            (REGISTRY, &head, registry.to_string().into_bytes()),
        ] {
            routes.insert(format!("contents/{path}?ref={revision}"),
                json!({"path":path,"type":"file","encoding":"base64","content":STANDARD.encode(&bytes),"size":bytes.len()}));
        }
        let mut entries = Vec::new();
        for (path, sha) in [
            (MANUSCRIPT, git_blob_oid(&text)),
            (PUBLICATION_README, git_blob_oid(preparation.as_bytes())),
            (
                PUBLICATION_LEAN,
                git_blob_oid(frozen.lean_statement.as_bytes()),
            ),
            (TARGET_LEAN, git_blob_oid(frozen.lean_statement.as_bytes())),
            (REGISTRY, git_blob_oid(registry.to_string().as_bytes())),
            (
                ANSWERS[0],
                git_blob_oid(format!("repository: {owner}/example\n").as_bytes()),
            ),
            (
                ANSWERS[1],
                git_blob_oid(format!("repository: {owner}/example\n").as_bytes()),
            ),
            (PATH, blob.clone()),
        ] {
            entries.push(json!({"path":path,"type":"blob","mode":"100644","sha":sha}));
        }
        let tree_path = format!("git/trees/{tree}?recursive=1");
        routes.insert(
            tree_path.clone(),
            json!({"sha":tree,"truncated":false,"tree":entries}),
        );
        let commit = |sha: &str, parent: &str, message: &str, files: Value| {
            json!({
                "sha":sha,"parents":[{"sha":parent}],
                "commit":{"message":message,"tree":{"sha":tree},"verification":{"verified":true}},
                "author":{"id":41898282,"login":"github-actions[bot]","type":"Bot"},"files":files
            })
        };
        let mut push = commit(
            &input,
            &base,
            "Publish Lean4Human problem.json",
            json!([{"filename":PATH,"status":"added","sha":blob}]),
        );
        push["author"] = app.clone();
        if correction {
            push["files"][0]["status"] = json!("modified");
        }
        let push_path = format!("commits/{input}");
        routes.insert(push_path.clone(), push);
        let mut files = Vec::new();
        for path in [MANUSCRIPT, REGISTRY, ANSWERS[0], ANSWERS[1]] {
            files.push(json!({"filename":path,"status":"modified"}));
        }
        for path in [TARGET_LEAN, PUBLICATION_LEAN, PUBLICATION_README] {
            files.push(json!({"filename":path,"status":"added"}));
        }
        if correction {
            files = [MANUSCRIPT, PUBLICATION_README]
                .map(|path| json!({"filename":path,"status":"modified"}))
                .to_vec();
        }
        let source_path = format!("commits/{source}");
        routes.insert(
            source_path.clone(),
            commit(&source, &input, GENERATE, json!(files)),
        );
        routes.insert(
            "commits/refs%2Fheads%2Fmain".to_owned(),
            commit(
                &head,
                &source,
                REGISTER,
                json!([{"filename":REGISTRY,"status":"modified"}]),
            ),
        );
        let attempt = "actions/runs/7/attempts/2";
        routes.insert(attempt.to_owned(),json!({
            "id":7,"workflow_id":8,"run_attempt":2,"head_sha":input,"head_branch":"main","event":"push",
            "repository":{"id":42},"head_repository":{"id":42},"path":PROBLEM_INPUT_WORKFLOW,
            "status":"completed","conclusion":"success"
        }));
        let jobs = format!("{attempt}/jobs?per_page=100");
        routes.insert(jobs.clone(),json!({"total_count":1,"jobs":[{
            "name":"Generate and register manuscript","status":"completed","conclusion":"success",
            "run_id":7,"run_attempt":2,"head_sha":input,
            "steps":[{"name":"Generate manuscript and registry","conclusion":"success"}]
        }]}));
        let responses = Arc::new(Mutex::new(routes));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let router = Router::new().fallback({
            let responses = responses.clone();
            let requests = requests.clone();
            move |request: Request| {
                let responses = responses.clone();
                let requests = requests.clone();
                async move {
                    let uri = request.uri().to_string();
                    let path = uri
                        .strip_prefix(&format!("/repos/{owner}/example/"))
                        .unwrap_or(&uri);
                    requests
                        .lock()
                        .unwrap()
                        .push((request.method().clone(), path.to_owned()));
                    let response = responses
                        .lock()
                        .unwrap()
                        .get(path)
                        .cloned()
                        .unwrap_or_default();
                    Json(response)
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let github = crate::provisioning::tests::github_at(
            format!("http://{}/", listener.local_addr().unwrap())
                .parse()
                .unwrap(),
        );
        let (stop, end) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = end.await;
                })
                .await
                .unwrap();
        });
        let verify = || async {
            let reader = ReadSession::new(&github, "token".into(), ReadScope::Generate);
            verify_generation(&reader, &repo, &verified, &frozen, &base, &blob, &run).await
        };
        assert_eq!(verify().await.unwrap(), source);
        assert_eq!(requests.lock().unwrap().len(), 11);
        if correction {
            let mut stale = verified.clone();
            stale.publication_commit_sha = Some(root);
            let reader = ReadSession::new(&github, "token".into(), ReadScope::Generate);
            assert!(
                verify_generation(&reader, &repo, &stale, &frozen, &base, &blob, &run)
                    .await
                    .is_err()
            );
            assert_eq!(requests.lock().unwrap().len(), 11);
        }
        let review = crate::publishing::SourceReview {
            reviewer_subject: "reviewer".to_owned(),
            submission_digest: String::new(),
            replacement_attestation: None,
            reviewer: "reviewer".to_owned(),
            source_revision: source.clone(),
            target_digest: sha256(frozen.lean_statement.as_bytes()),
            proposal: json!({}),
            audit: json!({}),
        };
        for forged in [
            other.clone(),
            json!({"id":app["id"],"type":"Bot","login":other["login"]}),
        ] {
            responses.lock().unwrap().get_mut(&push_path).unwrap()["author"] = forged;
            assert!(verify().await.is_err());
        }
        responses.lock().unwrap().get_mut(&push_path).unwrap()["author"] = app.clone();
        let pull = json!({
            "head":{"repo":{"id":42},"ref":source_review::source_review_branch(&review).unwrap()},
            "base":{"repo":{"id":42},"ref":"main"},
            "user":app, "merged":true, "merged_by":app,
        });
        let reader = ReadSession::new(&github, "token".into(), ReadScope::Generate);
        source_review::verify_site_pull(&reader, &repo, &pull, &review)
            .await
            .unwrap();
        for pointer in [
            "/user/id",
            "/merged_by/id",
            "/user/login",
            "/merged_by/type",
        ] {
            let mut forged = pull.clone();
            *forged.pointer_mut(pointer).unwrap() = json!(41898282);
            assert!(
                source_review::verify_site_pull(&reader, &repo, &forged, &review)
                    .await
                    .is_err(),
                "{pointer}"
            );
        }
        for (path, pointer, value) in [
            (&push_path, "/commit/verification/verified", json!(false)),
            (&push_path, "/author/id", json!(42)),
            (&push_path, "/files/0/filename", json!("README.md")),
            (&source_path, "/author/id", json!(363727369)),
            (
                &source_path,
                "/commit/message",
                json!("Generate different manuscript"),
            ),
            (&source_path, "/sha", json!(base)),
        ] {
            let swap = |value| {
                std::mem::replace(
                    responses
                        .lock()
                        .unwrap()
                        .get_mut(path)
                        .unwrap()
                        .pointer_mut(pointer)
                        .unwrap(),
                    value,
                )
            };
            let before = swap(value);
            assert!(
                source_review::verify_site_pull(&reader, &repo, &pull, &review)
                    .await
                    .is_err(),
                "{pointer}"
            );
            swap(before);
        }
        for (path, pointer, bad) in [
            (attempt, "/run_attempt", json!(1)),
            (&jobs, "/jobs/0/steps/0/conclusion", json!("skipped")),
            (&push_path, "/author/id", json!(1)),
            (&push_path, "/files/0/sha", json!(tree)),
            (&source_path, "/commit/verification/verified", json!(false)),
            (&source_path, "/parents/0/sha", json!(base)),
            (
                "commits/refs%2Fheads%2Fmain",
                "/files/0/filename",
                json!("README.md"),
            ),
            (&tree_path, "/tree/0/sha", json!(base)),
            (&tree_path, "/tree/2/mode", json!("120000")),
            (&tree_path, "/tree/4/sha", json!(base)),
        ] {
            let swap = |value| {
                std::mem::replace(
                    responses
                        .lock()
                        .unwrap()
                        .get_mut(path)
                        .unwrap()
                        .pointer_mut(pointer)
                        .unwrap(),
                    value,
                )
            };
            let before = swap(bad);
            assert!(verify().await.is_err(), "{path} {pointer}");
            swap(before);
        }
        assert!(requests
            .lock()
            .unwrap()
            .iter()
            .all(|(method, path)| method == reqwest::Method::GET && path != "/graphql"));
        stop.send(()).unwrap();
        server.await.unwrap();
    }
}
