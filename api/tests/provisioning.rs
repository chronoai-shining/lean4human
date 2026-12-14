use super::*;
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use mongodb::bson::Document;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{
    sync::{Mutex, Notify},
    task::JoinHandle,
};

pub(crate) const NAME: &str = "L4H-20261201-235959-CDEF-AddZero";
pub(crate) const REPOSITORY: u64 = 9_007_199_254_740_993;
const TEMPLATE_ID: u64 = 1479728351;
const TEMPLATE_COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const INITIAL_COMMIT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PINNED_TREE: &str = "cccccccccccccccccccccccccccccccccccccccc";
const INPUT_COMMIT: &str = "cd67626490f3bc456d504726e75101b29c0292bd";
const OTHER_TREE: &str = "dddddddddddddddddddddddddddddddddddddddd";
const SOURCE: &str = "/repos/the-omega-institute/lean4human-prover-template";
const PORTAL: &str = "https://portal.example.test";
const HOOK_ID: u64 = 81;
static HOOK_SECRET: LazyLock<String> = LazyLock::new(|| ObjectId::new().to_hex());
static HOOK_TOKEN: LazyLock<String> = LazyLock::new(|| ObjectId::new().to_hex());

static SIGNER: LazyLock<(String, Vec<u8>)> = LazyLock::new(|| {
    let key = aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048).unwrap();
    let der = aws_lc_rs::encoding::AsDer::<aws_lc_rs::encoding::Pkcs8V1Der>::as_der(&key).unwrap();
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        STANDARD.encode(der.as_ref())
    );
    let public = aws_lc_rs::signature::KeyPair::public_key(&key)
        .as_ref()
        .to_vec();
    (pem, public)
});

pub(crate) fn settings() -> crate::Settings {
    [
        ("GITHUB_APP_ID".into(), "10".into()),
        ("GITHUB_APP_INSTALLATION_ID".into(), "20".into()),
        ("GITHUB_APP_PRIVATE_KEY".into(), SIGNER.0.clone()),
        ("PUBLIC_BASE_URL".into(), PORTAL.into()),
        (
            "GITHUB_REPOSITORY_WEBHOOK_SECRET".into(),
            HOOK_SECRET.clone(),
        ),
    ]
    .into()
}

pub(crate) fn github_at(origin: url::Url) -> github::GitHub {
    let mut github = github::GitHub::new(&settings()).unwrap().unwrap();
    github.origin = origin;
    github
}

#[derive(Default)]
pub(crate) struct Gate {
    pub(crate) submitted: Notify,
    pub(crate) release: Notify,
}

#[derive(Clone)]
pub(super) struct MockRepository {
    name: String,
    id: u64,
}

impl Default for MockRepository {
    fn default() -> Self {
        Self {
            name: NAME.to_owned(),
            id: REPOSITORY,
        }
    }
}

#[derive(Default)]
pub(crate) struct Mock {
    pub(crate) legacy: Option<Value>,
    pub(crate) submitted: bool,
    pub(crate) concurrent_pull: bool,
    pub(crate) failed_pull: bool,
    pub(crate) failed_review_branch: Option<String>,
    pub(crate) newer_attempt: bool,
    pub(crate) later_success: bool,
    pub(crate) no_admission: bool,
    pub(crate) lose_archive_response: bool,
    pub(crate) lose_restore_response: bool,
    pub(crate) archive_calls: u32,
    pub(crate) generate_calls: u32,
    graphql_calls: u32,
    input_puts: Vec<Vec<u8>>,
    input_gate: Option<Arc<Gate>>,
    lose_input_response: bool,
    reject_input_token_once: bool,
    pub(crate) accept_allocated_name: bool,
    pub(crate) target_read_tokens: u32,
    pub(crate) publisher_gate: Option<Arc<Gate>>,
    pub(crate) correction_gate: Option<Arc<Gate>>,
    pub(crate) review_merge_gate: Option<Arc<Gate>>,
    pub(crate) publisher_read_delay: Duration,
    pub(crate) elaboration_run_rate_limit: Option<u64>,
    pub(crate) target: target_tests::TargetMock,
    repository: Option<Value>,
    template_disabled: bool,
    template_source_id: Option<u64>,
    pub(crate) proof_ruleset: Option<Value>,
    proof_update_ruleset: Option<Value>,
    pub(crate) proof_rule_writes: usize,
    ruleset_requests: Vec<(String, String)>,
    pub(crate) lose_rule_response: bool,
    template_default_branch: Option<&'static str>,
    template_metadata_error: Option<StatusCode>,
    template_commit_error: Option<StatusCode>,
    selected_repositories: bool,
    invalid_installation_permissions: bool,
    lose_response: bool,
    timeout_before_create: bool,
    reject_creation: bool,
    replace_tree: bool,
    has_parent: bool,
    initial_tree_unavailable: bool,
    initial_commit_errors: VecDeque<StatusCode>,
    initial_tree_ready_after: Option<Duration>,
    generated_at: Option<Instant>,
    initial_commit_reads: u32,
    pub(crate) provider_requests: usize,
    pub(crate) publisher_attempt_reads: usize,
    root_probe_reads: u32,
    pages_build_type: Option<&'static str>,
    pages_writes: Vec<String>,
    pages_read_failure: Option<StatusCode>,
    lose_pages_response: bool,
    initial_homepage: Option<&'static str>,
    lose_homepage_response: bool,
    hooks_denied: bool,
    hook_list_pages: Vec<u32>,
    hook_create_calls: u32,
    hook_patch_calls: u32,
    hook: Option<Value>,
    lose_hook_response: bool,
    gate: Option<Arc<Gate>>,
}

fn repository(name: &str, id: u64, description: &str, public: bool) -> Value {
    json!({
        "id": id, "owner": {"login": "lean4human", "id": 42},
        "full_name": format!("lean4human/{name}"), "private": !public,
        "default_branch": "main", "description": description,
        "visibility": if public { "public" } else { "private" },
        "template_repository": {"id": TEMPLATE_ID}
    })
}

fn commit(sha: &str, tree: &str, parents: Vec<Value>) -> Value {
    json!({"sha": sha, "commit": {"tree": {"sha": tree}}, "parents": parents})
}

fn assert_app_jwt(auth: &str) {
    let mut validator = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    validator.set_issuer(&["10"]);
    let decoded = jsonwebtoken::decode::<Value>(
        auth.strip_prefix("Bearer ").unwrap(),
        &jsonwebtoken::DecodingKey::from_rsa_der(&SIGNER.1),
        &validator,
    )
    .unwrap();
    let now = jsonwebtoken::get_current_timestamp();
    let iat = decoded.claims["iat"].as_u64().unwrap();
    let exp = decoded.claims["exp"].as_u64().unwrap();
    assert!(iat < now && exp > now && exp - iat <= 600);
}

