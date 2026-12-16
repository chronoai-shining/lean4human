use super::*;
use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use mongodb::bson::oid::ObjectId;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{oneshot, watch, Notify};
use tower::ServiceExt;

#[test]
fn verified_at_formats_object_id_seconds_in_utc() {
    for (prefix, expected) in [
        ("00000000", "1970-01-01T00:00:00Z"),
        ("38bc5d7f", "2000-02-29T23:59:59Z"),
        ("65dfc900", "2024-02-29T00:00:00Z"),
        ("6b169660", "2026-12-07T11:20:00Z"),
        ("ffffffff", "2106-02-07T06:28:15Z"),
    ] {
        let id = ObjectId::parse_str(format!("{prefix}1234567890abcdef")).unwrap();
        assert_eq!(verified_at(id), expected);
    }
}

#[test]
fn proof_merge_replay_requires_the_same_aged_unreported_lock() {
    let exact = ObjectId::parse_str("000000011234567890abcdef").unwrap();
    let archived = doc! {"id": exact, "base": "base", "head": "head"};
    let eligible_at = 1000 + RECEIPT_LEASE_MS;
    assert_eq!(
        replayable_merge_lock(&archived, true, true, eligible_at),
        Some(exact)
    );
    assert_eq!(
        replayable_merge_lock(&archived, true, true, eligible_at - 1),
        None
    );
    assert_eq!(
        replayable_merge_lock(&archived, true, false, eligible_at),
        None
    );
    assert_eq!(
        replayable_merge_lock(&archived, false, true, eligible_at),
        None
    );
    assert_eq!(
        replayable_merge_lock(&doc! {"id": "invalid"}, true, true, eligible_at),
        None
    );

    let mut reported = archived.clone();
    reported.insert("reportedSha", "expected-sha");
    assert_eq!(
        replayable_merge_lock(&reported, true, true, eligible_at),
        None
    );

    let mut replayed = archived;
    replayed.insert("replayedAt", DateTime::from_millis(eligible_at));
    assert_eq!(
        replayable_merge_lock(&replayed, true, true, eligible_at * 2),
        None
    );
}

const KEY: &str = "test-webhook-key";
const REPOSITORY_KEY: &str = "test-repository-webhook-key";
const REPOSITORY: &str = "9007199254740995";
const INSTALLATION: &str = "9007199254740993";
const RUN_ID: &str = "9007199254740997";
const AUTHOR: &str = "9007199254741001";
const BASELINE: &str = "1111111111111111111111111111111111111111";
const PROOF: &str = "2222222222222222222222222222222222222222";
const DISPROOF: &str = "3333333333333333333333333333333333333333";
const CANONICAL_ID: &str = "L4H-20261202-150401-7A3C-EveryEvenIntegerAboveTwoIsASumOfTwoPrimes";
const WORKFLOW: &str = include_str!("fixtures/proof-workflow.json");
const PULL: &str = include_str!("fixtures/proof-pull.json");
const RECEIPT_PROVIDER: &str = include_str!("fixtures/proof-receipt-provider.json");
const RECEIPT_TARGET: &str = "detlefs-a008365";
const TARGET_DIGEST: &str = "c40c9b0d14e28bd1e6bbf8c5876b3b0c8f408bed7b4be0438f966a1a72c89c4e";

fn verified_receipt_fixture() -> Document {
    doc! {
        "workflowRevision": receipt::ACCEPTED_REVISIONS[0],
        "checkerRevision": receipt::CHECKER,
        "checkSuiteNodeId": "CS_fixture",
        "artifactId": "123456",
        "artifactDigest": format!("sha256:{TARGET_DIGEST}"),
        "inputDigest": TARGET_DIGEST,
        "kernelLogSha256": TARGET_DIGEST,
    }
}

async fn app(settings: &Settings) -> App {
    Application::new(
        json!({"name":"Lean4Human", "permissionNamespace":"lean4human", "layout":"focus", "theme":"nyx"}),
        settings,
    )
    .await
    .unwrap()
}

fn webhook_request(body: &str, signature_body: &str) -> Request<Body> {
    signed_request(body, signature_body, KEY)
}

fn signed_request(body: &str, signature_body: &str, secret: &str) -> Request<Body> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let signature = hmac::sign(&key, signature_body.as_bytes());
    let signature = signature
        .as_ref()
        .iter()
        .fold(String::from("sha256="), |mut value, byte| {
            use std::fmt::Write;
            write!(value, "{byte:02x}").unwrap();
            value
        });
    Request::post("/api/github/webhook")
        .header("x-hub-signature-256", signature)
        .header("x-github-event", "workflow_run")
        .header(
            "x-github-delivery",
            "different-deliveries-may-reference-the-same-attempt",
        )
        .body(Body::from(body.to_owned()))
        .unwrap()
}

async fn status(app: &App, request: Request<Body>) -> StatusCode {
    router(app.clone())
        .await
        .unwrap()
        .oneshot(request)
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn signature_and_event_identity_are_checked_before_storage() {
    let app = app(&Settings::from([(
        "GITHUB_WEBHOOK_SECRET".into(),
        KEY.into(),
    )]))
    .await;
    assert_eq!(
        status(&app, webhook_request(WORKFLOW, "{}")).await,
        StatusCode::UNAUTHORIZED
    );
    let mut duplicate = webhook_request(WORKFLOW, WORKFLOW);
    let signature = duplicate.headers()["x-hub-signature-256"].clone();
    duplicate
        .headers_mut()
        .append("x-hub-signature-256", signature);
    assert_eq!(status(&app, duplicate).await, StatusCode::UNAUTHORIZED);
    let mut unrelated = webhook_request("{}", "{}");
    unrelated
        .headers_mut()
        .insert("x-github-event", "ping".parse().unwrap());
    assert_eq!(status(&app, unrelated).await, StatusCode::NO_CONTENT);

    for invalid_body in [
        "[]".to_owned(),
        WORKFLOW.replace("{ \"id\": 9007199254740993 }", "[9007199254740993]"),
        format!(
            r#"{{"unused":{}0{} }}"#,
            "[".repeat(MAX_WORKFLOW_DEPTH),
            "]".repeat(MAX_WORKFLOW_DEPTH)
        ),
        format!("{WORKFLOW}{{}}"),
        WORKFLOW.replace("\"completed\"", "42"),
        WORKFLOW.replace(
            "\"installation\": { \"id\": 9007199254740993 }",
            "\"installation\": null",
        ),
        WORKFLOW.replace("\"id\": 9007199254740993", "\"id\": \"9007199254740993\""),
        WORKFLOW.replace(
            "\"run_attempt\": 1",
            "\"run_attempt\": 1, \"run_attempt\": 2",
        ),
    ] {
        assert_eq!(
            status(&app, webhook_request(&invalid_body, "{}")).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(&app, webhook_request(&invalid_body, &invalid_body)).await,
            StatusCode::BAD_REQUEST
        );
    }
    let oversized = " ".repeat(25 * 1024 * 1024 + 1);
    assert_eq!(
        status(&app, webhook_request(&oversized, &oversized)).await,
        StatusCode::PAYLOAD_TOO_LARGE
    );

    let mut body: Value = serde_json::from_str(WORKFLOW).unwrap();
    body["workflow_run"]["repository"]["id"] = json!(7);
    let mismatch = body.to_string();
    assert_eq!(
        status(&app, webhook_request(&mismatch, &mismatch)).await,
        StatusCode::BAD_REQUEST
    );
    body["workflow_run"]["conclusion"] = json!("failure");
    let failure = body.to_string();
    assert_eq!(
        status(&app, webhook_request(&failure, &failure)).await,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn github_pull_author_comes_from_the_base_repository_and_survives_closed_pr() {
    let (base, mock) = mock_pull().await;
    let http = reqwest::Client::new();
    let endpoint = format!("{base}/pulls/25");
    let pull = checked_pull(&http, &endpoint, REPOSITORY, "25")
        .await
        .unwrap()
        .unwrap();
    let author = pull.attribution().unwrap();
    let created_at = pull.created_at;
    assert_eq!(
        (author.github_id.as_str(), author.login.as_str()),
        (AUTHOR, "fork-author")
    );
    assert_eq!(created_at.as_deref(), Some("2026-11-28T04:05:06Z"));
    assert!(checked_pull(&http, &endpoint, "87", "25")
        .await
        .unwrap()
        .is_none());
    assert!(checked_pull(&http, &endpoint, REPOSITORY, "26")
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        checked_pull(&http, &format!("{base}/missing"), REPOSITORY, "25")
            .await
            .err()
            .unwrap()
            .0
            .status(),
        Some(StatusCode::NOT_FOUND),
    );
    mock.abort();
    assert!(mock.await.unwrap_err().is_cancelled());
}

async fn mock_pull() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mock = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route(
                    "/pulls/25",
                    get(|| async { Json(serde_json::from_str::<Value>(PULL).unwrap()) }),
                )
                .route(
                    &format!("/repositories/{REPOSITORY}/pulls/25"),
                    get(|| async { Json(serde_json::from_str::<Value>(PULL).unwrap()) }),
                ),
        )
        .await
        .unwrap();
    });
    (base, mock)
}

fn mongo_settings() -> Settings {
    Settings::from([
        ("GITHUB_WEBHOOK_SECRET".into(), KEY.into()),
        (
            "GITHUB_REPOSITORY_WEBHOOK_SECRET".into(),
            REPOSITORY_KEY.into(),
        ),
        (
            "MONGODB_URI".into(),
            env::var("TEST_MONGODB_URI").expect("set TEST_MONGODB_URI"),
        ),
        (
            "MONGODB_DATABASE".into(),
            format!("lean4human_proof_test_{}", ObjectId::new()),
        ),
    ])
}

