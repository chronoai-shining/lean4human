//! Two API processes use the production private swarm and one MongoDB placement.
use super::{file, ReadSession, Repository};
use crate::{
    paper_dispatch::tests::Peer,
    provisioning::{file_reads::ReadScope, tests::settings},
    Application,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::get,
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use mongodb::bson::{doc, oid::ObjectId, DateTime, Document};
use serde_json::{json, Value};
use std::{io::BufRead, sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};
use tracing_subscriber::prelude::*;

const TEST: &str = "provisioning::target::cluster_tests::two_replicas_share_one_pinned_get";
const LEN: usize = 1_125_000;

async fn peer(database: &str, origin: &str) {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .without_time()
                .with_ansi(false)
                .with_filter(tracing_subscriber::filter::filter_fn(|m| {
                    m.target().ends_with("provisioning::file_reads")
                })),
        )
        .init();
    let mut env = settings();
    env.insert("MONGODB_DATABASE".into(), database.into());
    env.insert(
        "MONGODB_URI".into(),
        std::env::var("TEST_MONGODB_URI").unwrap(),
    );
    let config =
        json!({"name":"Files","permissionNamespace":"fixture","layout":"focus","theme":"nyx"});
    let mut app = Application::new(config, &env).await.unwrap();
    Arc::get_mut(&mut app)
        .unwrap()
        .problem_provisioner
        .set_test_origin(origin.parse().unwrap());
    let github = app.problem_provisioner.github.as_ref().unwrap();
    let routes = github.file_routes.as_ref().unwrap();
    let local = matches!(
        routes.owner().await.unwrap(),
        crate::file_routing::FileOwner::Local(_)
    );
    println!("PEER {local}");
    // The two child processes have independent tokens and ReadSessions.
    let token = format!("private-test-token-{}", std::process::id());
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        if line == "stop" {
            break;
        }
        let parts: Vec<_> = line.split(' ').collect();
        let [scope, name, revision] = parts.as_slice() else {
            panic!("invalid test command")
        };
        let scope = match *scope {
            "evidence" => ReadScope::Evidence(7),
            "target" => ReadScope::Target(7),
            _ => panic!("scope"),
        };
        let reader = ReadSession::new(github, token.clone(), scope);
        let repo: Repository = serde_json::from_value(json!({
            "id":7,"owner":{"id":4,"login":"editor"},"full_name":"editor/paper","private":false,"default_branch":"main"
        })).unwrap();
        let result = file(&reader, &repo, name, revision).await;
        let response = match result {
            Ok(bytes) => json!({"len":bytes.len(),"valid":bytes.iter().all(|byte| *byte == 255)}),
            Err(err) => json!({"error":err.code}),
        };
        println!("RESULT {response}");
    }
    app.problem_provisioner.shutdown().await.unwrap();
    app.actor_network.shutdown().await;
    let client = app.store.db.client().clone();
    drop(app);
    client.shutdown().immediate(true).await;
}

struct Request {
    name: String,
    release: oneshot::Sender<bool>,
}