pub(crate) async fn mock_github(
    State(state): State<Arc<Mutex<Mock>>>,
    request: Request,
) -> Response {
    let path = request.uri().path().to_owned();
    let method = request.method().as_str().to_owned();
    let request_query = request.uri().query().map(str::to_owned);
    let auth = request
        .headers()
        .get("authorization")
        .map_or("", |header| header.to_str().unwrap())
        .to_owned();
    assert_eq!(request.headers()["x-github-api-version"], "2022-11-28");
    let limit = if path == "/graphql" { 2 << 20 } else { 4096 };
    let body = to_bytes(request.into_body(), limit).await.unwrap();
    let mut mock = state.lock().await;
    mock.provider_requests += 1;
    if path == "/graphql" {
        mock.graphql_calls += 1;
    }
    if path.ends_with("/actions/runs/502/attempts/1") {
        mock.publisher_attempt_reads += 1;
    }
    if let Some(name) = path.strip_prefix("/repos/lean4human/").filter(|name| {
        mock.accept_allocated_name
            && method == "GET"
            && crate::problem_ids::valid(name)
            && name.ends_with("-AddingZeroPreservesN")
    }) {
        mock.expect_repository(name, REPOSITORY);
        mock.accept_allocated_name = false;
    }
    let MockRepository { name, id } = mock.target.repository.clone();
    if mock.legacy.is_some() {
        match (method.as_str(), path.as_str()) {
            ("POST", "/app/installations/20/access_tokens") => {
                let grant: Value = serde_json::from_slice(&body).unwrap();
                if grant["repository_ids"] == json!([77]) {
                    assert_app_jwt(&auth);
                    let token = if grant["permissions"] == json!({"administration":"write"}) {
                        "retire"
                    } else {
                        assert_eq!(
                            grant["permissions"],
                            json!({"actions":"read","checks":"read","contents":"read","pull_requests":"read"})
                        );
                        "inspect"
                    };
                    return (StatusCode::CREATED, Json(json!({"token":token}))).into_response();
                }
            }
            ("GET", "/repositories/77") => {
                assert_eq!(auth, "Bearer inspect");
                return Json(mock.legacy.clone().unwrap()).into_response();
            }
            ("GET", "/repositories/77/pulls") => {
                assert_eq!(auth, "Bearer inspect");
                assert!(matches!(
                    request_query.as_deref(),
                    Some("state=all&per_page=2" | "state=all&per_page=100&page=1")
                ));
                let mut pulls = vec![
                    json!({"number":1,"state":"closed","merged_at":"2026-12-01T00:00:00Z","base":{"repo":{"id":77},"ref":"main"}}),
                ];
                if mock.no_admission {
                    pulls.clear();
                }
                if mock.failed_pull {
                    pulls.push(json!({"number":3,"state":"open","merged_at":null,
                        "head":{"sha":"e".repeat(40),"ref":mock.failed_review_branch.as_deref().unwrap_or("feat/proof"),
                            "repo":{"id":if mock.no_admission {77} else {86}}},
                        "base":{"repo":{"id":77},"ref":"main"}}));
                }
                if mock.submitted
                    || mock.concurrent_pull && mock.legacy.as_ref().unwrap()["archived"] == true
                {
                    pulls.push(json!({"number":2,"state":"closed"}));
                }
                return Json(pulls).into_response();
            }
            ("GET", "/repositories/77/actions/workflows/paper-proof.yml/runs") => {
                assert_eq!(auth, "Bearer inspect");
                let mut runs = vec![
                    json!({"id":75,"run_attempt":if mock.newer_attempt {2} else {1},
                    "status":"completed","conclusion":if mock.newer_attempt {"success"} else {"failure"},
                    "path":".github/workflows/paper-proof.yml","event":"pull_request_target",
                    "repository":{"id":77},"head_repository":{"id":if mock.no_admission {77} else {86}},"head_sha":"e".repeat(40),
                    "head_branch":mock.failed_review_branch.as_deref().unwrap_or("feat/proof"),"pull_requests":[]}),
                ];
                if mock.later_success {
                    runs.push(json!({"id":76,"status":"completed","conclusion":"success"}));
                }
                return Json(json!({"total_count":runs.len(),"workflow_runs":runs}))
                    .into_response();
            }
            ("PATCH", "/repositories/77") => {
                assert_eq!(auth, "Bearer retire");
                let changes: Value = serde_json::from_slice(&body).unwrap();
                let repo = mock.legacy.as_mut().unwrap();
                assert_eq!(changes, json!({"archived":changes["archived"]}));
                if let Some(archived) = changes["archived"].as_bool() {
                    repo["archived"] = json!(archived);
                }
                if changes["archived"] == true {
                    assert_eq!(changes, json!({"archived":true}));
                    mock.archive_calls += 1;
                    if std::mem::take(&mut mock.lose_archive_response) {
                        return StatusCode::BAD_GATEWAY.into_response();
                    }
                }
                if changes["archived"] == false && std::mem::take(&mut mock.lose_restore_response) {
                    return StatusCode::BAD_GATEWAY.into_response();
                }
                return Json(mock.legacy.clone().unwrap()).into_response();
            }
            _ => {}
        }
    }
    if method == "PUT" && path == format!("/repos/lean4human/{name}/contents/problem.json") {
        assert_eq!(auth, "Bearer mock-target-contents-token");
        let request: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(request["branch"], "main");
        assert!(request.get("sha").is_none());
        let bytes = STANDARD
            .decode(request["content"].as_str().unwrap())
            .unwrap();
        let header = format!("blob {}\0", bytes.len());
        let object = [header.as_bytes(), &bytes].concat();
        let blob: String = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &object)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        mock.input_puts.push(bytes);
        if mock.lose_input_response {
            let lost = futures_util::stream::once(async {
                Err::<String, _>(std::io::Error::other("mock PUT response interrupted"))
            });
            return (StatusCode::CREATED, Body::from_stream(lost)).into_response();
        }
        if let Some(gate) = mock.input_gate.take() {
            drop(mock);
            gate.submitted.notify_one();
            gate.release.notified().await;
        }
        return (
            StatusCode::CREATED,
            Json(json!({
                "content":{"type":"file","path":"problem.json","sha":blob},
                "commit":{"sha":INPUT_COMMIT,"parents":[{"sha":INITIAL_COMMIT}]}
            })),
        )
            .into_response();
    }
    if let Some(suffix) = path.strip_prefix(&format!("/repos/lean4human/{name}/rulesets")) {
        mock.ruleset_requests
            .push((method.clone(), suffix.to_owned()));
    }
    if method == "GET" && path == format!("/repos/lean4human/{name}/actions/runs/501/attempts/2") {
        if let Some(reset) = mock.elaboration_run_rate_limit {
            return (
                StatusCode::FORBIDDEN,
                [
                    ("x-ratelimit-resource", "core".to_owned()),
                    ("x-ratelimit-remaining", "0".to_owned()),
                    ("x-ratelimit-reset", reset.to_string()),
                    ("x-github-request-id", "A1:B2:C3:D4:E5".to_owned()),
                ],
                Json(json!({"message":"API rate limit exceeded for installation ID 20."})),
            )
                .into_response();
        }
    }
    if path == "/graphql"
        && body
            .windows(b"Correct Lean4Human frozen manuscript".len())
            .any(|bytes| bytes == b"Correct Lean4Human frozen manuscript")
    {
        if let Some(gate) = mock.correction_gate.take() {
            drop(mock);
            gate.submitted.notify_one();
            gate.release.notified().await;
            mock = state.lock().await;
        }
    }

    if method == "GET" && path.ends_with("/actions/runs/503/attempts/1/jobs") {
        if let Some(gate) = mock.review_merge_gate.take() {
            let response =
                mock.target
                    .respond(&method, &path, request_query.as_deref(), &auth, &body);
            drop(mock);
            gate.submitted.notify_one();
            gate.release.notified().await;
            return response;
        }
    }

    // Delay two separate reads, each below the provider's eight-second request timeout.
    if auth == "Bearer mock-target-read-token"
        && (path == format!("/repos/lean4human/{name}")
            || path == format!("/repositories/{id}/commits/main"))
        && !mock.publisher_read_delay.is_zero()
    {
        let delay = mock.publisher_read_delay;
        drop(mock);
        tokio::time::sleep(delay).await;
        mock = state.lock().await;
    }
    match (method.as_str(), path.as_str()) {
        ("GET", "/app/installations/20") => {
            assert_app_jwt(&auth);
            Json(json!({
                "id": 20, "app_id": 10, "account": {"login": "lean4human", "id": 42, "type": "Organization"},
                "repository_selection": if mock.selected_repositories { "selected" } else { "all" },
                "permissions": {
                    "metadata": "read",
                    "contents": "read",
                    "repository_creation": if mock.invalid_installation_permissions { "read" } else { "write" },
                    "repository_hooks": "write"
                }, "suspended_at": null
            })).into_response()
        }
        ("POST", "/app/installations/20/access_tokens") => {
            assert_app_jwt(&auth);
            let input = serde_json::from_slice::<Value>(&body).unwrap();
            if input
                == json!({"repository_ids":[id],"permissions":{"pages":"write","administration":"write"}})
            {
                return (
                    StatusCode::CREATED,
                    Json(json!({"token":"mock-pages-token"})),
                )
                    .into_response();
            }
            if input
                == json!({"repository_ids":[id], "permissions":{
                    "actions":"read","checks":"read","contents":"read","pull_requests":"read"
                }})
            {
                return (
                    StatusCode::CREATED,
                    Json(json!({"token":"mock-target-read-token"})),
                )
                    .into_response();
            }
            if input
                == json!({"repository_ids":[id],"permissions":{"contents":"write","pull_requests":"write"}})
            {
                return (
                    StatusCode::CREATED,
                    Json(json!({"token":"mock-source-review-token"})),
                )
                    .into_response();
            }
            if input["permissions"]["contents"] == "write" {
                assert_eq!(
                    input,
                    json!({"repository_ids":[id],"permissions":{"contents":"write"}})
                );
                assert!(mock.hook.is_some());
                mock.target.tokens += 1;
                if std::mem::take(&mut mock.reject_input_token_once) {
                    return StatusCode::BAD_GATEWAY.into_response();
                }
                return (
                    StatusCode::CREATED,
                    Json(json!({"token":"mock-target-contents-token"})),
                )
                    .into_response();
            }
            if input == json!({"repository_ids":[id],"permissions":{"contents":"read"}}) {
                return (
                    StatusCode::CREATED,
                    Json(json!({"token":"mock-target-read-token"})),
                )
                    .into_response();
            }
            if input
                == json!({"repository_ids":[id],"permissions":{
                    "actions":"read","contents":"read","pull_requests":"read"
                }})
            {
                mock.target_read_tokens += 1;
                if let Some(gate) = mock.publisher_gate.take() {
                    drop(mock);
                    gate.submitted.notify_one();
                    gate.release.notified().await;
                }
                return (
                    StatusCode::CREATED,
                    Json(json!({"token":"mock-target-read-token"})),
                )
                    .into_response();
            }
            if input
                == json!({"repository_ids":[id],"permissions":{"administration":"write","contents":"read"}})
            {
                return (
                    StatusCode::CREATED,
                    Json(json!({"token":"mock-rules-token"})),
                )
                    .into_response();
            }
            if input == json!({"repository_ids":[id],"permissions":{"pull_requests":"write"}}) {
                return (
                    StatusCode::CREATED,
                    Json(json!({"token":"mock-review-close-token"})),
                )
                    .into_response();
            }
            if input.get("repository_ids").is_some() {
                assert_eq!(
                    input,
                    json!({
                        "repository_ids": [id],
                        "permissions": {"repository_hooks": "write"}
                    })
                );
                assert!(mock.repository.is_some());
                if mock.hooks_denied {
                    return StatusCode::FORBIDDEN.into_response();
                }
                return (
                    StatusCode::CREATED,
                    Json(json!({"token": HOOK_TOKEN.as_str()})),
                )
                    .into_response();
            }
            assert_eq!(
                input,
                json!({
                    "permissions": {
                        "metadata": "read", "contents": "read", "repository_creation": "write"
                    }
                })
            );
            (
                StatusCode::CREATED,
                Json(json!({"token": "mock-installation-token"})),
            )
                .into_response()
        }
        ("GET", SOURCE) => {
            if auth.is_empty() {
                return (StatusCode::FORBIDDEN, [("x-github-request-id", "AB:41:CD")])
                    .into_response();
            }
            assert_eq!(auth, "Bearer mock-installation-token");
            if let Some(status) = mock.template_metadata_error {
                return (status, [("x-github-request-id", "AB:42:01")]).into_response();
            }
            Json(json!({
                "id": mock.template_source_id.unwrap_or(TEMPLATE_ID), "owner": {"login": "the-omega-institute", "id": 400},
                "full_name": &SOURCE[7..], "private": false,
                "default_branch": mock.template_default_branch.unwrap_or("main"),
                "is_template": !mock.template_disabled
            }))
            .into_response()
        }
        ("GET", p)
            if p == format!(
                "/repositories/{}/commits/refs%2Fheads%2Fmain",
                mock.template_source_id.unwrap_or(TEMPLATE_ID)
            ) =>
        {
            assert_eq!(auth, "Bearer mock-installation-token");
            if let Some(status) = mock.template_commit_error {
                let mut response = (status, [("x-github-request-id", "AB:42:02")]).into_response();
                if status == StatusCode::TOO_MANY_REQUESTS {
                    response
                        .headers_mut()
                        .insert("retry-after", "1".parse().unwrap());
                }
                return response;
            }
            Json(commit(TEMPLATE_COMMIT, PINNED_TREE, vec![])).into_response()
        }
        ("GET", p) if p == format!("/repos/lean4human/{name}") => {
            assert!(matches!(
                auth.as_str(),
                "Bearer mock-installation-token"
                    | "Bearer mock-target-read-token"
                    | "Bearer mock-rules-token"
            ));
            match &mock.repository {
                Some(repo) => Json(repo.clone()).into_response(),
                None => {
                    (StatusCode::NOT_FOUND, [("x-github-request-id", "AB:42:05")]).into_response()
                }
            }
        }
        ("POST", p) if p == format!("{SOURCE}/generate") => {
            assert_eq!(auth, "Bearer mock-installation-token");
            let input: Value = serde_json::from_slice(&body).unwrap();
            let description = input["description"].as_str().unwrap();
            assert!(description.starts_with("Lean4Human publication "));
            assert_eq!(
                input,
                json!({
                    "owner": "lean4human", "name": name, "private": false,
                    "include_all_branches": false, "description": description
                })
            );
            mock.generate_calls += 1;
            mock.generated_at = Some(Instant::now());
            if let Some(gate) = mock.gate.clone() {
                drop(mock);
                gate.submitted.notify_one();
                gate.release.notified().await;
                mock = state.lock().await;
            }
            if mock.timeout_before_create {
                return StatusCode::GATEWAY_TIMEOUT.into_response();
            }
            if mock.reject_creation {
                return (StatusCode::FORBIDDEN, [("x-github-request-id", "AB:42:CD")])
                    .into_response();
            }
            assert!(mock.repository.is_none());
            let mut repo = repository(&name, id, description, true);
            repo["homepage"] = json!(mock.initial_homepage);
            mock.repository = Some(repo.clone());
            if mock.lose_response {
                let lost = futures_util::stream::once(async {
                    Err::<String, _>(std::io::Error::other("mock response interrupted"))
                });
                return (StatusCode::CREATED, Body::from_stream(lost)).into_response();
            }
            (StatusCode::CREATED, Json(repo)).into_response()
        }
        ("GET", p) if p == format!("/repositories/{id}/commits/main") => {
            assert!(matches!(
                auth.as_str(),
                "Bearer mock-installation-token" | "Bearer mock-target-read-token"
            ));
            mock.initial_commit_reads += 1;
            if mock.hook_create_calls == 0 {
                mock.root_probe_reads += 1;
            }
            if let Some(status) = mock.initial_commit_errors.pop_front() {
                let request_id = format!("AB:42:{:X}", mock.initial_commit_reads);
                return (status, [("x-github-request-id", request_id)]).into_response();
            }
            if mock
                .initial_tree_ready_after
                .zip(mock.generated_at)
                .is_some_and(|(delay, start)| start.elapsed() < delay)
            {
                return StatusCode::CONFLICT.into_response();
            }
            if mock.initial_tree_unavailable {
                return StatusCode::CONFLICT.into_response();
            }
            let (head, observed_tree, delay) = mock.target.branch_readback();
            let tree = if mock.replace_tree {
                OTHER_TREE
            } else {
                observed_tree
            };
            let parents = if mock.has_parent {
                vec![json!({"sha": TEMPLATE_COMMIT})]
            } else {
                vec![]
            };
            drop(mock);
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            Json(commit(head, tree, parents)).into_response()
        }
        (_, p) if p == format!("/repos/lean4human/{name}/pages") => {
            assert_eq!(auth, "Bearer mock-pages-token");
            if method == "GET" {
                if let Some(status) = mock.pages_read_failure {
                    return status.into_response();
                }
                return match mock.pages_build_type {
                    Some(build_type) => Json(json!({
                        "build_type": build_type, "html_url": format!("https://papers.example.test/{name}/")
                    })).into_response(),
                    None => StatusCode::NOT_FOUND.into_response(),
                };
            }
            let input: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(input, json!({"build_type":"workflow"}));
            let response = match (method.as_str(), mock.pages_build_type) {
                ("POST", None) => (StatusCode::CREATED, Json(json!({
                    "build_type": "workflow", "html_url": format!("https://papers.example.test/{name}/")
                }))).into_response(),
                ("PUT", Some("legacy")) => StatusCode::NO_CONTENT.into_response(),
                _ => panic!("unexpected Pages write {method}"),
            };
            mock.pages_writes.push(method);
            mock.pages_build_type = Some("workflow");
            if mock.lose_pages_response {
                return StatusCode::BAD_GATEWAY.into_response();
            }
            response
        }
        ("PATCH", p) if p == format!("/repos/lean4human/{name}") => {
            assert_eq!(auth, "Bearer mock-pages-token");
            assert_eq!(mock.pages_build_type, Some("workflow"));
            assert_eq!(mock.target.mutations, 0);
            let input: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                input,
                json!({"homepage": format!("https://papers.example.test/{name}/")})
            );
            let repo = mock.repository.as_mut().unwrap();
            assert!(repo["homepage"].as_str().unwrap_or_default().is_empty());
            repo["homepage"] = input["homepage"].clone();
            let updated = repo.clone();
            if mock.lose_homepage_response {
                return StatusCode::BAD_GATEWAY.into_response();
            }
            Json(updated).into_response()
        }
        ("GET", p) if p == format!("/repos/lean4human/{name}/rulesets") => {
            assert_eq!(auth, "Bearer mock-rules-token");
            assert_eq!(
                request_query.as_deref(),
                Some("includes_parents=false&per_page=100")
            );
            let mut listed = vec![json!({"id": 23, "name": "Legacy workflows"})];
            listed.extend(mock.proof_ruleset.clone());
            listed.extend(mock.proof_update_ruleset.clone());
            Json(listed).into_response()
        }
        ("GET", p) if p == format!("/repos/lean4human/{name}/rules/branches/main") => {
            assert_eq!(auth, "Bearer mock-rules-token");
            assert_eq!(request_query.as_deref(), Some("per_page=100"));
            let mut rules = mock
                .proof_ruleset
                .as_ref()
                .and_then(|rule| rule["rules"].as_array())
                .cloned()
                .unwrap_or_default();
            for rule in &mut rules {
                rule["ruleset_id"] = json!(24);
            }
            let mut update_rules = mock.proof_update_ruleset.as_ref().unwrap()["rules"]
                .as_array()
                .unwrap()
                .clone();
            for rule in &mut update_rules {
                rule["ruleset_id"] = json!(25);
            }
            rules.extend(update_rules);
            Json(rules).into_response()
        }
        ("GET", p) if p == format!("/repos/lean4human/{name}/rulesets/24") => {
            assert_eq!(auth, "Bearer mock-rules-token");
            Json(mock.proof_ruleset.clone().unwrap()).into_response()
        }
        ("GET", p) if p == format!("/repos/lean4human/{name}/rulesets/25") => {
            assert_eq!(auth, "Bearer mock-rules-token");
            Json(mock.proof_update_ruleset.clone().unwrap()).into_response()
        }
        ("POST", p) if p == format!("/repos/lean4human/{name}/rulesets") => {
            assert_eq!(auth, "Bearer mock-rules-token");
            let mut rule: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(rule["target"], "branch");
            assert_eq!(rule["enforcement"], "active");
            assert_eq!(
                rule["conditions"]["ref_name"],
                json!({"include":["refs/heads/main"],"exclude":[]})
            );
            if rule["name"] == "Lean4Human App-only topic merges" {
                assert!(mock.proof_update_ruleset.is_none());
                assert_eq!(
                    rule["bypass_actors"],
                    json!([{
                        "actor_id": 10, "actor_type": "Integration", "bypass_mode": "pull_request"
                    }])
                );
                assert_eq!(rule["rules"].as_array().unwrap().len(), 1);
                assert_eq!(rule["rules"][0]["type"], "update");
                rule["id"] = json!(25);
                mock.proof_update_ruleset = Some(rule.clone());
                return (StatusCode::CREATED, Json(rule)).into_response();
            }
            assert!(mock.proof_ruleset.is_none());
            assert_eq!(rule["bypass_actors"], json!([]));
            let rules = rule["rules"].as_array().unwrap();
            assert!(rules.iter().any(|rule| rule["type"] == "pull_request"
                && rule["parameters"]["allowed_merge_methods"] == json!(["merge"])));
            assert!(rules
                .iter()
                .any(|rule| rule["type"] == "required_status_checks"
                    && rule["parameters"]["strict_required_status_checks_policy"] == true
                    && rule["parameters"]["required_status_checks"]
                        == json!([{"context":PROOF_GATE_CONTEXT,"integration_id":10}])));
            rule["id"] = json!(24);
            mock.proof_rule_writes += 1;
            mock.proof_ruleset = Some(rule.clone());
            if mock.lose_rule_response {
                return StatusCode::BAD_GATEWAY.into_response();
            }
            (StatusCode::CREATED, Json(rule)).into_response()
        }
        ("GET", p) if p == format!("/repos/lean4human/{name}/hooks") => {
            assert!(auth.strip_prefix("Bearer ") == Some(HOOK_TOKEN.as_str()));
            let other = json!({
                "id": 78, "name": "web", "active": true, "events": ["workflow_run"],
                "config": {"url": format!("{PORTAL}/api/github/webhook"), "content_type": "json"}
            });
            let mut hooks = vec![other.clone()];
            if mock.lose_hook_response {
                let params =
                    url::form_urlencoded::parse(request_query.as_deref().unwrap().as_bytes())
                        .into_owned()
                        .collect::<std::collections::HashMap<_, _>>();
                assert_eq!(params["per_page"], "100");
                let page = params["page"].parse::<u32>().unwrap();
                mock.hook_list_pages.push(page);
                let link = match page {
                    1 => "</hooks?page=2>; rel=\"next\"",
                    2 => {
                        hooks.extend(mock.hook.clone());
                        "</hooks?page=1>; rel=\"prev\""
                    }
                    _ => panic!("unexpected hooks page {page}"),
                };
                while hooks.len() < 100 {
                    let mut filler = other.clone();
                    filler["id"] = json!(1000 * page + hooks.len() as u32);
                    hooks.push(filler);
                }
                return ([("link", link)], Json(hooks)).into_response();
            }
            hooks.extend(mock.hook.clone());
            Json(hooks).into_response()
        }
        ("POST", p) if p == format!("/repos/lean4human/{name}/hooks") => {
            assert!(auth.strip_prefix("Bearer ") == Some(HOOK_TOKEN.as_str()));
            let mut input: Value = serde_json::from_slice(&body).unwrap();
            let secret = input["config"].as_object_mut().unwrap().remove("secret");
            assert!(secret.as_ref().and_then(Value::as_str) == Some(HOOK_SECRET.as_str()));
            let publication = mock.repository.as_ref().unwrap()["description"]
                .as_str()
                .unwrap()
                .strip_prefix("Lean4Human publication ")
                .unwrap();
            assert_eq!(
                input,
                json!({
                    "name": "web", "active": true, "events": ["workflow_run", "pull_request"],
                    "config": {"url": format!("{PORTAL}/api/github/webhook?publication={publication}"),
                        "content_type": "json", "insecure_ssl": "0"}
                })
            );
            mock.hook_create_calls += 1;
            if mock.hook.is_some() {
                return StatusCode::UNPROCESSABLE_ENTITY.into_response();
            }
            input["id"] = json!(HOOK_ID);
            mock.hook = Some(input.clone());
            if mock.lose_hook_response {
                let lost = futures_util::stream::once(async {
                    Err::<String, _>(std::io::Error::other("mock hook response interrupted"))
                });
                return (StatusCode::CREATED, Body::from_stream(lost)).into_response();
            }
            (StatusCode::CREATED, Json(input)).into_response()
        }
        ("GET", p) if p == format!("/repos/lean4human/{name}/hooks/{HOOK_ID}") => {
            assert!(auth.strip_prefix("Bearer ") == Some(HOOK_TOKEN.as_str()));
            Json(mock.hook.as_ref().unwrap().clone()).into_response()
        }
        ("PATCH", p) if p == format!("/repos/lean4human/{name}/hooks/{HOOK_ID}") => {
            assert!(auth.strip_prefix("Bearer ") == Some(HOOK_TOKEN.as_str()));
            let mut input: Value = serde_json::from_slice(&body).unwrap();
            if input == json!({"add_events":["pull_request"]}) {
                let events = &mut mock.hook.as_mut().unwrap()["events"];
                assert_eq!(*events, json!(["workflow_run"]));
                *events = json!(["pull_request", "workflow_run"]);
                mock.hook_patch_calls += 1;
                return Json(mock.hook.clone().unwrap()).into_response();
            }
            let secret = input["config"].as_object_mut().unwrap().remove("secret");
            assert!(secret.as_ref().and_then(Value::as_str) == Some(HOOK_SECRET.as_str()));
            assert_eq!(
                input,
                json!({"events":["workflow_run","pull_request"],"config":{}})
            );
            mock.hook.as_mut().unwrap()["events"] = input["events"].clone();
            mock.hook_patch_calls += 1;
            Json(mock.hook.clone().unwrap()).into_response()
        }
        _ => mock
            .target
            .respond(&method, &path, request_query.as_deref(), &auth, &body),
    }
}