async fn read(app: &App, path: &str) -> (StatusCode, Value) {
    let (parts, body) = router(app.clone())
        .await
        .unwrap()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
        .into_parts();
    let bytes = to_bytes(body, 1 << 20).await.unwrap();
    (parts.status, serde_json::from_slice(&bytes).unwrap())
}

fn ready_problem(problem_id: &str) -> Document {
    doc! {
        "problemId": problem_id,
        "stage": "ready",
        "repository": {
            "id": REPOSITORY,
            "installationId": INSTALLATION,
            "url": format!("https://github.com/example/{problem_id}")
        },
        "target": { "id": "P", "digest": TARGET_DIGEST, "baselineSha": BASELINE }
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn signed_proof_completion_is_acknowledged_before_verification_and_drained_after_reopen() {
    let mut settings = crate::provisioning::tests::settings();
    settings.extend(mongo_settings());
    let draft_id = ObjectId::new();
    let (problem_id, problem_prefix) = crate::problem_ids::candidates(draft_id, "DetlefsA008365")
        .next()
        .unwrap();
    let slug = format!("lean4human/{problem_id}");
    let provider: Value = serde_json::from_str(&RECEIPT_PROVIDER.replace(
        "the-omega-institute/lean4human-prover-example-a008365",
        &slug,
    ))
    .unwrap();
    let run = &provider["attempt"];
    let run_id = run["id"].as_u64().unwrap();
    let repository_id = run["repository"]["id"].as_u64().unwrap();
    let baseline = run["pull_requests"][0]["base"]["sha"].as_str().unwrap();
    let digest = provider["registry"]["targets"][RECEIPT_TARGET]["target_digest"]
        .as_str()
        .unwrap();
    let run_path = format!("/repos/{slug}/actions/runs/{run_id}");
    let mut build = run.clone();
    build["id"] = json!(run_id + 1);
    build["workflow_id"] = json!(run["workflow_id"].as_u64().unwrap() + 1);
    build["path"] = json!(".github/workflows/build.yml");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let exact_attempt_requested = Arc::new(Notify::new());
    let failed_attempt_requested = Arc::new(AtomicBool::new(false));
    let failed_source_requested = Arc::new(AtomicBool::new(false));
    let (release, released) = watch::channel(false);
    let mut routes = Router::new()
        .route(
            "/app/installations/20/access_tokens",
            post(move |Json(body): Json<Value>| async move {
                assert_eq!(
                    body,
                    json!({
                        "repository_ids": [repository_id],
                        "permissions": {"actions": "read", "checks": "read", "contents": "read", "pull_requests": "read"}
                    })
                );
                (
                    StatusCode::CREATED,
                    Json(json!({"token": "mock-read-token"})),
                )
            }),
        )
        .route(
            &format!("{run_path}/attempts/1"),
            get({
                let response = run.clone();
                let requested = exact_attempt_requested.clone();
                move |headers: HeaderMap| async move {
                    assert_eq!(headers["authorization"], "Bearer mock-read-token");
                    requested.notify_one();
                    let mut released = released;
                    released.wait_for(|released| *released).await.unwrap();
                    Json(response)
                }
            }),
        )
        .route(
            &format!("{run_path}/attempts/2"),
            get({
                let mut response = run.clone();
                response["run_attempt"] = json!(2);
                response["conclusion"] = json!("failure");
                response["check_suite_node_id"] = json!("failed-attempt-suite");
                let requested = failed_attempt_requested.clone();
                move || async move {
                    requested.store(true, Ordering::Relaxed);
                    Json(response)
                }
            }),
        )
        .route(
            "/graphql",
            post({
                let suite = run["check_suite_node_id"].clone();
                let response = provider["source"].clone();
                let failed_source_requested = failed_source_requested.clone();
                move |Json(body): Json<Value>| async move {
                    if body["variables"]["suite"] == "failed-attempt-suite" {
                        failed_source_requested.store(true, Ordering::Relaxed);
                        return (StatusCode::NOT_FOUND, Json(Value::Null));
                    }
                    assert_eq!(body["variables"]["suite"], suite);
                    (StatusCode::OK, Json(response))
                }
            }),
        );
    for (path, response) in [
        (
            format!("/repos/{slug}/actions/runs/{}/attempts/1", run_id + 1),
            build.clone(),
        ),
        (
            format!("{run_path}/attempts/1/jobs"),
            provider["jobs"].clone(),
        ),
        (
            format!("{run_path}/artifacts"),
            json!({"total_count": 0, "artifacts": []}),
        ),
        (
            format!("/repositories/{repository_id}/contents/lean/targets.json"),
            provider["registry"].clone(),
        ),
    ] {
        routes = routes.route(&path, get(move || async move { Json(response) }));
    }
    let (stop, shutdown) = oneshot::channel();
    let mock = tokio::spawn(async move {
        axum::serve(listener, routes)
            .with_graceful_shutdown(async { shutdown.await.unwrap() })
            .await
            .unwrap();
    });

    let open = || async {
        let mut portal = app(&settings).await;
        Arc::get_mut(&mut portal)
            .unwrap()
            .problem_provisioner
            .set_test_origin(origin.clone());
        portal
    };
    let portal = open().await;
    portal
        .store
        .db
        .collection::<Document>("proofProblems")
        .insert_one(doc! {
            "_id": draft_id,
            "problemId": &problem_id,
            "problemIdPrefix": problem_prefix,
            "stage": "ready",
            "repository": {
                "id": repository_id.to_string(), "installationId": "20",
                "url": format!("https://github.com/{slug}")
            },
            "target": {"id": RECEIPT_TARGET, "digest": digest, "baselineSha": baseline}
        })
        .await
        .unwrap();
    let event = json!({
        "action": "completed", "installation": {"id": 20},
        "repository": {"id": repository_id}, "workflow_run": run
    });
    let body = event.to_string();
    let ack = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            biased;
            _ = exact_attempt_requested.notified() => panic!("webhook requested GitHub verification before acknowledging"),
            ack = status(&portal, webhook_request(&body, &body)) => ack,
        }
    })
    .await
    .expect("webhook acknowledgment while GitHub verification is gated");
    assert_eq!(ack, StatusCode::ACCEPTED);
    drop(portal);

    let reopened = open().await;
    let inbox = reopened.store.proof_attempts().await.unwrap();
    let saved = || async {
        inbox
            .find_one(doc! {"runId": run_id.to_string(), "runAttempt": 1_i64})
            .await
            .unwrap()
            .expect("the accepted signed attempt is durable")
    };
    let accepted = saved().await;
    assert_eq!(accepted.get_str("problemId").unwrap(), problem_id);
    assert!(!accepted.contains_key("receiptStatus"));
    let path = format!("/api/v1/problems/{problem_id}/proofs");
    let unproved = json!({"status":"unproved","proofs":[],"nextCursor":null});
    assert_eq!(
        read(&reopened, &path).await,
        (StatusCode::OK, unproved.clone())
    );

    let drain = crate::proofs::process_pending(&reopened);
    tokio::pin!(drain);
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            _ = exact_attempt_requested.notified() => {},
            _ = &mut drain => panic!("drain finished without looking up the exact accepted attempt"),
        }
    })
    .await
    .expect("reopened application requests the accepted attempt");
    release.send(true).unwrap();
    let processed = tokio::time::timeout(Duration::from_secs(15), drain)
        .await
        .expect("drain finishes after GitHub responds")
        .unwrap();
    assert_eq!(processed, 1);
    let checked = saved().await;
    // The verifier gets through the trusted run, workflow source and upload
    // checks, then persists the result of the empty artifact listing.
    assert_eq!(checked.get_str("receiptStatus").unwrap(), "unverified");
    assert_eq!(
        checked.get_str("receiptReason").unwrap(),
        "artifact_unavailable"
    );

    let mut duplicate = webhook_request(&body, &body);
    duplicate
        .headers_mut()
        .insert("x-github-delivery", "new-delivery".parse().unwrap());
    assert_eq!(status(&reopened, duplicate).await, StatusCode::ACCEPTED);
    assert_eq!(inbox.count_documents(doc! {}).await.unwrap(), 1);
    let redelivered = saved().await;

    let mut unrelated = event.clone();
    unrelated["repository"]["id"] = json!(42);
    unrelated["workflow_run"]["repository"]["id"] = json!(42);
    let unrelated = unrelated.to_string();
    assert_eq!(
        status(&reopened, webhook_request(&unrelated, &unrelated)).await,
        StatusCode::NO_CONTENT
    );
    let mut rerun = event;
    rerun["workflow_run"]["run_attempt"] = json!(2);
    rerun["workflow_run"]["conclusion"] = json!("failure");
    let failed = rerun.to_string();
    assert_eq!(
        status(&reopened, webhook_request(&failed, &failed)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(inbox.count_documents(doc! {}).await.unwrap(), 1);

    // A successful-looking delivery cannot overrule GitHub's failed exact rerun.
    rerun["workflow_run"]["conclusion"] = json!("success");
    let false_success = rerun.to_string();
    assert_eq!(
        status(&reopened, webhook_request(&false_success, &false_success)).await,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        inbox.count_documents(doc! {}).await.unwrap(),
        2,
        "a separate signed attempt has its own inbox entry"
    );
    let mut ordinary_build = json!({
        "action": "completed", "installation": {"id": 20},
        "repository": {"id": repository_id}, "workflow_run": build
    });
    // The provider identifies this ordinary build when the hook omits its path.
    ordinary_build["workflow_run"]
        .as_object_mut()
        .unwrap()
        .remove("path");
    let ordinary_build = ordinary_build.to_string();
    assert_eq!(
        status(&reopened, webhook_request(&ordinary_build, &ordinary_build)).await,
        StatusCode::ACCEPTED
    );
    tokio::time::timeout(
        Duration::from_secs(15),
        crate::proofs::process_pending(&reopened),
    )
    .await
    .expect("drain checks the rerun and ordinary build")
    .unwrap();
    assert!(failed_attempt_requested.load(Ordering::Relaxed));
    assert!(!failed_source_requested.load(Ordering::Relaxed));
    let build_result = inbox
        .find_one(doc! {"runId": (run_id + 1).to_string(), "runAttempt": 1_i64})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(build_result.get_str("receiptStatus").unwrap(), "unverified");
    assert_eq!(
        build_result.get_str("receiptReason").unwrap(),
        "independent_workflow_unavailable"
    );
    let rechecked = saved().await;
    for field in ["_id", "receivedAt", "receiptStatus", "receiptReason"] {
        assert_eq!(redelivered.get(field), checked.get(field), "{field}");
        assert_eq!(rechecked.get(field), checked.get(field), "{field}");
    }
    assert_eq!(read(&reopened, &path).await, (StatusCode::OK, unproved));
    assert_eq!(
        reopened
            .store
            .proof_records()
            .await
            .unwrap()
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );

    reopened.store.db.drop().await.unwrap();
    stop.send(()).unwrap();
    mock.await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn durable_intake_binds_installation_repository_target_and_exact_run_attempt() {
    let settings = mongo_settings();
    let portal = app(&settings).await;
    let mut retired = ready_problem(CANONICAL_ID);
    retired.remove("problemId");
    retired.insert("number", 1_i64);
    portal
        .store
        .db
        .collection::<Document>("proofProblems")
        .insert_one(retired)
        .await
        .unwrap();
    assert_eq!(
        status(&portal, webhook_request(WORKFLOW, WORKFLOW)).await,
        StatusCode::NO_CONTENT
    );
    portal
        .store
        .db
        .collection::<Document>("proofProblems")
        .insert_one(ready_problem(CANONICAL_ID))
        .await
        .unwrap();

    let mut wrong: Value = serde_json::from_str(WORKFLOW).unwrap();
    wrong["installation"]["id"] = json!(901);
    let wrong = wrong.to_string();
    assert_eq!(
        status(&portal, webhook_request(&wrong, &wrong)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        status(&portal, signed_request(&wrong, &wrong, REPOSITORY_KEY)).await,
        StatusCode::NO_CONTENT
    );

    let mut hook: Value = serde_json::from_str(WORKFLOW).unwrap();
    hook.as_object_mut().unwrap().remove("installation");
    let body = hook.to_string();
    assert_eq!(
        status(&portal, webhook_request(&body, &body)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        status(&portal, signed_request(&body, "{}", REPOSITORY_KEY)).await,
        StatusCode::UNAUTHORIZED
    );
    hook["repository"]["id"] = json!(42);
    hook["workflow_run"]["repository"]["id"] = json!(42);
    let unregistered = hook.to_string();
    assert_eq!(
        status(
            &portal,
            signed_request(&unregistered, &unregistered, REPOSITORY_KEY)
        )
        .await,
        StatusCode::NO_CONTENT
    );

    assert_eq!(
        status(&portal, signed_request(&body, &body, REPOSITORY_KEY)).await,
        StatusCode::ACCEPTED
    );
    let snapshot = portal
        .store
        .proof_attempts()
        .await
        .unwrap()
        .find_one(doc! {"runId": RUN_ID, "runAttempt": 1_i64})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.get_str("installationId").unwrap(), INSTALLATION);
    assert_eq!(
        status(&portal, signed_request(WORKFLOW, WORKFLOW, REPOSITORY_KEY)).await,
        StatusCode::ACCEPTED
    );

    let mut attempts = serde_json::from_str::<Value>(WORKFLOW).unwrap();
    let mut redelivery = webhook_request(WORKFLOW, WORKFLOW);
    redelivery
        .headers_mut()
        .insert("x-github-delivery", "new-delivery".parse().unwrap());
    let (first, second, third) = tokio::join!(
        status(&portal, webhook_request(WORKFLOW, WORKFLOW)),
        status(&portal, redelivery),
        status(&portal, signed_request(&body, &body, REPOSITORY_KEY))
    );
    assert_eq!(
        (first, second, third),
        (
            StatusCode::ACCEPTED,
            StatusCode::ACCEPTED,
            StatusCode::ACCEPTED
        )
    );

    attempts["workflow_run"]["run_attempt"] = json!(2);
    let retry = attempts.to_string();
    assert_eq!(
        status(&portal, webhook_request(&retry, &retry)).await,
        StatusCode::ACCEPTED
    );
    let reopened = app(&settings).await;
    let inbox = reopened.store.proof_attempts().await.unwrap();
    assert_eq!(inbox.count_documents(doc! {}).await.unwrap(), 2);
    let saved = inbox
        .find_one(doc! {"runId": RUN_ID, "runAttempt": 1_i64})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.get_str("installationId").unwrap(), INSTALLATION);
    assert_eq!(saved.get_str("repositoryId").unwrap(), REPOSITORY);
    assert_eq!(saved.get_str("problemId").unwrap(), CANONICAL_ID);
    assert!(!saved.contains_key("problemNumber"));
    assert_eq!(saved.get_str("targetId").unwrap(), "P");
    assert_eq!(saved.get_str("targetDigest").unwrap(), TARGET_DIGEST);
    assert_eq!(saved.get_str("baselineSha").unwrap(), BASELINE);
    assert_eq!(saved.get_str("workflowId").unwrap(), "9007199254740999");
    assert!(!saved.contains_key("sender"));
    assert!(!saved.contains_key("proofSha"));
    assert_eq!(
        read(
            &reopened,
            &format!("/api/v1/problems/{CANONICAL_ID}/proofs")
        )
        .await,
        (
            StatusCode::OK,
            json!({"status":"unproved","proofs":[],"nextCursor":null})
        )
    );

    portal.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn replicas_deduplicate_signed_deliveries_when_attempt_two_arrives_first() {
    let settings = mongo_settings();
    let left = app(&settings).await;
    let right = app(&settings).await;
    left.store
        .problems_with_decisions()
        .insert_one(ready_problem(CANONICAL_ID))
        .await
        .unwrap();
    let inbox = left.store.proof_attempts().await.unwrap();
    let mut event: Value = serde_json::from_str(WORKFLOW).unwrap();
    for (attempt, expected_records) in [(2_i64, 1_u64), (1, 2)] {
        event["workflow_run"]["run_attempt"] = json!(attempt);
        let body = event.to_string();
        let delivery = |replica: &str| {
            let mut request = webhook_request(&body, &body);
            request.headers_mut().insert(
                "x-github-delivery",
                format!("delivery-{attempt}-{replica}").parse().unwrap(),
            );
            request
        };
        let (a, b) = tokio::join!(
            status(&left, delivery("left")),
            status(&right, delivery("right"))
        );
        assert_eq!((a, b), (StatusCode::ACCEPTED, StatusCode::ACCEPTED));
        assert_eq!(
            inbox.count_documents(doc! {}).await.unwrap(),
            expected_records
        );
    }
    for attempt in [1_i64, 2] {
        let filter = doc! {
            "repositoryId": REPOSITORY, "problemId": CANONICAL_ID,
            "runId": RUN_ID, "runAttempt": attempt, "receiptPublished": {"$ne": true}
        };
        assert_eq!(inbox.count_documents(filter).await.unwrap(), 1);
    }
    left.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn history_keeps_verified_commit_and_author_and_hides_unready_or_wrong_target() {
    let app = app(&mongo_settings()).await;
    let ready = ready_problem(CANONICAL_ID);
    let draft_id = CANONICAL_ID.replace("7A3C", "7A3D");
    let mut draft = ready_problem(&draft_id);
    draft.insert("stage", "draft");
    app.store
        .db
        .collection::<Document>("proofProblems")
        .insert_many([ready.clone(), draft])
        .await
        .unwrap();

    // Seed a portal-owned record after the future provider boundary. This test
    // supplies no inbound receipt and makes no claim about the template CI.
    let mut verified = Registration::read(&ready).unwrap().proof_filter();
    verified.extend(doc! {
        "verdict": "proved",
        "proofSha": PROOF,
        "runId": RUN_ID,
        "runAttempt": 1_i64,
        "pullRequestNumber": "25",
        "author": { "githubId": AUTHOR, "login": "fork-author" },
        "receiptEvidence": verified_receipt_fixture(),
    });
    app.store.proof_records().await.unwrap();
    let records = app.store.db.collection::<Document>("proofRecords");
    records.insert_one(&verified).await.unwrap();
    assert!(records.insert_one(&verified).await.is_err());

    let mut stale = verified.clone();
    stale.insert("targetDigest", "f".repeat(64));
    records.insert_one(stale).await.unwrap();

    let mut failed: Value = serde_json::from_str(WORKFLOW).unwrap();
    failed["workflow_run"]["conclusion"] = json!("failure");
    failed["workflow_run"]["run_attempt"] = json!(2);
    let failed = failed.to_string();
    assert_eq!(
        status(&app, webhook_request(&failed, &failed)).await,
        StatusCode::NO_CONTENT
    );

    let path = format!("/api/v1/problems/{CANONICAL_ID}/proofs");
    let (status, history) = read(&app, &path).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history["status"], "proved");
    assert_eq!(history["proofs"].as_array().unwrap().len(), 1);
    let proof = &history["proofs"][0];
    assert_eq!(proof["verdict"], "proved");
    assert_eq!(proof["proofSha"], PROOF);
    assert_eq!(
        proof["runUrl"],
        format!("https://github.com/example/{CANONICAL_ID}/actions/runs/{RUN_ID}/attempts/1")
    );
    assert_eq!(
        proof["pullRequestUrl"],
        format!("https://github.com/example/{CANONICAL_ID}/pull/25")
    );
    assert_eq!(proof["author"]["githubId"], AUTHOR);
    assert_eq!(proof["author"]["login"], "fork-author");
    for retired in ["1", "L4H-000001"] {
        assert_eq!(
            read(&app, &format!("/api/v1/problems/{retired}/proofs"))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }

    let (_, final_page) = read(&app, &format!("{path}?after={PROOF}")).await;
    assert_eq!(
        final_page,
        json!({"status":"proved","proofs":[],"nextCursor":null})
    );
    assert_eq!(
        read(&app, &format!("/api/v1/problems/{draft_id}/proofs"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn canonical_history_deduplicates_verified_runs_for_the_pinned_target() {
    let settings = mongo_settings();
    let portal = app(&settings).await;
    let mut ready = ready_problem(CANONICAL_ID);
    ready.extend(doc! {"title":"Test proposition","statement":"True","source":"","assumptions":"","leanStatement":"True"});
    let target = ready.get_document_mut("target").unwrap();
    target.insert("sourcePath", "Target.lean");
    target.insert("proofPath", "Proof.lean");
    let mut draft = ready.clone();
    let draft_id = CANONICAL_ID.replace("7A3C", "7A3D");
    draft.insert("problemId", &draft_id);
    draft.insert("stage", "draft");
    portal
        .store
        .db
        .collection::<Document>("proofProblems")
        .insert_many([ready.clone(), draft])
        .await
        .unwrap();
    let binding = Registration::read(&ready).unwrap().proof_filter();
    let mut topic_receipt = verified_receipt_fixture();
    topic_receipt.insert("workflowKind", receipt::TOPIC_SOURCE);
    topic_receipt.insert("workflowRevision", BASELINE);
    topic_receipt.insert("checkerRevision", provisioning::RUN_UPSTREAM_CHECKER);
    let evidence = doc! {
        "problemId": CANONICAL_ID,
        "proofSha": DISPROOF, "verdict": "disproved", "runId": RUN_ID, "runAttempt": 1_i64,
        "pullRequestNumber": "25", "author": {"githubId": AUTHOR, "login": "fork-author"},
        "receiptEvidence": topic_receipt, "trureturingRevision": PROOF,
    };
    let mut malformed = binding.clone();
    malformed.extend(evidence.clone());
    malformed.remove("problemId");
    malformed.insert("proofSha", "4444444444444444444444444444444444444444");
    malformed.remove("runAttempt");
    let mut wrong_installation = binding.clone();
    wrong_installation.extend(evidence.clone());
    wrong_installation.remove("problemId");
    wrong_installation.insert("proofSha", "5555555555555555555555555555555555555555");
    wrong_installation.insert("installationId", "123");
    let mut unknown_checker = binding.clone();
    unknown_checker.extend(evidence.clone());
    unknown_checker.insert("proofSha", PROOF);
    unknown_checker
        .get_document_mut("receiptEvidence")
        .unwrap()
        .insert("checkerRevision", BASELINE);
    let mut legacy_with_upstream = binding.clone();
    legacy_with_upstream.extend(evidence.clone());
    legacy_with_upstream.insert("proofSha", "6666666666666666666666666666666666666666");
    legacy_with_upstream
        .get_document_mut("receiptEvidence")
        .unwrap()
        .insert("checkerRevision", provisioning::FORK_CHECKER);
    let mut unresolved_upstream = binding.clone();
    unresolved_upstream.extend(evidence.clone());
    unresolved_upstream.insert("proofSha", "7777777777777777777777777777777777777777");
    unresolved_upstream.insert("trureturingRevision", "dev");
    let records = portal.store.db.collection::<Document>("proofRecords");
    records
        .insert_many([
            malformed,
            wrong_installation,
            unknown_checker,
            legacy_with_upstream,
            unresolved_upstream,
        ])
        .await
        .unwrap();

    let path = format!("/api/v1/problems/{CANONICAL_ID}/proofs");
    assert_eq!(read(&portal, &path).await.1["status"], "unproved");
    for missing in [CANONICAL_ID.replace("Every", "every"), draft_id] {
        assert_eq!(
            read(&portal, &format!("/api/v1/problems/{missing}/proofs"))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }

    assert!(portal
        .store
        .insert_verified_proof(binding.clone(), evidence.clone())
        .await
        .unwrap());
    let mut retry = evidence.clone();
    retry.insert("runAttempt", 2_i64);
    retry.insert("trureturingRevision", DISPROOF);
    assert!(!portal
        .store
        .insert_verified_proof(binding.clone(), retry)
        .await
        .unwrap());
    let mut opposite = evidence;
    opposite.insert("verdict", "proved");
    let _ = portal.store.insert_verified_proof(binding, opposite).await;

    let reopened = app(&settings).await;
    let (code, history) = read(&reopened, &path).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(history["status"], "disproved");
    assert_eq!(history["proofs"].as_array().unwrap().len(), 1);
    assert_eq!(history["proofs"][0]["verdict"], "disproved");
    assert_eq!(history["proofs"][0]["runAttempt"], 1);
    assert_eq!(history["proofs"][0]["trureturingRevision"], PROOF);
    let (_, detail) = read(&reopened, &format!("/api/v1/problems/{CANONICAL_ID}")).await;
    assert_eq!(detail["disproofs"][0]["trureturingRevision"], PROOF);
    assert!(detail.get("inscription").is_none());
    assert_eq!(history["proofs"][0]["author"]["githubId"], AUTHOR);

    let (_, page) = read(&reopened, &format!("{path}?after={PROOF}")).await;
    assert_eq!(page, history);
    let (_, page) = read(&reopened, &format!("{path}?after={DISPROOF}")).await;
    assert_eq!(
        page,
        json!({"status":"disproved","proofs":[],"nextCursor":null})
    );
    portal.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn detail_pages_cite_the_library_declarations_from_the_receipt() {
    let portal = app(&mongo_settings()).await;
    let mut ready = ready_problem(CANONICAL_ID);
    ready.extend(doc! {"title":"Test proposition","statement":"True","source":"","assumptions":"","leanStatement":"True"});
    let target = ready.get_document_mut("target").unwrap();
    target.insert("sourcePath", "Target.lean");
    target.insert("proofPath", "Proof.lean");
    portal
        .store
        .db
        .collection::<Document>("proofProblems")
        .insert_one(&ready)
        .await
        .unwrap();
    let binding = Registration::read(&ready).unwrap().proof_filter();
    let mut topic_receipt = verified_receipt_fixture();
    topic_receipt.insert("workflowKind", receipt::TOPIC_SOURCE);
    topic_receipt.insert("workflowRevision", BASELINE);
    topic_receipt.insert("checkerRevision", provisioning::RUN_UPSTREAM_CHECKER);
    // The receipt's compiler report, as the proof workflow emits it.
    let library_use = json!({
        "libraries": [
            {"name":"trureturing","revision":BASELINE,"url":"https://github.com/the-omega-institute/trureturing"},
            {"name":"omegamath","revision":DISPROOF,"url":"https://github.com/the-omega-institute/omegamath"}
        ],
        "declarations": [
            {"library":"omegamath","module":"OmegaMath.Algebra.Group.Basic","name":"OmegaMath.groupLemma"},
            {"library":"trureturing","module":"D5.S3.Arith.Divisors.DimitrovPairSumC2","name":"D5.S3.Arith.Divisors.DimitrovPairSumC2.result"}
        ],
        "total": 2,
        "complete": true
    });
    let evidence = |proof_sha: &str, run_id: &str| {
        doc! {
            "problemId": CANONICAL_ID,
            "proofSha": proof_sha, "verdict": "proved", "runId": run_id, "runAttempt": 1_i64,
            "pullRequestNumber": "25", "author": {"githubId": AUTHOR, "login": "fork-author"},
            "receiptEvidence": topic_receipt.clone(), "trureturingRevision": BASELINE,
        }
    };
    let mut cited = evidence(PROOF, RUN_ID);
    cited.insert(
        "libraryUse",
        mongodb::bson::serialize_to_bson(&library_use).unwrap(),
    );
    let uncited = evidence(DISPROOF, "9007199254740998");
    let malformed_sha = "4444444444444444444444444444444444444444";
    let mut malformed = evidence(malformed_sha, "9007199254740999");
    malformed.insert("libraryUse", doc! {"declarations": "unlisted"});
    for record in [cited, uncited, malformed] {
        let _ = portal
            .store
            .insert_verified_proof(binding.clone(), record)
            .await
            .unwrap();
    }

    let (code, history) = read(&portal, &format!("/api/v1/problems/{CANONICAL_ID}/proofs")).await;
    assert_eq!(code, StatusCode::OK);
    let (_, detail) = read(&portal, &format!("/api/v1/problems/{CANONICAL_ID}")).await;
    // The history page lists the same proofs without their reports.
    let listed = history["proofs"].as_array().unwrap();
    assert_eq!(listed.len(), 3);
    assert!(
        listed
            .iter()
            .all(|proof| proof.get("libraryUse").is_none()
                && proof["trureturingRevision"] == BASELINE)
    );
    {
        let proofs = detail["proofs"].as_array().unwrap();
        assert_eq!(proofs.len(), 3);
        let by_sha = |sha: &str| {
            proofs
                .iter()
                .find(|proof| proof["proofSha"] == sha)
                .unwrap()
        };
        assert_eq!(by_sha(PROOF)["libraryUse"], library_use);
        assert_eq!(by_sha(PROOF)["trureturingRevision"], BASELINE);
        for sha in [DISPROOF, malformed_sha] {
            let proof = by_sha(sha);
            assert!(proof.get("libraryUse").is_none());
            assert_eq!(proof["trureturingRevision"], BASELINE);
            assert_eq!(proof["author"]["githubId"], AUTHOR);
        }
    }
    portal.store.db.drop().await.unwrap();
}

// Measures the evidence pages at the checker's cap: every stored proof lists 64 declarations.
// Detail pages return them 20 proofs at a time. History pages of 50 leave them out.
#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn worst_case_library_reports_keep_evidence_pages_within_budget() {
    const PROOFS: usize = 50;
    const READERS: usize = 8;
    const READS: usize = 25;
    let portal = app(&mongo_settings()).await;
    let plain_id = CANONICAL_ID.replace("7A3C", "7A3D");
    let mut topic_receipt = verified_receipt_fixture();
    topic_receipt.insert("workflowKind", receipt::TOPIC_SOURCE);
    topic_receipt.insert("workflowRevision", BASELINE);
    topic_receipt.insert("checkerRevision", provisioning::RUN_UPSTREAM_CHECKER);
    let declarations: Vec<Value> = (0..64)
        .map(|n| {
            let module = format!("D5.S3.{}{n:02}", "M".repeat(52));
            json!({"library":"trureturing","name":format!("{module}.{}", "d".repeat(39)),"module":module})
        })
        .collect();
    assert!(declarations
        .iter()
        .all(|d| d["module"].as_str().unwrap().len() == 60
            && d["name"].as_str().unwrap().len() == 100));
    let library_use = json!({
        "libraries": [
            {"name":"trureturing","revision":BASELINE,"url":"https://github.com/the-omega-institute/trureturing"},
            {"name":"omegamath","revision":DISPROOF,"url":"https://github.com/the-omega-institute/omegamath"}
        ],
        "declarations": declarations, "total": 64, "complete": true
    });
    for (problem_id, repository, cited) in [
        (CANONICAL_ID, REPOSITORY, true),
        (&plain_id, "9007199254740996", false),
    ] {
        let mut ready = ready_problem(problem_id);
        ready.extend(doc! {"title":"Test proposition","statement":"True","source":"","assumptions":"","leanStatement":"True"});
        ready
            .get_document_mut("repository")
            .unwrap()
            .insert("id", repository);
        let target = ready.get_document_mut("target").unwrap();
        target.insert("sourcePath", "Target.lean");
        target.insert("proofPath", "Proof.lean");
        portal
            .store
            .db
            .collection::<Document>("proofProblems")
            .insert_one(&ready)
            .await
            .unwrap();
        let binding = Registration::read(&ready).unwrap().proof_filter();
        for n in 0..PROOFS {
            let mut record = doc! {
                "problemId": problem_id,
                "proofSha": format!("{:040x}", n + 1), "verdict": "proved",
                "runId": (9007199254750000_u64 + n as u64).to_string(), "runAttempt": 1_i64,
                "pullRequestNumber": "25", "author": {"githubId": AUTHOR, "login": "fork-author"},
                "receiptEvidence": topic_receipt.clone(), "trureturingRevision": BASELINE,
            };
            if cited {
                record.insert(
                    "libraryUse",
                    mongodb::bson::serialize_to_bson(&library_use).unwrap(),
                );
            }
            let _ = portal
                .store
                .insert_verified_proof(binding.clone(), record)
                .await
                .unwrap();
        }
    }

    let routes = router(portal.clone()).await.unwrap();
    let mut report = Vec::new();
    let mut measured = Vec::new();
    for (problem_id, cited) in [(CANONICAL_ID, true), (plain_id.as_str(), false)] {
        // Each API replica admits 64 detail reads a second, so detail is read in three
        // one-second windows of 64. The history route has no per-second count.
        for (page, suffix, limit, reads, windows) in [
            ("history", "/proofs", 64 << 10, READS, 1),
            ("detail", "", 512 << 10, 8, 3),
        ] {
            let path = format!("/api/v1/problems/{problem_id}{suffix}");
            let mut elapsed = Vec::new();
            let mut body = None;
            for _ in 0..windows {
                if page == "detail" {
                    tokio::time::sleep(Duration::from_millis(1100)).await;
                }
                let readers: Vec<_> = (0..READERS)
                    .map(|_| {
                        let (routes, path) = (routes.clone(), path.clone());
                        tokio::spawn(async move {
                            let mut samples = Vec::with_capacity(reads);
                            for _ in 0..reads {
                                let start = std::time::Instant::now();
                                let response = routes
                                    .clone()
                                    .oneshot(Request::get(&path).body(Body::empty()).unwrap())
                                    .await
                                    .unwrap();
                                assert_eq!(response.status(), StatusCode::OK);
                                let body = to_bytes(response.into_body(), 4 << 20).await.unwrap();
                                samples.push((start.elapsed(), body));
                            }
                            samples
                        })
                    })
                    .collect();
                for reader in readers {
                    for (time, bytes) in reader.await.unwrap() {
                        elapsed.push(time);
                        body = Some(bytes);
                    }
                }
            }
            elapsed.sort();
            let p95 = elapsed[elapsed.len() * 95 / 100 - 1];
            let body = body.unwrap();
            let json: Value = serde_json::from_slice(&body).unwrap();
            let proofs = json["proofs"].as_array().unwrap();
            assert_eq!(proofs.len(), if page == "history" { PROOFS } else { 20 });
            assert!(proofs.iter().all(|proof| {
                proof["libraryUse"]["declarations"]
                    .as_array()
                    .map_or(0, Vec::len)
                    == if cited && page == "detail" { 64 } else { 0 }
            }));
            report.push(format!(
                "{page} cited={cited}: {} requests, {} bytes, median {:?}, p95 {:?}, max {:?}",
                elapsed.len(),
                body.len(),
                elapsed[elapsed.len() / 2],
                p95,
                elapsed[elapsed.len() - 1]
            ));
            measured.push((page, cited, body.len(), limit));
        }
    }
    eprintln!(
        "in-process Axum, {PROOFS} proofs per problem, {READERS} concurrent readers: {report:#?}"
    );
    portal.store.db.drop().await.unwrap();
    // CI runs the database fixtures together, so the timings above are read from an isolated run.
    for (page, cited, bytes, limit) in measured {
        assert!(bytes <= limit, "{page} cited={cited} body is {bytes} bytes");
    }
}

// Catalog rows carry one inscription per problem. Declarations stay on the evidence pages.
#[test]
fn inscriptions_omit_the_library_declarations_of_their_record() {
    let row: AcceptedProofRow = mongodb::bson::deserialize_from_document(doc! {
        "_id": ObjectId::new(),
        "verdict": "proved", "proofSha": PROOF, "runId": RUN_ID, "runAttempt": 1_i64,
        "pullRequestNumber": "25", "trureturingRevision": BASELINE,
        "libraryUse": {
            "libraries": [{"name":"trureturing","revision":BASELINE}],
            "declarations": [{"library":"trureturing","module":"D5.Example","name":"D5.Example.result"}],
            "total": 1_i64,
            "complete": true
        },
    })
    .unwrap();
    assert!(row.record.library_use.is_some());
    let repository = url::Url::parse("https://github.com/example/topic").unwrap();
    let inscription = serde_json::to_value(row.into_inscription(&repository)).unwrap();
    assert_eq!(inscription["proofSha"], PROOF);
    assert_eq!(inscription["trureturingRevision"], BASELINE);
    assert!(inscription.get("libraryUse").is_none());
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn competing_authors_keep_one_decision_and_both_citations_after_cross_replica_replay() {
    let settings = mongo_settings();
    let left = app(&settings).await;
    let right = app(&settings).await;
    let ready = ready_problem(CANONICAL_ID);
    let binding = Registration::read(&ready).unwrap().proof_filter();
    let problems = left.store.problems_with_decisions();
    problems.insert_one(ready).await.unwrap();
    let records = left
        .store
        .proof_records()
        .await
        .unwrap()
        .clone_with_type::<Document>();
    let citation = |sha: &str, run: &str, number: &str, author: &str, login: &str| {
        doc! {
            "problemId": CANONICAL_ID, "proofSha": sha, "verdict": "proved",
            "runId": run, "runAttempt": 1_i64, "pullRequestNumber": number,
            "author": {"githubId": author, "login": login}, "receiptEvidence": verified_receipt_fixture()
        }
    };
    let alice = citation(PROOF, RUN_ID, "25", AUTHOR, "alice");
    let bob = citation(
        "4444444444444444444444444444444444444444",
        "9007199254740998",
        "26",
        "9007199254741002",
        "bob",
    );
    let (a, b) = tokio::join!(
        left.store
            .insert_verified_proof(binding.clone(), alice.clone()),
        right
            .store
            .insert_verified_proof(binding.clone(), bob.clone())
    );
    assert_ne!(a.unwrap(), b.unwrap());
    let decision = || problems.find_one(doc! {"problemId": CANONICAL_ID});
    let before = decision()
        .await
        .unwrap()
        .unwrap()
        .get_object_id("proofDecision")
        .unwrap();
    assert_eq!(records.count_documents(doc! {}).await.unwrap(), 2);
    assert_eq!(
        records
            .count_documents(doc! {"_id": before, "problemId": CANONICAL_ID})
            .await
            .unwrap(),
        1
    );

    let (a, b) = tokio::join!(
        right
            .store
            .insert_verified_proof(binding.clone(), alice.clone()),
        left.store.insert_verified_proof(binding, bob.clone())
    );
    assert!(!a.unwrap());
    assert!(!b.unwrap());
    assert_eq!(
        decision()
            .await
            .unwrap()
            .unwrap()
            .get_object_id("proofDecision")
            .unwrap(),
        before
    );
    assert_eq!(records.count_documents(doc! {}).await.unwrap(), 2);
    let (code, history) = read(&right, &format!("/api/v1/problems/{CANONICAL_ID}/proofs")).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(history["status"], "proved");
    let proofs = history["proofs"].as_array().unwrap();
    assert_eq!(proofs.len(), 2);
    for evidence in [alice, bob] {
        let sha = evidence.get_str("proofSha").unwrap();
        let author = evidence.get_document("author").unwrap();
        let proof = proofs.iter().find(|p| p["proofSha"] == sha).unwrap();
        assert_eq!(
            proof["author"]["githubId"],
            author.get_str("githubId").unwrap()
        );
        assert_eq!(proof["author"]["login"], author.get_str("login").unwrap());
    }
    left.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn first_durable_citation_wins_after_interrupted_decision() {
    for ((first_sha, first_verdict), (second_sha, second_verdict)) in [
        ((PROOF, "proved"), (DISPROOF, "disproved")),
        ((DISPROOF, "disproved"), (PROOF, "proved")),
    ] {
        check_interrupted_decision(first_sha, first_verdict, second_sha, second_verdict).await;
    }
}

async fn check_interrupted_decision(
    first_sha: &str,
    first_verdict: &str,
    second_sha: &str,
    second_verdict: &str,
) {
    let settings = mongo_settings();
    let portal = app(&settings).await;
    let ready = ready_problem(CANONICAL_ID);
    let binding = Registration::read(&ready).unwrap().proof_filter();
    let problems = portal.store.problems_with_decisions();
    problems.insert_one(ready).await.unwrap();
    let first = doc! {
        "problemId": CANONICAL_ID,
        "proofSha": first_sha, "verdict": first_verdict, "runId": RUN_ID, "runAttempt": 1_i64,
        "pullRequestNumber": "25", "author": {"githubId": AUTHOR, "login": "fork-author"},
        "receiptEvidence": verified_receipt_fixture(),
    };
    let records = portal
        .store
        .proof_records()
        .await
        .unwrap()
        .clone_with_type::<Document>();
    let mut saved = binding.clone();
    saved.extend(first.clone());
    let mut wrong_problem = saved.clone();
    wrong_problem.insert("problemId", CANONICAL_ID.replace("7A3C", "7A3D"));
    wrong_problem.insert("proofSha", "4444444444444444444444444444444444444444");
    let mut unverified = saved.clone();
    unverified.remove("receiptEvidence");
    unverified.insert("proofSha", "5555555555555555555555555555555555555555");
    // Simulate interruption after the durable citation write. ObjectId order
    // can differ from write order across primaries, so give it a later ID.
    let first_id = ObjectId::from_bytes([u8::MAX; 12]);
    saved.insert("_id", first_id);
    records
        .insert_many([wrong_problem, unverified, saved])
        .await
        .unwrap();

    let reopened = app(&settings).await;
    let path = format!("/api/v1/problems/{CANONICAL_ID}/proofs");
    assert_eq!(
        read(&reopened, &path).await,
        (
            StatusCode::OK,
            json!({"status":"unproved","proofs":[],"nextCursor":null})
        )
    );
    let mut second = first.clone();
    second.insert("proofSha", second_sha);
    second.insert("verdict", second_verdict);
    second.insert("runId", "9007199254740998");

    // Reject the competitor's upsert with a duplicate _id. Recovery must have
    // published the first citation before attempting that write.
    let mut blocked = second.clone();
    blocked.insert("_id", first_id);
    let error = reopened
        .store
        .insert_verified_proof(binding.clone(), blocked)
        .await
        .unwrap_err();
    assert_eq!(error.0, StatusCode::SERVICE_UNAVAILABLE);
    let problem = problems
        .find_one(doc! {"problemId": CANONICAL_ID})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(problem.get_object_id("proofDecision").unwrap(), first_id);

    // Simulate the next crash just after a valid competitor is durably inserted.
    let mut competitor = binding.clone();
    competitor.extend(second.clone());
    competitor.insert("_id", ObjectId::from_bytes([0; 12]));
    records.insert_one(competitor).await.unwrap();
    drop(reopened);

    let reopened = app(&settings).await;
    reopened
        .store
        .insert_verified_proof(binding.clone(), second)
        .await
        .unwrap();
    reopened
        .store
        .insert_verified_proof(binding, first)
        .await
        .unwrap();
    let (status, history) = read(&reopened, &path).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history["status"], first_verdict);
    assert_eq!(history["proofs"].as_array().unwrap().len(), 2);
    let problem = problems
        .find_one(doc! {"problemId": CANONICAL_ID})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(problem.get_object_id("proofDecision").unwrap(), first_id);
    portal.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn attribution_can_arrive_later_without_changing_proof_identity() {
    let mut portal = app(&mongo_settings()).await;
    // Route any public github.com connection through an observed socket. The local
    // API used by the recovery worker remains directly reachable by this client.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = format!("http://{}", listener.local_addr().unwrap());
    let attempted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let attempts = attempted.clone();
    let (stop, mut stopped) = oneshot::channel::<()>();
    let observer = tokio::spawn(async move {
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    drop(accepted.unwrap());
                    attempts.fetch_add(1, Ordering::Relaxed);
                }
                _ = &mut stopped => break,
            }
        }
    });
    Arc::get_mut(&mut portal).unwrap().http = reqwest::Client::builder()
        .proxy(reqwest::Proxy::custom(move |url| {
            (url.host_str() == Some("api.github.com")).then(|| proxy.clone())
        }))
        .build()
        .unwrap();
    let mut problem = ready_problem(CANONICAL_ID);
    problem.insert("_id", ObjectId::new());
    portal
        .store
        .problems()
        .await
        .unwrap()
        .insert_one(&problem)
        .await
        .unwrap();
    let registration = Registration::read(&problem).unwrap();
    let mut binding = registration.proof_filter();
    binding.insert("problemId", CANONICAL_ID);
    portal
        .store
        .insert_verified_proof(
            binding.clone(),
            doc! {
                "problemId":CANONICAL_ID,"verdict":"proved","proofSha":PROOF,"runId":RUN_ID,"runAttempt":1_i64,
                "pullRequestNumber":"25","receiptEvidence":verified_receipt_fixture()
            },
        )
        .await
        .unwrap();
    let id = portal
        .store
        .db
        .collection::<Document>("proofRecords")
        .find_one(binding.clone())
        .await
        .unwrap()
        .unwrap()
        .get_object_id("_id")
        .unwrap();
    problems::public_evidence::publish(
        portal.store.problems().await.unwrap(),
        doc! {"problemId":CANONICAL_ID},
        doc! {"$set":{"acceptedSolution":{"proofId":id,"mergeSha":DISPROOF}}},
        ReturnDocument::After,
    )
    .await
    .unwrap()
    .unwrap();
    let path = format!("/api/v1/problems/{CANONICAL_ID}/proofs");
    let before = futures_util::future::join_all((0..8).map(|_| read(&portal, &path))).await;
    assert!(before
        .iter()
        .all(|(status, body)| *status == StatusCode::OK && body["proofs"][0]["author"].is_null()));
    assert_eq!(attempted.load(Ordering::Relaxed), 0);
    let (base, mock) = mock_pull().await;
    let now = DateTime::now();
    recover_pr_attributions(&portal, &format!("{base}/missing"), now)
        .await
        .unwrap();
    recover_pr_attributions(&portal, &base, now).await.unwrap();
    assert!(read(&portal, &path).await.1["proofs"][0]["author"].is_null());
    let later = DateTime::from_millis(now.timestamp_millis() + AUTHOR_RETRY_MS);
    recover_pr_attributions(&portal, &base, later)
        .await
        .unwrap();
    let history = read(&portal, &path).await.1;
    assert_eq!(history["proofs"][0]["proofSha"], PROOF);
    assert_eq!(history["proofs"][0]["author"]["githubId"], AUTHOR);
    assert_eq!(
        history["proofs"][0]["pullRequestCreatedAt"],
        "2026-11-28T04:05:06Z"
    );
    let refreshed = portal
        .store
        .problems()
        .await
        .unwrap()
        .find_one(doc! {"problemId":CANONICAL_ID})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        refreshed
            .get_document("publicEvidence")
            .unwrap()
            .get_document("acceptedProof")
            .unwrap()
            .get_document("author")
            .unwrap()
            .get_str("githubId")
            .unwrap(),
        AUTHOR
    );
    mock.abort();
    assert!(mock.await.unwrap_err().is_cancelled());
    stop.send(()).unwrap();
    observer.await.unwrap();
    assert_eq!(attempted.load(Ordering::Relaxed), 0);
    portal.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn recovery_fills_only_missing_dates_once_per_verified_pr() {
    use std::sync::atomic::AtomicUsize;
    let app = app(&mongo_settings()).await;
    let registration = Registration::read(&ready_problem(CANONICAL_ID)).unwrap();
    let records = app
        .store
        .proof_records()
        .await
        .unwrap()
        .clone_with_type::<Document>();
    let row = |index: u32, pr: &str| {
        let mut row = registration.proof_filter();
        row.extend(doc! {
            "_id": ObjectId::new(), "verdict": "proved", "proofSha": format!("{index:040x}"),
            "runId": RUN_ID, "runAttempt": 1_i64, "pullRequestNumber": pr,
            "author": {"githubId": AUTHOR, "login": "original-login"},
            "receiptEvidence": verified_receipt_fixture(),
        });
        row
    };
    let mut proof = row(1, "25");
    proof.remove("author");
    let mut disproof = row(2, "25");
    disproof.insert("verdict", "disproved");
    let mut dated = row(3, "25");
    dated.insert("pullRequestCreatedAt", "2026-12-01T00:00:00Z");
    let mut unverified = row(4, "25");
    unverified.remove("receiptEvidence");
    let mismatched = row(5, "26");
    let original = [proof, disproof, dated, unverified, mismatched];
    records.insert_many(original.iter()).await.unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let routes = Router::new().route(
        &format!("/repositories/{REPOSITORY}/pulls/{{number}}"),
        get({
            let calls = calls.clone();
            move |axum::extract::Path(number): axum::extract::Path<String>| async move {
                calls.fetch_add(1, Ordering::Relaxed);
                if number == "27" {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        [("retry-after", "7200")],
                        Json(json!({})),
                    );
                }
                (
                    StatusCode::OK,
                    [("retry-after", "0")],
                    Json(serde_json::from_str::<Value>(PULL).unwrap()),
                )
            }
        }),
    );
    let mock = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let now = DateTime::now();
    let (a, b) = tokio::join!(
        recover_pr_attributions(&app, &origin, now),
        recover_pr_attributions(&app, &origin, now)
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    for (i, mut expected) in original.into_iter().enumerate() {
        if i < 2 {
            expected.insert("pullRequestCreatedAt", "2026-11-28T04:05:06Z");
        }
        if i == 0 {
            expected.insert("author", doc! {"githubId":AUTHOR,"login":"fork-author"});
        }
        if i == 4 {
            expected.insert(
                "authorRetryAt",
                DateTime::from_millis(now.timestamp_millis() + AUTHOR_RETRY_MS),
            );
        }
        let actual = records
            .find_one(doc! {"_id": expected.get("_id").unwrap()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(actual, expected);
    }
    recover_pr_attributions(&app, &origin, now).await.unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    recover_pr_attributions(
        &app,
        &origin,
        DateTime::from_millis(now.timestamp_millis() + AUTHOR_RETRY_MS),
    )
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 3); // only the previously mismatched PR is still missing
    records.insert_one(row(6, "27")).await.unwrap();
    for periods in [2, 3] {
        recover_pr_attributions(
            &app,
            &origin,
            DateTime::from_millis(now.timestamp_millis() + periods * AUTHOR_RETRY_MS),
        )
        .await
        .unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 4);
    }
    mock.abort();
    assert!(mock.await.unwrap_err().is_cancelled());
    app.store.db.drop().await.unwrap();
}

#[test]
fn receipt_window_accepts_only_complete_safe_suffixes() {
    use crate::runtime_policy::receipt_window;
    for (n, len) in [
        (0, 0),
        (1, 1),
        (127, 127),
        (128, 128),
        (500, 128),
        (9007199254740991, 128),
    ] {
        assert!(receipt_window(n, len, true));
        assert!(!receipt_window(n, len, false));
        assert!(!receipt_window(n, len + 1, true));
        if len > 0 {
            assert!(!receipt_window(n, len - 1, true));
        }
    }
    assert!(!receipt_window(9007199254740992, 128, true));
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn receipt_window_survives_missed_notices_and_skips_unpublished_problems() {
    use crate::live::receipts::changed;
    use crate::test_http::public_stats::{snapshot, visible, Replica};
    use tokio::time::Instant;
    let settings = mongo_settings();
    let writer = app(&settings).await;
    let peer = app(&settings).await;
    // Finish the catalog's initial receipt reconciliation before inserting
    // synthetic evidence without the underlying proof records.
    writer.hot_problems.wait_for_startup().await;
    peer.hot_problems.wait_for_startup().await;
    let other = CANONICAL_ID.replace("7A3C", "7A3D");
    let draft = CANONICAL_ID.replace("7A3C", "7A3E");
    let mut rows = vec![];
    for id in [CANONICAL_ID, &other, &draft] {
        let mut row = ready_problem(id);
        row.insert("publicEvidence", doc! {"version":1_i64,"status":"proved"});
        if id == draft {
            row.insert("stage", "draft");
        }
        rows.push(row);
    }
    writer
        .store
        .problems()
        .await
        .unwrap()
        .insert_many(rows)
        .await
        .unwrap();
    changed(&writer, &draft).await;
    changed(&writer, &other).await;
    changed(&peer, &other).await;
    for _ in 0..64 {
        tokio::join!(changed(&writer, CANONICAL_ID), changed(&peer, CANONICAL_ID));
    }
    let restarted = Replica::start(app(&settings).await).await;
    let mut stream = restarted.subscribe("/api/v1/problems/receipts/live").await;
    let frame = visible(
        Instant::now(),
        "receipt window after offline burst",
        snapshot(&mut stream, |v| v["sequence"].is_number()),
    )
    .await;
    assert_eq!(frame["sequence"], 130);
    assert_eq!(frame["problemIds"], json!(vec![CANONICAL_ID; 128]));
    let prior_epoch = frame["epoch"].clone();
    writer
        .store
        .db
        .collection::<Document>("publicReceiptChanges")
        .drop()
        .await
        .unwrap();
    let mut reset = restarted.subscribe("/api/v1/problems/receipts/live").await;
    let fresh = visible(
        Instant::now(),
        "receipt epoch reset",
        snapshot(&mut reset, |_| true),
    )
    .await;
    assert_eq!(fresh["sequence"], 0);
    assert_ne!(fresh["epoch"], prior_epoch);
    assert_eq!(fresh["problemIds"], json!([]));
    // No Redis and no new subscriptions. This write cannot wake the reader.
    changed(&writer, &other).await;
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(25)).await;
    tokio::time::resume();
    let recovered = visible(
        Instant::now(),
        "missed receipt notification",
        snapshot(&mut reset, |_| true),
    )
    .await;
    assert_eq!(
        recovered,
        json!({"epoch":fresh["epoch"], "sequence":1, "problemIds":[other]})
    );
    reset.close(None).await.unwrap();
    stream.close(None).await.unwrap();
    restarted.stop().await;
    writer.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn shared_stats_decision_and_first_solution_reach_remote_readers() {
    use crate::test_http::public_stats::{enable_redis, hot_read, snapshot, visible, Replica};
    use tokio::time::Instant;
    let mut settings = mongo_settings();
    enable_redis(&mut settings);
    let writer = app(&settings).await;
    let mut problem = ready_problem(CANONICAL_ID);
    problem.extend(doc! {
        "_id": ObjectId::new(), "title": "A conjecture",
        "tags": [{"category":"form","key":"conjecture","en":"Conjecture","zh":"猜想"}]
    });
    writer
        .store
        .problems()
        .await
        .unwrap()
        .insert_one(&problem)
        .await
        .unwrap();
    let (a, b, c) = tokio::join!(
        Replica::start(writer.clone()),
        async { Replica::start(app(&settings).await).await },
        async { Replica::start(app(&settings).await).await }
    );
    let mut ledger = b.subscribe("/api/v1/problems/overview/live").await;
    let path = "/api/v1/problems/receipts/live";
    let mut receipts = b.subscribe(path).await;
    let empty = visible(
        Instant::now(),
        "initial receipt window",
        snapshot(&mut receipts, |v| v["sequence"] == 0),
    )
    .await;
    assert_eq!(empty["problemIds"], json!([]));
    let mut board = c.subscribe("/api/v1/leaderboard/live").await;
    let mut hot = c.subscribe("/api/v1/problems/hot/live?locale=en").await;
    visible(Instant::now(), "initial proof views", async {
        tokio::join!(
            snapshot(&mut ledger, |v| v["unprovedProblems"] == 1),
            snapshot(&mut board, |v| v["entries"] == json!([])),
            hot_read(&mut hot, |rows| rows
                .iter()
                .any(|p| p["problemId"] == CANONICAL_ID))
        );
    })
    .await;
    let registration = Registration::read(&problem).unwrap();
    let run = receipt::Attempt {
        registration: &registration,
        slug: CANONICAL_ID,
        repository: REPOSITORY.parse().unwrap(),
        run: RUN_ID.parse().unwrap(),
        attempt: 1,
    };
    let citation = doc! {
        "verdict":"proved","proofSha":PROOF,"runId":RUN_ID,"runAttempt":1_i64,
        "pullRequestNumber":"25","author":{"githubId":AUTHOR,"login":"solver"},
        "receiptEvidence": verified_receipt_fixture(),
    };
    let start = Instant::now();
    publish_receipt(&writer, &run, citation.clone())
        .await
        .unwrap();
    let first = visible(
        start,
        "receipt A -> B",
        snapshot(&mut receipts, |v| v["sequence"] == 1),
    )
    .await;
    assert_eq!(
        first,
        json!({"epoch":empty["epoch"], "sequence":1,"problemIds":[CANONICAL_ID]})
    );
    let committed = Instant::now();
    tokio::join!(
        visible(
            committed,
            "proof -> ledger B",
            snapshot(&mut ledger, |v| v["provedProblems"] == 1
                && v["unprovedProblems"] == 0)
        ),
        visible(
            committed,
            "proof -> hot C",
            hot_read(&mut hot, |r| r.is_empty())
        )
    );
    let accepted = receipt::FirstSolution {
        owner: AUTHOR.into(),
        number: 25,
        head: PROOF.into(),
        merge: DISPROOF.into(),
    };
    registration
        .save_first_solution(&writer, &problem, &accepted)
        .await
        .unwrap();
    visible(
        Instant::now(),
        "acceptance A -> B",
        snapshot(&mut receipts, |v| v["sequence"] == 2),
    )
    .await;
    let committed = Instant::now();
    tokio::join!(
        visible(
            committed,
            "inscription -> ledger B",
            snapshot(&mut ledger, |v| v["inscribedDiscoverers"] == 1)
        ),
        visible(
            committed,
            "inscription -> board C",
            snapshot(&mut board, |v| v["openResolutions"][0]["githubId"]
                == AUTHOR
                && v["openResolutions"][0]["count"] == 1
                && v["recentHighlights"][0]["problemId"] == CANONICAL_ID)
        )
    );
    receipts.close(None).await.unwrap();
    let mut later = citation.clone();
    later.insert("proofSha", "f".repeat(40));
    later.insert("verdict", "disproved");
    let start = Instant::now();
    publish_receipt(&writer, &run, later).await.unwrap();
    let mut resumed = c.subscribe(path).await;
    let latest = visible(
        start,
        "follow-up A -> reconnected C",
        snapshot(&mut resumed, |v| v["sequence"] == 3),
    )
    .await;
    assert_eq!(latest["epoch"], empty["epoch"]);
    assert_eq!(
        latest["problemIds"],
        json!([CANONICAL_ID, CANONICAL_ID, CANONICAL_ID])
    );
    resumed.close(None).await.unwrap();
    publish_receipt(&writer, &run, citation).await.unwrap();
    registration
        .save_first_solution(&writer, &problem, &accepted)
        .await
        .unwrap();
    board.close(None).await.unwrap();
    let mut reconnected = b.subscribe("/api/v1/leaderboard/live").await;
    visible(
        Instant::now(),
        "reconnect B after duplicate receipt",
        snapshot(&mut reconnected, |v| {
            v["totals"]["acceptedSolutions"] == 1
                && v["recentHighlights"]
                    .as_array()
                    .is_some_and(|a| a.len() == 1)
        }),
    )
    .await;
    hot.close(None).await.unwrap();
    ledger.close(None).await.unwrap();
    reconnected.close(None).await.unwrap();
    tokio::join!(a.stop(), b.stop(), c.stop());
    writer.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_evidence_repairs_interrupted_writes_and_serializes_competing_replicas() {
    use crate::problems::public_evidence::{backfill, rebuild_one, reconcile, repair_attributions};
    let settings = mongo_settings();
    let first = store::Store::new(&settings).await.unwrap();
    let second = store::Store::new(&settings).await.unwrap();
    let catalog = first.problems_with_decisions();
    let records = first.durable_collection(store::PROOF_RECORDS);
    let problem = ready_problem(CANONICAL_ID);
    let binding = Registration::read(&problem).unwrap().proof_filter();
    let identifier = doc! {"problemId":CANONICAL_ID};
    catalog.insert_one(&problem).await.unwrap();
    let read_row = || catalog.find_one(identifier.clone());
    backfill(&first).await.unwrap();
    let initial = read_row().await.unwrap().unwrap();
    assert_eq!(
        initial.get_document("publicEvidence").unwrap(),
        &doc! {"status":"unproved","version":1_i64}
    );

    let citation = doc! {"problemId":CANONICAL_ID,"proofSha":PROOF,"verdict":"proved",
    "runId":RUN_ID,"runAttempt":1_i64,"pullRequestNumber":"25",
    "author":{"githubId":AUTHOR,"login":"solver"},"receiptEvidence":verified_receipt_fixture()};
    // Simulate losing the process immediately after archiving a scoped receipt.
    // Its decision and public state must both wait for the recovered publication.
    let mut archived = binding.clone();
    archived.extend(citation.clone());
    let id = records
        .insert_one(archived)
        .await
        .unwrap()
        .inserted_id
        .as_object_id()
        .unwrap();
    reconcile(&second).await.unwrap();
    let waiting = read_row().await.unwrap().unwrap();
    assert_eq!(
        waiting.get_document("publicEvidence").unwrap(),
        initial.get_document("publicEvidence").unwrap()
    );
    assert!(!waiting.contains_key("proofDecision"));

    let (left, right) = tokio::join!(
        first.insert_verified_proof(binding.clone(), citation.clone()),
        second.insert_verified_proof(binding.clone(), citation.clone()),
    );
    assert_ne!(left.unwrap(), right.unwrap());
    let published = read_row().await.unwrap().unwrap();
    assert_eq!(published.get_object_id("proofDecision").unwrap(), id);
    assert_eq!(
        published.get_document("publicEvidence").unwrap(),
        &doc! {"status":"proved","version":2_i64}
    );
    assert!(!second
        .insert_verified_proof(binding, citation)
        .await
        .unwrap());
    let replayed = read_row().await.unwrap().unwrap();
    assert_eq!(
        published.get_document("publicEvidence").unwrap(),
        replayed.get_document("publicEvidence").unwrap()
    );

    // A first-solution writer may already have read the old author while its
    // pointer is still absent. Recovery fences that snapshot before clearing the marker.
    records
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{
            "author.login":"before-acceptance","catalogAttributionPending":ObjectId::new()}},
        )
        .await
        .unwrap();
    repair_attributions(&second, doc! {}).await.unwrap();
    assert_eq!(
        catalog
            .update_one(
                doc! {"problemId":CANONICAL_ID,
                "publicEvidenceFence":replayed.get_object_id("publicEvidenceFence").unwrap()},
                doc! {"$set":{"publicEvidence.status":"unproved"}},
            )
            .await
            .unwrap()
            .matched_count,
        0
    );
    crate::problems::public_evidence::publish(
        &catalog,
        identifier.clone(),
        doc! {"$set":{"acceptedSolution":{"proofId":id,"mergeSha":DISPROOF}}},
        mongodb::options::ReturnDocument::After,
    )
    .await
    .unwrap()
    .unwrap();
    let accepted = read_row().await.unwrap().unwrap();
    let evidence = accepted.get_document("publicEvidence").unwrap();
    assert_eq!(evidence.get_i64("version").unwrap(), 3);
    assert_eq!(
        evidence
            .get_document("acceptedProof")
            .unwrap()
            .get_str("mergeSha")
            .unwrap(),
        DISPROOF
    );

    // Attribution and its durable pending marker have committed, but no summary
    // update happened. A second process consumes that marker after restart.
    let token = ObjectId::new();
    records
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{
            "author.login":"renamed","catalogAttributionPending":token}},
        )
        .await
        .unwrap();
    repair_attributions(&second, doc! {}).await.unwrap();
    let repaired = read_row().await.unwrap().unwrap();
    let evidence = repaired.get_document("publicEvidence").unwrap();
    assert_eq!(evidence.get_i64("version").unwrap(), 4);
    assert_eq!(
        evidence
            .get_document("acceptedProof")
            .unwrap()
            .get_document("author")
            .unwrap()
            .get_str("login")
            .unwrap(),
        "renamed"
    );
    assert!(!records
        .find_one(doc! {"_id":id})
        .await
        .unwrap()
        .unwrap()
        .contains_key("catalogAttributionPending"));
    reconcile(&first).await.unwrap();
    let checked = read_row().await.unwrap().unwrap();
    assert_eq!(checked.get_document("publicEvidence").unwrap(), evidence);
    // A previously evaluated writer must retry even when the new reconciliation
    // observed exactly the bytes already visible to readers.
    assert_eq!(
        catalog
            .update_one(
                doc! {"problemId":CANONICAL_ID,
                "publicEvidenceFence":repaired.get_object_id("publicEvidenceFence").unwrap()},
                doc! {"$set":{"publicEvidence.status":"unproved"}},
            )
            .await
            .unwrap()
            .matched_count,
        0
    );

    catalog
        .update_one(identifier, doc! {"$set":{"stage":"deleted"}})
        .await
        .unwrap();
    assert!(!rebuild_one(&second, CANONICAL_ID).await.unwrap());
    first.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn first_direct_reader_reconciles_a_stale_row_from_the_writer_rollout() {
    let settings = mongo_settings();
    let store = store::Store::new(&settings).await.unwrap();
    let catalog = store.problems_with_decisions();
    let id = doc! {"problemId": CANONICAL_ID};
    let mut problem = ready_problem(CANONICAL_ID);
    // A compatible writer published this revision. An older replica subsequently
    // left its receipt pointer without matching evidence before it stopped.
    problem.insert("publicEvidence", doc! {"version":4_i64,"status":"proved"});
    catalog.insert_one(problem).await.unwrap();

    let first = problems::PublicProblems::default();
    first.evidence_collection(&store).await.unwrap();
    let row = catalog.find_one(id.clone()).await.unwrap().unwrap();
    assert_eq!(
        row.get_document("publicEvidence").unwrap(),
        &doc! {"status":"unproved", "version":5_i64}
    );
    let fence = row.get_object_id("publicEvidenceFence").unwrap();

    // A later replica must open the already migrated data without republishing it.
    let second = problems::PublicProblems::default();
    second.evidence_collection(&store).await.unwrap();
    let confirmed = catalog.find_one(id).await.unwrap().unwrap();
    assert_eq!(
        confirmed.get_object_id("publicEvidenceFence").unwrap(),
        fence
    );
    store.db.drop().await.unwrap();
}