async fn upstream(
    State(sender): State<mpsc::UnboundedSender<Request>>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Json<Value> {
    assert!(headers["authorization"]
        .to_str()
        .unwrap()
        .starts_with("Bearer private-test-token-"));
    let (release, wait) = oneshot::channel();
    sender
        .send(Request {
            name: name.clone(),
            release,
        })
        .unwrap();
    let valid = tokio::time::timeout(Duration::from_secs(6), wait)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false);
    let bytes = vec![255; if name == "large" { LEN } else { 3 }];
    Json(
        json!({"type":"file","path":name,"encoding":"base64","content":STANDARD.encode(&bytes),
        "size":if valid {bytes.len()} else {0}}),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires TEST_MONGODB_URI"]
async fn two_replicas_share_one_pinned_get() {
    if let Ok(origin) = std::env::var("L4H_FILE_TEST_ORIGIN") {
        return peer(&std::env::var("L4H_DISPATCH_TEST_PEER").unwrap(), &origin).await;
    }
    tokio::time::timeout(Duration::from_secs(150), exercise())
        .await
        .expect("two-replica file acceptance deadline");
}

async fn exercise() {
    let db_name = format!("file_reads_{}", ObjectId::new().to_hex());
    let client = mongodb::Client::with_uri_str(std::env::var("TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let (send, mut requests) = mpsc::unbounded_channel();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}/", listener.local_addr().unwrap());
    let mock = Router::new()
        .route("/repos/editor/paper/contents/{name}", get(upstream))
        .with_state(send);
    let server = tokio::spawn(async move { axum::serve(listener, mock).await });
    let env = [("L4H_FILE_TEST_ORIGIN", origin.as_str())];
    let mut host = Peer::start_with(&db_name, TEST, &env);
    let mut other = Peer::start_with(&db_name, TEST, &env);
    let sha = "a".repeat(40);

    for (host_fetches, valid) in [(false, true), (true, true), (false, false)] {
        let command = format!("target large {sha}");
        if host_fetches {
            host.send(&command)
        } else {
            other.send(&command)
        }
        let request = requests.recv().await.unwrap();
        assert_eq!(request.name, "large");
        if host_fetches {
            other.send(&command)
        } else {
            host.send(&command)
        }
        host.read("github_pinned_file_joined");
        request.release.send(valid).unwrap();
        let expected = if valid {
            json!({"len":LEN,"valid":true})
        } else {
            json!({"error":"target_read_unavailable"})
        };
        assert_eq!(host.result(), expected);
        assert_eq!(other.result(), expected);
        assert!(requests.try_recv().is_err());
    }

    // An uncontended remote fetch also serves a later, separate ReadSession.
    let repeat = format!("target reusable {sha}");
    other.send(&repeat);
    let first = requests.recv().await.unwrap();
    assert_eq!(first.name, "reusable");
    first.release.send(true).unwrap();
    assert_eq!(other.result(), json!({"len":3,"valid":true}));
    host.send(&repeat);
    assert_eq!(host.result(), json!({"len":3,"valid":true}));
    assert!(requests.try_recv().is_err());

    let retry = format!("target retry {sha}");
    other.send(&retry);
    requests.recv().await.unwrap().release.send(false).unwrap();
    assert_eq!(other.result(), json!({"error":"target_read_unavailable"}));
    host.send(&retry);
    requests.recv().await.unwrap().release.send(true).unwrap();
    assert_eq!(host.result(), json!({"len":3,"valid":true}));

    // Each comparison starts with separate files so neither exact key is warm.
    for (left, right) in [
        (
            format!("target scope {sha}"),
            format!("evidence scope {sha}"),
        ),
        (
            format!("target revision {sha}"),
            format!("target revision {}", "b".repeat(40)),
        ),
        (
            format!("target path {sha}"),
            format!("target different {sha}"),
        ),
        (
            "target small main".to_owned(),
            "target small main".to_owned(),
        ),
    ] {
        host.send(&left);
        other.send(&right);
        let one = requests.recv().await.unwrap();
        let two = tokio::time::timeout(Duration::from_secs(5), requests.recv())
            .await
            .unwrap()
            .unwrap();
        one.release.send(true).unwrap();
        two.release.send(true).unwrap();
        assert_eq!(host.result(), json!({"len":3,"valid":true}));
        assert_eq!(other.result(), json!({"len":3,"valid":true}));
    }
    // Kill the holder during a GET: messages after its loss must not issue
    // another GET while the recorded lease is valid. Advancing the fixture's
    // persisted expiry exercises takeover without a two-minute wall-clock wait.
    let command = format!("target takeover {sha}");
    host.send(&command);
    let active = requests.recv().await.unwrap();
    host.crash();
    let _ = active.release.send(true);
    other.send(&command);
    let failure = other.read("github_pinned_file_read_failed");
    assert!(
        failure.contains(r#"stage="peer_connection""#)
            || failure.contains(r#"stage="begin_transport""#),
        "{failure}"
    );
    assert!(failure.contains(r#"path=takeover"#), "{failure}");
    assert_eq!(other.result(), json!({"error":"target_read_unavailable"}));
    assert!(requests.try_recv().is_err());
    let directory = client
        .database(&db_name)
        .collection::<Document>("githubFileOwners");
    let original = directory.find_one(doc! {}).await.unwrap().unwrap();
    let old_holder = original
        .get_document("placement")
        .unwrap()
        .get_str("incarnation")
        .unwrap();
    assert!(original.get_datetime("until").unwrap() > &DateTime::now());
    let expired = directory
        .update_one(
            doc! {"_id": original.get("_id").unwrap(),"placement.incarnation":old_holder},
            doc! {"$set":{"until":DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    assert_eq!(expired.modified_count, 1);
    other.send(&command);
    requests.recv().await.unwrap().release.send(true).unwrap();
    assert_eq!(other.result(), json!({"len":3,"valid":true}));
    let successor = directory.find_one(doc! {}).await.unwrap().unwrap();
    assert_ne!(
        successor
            .get_document("placement")
            .unwrap()
            .get_str("incarnation")
            .unwrap(),
        old_holder
    );
    other.stop();
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
    client.database(&db_name).drop().await.unwrap();
    client.shutdown().await;
}

#[tokio::test]
async fn workspace_inputs_share_one_query_and_retry_only_validated_bytes() {
    use crate::provisioning::{github::GitHub, VerifiedRepository};
    use axum::{extract::Query, routing::post};
    use ring::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    #[derive(Default)]
    struct Counts {
        mode: AtomicUsize,
        queries: AtomicUsize,
        contents: AtomicUsize,
    }
    let counts = Arc::new(Counts::default());
    let answers = format!("repository: {}\r\n", super::TEMPLATE);
    fn registry() -> String {
        json!({"schema":"mathesis.paper-targets.v1","repository":super::TEMPLATE,
            "branch":"main","auto_merge":false,"allow_solution_updates":false,
            "harness_revision":super::CHECKER,"environment":{},"targets":{}})
        .to_string()
    }
    let mock = Router::new()
        .route("/graphql", post({
            let counts = counts.clone();
            let answers = answers.clone();
            move |headers: HeaderMap, Json(body): Json<Value>| {
                let counts = counts.clone();
                let answers = answers.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer scoped");
                    assert!(body["query"].as_str().unwrap().contains("object(oid:$revision)"));
                    let vars = &body["variables"];
                    assert_eq!(vars["owner"], "editor");
                    assert_eq!(vars["name"], "paper");
                    assert_eq!(vars["file0"], super::REGISTRY);
                    assert_eq!(vars["file1"], super::ANSWERS[0]);
                    assert_eq!(vars["file2"], super::ANSWERS[1]);
                    counts.queries.fetch_add(1, SeqCst);
                    let mode = counts.mode.load(SeqCst);
                    let diagnostics = [("x-github-request-id", "ABCD:1234")];
                    if mode == 4 {
                        return (diagnostics, Json(json!({"errors":[{"type":"FORBIDDEN"}]})));
                    }
                    let mut registry = registry();
                    let mut answers = answers;
                    if mode == 5 {
                        registry = registry.replace(super::TEMPLATE, "editor/paper");
                        answers = "repository: editor/paper\r\n".to_owned();
                    }
                    let mut commit = json!({"oid":if mode == 3 { json!("wrong") } else { vars["revision"].clone() }});
                    let mut files = vec![("file0", &registry), ("file1", &answers), ("file2", &answers)];
                    let guide = String::from("Guide\n");
                    if vars.get("file3").is_some() {
                        assert_eq!(vars["file3"], super::MANUSCRIPT);
                        files.push(("file3", &guide));
                    }
                    for (key,text) in files {
                        let oid = digest(&SHA1_FOR_LEGACY_USE_ONLY,format!("blob {}\0{text}",text.len()).as_bytes());
                        commit[key] = json!({"path":vars[key],"mode":33188,"object":{
                            "oid":oid.as_ref().iter().map(|b|format!("{b:02x}")).collect::<String>(),
                            "byteSize":text.len(),"text":text,"isBinary":false,"isTruncated":(mode == 1 && key == "file2") || mode >= 6
                        }});
                    }
                    (diagnostics, Json(json!({"data":{"repository":{"fullDatabaseId":if mode == 2 {"8"} else {"7"},"object":commit},
                        "rateLimit":{"cost":1}}})))
                }
            }
        }))
        .route("/repositories/7/contents/{*path}", get({
            let counts = counts.clone();
            move |Path(path):Path<String>, Query(query):Query<HashMap<String,String>>, headers:HeaderMap| {
                let counts = counts.clone();
                let answers = answers.clone();
                async move {
                    let mode = counts.mode.load(SeqCst);
                    match mode {
                        1 => {
                            assert_eq!(query["ref"], "b".repeat(40));
                            assert_eq!(path, super::ANSWERS[1]);
                        }
                        4 => assert_eq!(query["ref"], "c".repeat(40)),
                        6 | 7 => assert_eq!(query["ref"], "e".repeat(40)),
                        _ => panic!("unexpected Contents request in mode {mode}"),
                    }
                    let text = if path == super::REGISTRY { registry() } else { answers };
                    assert_eq!(headers["authorization"],"Bearer scoped");
                    counts.contents.fetch_add(1,SeqCst);
                    let status = if mode == 7 { StatusCode::BAD_GATEWAY } else { StatusCode::OK };
                    let size = if mode == 6 { 0 } else { text.len() };
                    (status, [("x-github-request-id", "CAFE:1234")],
                        Json(json!({"path":path,"type":"file","encoding":"base64","content":STANDARD.encode(&text),"size":size})))
                }
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut github = GitHub::new(&settings()).unwrap().unwrap();
    github.origin = format!("http://{}/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await });
    let repo: Repository = serde_json::from_value(json!({"id":7,"owner":{"id":4,"login":"editor"},
        "full_name":"editor/paper","private":false,"default_branch":"main"}))
    .unwrap();
    let mut verified = VerifiedRepository {
        id: "7".into(),
        installation_id: "20".into(),
        url: "https://github.com/editor/paper".into(),
        default_branch: "main".into(),
        initial_commit_sha: "a".repeat(40),
        initial_tree_sha: "0".repeat(40),
        publication_commit_sha: None,
    };
    let reader = ReadSession::new(&github, "scoped".into(), ReadScope::Target(7));
    let read = || async {
        let batch = super::FileBatch::new([
            super::REGISTRY,
            super::ANSWERS[0],
            super::ANSWERS[1],
            super::MANUSCRIPT,
        ]);
        let inputs = super::workspace_inputs(&reader, &repo, &verified, &batch).await?;
        let guide = super::file_with_batch(
            &reader,
            &repo,
            super::MANUSCRIPT,
            &verified.initial_commit_sha,
            Some(&batch),
        )
        .await?;
        assert_eq!(guide, b"Guide\n");
        Ok::<_, crate::provisioning::Failure>(inputs)
    };
    let (first, second) = tokio::try_join!(read(), read()).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.0["repository"], "editor/paper");
    assert!(first
        .1
        .iter()
        .all(|(_, b)| b == b"repository: editor/paper\r\n"));
    assert_eq!(read().await.unwrap(), first);
    assert_eq!(
        (counts.queries.load(SeqCst), counts.contents.load(SeqCst)),
        (1, 0)
    );
    counts.mode.store(1, SeqCst);
    verified.initial_commit_sha = "b".repeat(40);
    assert_eq!(
        super::workspace_base(&reader, &repo, &verified)
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        (counts.queries.load(SeqCst), counts.contents.load(SeqCst)),
        (2, 1)
    );
    let wrong_scope = ReadSession::new(&github, "scoped".into(), ReadScope::Evidence(8));
    assert!(super::workspace_base(&wrong_scope, &repo, &verified)
        .await
        .is_err());
    verified.initial_commit_sha = "c".repeat(40);
    for mode in [2, 3] {
        counts.mode.store(mode, SeqCst);
        let (result, logs) =
            crate::logging::tests::capture(super::workspace_base(&reader, &repo, &verified)).await;
        assert_eq!(result.unwrap_err().request_id(), Some("ABCD:1234"));
        assert!(
            logs.iter().any(|event| {
                let fields = &event["fields"];
                fields["event"] == "github_pinned_file_read_failed"
                    && fields["stage"] == "workspace_identity"
                    && fields["revision"] == verified.initial_commit_sha
                    && fields["path"] == super::REGISTRY
                    && fields["repository_id"] == 7
                    && fields["github_request_id"] == "ABCD:1234"
            }),
            "{logs:?}"
        );
    }
    counts.mode.store(4, SeqCst);
    assert_eq!(
        super::workspace_base(&reader, &repo, &verified)
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        (counts.queries.load(SeqCst), counts.contents.load(SeqCst)),
        (5, 4)
    );
    counts.mode.store(5, SeqCst);
    let head = "d".repeat(40);
    let reread = || super::rebound_registry(&reader, &repo, &head, &first.0, &first.1);
    assert_eq!(reread().await.unwrap(), first.0);
    assert_eq!(reread().await.unwrap(), first.0);
    assert_eq!(
        (counts.queries.load(SeqCst), counts.contents.load(SeqCst)),
        (6, 4)
    );
    verified.initial_commit_sha = "e".repeat(40);
    let request_id = uuid::Uuid::new_v4();
    for (mode, stage, status) in [
        (6, "contents_validation", 200),
        (7, "contents_response", 502),
    ] {
        counts.mode.store(mode, SeqCst);
        let (result, logs) = crate::logging::tests::capture(
            crate::logging::http_request_id()
                .scope(request_id, super::workspace_base(&reader, &repo, &verified)),
        )
        .await;
        assert_eq!(result.unwrap_err().request_id(), Some("CAFE:1234"));
        assert!(
            logs.iter().any(|event| {
                let fields = &event["fields"];
                fields["event"] == "github_pinned_file_read_failed"
                    && fields["stage"] == stage
                    && fields["repository_id"] == 7
                    && fields["revision"] == verified.initial_commit_sha
                    && fields["path"] == super::REGISTRY
                    && fields["request_id"] == request_id.to_string()
                    && fields["github_request_id"] == "CAFE:1234"
                    && fields["http_status"] == status
            }),
            "{logs:?}"
        );
    }
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
}