impl Mock {
    pub(crate) fn expect_repository(&mut self, name: &str, id: u64) {
        self.target.repository = MockRepository {
            name: name.to_owned(),
            id,
        };
    }

    pub(crate) fn interrupted_creation(gate: Arc<Gate>) -> Self {
        Self {
            gate: Some(gate),
            lose_response: true,
            ..Self::default()
        }
    }
}

impl ProblemProvisioner {
    pub(crate) fn set_test_origin(&mut self, origin: url::Url) {
        self.github.as_mut().unwrap().origin = origin;
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn publisher_worker_lease_excludes_other_replicas_and_preserves_reset() {
    let fixture = Fixture::new(Mock::default()).await;
    let first = fixture.service();
    let second = fixture.service();
    let first_owner = ObjectId::new();
    let second_owner = ObjectId::new();
    let (a, b) = tokio::join!(
        first.claim_publisher_worker(first_owner),
        second.claim_publisher_worker(second_owner)
    );
    let (first_acquired, _) = a.unwrap();
    let (second_acquired, _) = b.unwrap();
    assert_ne!(first_acquired, second_acquired);
    let (owner, candidate) = if first_acquired {
        (first_owner, second_owner)
    } else {
        (second_owner, first_owner)
    };
    assert!(first.claim_publisher_worker(owner).await.unwrap().0);
    let reset = DateTime::from_millis(DateTime::now().timestamp_millis() + 600_000);
    first
        .publisher_workers
        .update_one(
            doc! {"_id": PUBLISHER_WORKER, "owner": owner},
            doc! {"$set": {"leaseUntil": DateTime::from_millis(0), "deferredUntil": reset}},
        )
        .await
        .unwrap();
    let (acquired, observed) = second.claim_publisher_worker(candidate).await.unwrap();
    assert!(!acquired);
    assert_eq!(*observed.get_datetime("deferredUntil").unwrap(), reset);
    first
        .publisher_workers
        .update_one(
            doc! {"_id": PUBLISHER_WORKER},
            doc! {"$set": {"deferredUntil": DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    assert!(second.claim_publisher_worker(candidate).await.unwrap().0);
    assert!(!first.claim_publisher_worker(owner).await.unwrap().0);
    fixture.finish(0).await;
}

struct Fixture {
    db: Database,
    collection: Collection<Document>,
    id: ObjectId,
    origin: url::Url,
    mock: Arc<Mutex<Mock>>,
    stop: tokio::sync::oneshot::Sender<()>,
    server: JoinHandle<()>,
}

impl Fixture {
    async fn new(mock: Mock) -> Self {
        let uri = std::env::var("TEST_MONGODB_URI")
            .expect("set TEST_MONGODB_URI for provisioning acceptance");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let id = ObjectId::parse_str("6b0f5f7f0123456789abcdef").unwrap();
        let db = client.database(&format!("chrono_provisioning_{}", ObjectId::new()));
        let collection = db.collection("proofProblems");
        collection
            .insert_one(doc! {"_id": id, "problemId": NAME, "stage": "queued", "frozen": {
                "title": "Add zero", "statement": "Adding zero preserves n.", "source": "Original formulation.",
                "assumptions": "n is a natural number.", "leanStatement": target_tests::LEAN,
            }})
            .await
            .unwrap();
        let mock = Arc::new(Mutex::new(mock));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin =
            url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let router = Router::new().fallback(mock_github).with_state(mock.clone());
        let (stop, shutdown) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = shutdown.await;
                })
                .await
                .unwrap();
        });
        Self {
            db,
            collection,
            id,
            origin,
            mock,
            stop,
            server,
        }
    }

    fn service(&self) -> ProblemProvisioner {
        let mut service = ProblemProvisioner::new(&self.db, &settings()).unwrap();
        service.set_test_origin(self.origin.clone());
        service
    }

    async fn saved(&self) -> Document {
        self.collection
            .find_one(doc! {"_id": self.id})
            .await
            .unwrap()
            .unwrap()
    }

    async fn expire_initial_probe(&self) {
        let result = self.collection.update_one(
            doc! {"_id":self.id, "stage":"provisioning", "provisioning.step":"verifying_initial_tree"},
            doc! {"$set":{"provisioning.probe.dueAt":DateTime::from_millis(0)}},
        ).await.unwrap();
        assert_eq!(result.matched_count, 1);
    }

    async fn assert_waiting_target(&self) {
        let saved = self.saved().await;
        assert_eq!(saved.get_str("problemId").unwrap(), NAME);
        assert_eq!(saved.get_str("stage").unwrap(), "provisioning");
        let provisioning = saved.get_document("provisioning").unwrap();
        assert_eq!(provisioning.get_str("step").unwrap(), "awaiting_target");
        assert_eq!(provisioning.get_str("workflowHookId").ok(), Some("81"));
        assert!(!provisioning.contains_key("error"));
        assert_eq!(
            saved.get_document("repository").unwrap(),
            &doc! {
                "id": REPOSITORY.to_string(), "installationId": "20",
                "url": format!("https://github.com/lean4human/{NAME}"),
                "defaultBranch": "main", "initialCommitSha": INITIAL_COMMIT, "initialTreeSha": PINNED_TREE,
                "publicationCommitSha": target_tests::BOUND,
            }
        );
        assert!(!saved.contains_key("target"));
    }

    async fn finish(self, generate_calls: u32) {
        assert_eq!(self.mock.lock().await.generate_calls, generate_calls);
        self.stop.send(()).unwrap();
        self.server.await.unwrap();
        self.db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn hook_failure_holds_target_handoff_and_lost_response_recovers_same_hook() {
    let fixture = Fixture::new(Mock {
        hooks_denied: true,
        lose_hook_response: true,
        ..Mock::default()
    })
    .await;
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::WorkflowHookTokenUnavailable);
    let saved = fixture.saved().await;
    assert_eq!(saved.get_str("stage").unwrap(), "failed");
    let progress = saved.get_document("provisioning").unwrap();
    assert_eq!(
        progress.get_str("step").unwrap(),
        "configuring_workflow_hook"
    );
    assert!(!saved.contains_key("repository"));
    {
        let mut mock = fixture.mock.lock().await;
        mock.hooks_denied = false;
        mock.initial_tree_unavailable = true;
    }
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::WorkflowHookUnconfirmed);
    assert_eq!(fixture.saved().await.get_str("stage").unwrap(), "failed");

    fixture.mock.lock().await.hook.as_mut().unwrap()["active"] = json!(false);
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::WorkflowHookConflict);
    assert_eq!(fixture.saved().await.get_str("stage").unwrap(), "failed");
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.hook_patch_calls, 0);
        mock.hook.as_mut().unwrap()["active"] = json!(true);
        mock.initial_tree_unavailable = false;
    }
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.service().resume(fixture.id).await.unwrap();
    {
        let mock = fixture.mock.lock().await;
        assert_eq!(mock.hook_create_calls, 1);
        assert_eq!(mock.hook_patch_calls, 1);
        assert_eq!(mock.hook_list_pages, [1, 2, 1, 2, 1, 2]);
    }

    fixture
        .collection
        .update_one(
            doc! {"_id": fixture.id},
            doc! {"$unset": {"provisioning.workflowHookId": ""}},
        )
        .await
        .unwrap();
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    assert_eq!(fixture.mock.lock().await.hook_create_calls, 1);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn pages_uses_actions_before_the_first_publication_commit() {
    for (initial, homepage, writes) in [
        (None, None, vec!["POST"]),
        (Some("legacy"), Some(""), vec!["PUT"]),
        (Some("workflow"), None, vec![]),
        (Some("workflow"), Some("https://author.example/"), vec![]),
    ] {
        let fixture = Fixture::new(Mock {
            pages_build_type: initial,
            initial_homepage: homepage,
            ..Mock::default()
        })
        .await;
        fixture.service().resume(fixture.id).await.unwrap();
        fixture.assert_waiting_target().await;
        {
            let mock = fixture.mock.lock().await;
            assert_eq!(mock.pages_build_type, Some("workflow"));
            assert_eq!(mock.pages_writes, writes);
            let site = format!("https://papers.example.test/{NAME}/");
            assert_eq!(
                mock.repository.as_ref().unwrap()["homepage"],
                homepage.filter(|url| !url.is_empty()).unwrap_or(&site)
            );
            assert_eq!(mock.target.mutations, 1);
        }
        fixture.finish(1).await;
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn pages_recovers_a_saved_homepage_after_a_lost_response() {
    let fixture = Fixture::new(Mock {
        lose_homepage_response: true,
        ..Mock::default()
    })
    .await;
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::PagesConfigurationUnavailable);
    assert_eq!(
        result.error.unwrap().http_status(),
        Some(StatusCode::BAD_GATEWAY)
    );
    assert_eq!(fixture.mock.lock().await.target.mutations, 0);
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    assert_eq!(fixture.mock.lock().await.pages_writes, ["POST"]);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn pages_recovers_an_ambiguous_create_before_writing_the_target() {
    let fixture = Fixture::new(Mock {
        pages_read_failure: Some(StatusCode::FORBIDDEN),
        lose_pages_response: true,
        ..Mock::default()
    })
    .await;
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::PagesConfigurationUnavailable);
    assert_eq!(
        result.error.unwrap().http_status(),
        Some(StatusCode::FORBIDDEN)
    );
    {
        let mut mock = fixture.mock.lock().await;
        assert!(mock.pages_writes.is_empty());
        assert_eq!(mock.target.mutations, 0);
        mock.pages_read_failure = None;
    }
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::PagesConfigurationUnavailable);
    assert_eq!(
        result.error.unwrap().http_status(),
        Some(StatusCode::BAD_GATEWAY)
    );
    assert_eq!(fixture.mock.lock().await.target.mutations, 0);
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    assert_eq!(fixture.mock.lock().await.target_read_tokens, 0);
    assert_eq!(fixture.mock.lock().await.pages_writes, ["POST"]);
    fixture.finish(1).await;
}

fn failure(status: &Status) -> FailureCode {
    status.error.as_ref().unwrap().code
}

#[test]
fn github_configuration_is_optional_and_partial_or_invalid_values_are_rejected() {
    assert!(GitHub::new(&crate::Settings::new()).unwrap().is_none());
    let mut config = crate::Settings::from([("GITHUB_APP_ID".into(), "10".into())]);
    assert!(GitHub::new(&config).is_err());
    config = settings();
    config.insert("GITHUB_APP_INSTALLATION_ID".into(), "../20".into());
    assert!(GitHub::new(&config).is_err());
    config = settings();
    config.insert("GITHUB_APP_PRIVATE_KEY".into(), "malformed".into());
    assert!(GitHub::new(&config).is_err());

    config = settings();
    config.remove("GITHUB_REPOSITORY_WEBHOOK_SECRET");
    assert!(GitHub::new(&config)
        .unwrap()
        .unwrap()
        .workflow_hook
        .is_none());
    config = settings();
    config.insert("PUBLIC_BASE_URL".into(), "http://localhost:5173".into());
    assert!(GitHub::new(&config)
        .unwrap()
        .unwrap()
        .workflow_hook
        .is_none());
    config = settings();
    config.insert("PUBLIC_BASE_URL".into(), format!("{PORTAL}/nested"));
    assert!(GitHub::new(&config)
        .unwrap()
        .unwrap()
        .workflow_hook
        .is_none());
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn lost_generation_response_is_recovered_after_restart() {
    let fixture = Fixture::new(Mock {
        lose_response: true,
        ..Mock::default()
    })
    .await;
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::CreationUnconfirmed);
    let saved = fixture.saved().await;
    assert_eq!(saved.get_str("stage").unwrap(), "failed");
    let progress = saved.get_document("provisioning").unwrap();
    let template = progress
        .get_document("intent")
        .unwrap()
        .get_document("template")
        .unwrap();
    assert_eq!(template.get_str("id").unwrap(), TEMPLATE_ID.to_string());
    assert_eq!(template.get_str("commitSha").unwrap(), TEMPLATE_COMMIT);
    assert_eq!(template.get_str("treeSha").unwrap(), PINNED_TREE);
    let original_failure = progress.get_document("generationFailure").unwrap();
    assert_eq!(original_failure, progress.get_document("error").unwrap());
    let repository = fixture.mock.lock().await.repository.take();
    fixture.service().resume(fixture.id).await.unwrap();
    let retry = fixture.saved().await;
    let progress = retry.get_document("provisioning").unwrap();
    assert_eq!(
        progress.get_document("generationFailure").unwrap(),
        original_failure
    );
    let recovery_failure = progress.get_document("error").unwrap();
    assert_eq!(recovery_failure.get_i32("httpStatus").unwrap(), 404);
    {
        let mut mock = fixture.mock.lock().await;
        mock.repository = repository;
        mock.repository.as_mut().unwrap()["template_repository"] = Value::Null;
        mock.initial_commit_errors.push_back(StatusCode::CONFLICT);
        mock.template_metadata_error = Some(StatusCode::FORBIDDEN);
        mock.template_commit_error = Some(StatusCode::FORBIDDEN);
    }
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.expire_initial_probe().await;
    fixture.service().process_due_initial_trees().await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn confirmed_absence_is_bound_to_one_read_and_one_generation_after_restart() {
    let fixture = Fixture::new(Mock {
        timeout_before_create: true,
        ..Mock::default()
    })
    .await;
    let service = fixture.service();
    let id = fixture.id;
    service.resume(id).await.unwrap();
    let original = fixture.saved().await;
    let marker = original
        .get_document("provisioning")
        .unwrap()
        .get_document("intent")
        .unwrap()
        .get_str("description")
        .unwrap();
    fixture.mock.lock().await.timeout_before_create = false;
    let missing = service.resume(id).await.unwrap();
    assert_eq!(failure(&missing), FailureCode::CreationUnconfirmed);
    assert_eq!(fixture.mock.lock().await.generate_calls, 1);
    assert!(service.resume_absent(id, "AB:42:00").await.is_err());
    let replica = fixture.service();
    let started = Instant::now();
    let (a, b) = tokio::join!(
        service.resume_absent(id, "AB:42:05"),
        replica.resume_absent(id, "AB:42:05")
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let generated_at = fixture.mock.lock().await.generated_at.unwrap();
    assert!(generated_at.duration_since(started) < Duration::from_secs(5));
    eprintln!(
        "recovery to Generate {:?}, including initial tree {:?}",
        generated_at.duration_since(started),
        started.elapsed()
    );
    assert!(service.resume_absent(id, "AB:42:05").await.is_err());
    assert_eq!(
        fixture.mock.lock().await.repository.as_ref().unwrap()["description"],
        marker
    );
    fixture.assert_waiting_target().await;
    fixture.finish(2).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn reconciled_lookup_accepts_a_late_repository_without_reissuing_generation() {
    let fixture = Fixture::new(Mock {
        timeout_before_create: true,
        ..Mock::default()
    })
    .await;
    let service = fixture.service();
    let id = fixture.id;
    service.resume(id).await.unwrap();
    service.resume(id).await.unwrap();
    let original = fixture.saved().await;
    let intent = original
        .get_document("provisioning")
        .unwrap()
        .get_document("intent")
        .unwrap();
    let marker = intent.get_str("description").unwrap();
    fixture.mock.lock().await.repository = Some(repository(NAME, REPOSITORY, marker, true));
    service.resume_absent(id, "AB:42:05").await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn a_second_ambiguous_write_consumes_the_previous_confirmation() {
    let fixture = Fixture::new(Mock {
        timeout_before_create: true,
        ..Mock::default()
    })
    .await;
    let service = fixture.service();
    let id = fixture.id;
    service.resume(id).await.unwrap();
    service.resume(id).await.unwrap();
    let failed = service.resume_absent(id, "AB:42:05").await.unwrap();
    assert_eq!(failure(&failed), FailureCode::CreationUnconfirmed);
    assert!(service.resume_absent(id, "AB:42:05").await.is_err());
    let row = fixture.saved().await;
    assert!(row
        .get_document("provisioning")
        .unwrap()
        .contains_key("generationFailure"));
    fixture.finish(2).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn problem_input_initialization_uses_one_generate_one_put_and_no_graphql() {
    let gate = Arc::new(Gate::default());
    let mut mock = Mock {
        input_gate: Some(gate.clone()),
        ..Mock::default()
    };
    mock.target.input_workflow = true;
    mock.target.input_declaration = Some("2345c254469db3a5cd6b957988b83a80a0df1bb0");
    mock.target.input_script = Some(OTHER_TREE);
    let fixture = Fixture::new(mock).await;
    let id = fixture.id;
    let service = fixture.service();
    let first = tokio::spawn(async move { service.start(id).await });
    tokio::time::timeout(Duration::from_secs(30), gate.submitted.notified())
        .await
        .unwrap();
    let saved = fixture.saved().await;
    let input = saved.get_document("problemInput").unwrap();
    assert_eq!(input.get_str("base").unwrap(), INITIAL_COMMIT);
    assert!(!input.get_bool("correction").unwrap());
    assert!(!input.contains_key("commit"));
    let concurrent = fixture.service().resume(id).await;
    gate.release.notify_one();
    assert!(first.await.unwrap().unwrap().error.is_none());
    assert!(concurrent.unwrap().error.is_none());

    let saved = fixture.saved().await;
    assert_eq!(saved.get_str("stage").unwrap(), "provisioning");
    assert_eq!(
        saved
            .get_document("provisioning")
            .unwrap()
            .get_str("step")
            .unwrap(),
        "awaiting_target"
    );
    assert!(!saved
        .get_document("repository")
        .unwrap()
        .contains_key("publicationCommitSha"));
    assert!(!saved.contains_key("target"));
    let pending = saved.get_document("problemInput").unwrap();
    assert_eq!(pending.get_str("commit").unwrap(), INPUT_COMMIT);
    assert_eq!(
        pending.get_str("blob").unwrap(),
        input.get_str("blob").unwrap()
    );

    let restarted = fixture.service();
    assert!(restarted.resume(id).await.unwrap().error.is_none());
    assert_eq!(fixture.saved().await, saved);
    {
        let mock = fixture.mock.lock().await;
        assert_eq!(mock.input_puts.len(), 1);
        assert_eq!(mock.graphql_calls, 0);
        assert_eq!(mock.target.mutations, 0);
        assert_eq!(mock.hook_create_calls, 1);
        assert_eq!(mock.pages_writes, ["POST"]);
        let bytes = &mock.input_puts[0];
        assert_eq!(
            pending.get_str("blob").unwrap(),
            target::git_blob_oid(bytes)
        );
        let payload: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(payload["schema"], "lean4human.problem.v1");
        assert_eq!(payload["repository"], format!("lean4human/{NAME}"));
        assert_eq!(payload["base"], INITIAL_COMMIT);
        assert_eq!(payload["templateTree"], PINNED_TREE);
        assert_eq!(payload["title"], "Add zero");
        assert_eq!(payload["lean"], target_tests::LEAN);
    }
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn problem_input_permission_failure_before_put_allows_recovery() {
    let mut mock = Mock {
        reject_input_token_once: true,
        ..Mock::default()
    };
    mock.target.input_workflow = true;
    mock.target.input_declaration = Some("2345c254469db3a5cd6b957988b83a80a0df1bb0");
    mock.target.input_script = Some("66c2fc831190a2b9a3f2d9c2a3d010890d283fa1");
    let fixture = Fixture::new(mock).await;
    let first = fixture.service().start(fixture.id).await.unwrap();
    assert!(first.error.is_some());
    assert!(fixture.mock.lock().await.input_puts.is_empty());
    let claimed = fixture.saved().await.contains_key("problemInput");
    let resumed = fixture.service().resume(fixture.id).await.unwrap();
    let saved = fixture.saved().await;
    let writes = fixture.mock.lock().await.input_puts.len();
    fixture.finish(1).await;
    assert!(!claimed, "no contents request could have been sent");
    assert!(resumed.error.is_none());
    assert_eq!(writes, 1);
    assert_eq!(
        saved
            .get_document("problemInput")
            .unwrap()
            .get_str("commit")
            .unwrap(),
        INPUT_COMMIT
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn problem_input_lost_acknowledgement_preserves_original_write() {
    let mut mock = Mock {
        lose_input_response: true,
        ..Mock::default()
    };
    mock.target.input_workflow = true;
    mock.target.input_declaration = Some("2345c254469db3a5cd6b957988b83a80a0df1bb0");
    mock.target.input_script = Some("66c2fc831190a2b9a3f2d9c2a3d010890d283fa1");
    let fixture = Fixture::new(mock).await;
    let first = fixture.service().start(fixture.id).await.unwrap();
    assert!(first.error.is_some());
    let before = fixture.saved().await;
    let input = before.get_document("problemInput").unwrap();
    assert!(!input.contains_key("commit"));
    fixture.service().resume(fixture.id).await.unwrap();
    let after = fixture.saved().await;
    assert_eq!(after.get_document("problemInput").unwrap(), input);
    assert!(!after
        .get_document("repository")
        .unwrap()
        .contains_key("publicationCommitSha"));
    {
        let server = fixture.mock.lock().await;
        assert_eq!(server.graphql_calls, 0);
        assert_eq!(server.input_puts.len(), 1);
        assert_eq!(
            input.get_str("blob").unwrap(),
            target::git_blob_oid(&server.input_puts[0])
        );
    }
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn problem_input_rejects_partial_or_unrecognized_generator_before_content_writes() {
    let current = Some("2345c254469db3a5cd6b957988b83a80a0df1bb0");
    let script = Some("66c2fc831190a2b9a3f2d9c2a3d010890d283fa1");
    for (workflow, script, declaration) in [
        (true, None, current),
        (false, None, current),
        (true, script, None),
        (true, script, Some(OTHER_TREE)),
    ] {
        let mut mock = Mock::default();
        mock.target.input_workflow = workflow;
        mock.target.input_declaration = declaration;
        mock.target.input_script = script;
        let fixture = Fixture::new(mock).await;
        let result = fixture.service().start(fixture.id).await.unwrap();
        assert_eq!(failure(&result), FailureCode::TemplateUnavailable);
        assert!(!fixture.saved().await.contains_key("problemInput"));
        {
            let mock = fixture.mock.lock().await;
            assert_eq!(mock.graphql_calls, 0);
            assert!(mock.input_puts.is_empty());
            assert_eq!(mock.target.tokens, 0);
        }
        fixture.finish(1).await;
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn concurrent_retry_does_not_repeat_a_creation_that_may_be_in_flight() {
    let gate = Arc::new(Gate::default());
    let fixture = Fixture::new(Mock {
        gate: Some(gate.clone()),
        ..Mock::default()
    })
    .await;
    let service = fixture.service();
    let id = fixture.id;
    let first = tokio::spawn(async move { service.start(id).await });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate.submitted.notified())
        .await
        .unwrap();
    let in_flight = fixture.saved().await;
    let checkpoint = in_flight.get_document("provisioning").unwrap();
    assert_eq!(checkpoint.get_str("step").unwrap(), "creating_repository");
    assert!(matches!(
        fixture.service().start(id).await,
        Err(ResumeError::Changed)
    ));
    assert_eq!(fixture.saved().await, in_flight);
    let result = fixture.service().resume(id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::CreationUnconfirmed);
    gate.release.notify_one();
    first.await.unwrap().unwrap();
    fixture.assert_waiting_target().await;
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn definite_rejection_can_retry_and_other_preflight_failures_create_nothing() {
    let fixture = Fixture::new(Mock {
        selected_repositories: true,
        ..Mock::default()
    })
    .await;
    let service = fixture.service();
    assert_eq!(
        failure(&service.resume(fixture.id).await.unwrap()),
        FailureCode::InstallationScope
    );
    {
        let mut mock = fixture.mock.lock().await;
        mock.selected_repositories = false;
        mock.template_disabled = true;
    }
    assert_eq!(
        failure(&service.resume(fixture.id).await.unwrap()),
        FailureCode::TemplateNotEnabled
    );
    fixture.mock.lock().await.invalid_installation_permissions = true;
    assert_eq!(
        failure(&service.resume(fixture.id).await.unwrap()),
        FailureCode::InstallationScope
    );
    fixture.mock.lock().await.invalid_installation_permissions = false;
    {
        let mut mock = fixture.mock.lock().await;
        mock.template_disabled = false;
        mock.template_default_branch = Some("dev");
    }
    assert_eq!(
        failure(&service.resume(fixture.id).await.unwrap()),
        FailureCode::TemplateUnavailable
    );
    {
        let mut mock = fixture.mock.lock().await;
        mock.template_default_branch = None;
        mock.repository = Some(repository(NAME, 123, "existing repository", true));
    }
    assert_eq!(
        failure(&service.resume(fixture.id).await.unwrap()),
        FailureCode::RepositoryConflict
    );
    {
        let mut mock = fixture.mock.lock().await;
        mock.repository = None;
        mock.reject_creation = true;
        assert_eq!(mock.generate_calls, 0);
    }
    let result = service.resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::CreationRejected);
    let saved = fixture.saved().await;
    let error = saved
        .get_document("provisioning")
        .unwrap()
        .get_document("error")
        .unwrap();
    assert_eq!(error.get_i32("httpStatus").unwrap(), 403);
    assert_eq!(error.get_str("requestId").unwrap(), "AB:42:CD");
    fixture.mock.lock().await.reject_creation = false;
    service.resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.finish(2).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn template_identity_mismatch_never_crosses_deployments() {
    let fixture = Fixture::new(Mock {
        template_source_id: Some(1494331159),
        ..Mock::default()
    })
    .await;
    let result = fixture.service().start(fixture.id).await.unwrap();
    let writes = fixture.mock.lock().await.generate_calls;
    fixture.finish(writes).await;
    assert_eq!(writes, 0);
    assert_eq!(failure(&result), FailureCode::TemplateUnavailable);
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn template_read_failures_preserve_the_number_and_preparing_checkpoint() {
    let fixture = Fixture::new(Mock::default()).await;
    let service = fixture.service();
    for (metadata_error, commit_error, request_id) in [
        (Some(StatusCode::FORBIDDEN), None, "AB:42:01"),
        (None, Some(StatusCode::NOT_FOUND), "AB:42:02"),
        (None, Some(StatusCode::TOO_MANY_REQUESTS), "AB:42:02"),
    ] {
        {
            let mut mock = fixture.mock.lock().await;
            mock.template_metadata_error = metadata_error;
            mock.template_commit_error = commit_error;
        }
        let status = service.resume(fixture.id).await.unwrap();
        assert_eq!(failure(&status), FailureCode::TemplateUnavailable);
        let saved = fixture.saved().await;
        assert_eq!(saved.get_str("problemId").unwrap(), NAME);
        assert_eq!(saved.get_str("stage").unwrap(), "failed");
        assert!(!saved.contains_key("repository"));
        let checkpoint = saved.get_document("provisioning").unwrap();
        assert_eq!(checkpoint.get_str("step").unwrap(), "preparing");
        assert!(!checkpoint.contains_key("intent"));
        let failure = checkpoint.get_document("error").unwrap();
        let expected = metadata_error.or(commit_error).unwrap();
        assert_eq!(
            failure.get_i32("httpStatus").unwrap(),
            i32::from(expected.as_u16())
        );
        assert_eq!(failure.get_str("requestId").unwrap(), request_id);
    }
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.generate_calls, 0);
        mock.template_commit_error = None;
    }
    // Resume after the mock installation's one-second Retry-After has elapsed.
    tokio::time::sleep(Duration::from_secs(1)).await;
    service.resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn new_repository_first_probe_waits_for_observed_readiness() {
    // The old schedule issued four initial reads at 0, 3.5, 5.25 and 6.8s for a 6s cold root.
    let fixture = Fixture::new(Mock {
        initial_tree_ready_after: Some(Duration::from_secs(6)),
        ..Mock::default()
    })
    .await;
    let started = Instant::now();
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    let state = fixture.mock.lock().await;
    // Other reads of main verify target creation and do not check the virgin root.
    assert_eq!(state.root_probe_reads, 1);
    assert!(started.elapsed() >= Duration::from_secs(6));
    drop(state);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn due_root_survives_restart_and_only_one_replica_probes() {
    let fixture = Fixture::new(Mock {
        initial_commit_errors: [StatusCode::CONFLICT, StatusCode::CONFLICT].into(),
        ..Mock::default()
    })
    .await;
    let pending = fixture.service().resume(fixture.id).await.unwrap();
    assert!(pending.error.is_none());
    let saved = fixture.saved().await;
    let checkpoint = saved.get_document("provisioning").unwrap();
    let probe = checkpoint.get_document("probe").unwrap();
    assert!(probe.get_datetime("dueAt").unwrap() > &DateTime::now());
    assert_eq!(probe.get_i32("conflicts").unwrap(), 1);
    assert_eq!(
        probe
            .get_document("lastConflict")
            .unwrap()
            .get_str("requestId")
            .unwrap(),
        "AB:42:1"
    );
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.service().process_due_initial_trees().await.unwrap();
    assert_eq!(fixture.mock.lock().await.initial_commit_reads, 1);
    fixture.expire_initial_probe().await;
    let first = fixture.service();
    let second = fixture.service();
    let (left, right) = tokio::join!(
        first.process_due_initial_trees(),
        second.process_due_initial_trees()
    );
    left.unwrap();
    right.unwrap();
    assert_eq!(fixture.mock.lock().await.initial_commit_reads, 2);
    fixture.expire_initial_probe().await;
    fixture.service().process_due_initial_trees().await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn root_conflicts_stop_across_restarts_and_allow_explicit_recovery() {
    let fixture = Fixture::new(Mock {
        initial_commit_errors: [StatusCode::CONFLICT; 4].into(),
        ..Mock::default()
    })
    .await;
    fixture.service().resume(fixture.id).await.unwrap();
    for _ in 0..3 {
        fixture.expire_initial_probe().await;
        fixture.service().process_due_initial_trees().await.unwrap();
    }
    let failed = fixture.saved().await;
    assert_eq!(failed.get_str("stage").unwrap(), "failed");
    assert_eq!(
        failed
            .get_document("provisioning")
            .unwrap()
            .get_document("error")
            .unwrap(),
        &doc! {"code":"initial_tree_unavailable","httpStatus":409,"requestId":"AB:42:4"}
    );
    fixture.service().process_due_initial_trees().await.unwrap();
    fixture.service().resume_paper(fixture.id).await.unwrap();
    assert_eq!(fixture.mock.lock().await.initial_commit_reads, 4);
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn old_verifying_checkpoint_recovers_and_non_conflicts_stop() {
    let fixture = Fixture::new(Mock {
        initial_commit_errors: [StatusCode::CONFLICT, StatusCode::BAD_GATEWAY].into(),
        ..Mock::default()
    })
    .await;
    fixture.service().resume(fixture.id).await.unwrap();
    // An existing publication from before durable scheduling has the repository ID and intent.
    fixture
        .collection
        .update_one(
            doc! {"_id":fixture.id},
            doc! {"$unset":{"provisioning.probe":""}},
        )
        .await
        .unwrap();
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::InitialTreeUnavailable);
    assert_eq!(
        fixture
            .saved()
            .await
            .get_document("provisioning")
            .unwrap()
            .get_document("error")
            .unwrap(),
        &doc! {"code":"initial_tree_unavailable","httpStatus":502,"requestId":"AB:42:2"}
    );
    fixture.service().process_due_initial_trees().await.unwrap();
    assert_eq!(fixture.mock.lock().await.initial_commit_reads, 2);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn initial_tree_and_repository_identity_are_verified_before_repository_is_recorded() {
    let fixture = Fixture::new(Mock {
        initial_tree_unavailable: true,
        ..Mock::default()
    })
    .await;
    let pending = fixture.service().resume(fixture.id).await.unwrap();
    assert!(pending.error.is_none());
    fixture.expire_initial_probe().await;
    let original = {
        let mut mock = fixture.mock.lock().await;
        let original = mock.repository.clone().unwrap();
        mock.repository.as_mut().unwrap()["id"] = json!(42);
        mock.initial_tree_unavailable = false;
        original
    };
    assert_eq!(
        failure(&fixture.service().resume(fixture.id).await.unwrap()),
        FailureCode::RepositoryConflict
    );
    {
        let mut mock = fixture.mock.lock().await;
        mock.repository = Some(original);
        mock.replace_tree = true;
    }
    assert_eq!(
        failure(&fixture.service().resume(fixture.id).await.unwrap()),
        FailureCode::InitialTreeMismatch
    );
    {
        let mut mock = fixture.mock.lock().await;
        mock.replace_tree = false;
        mock.has_parent = true;
    }
    assert_eq!(
        failure(&fixture.service().resume(fixture.id).await.unwrap()),
        FailureCode::InitialTreeMismatch
    );
    let saved = fixture.saved().await;
    assert_eq!(saved.get_str("stage").unwrap(), "failed");
    assert!(!saved.contains_key("repository"));
    fixture.mock.lock().await.has_parent = false;
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn uncertain_creation_will_not_adopt_an_unrelated_repository() {
    let fixture = Fixture::new(Mock {
        lose_response: true,
        ..Mock::default()
    })
    .await;
    assert_eq!(
        failure(&fixture.service().resume(fixture.id).await.unwrap()),
        FailureCode::CreationUnconfirmed
    );
    fixture.mock.lock().await.repository =
        Some(repository(NAME, 123, "different description", true));
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::RepositoryConflict);
    let saved = fixture.saved().await;
    assert!(!saved.contains_key("repository"));
    let progress = saved.get_document("provisioning").unwrap();
    assert_eq!(progress.get_str("step").unwrap(), "creating_repository");
    let marker = progress
        .get_document("intent")
        .unwrap()
        .get_str("description")
        .unwrap();
    let mut wrong_owner = repository(NAME, 123, marker, true);
    wrong_owner["owner"]["id"] = json!(43);
    fixture.mock.lock().await.repository = Some(wrong_owner);
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::RepositoryConflict);

    let mut wrong_template = repository(NAME, 123, marker, true);
    wrong_template["template_repository"]["id"] = json!(TEMPLATE_ID + 1);
    fixture.mock.lock().await.repository = Some(wrong_template);
    let result = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&result), FailureCode::RepositoryConflict);
    assert!(!fixture.saved().await.contains_key("repository"));
    fixture.finish(1).await;
}

#[path = "target.rs"]
pub(crate) mod target_tests;
