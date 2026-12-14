use super::*;
use mongodb::bson::oid::ObjectId;
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

pub(super) static HANDLED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn hints_ignore_uncollected_expiries_without_touching_the_ticket_or_charge() {
    use crate::papers::assignment_io::review_hints;
    let (env, db) = crate::auth::tests::mongo_fixture().await;
    let app = Application::new(crate::auth::tests::defaults(), &env)
        .await
        .unwrap();
    let rounds = app.store.db.collection::<Document>("papers");
    let id = ObjectId::new();
    let expired = DateTime::now();
    let row = doc! {"_id":id,"status":"pending","approvalThreshold":1,"owner":"writer",
    "reviewAuthors":["coauthor"],"votes":[{"account":"voter"}],
    "tickets":[
        {"account":"returning","id":"r","claimed":true,"expiresAt":expired,"timeoutPenalty":1},
        {"account":"other","id":"o","claimed":true,"expiresAt":expired,"timeoutPenalty":1}
    ]};
    rounds.insert_one(row.clone()).await.unwrap();
    for reviewer in ["new", "returning"] {
        assert_eq!(
            review_hints(&app, reviewer).await.unwrap(),
            vec![(id.to_hex(), "pending".to_owned())]
        );
    }
    for reviewer in ["writer", "coauthor", "voter"] {
        assert!(review_hints(&app, reviewer).await.unwrap().is_empty());
    }
    assert_eq!(
        rounds.find_one(doc! {"_id":id}).await.unwrap().unwrap(),
        row
    );
    let future = DateTime::from_millis(expired.timestamp_millis() + 60_000);
    rounds
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{"tickets.0.expiresAt":future}},
        )
        .await
        .unwrap();
    assert!(review_hints(&app, "returning").await.unwrap().is_empty());
    assert_eq!(review_hints(&app, "new").await.unwrap().len(), 1);
    rounds
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{"tickets.1.expiresAt":future}},
        )
        .await
        .unwrap();
    assert!(review_hints(&app, "new").await.unwrap().is_empty());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn accepted_review_is_preferred_after_existing_tickets_and_can_fall_back() {
    use crate::live::ledger;
    let (env, db) = crate::auth::tests::mongo_fixture().await;
    let app = Application::new(crate::auth::tests::defaults(), &env)
        .await
        .unwrap();
    let rounds = app.store.db.collection::<Document>("papers");
    let target = ObjectId::new();
    let alternate = ObjectId::new();
    for (id, owner) in [(target, "writer1"), (alternate, "writer2")] {
        rounds.insert_one(doc!{"_id":id,"title":"Test round","owner":owner,
            "pointCount":0,"points":[],"sourceUrl":"https://example.org/paper","sourceSha256":"a".repeat(64),
            "status":"pending","decisionSlot":"test","approvalThreshold":1,"reviewAuthors":[owner]}).await.unwrap();
    }
    for account in ["first", "second", "overflow", "writer1"] {
        let choices = [ledger::Candidate {
            task: "review".into(),
            id: target.to_hex(),
            event_id: format!("review:{}:pending", target.to_hex()),
        }];
        let event = ledger::offer(&app, account, &choices)
            .await
            .unwrap()
            .unwrap();
        let route = ledger::test_route(account);
        for action in ["received", "accept"] {
            ledger::apply(&app, &route, action, &event.delivery_id, action)
                .await
                .unwrap()
                .unwrap();
        }
    }
    for account in ["first", "second"] {
        let result = claim(&app, account).await.unwrap();
        assert_eq!(result["paper"]["id"], target.to_hex());
        assert_eq!(claim(&app, account).await.unwrap(), result);
    }
    let fallback = claim(&app, "overflow").await.unwrap();
    assert_eq!(fallback["paper"]["id"], alternate.to_hex());
    // Releasing a preferred seat must not displace an existing formal ticket.
    rounds
        .update_one(
            doc! {"_id":target},
            doc! {"$set":{"tickets":[]}, "$inc":{"reviewRevision":1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(claim(&app, "overflow").await.unwrap(), fallback);
    assert_eq!(
        claim(&app, "writer1").await.unwrap()["paper"]["id"],
        alternate.to_hex()
    );
    app.paper_dispatch.shutdown(&app).await.unwrap();
    db.drop().await.unwrap();
}

/// Kameo owns one swarm per OS process. Use a child copy of this Rust test
/// executable for each API instance, with a separate test database for each run.
fn peer_process(database: String) {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(tracing_subscriber::filter::LevelFilter::INFO)
        .try_init()
        .unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let env = crate::Settings::from([
        ("MONGODB_DATABASE".into(), database),
        (
            "MONGODB_URI".into(),
            std::env::var("TEST_MONGODB_URI").unwrap(),
        ),
    ]);
    let config =
        json!({"name":"Dispatch","permissionNamespace":"fixture","layout":"focus","theme":"nyx"});
    let app = runtime.block_on(Application::new(config, &env)).unwrap();
    if std::env::var_os("L4H_COLD_OBSERVER").is_some() {
        let sample = runtime.block_on(snapshot(&app)).unwrap();
        assert_eq!(sample["state"], "available");
        assert!(app.paper_dispatch.node.get().is_none());
    }
    let node = runtime
        .block_on(
            app.paper_dispatch
                .node
                .get_or_try_init(|| Node::start(&app)),
        )
        .unwrap();
    println!("PEER {}", node.incarnation);
    for line in std::io::stdin().lock().lines() {
        let account = line.unwrap();
        if account == "snapshot" {
            println!("RESULT {}", runtime.block_on(snapshot(&app)).unwrap());
            continue;
        }
        if account == "count" {
            println!(
                "RESULT {}",
                HANDLED.load(std::sync::atomic::Ordering::Relaxed)
            );
            continue;
        }
        if account == "stop" {
            runtime.block_on(app.paper_dispatch.shutdown(&app)).unwrap();
            break;
        }
        let (result, events) =
            runtime.block_on(crate::logging::tests::capture(claim(&app, &account)));
        let reply = result.unwrap_or_else(|e| json!({"status":e.0.as_u16(),"error":e.1}));
        let timings: Vec<_> = events
            .iter()
            .map(|record| &record["fields"])
            .filter(|fields| fields["event"] == "operation_timing")
            .filter(|fields| {
                fields["operation"]
                    .as_str()
                    .unwrap()
                    .starts_with("dispatch.")
            })
            .map(|fields| {
                assert!(fields["duration_ms"].as_f64().unwrap() >= 0.0);
                assert_eq!(fields.as_object().unwrap().len(), 4, "{fields}");
                (&fields["operation"], &fields["outcome"])
            })
            .collect();
        println!("TIMINGS {}", json!(timings));
        println!("RESULT {}", reply);
    }
}

pub(crate) struct Peer {
    child: Child,
    input: ChildStdin,
    output: Receiver<String>,
    reader: Option<std::thread::JoinHandle<()>>,
    deadline: Instant,
    id: String,
}
impl Peer {
    fn start(database: &str) -> Self {
        Self::start_with(
            database,
            "paper_dispatch::tests::three_entries_recover_the_same_assignment_after_owner_exit",
            &[],
        )
    }

    pub(crate) fn start_with(database: &str, test: &str, environment: &[(&str, &str)]) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--ignored", "--nocapture"])
            .env("L4H_DISPATCH_TEST_PEER", database)
            .envs(environment.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (out, output) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if out.send(line).is_err() {
                    break;
                }
            }
        });
        let mut node = Self {
            input: child.stdin.take().unwrap(),
            output,
            reader: Some(reader),
            deadline: Instant::now() + Duration::from_secs(150),
            child,
            id: String::new(),
        };
        node.id = node.read("PEER ");
        node
    }

    pub(crate) fn read(&mut self, marker: &str) -> String {
        let deadline = self.deadline.min(Instant::now() + Duration::from_secs(30));
        loop {
            let line = self
                .output
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|e| panic!("peer stopped responding before {marker}: {e}"));
            if let Some((_, data)) = line.split_once(marker) {
                return data.trim().to_owned();
            }
            assert!(
                !line.starts_with("RESULT "),
                "peer returned before {marker}: {line}"
            );
        }
    }

    pub(crate) fn send(&mut self, account: &str) {
        writeln!(self.input, "{account}").unwrap();
    }
    pub(crate) fn result(&mut self) -> Value {
        serde_json::from_str(&self.read("RESULT ")).unwrap()
    }
    fn timings(&mut self) -> Vec<(String, String)> {
        serde_json::from_str(&self.read("TIMINGS ")).unwrap()
    }
    pub(crate) fn crash(&mut self) {
        self.child.kill().unwrap();
        assert!(!self.child.wait().unwrap().success());
    }

    pub(crate) fn stop(&mut self) {
        self.send("stop");
        loop {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            match self
                .output
                .recv_timeout(remaining.min(Duration::from_secs(30)))
            {
                Ok(_) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(error) => panic!("peer did not shut down: {error}"),
            }
        }
        assert!(self.child.wait().unwrap().success());
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            reader.join().unwrap();
        }
    }
}

#[test]
#[ignore = "requires TEST_MONGODB_URI"]
fn three_entries_recover_the_same_assignment_after_owner_exit() {
    if let Ok(database) = std::env::var("L4H_DISPATCH_TEST_PEER") {
        return peer_process(database);
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(exercise_failover());
}

async fn exercise_failover() {
    let uri = std::env::var("TEST_MONGODB_URI").unwrap();
    let dbname = format!("dispatch_{}", ObjectId::new().to_hex());
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&dbname);
    let rounds = db.collection::<Document>("papers");
    rounds.insert_one(doc!{"_id":ObjectId::new(),"title":"Test round","owner":"writer",
        "pointCount":0,"points":[],"sourceUrl":"https://example.org/paper","sourceSha256":"a".repeat(64),
        "status":"pending","decisionSlot":"test","approvalThreshold":1,"reviewAuthors":["writer"]}).await.unwrap();
    let directory = db.collection::<Document>("paperDispatch");
    let mut peers: Vec<_> = (0..3).map(|_| Peer::start(&dbname)).collect();
    for peer in &mut peers {
        peer.send("one-reader");
    }
    let timings: Vec<_> = peers.iter_mut().map(Peer::timings).collect();
    let replies: Vec<_> = peers.iter_mut().map(Peer::result).collect();
    let receipt = replies[0]["assignmentId"]
        .as_str()
        .unwrap_or_else(|| panic!("missing assignment: {replies:?}"));
    assert!(
        replies.iter().all(|r| r["assignmentId"] == receipt),
        "{replies:?}"
    );
    let first = directory
        .find_one(doc! {"_id":OWNER})
        .await
        .unwrap()
        .unwrap();
    let lease = first
        .get_datetime("until")
        .unwrap()
        .try_to_rfc3339_string()
        .unwrap();
    for peer in &mut peers {
        peer.send("snapshot");
        assert_eq!(
            peer.result(),
            json!({
                "state":"available", "leaseUntil":lease,
                "load":{"queuedAccounts":0, "blockedAccounts":0, "busyWorkers":0,
                    "totalWorkers":4, "pendingAccounts":0, "accountLimit":64, "uncertainAccounts":0}
            })
        );
    }
    assert_eq!(
        directory
            .find_one(doc! {"_id":OWNER})
            .await
            .unwrap()
            .as_ref(),
        Some(&first)
    );
    // Even with the public network address and actor reference, a different
    // deployment's swarm key must not give that process an assignment.
    let foreign_db = client.database(&format!("{dbname}_other"));
    let mut advertised = first.clone();
    advertised.insert("until", DateTime::from_millis(i64::MAX));
    foreign_db
        .collection::<Document>("paperDispatch")
        .insert_one(advertised)
        .await
        .unwrap();
    let mut foreign = Peer::start(foreign_db.name());
    foreign.send("one-reader");
    assert_eq!(
        foreign.timings(),
        [
            ("dispatch.owner_lookup".to_owned(), "ok".to_owned()),
            ("dispatch.remote".to_owned(), "error".to_owned()),
            ("dispatch.owner_lookup".to_owned(), "ok".to_owned()),
        ]
    );
    assert_eq!(foreign.result()["status"], 503);
    foreign.stop();
    foreign_db.drop().await.unwrap();
    let id = first.get_str("incarnation").unwrap();
    let host = peers.iter().position(|n| n.id == id).unwrap();
    for (i, peer) in peers.iter_mut().enumerate() {
        let (call, reads) = timings[i].split_last().unwrap();
        assert_eq!(
            call.0,
            if i == host {
                "dispatch.local"
            } else {
                "dispatch.remote"
            }
        );
        assert_eq!(call.1, "ok");
        // Losing a concurrent first placement adds one read of the winner.
        assert!((1..=2).contains(&reads.len()));
        assert!(reads
            .iter()
            .all(|(op, outcome)| op == "dispatch.owner_lookup" && outcome == "ok"));
        peer.send("count");
        assert_eq!(peer.result(), if i == host { 3 } else { 0 });
    }
    let mut crashed = peers.remove(host);
    crashed.crash();
    peers[0].send("snapshot");
    assert_eq!(
        peers[0].result(),
        json!({"state":"unreachable", "leaseUntil":lease, "load":null})
    );
    peers[0].send("one-reader");
    assert_eq!(peers[0].result()["status"], 503);
    let until = first.get_datetime("until").unwrap().timestamp_millis();
    let remaining = until
        .saturating_sub(DateTime::now().timestamp_millis())
        .max(0) as u64;
    tokio::time::sleep(Duration::from_millis(remaining + 100)).await;
    peers[0].send("snapshot");
    assert_eq!(
        peers[0].result(),
        json!({"state":"expired", "leaseUntil":lease, "load":null})
    );
    assert_eq!(
        directory
            .find_one(doc! {"_id":OWNER})
            .await
            .unwrap()
            .as_ref(),
        Some(&first)
    );
    for peer in &mut peers {
        peer.send("one-reader");
    }
    for peer in &mut peers {
        assert_eq!(peer.result()["assignmentId"], receipt);
    }
    let successor = directory
        .find_one(doc! {"_id":OWNER})
        .await
        .unwrap()
        .unwrap();
    assert_ne!(successor.get_str("incarnation").unwrap(), id);
    let mut restart = Peer::start_with(
        &dbname,
        "paper_dispatch::tests::three_entries_recover_the_same_assignment_after_owner_exit",
        &[("L4H_COLD_OBSERVER", "1")],
    );
    restart.send("other-reader");
    let spare = restart.result();
    assert!(spare["assignmentId"].is_string());
    assert_ne!(spare["assignmentId"], receipt);
    restart.send("overflow-reader");
    assert_eq!(restart.result(), json!({"paper":null}));
    let round = rounds.find_one(doc! {}).await.unwrap().unwrap();
    assert_eq!(round.get_array("tickets").unwrap().len(), 2);
    restart.stop();
    for peer in &mut peers {
        peer.stop();
    }
    db.drop().await.unwrap();
}

#[derive(Clone)]
pub(super) struct CommitGate {
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    lose: Arc<std::sync::atomic::AtomicBool>,
    hold_once: Arc<std::sync::atomic::AtomicBool>,
}

impl CommitGate {
    pub(super) fn lose_response(&self, account: &str) -> bool {
        account == "lost" && self.lose.swap(false, std::sync::atomic::Ordering::SeqCst)
    }
    pub(super) async fn hold(&self, account: &str) {
        if account == "slow"
            && self
                .hold_once
                .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            self.entered.notify_one();
            self.release.notified().await;
        }
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn another_account_commits_while_one_write_is_held() {
    let database = format!("dispatch_{}", ObjectId::new().to_hex());
    let env = crate::Settings::from([
        ("MONGODB_DATABASE".into(), database),
        (
            "MONGODB_URI".into(),
            std::env::var("TEST_MONGODB_URI").unwrap(),
        ),
    ]);
    let cfg =
        json!({"name":"Dispatch","permissionNamespace":"fixture","layout":"focus","theme":"nyx"});
    let app = Application::new(cfg, &env).await.unwrap();
    assert_eq!(
        snapshot(&app).await.unwrap(),
        json!({"state":"unassigned", "leaseUntil":null, "load":null})
    );
    assert!(app.paper_dispatch.node.get().is_none());
    assert_eq!(directory(&app).count_documents(doc! {}).await.unwrap(), 0);
    let rounds = app.store.db.collection::<Document>("papers");
    for n in 0..2 {
        rounds.insert_one(doc!{"_id":ObjectId::new(),"title":"Test round","owner":format!("writer{n}"),
            "pointCount":0,"points":[],"sourceUrl":"https://example.org/paper","sourceSha256":"a".repeat(64),
            "status":"pending","decisionSlot":"test","approvalThreshold":1,"reviewAuthors":[format!("writer{n}")]}).await.unwrap();
    }
    let gate = CommitGate {
        entered: Arc::new(Default::default()),
        release: Arc::new(Default::default()),
        lose: Arc::new(true.into()),
        hold_once: Arc::new(true.into()),
    };
    let node = app
        .paper_dispatch
        .node
        .get_or_try_init(|| Node::start(&app))
        .await
        .unwrap();
    node.actor.ask(gate.clone()).await.unwrap();
    let spawn_claim = |user: &'static str| {
        let app = app.clone();
        tokio::spawn(async move { claim(&app, user).await.unwrap() })
    };
    let slow = spawn_claim("slow");
    tokio::time::timeout(Duration::from_secs(30), gate.entered.notified())
        .await
        .expect("slow reached the commit boundary");
    let duplicate = spawn_claim("slow");
    let other = tokio::time::timeout(Duration::from_secs(10), spawn_claim("other"))
        .await
        .expect("independent account blocked behind slow write")
        .unwrap();
    assert!(other["assignmentId"].is_string());
    assert_eq!(
        rounds
            .count_documents(doc! {"tickets.account":"slow"})
            .await
            .unwrap(),
        0
    );
    assert!(!slow.is_finished());
    assert_eq!(
        snapshot(&app).await.unwrap()["load"],
        json!({"queuedAccounts":0, "blockedAccounts":0, "busyWorkers":1,
            "totalWorkers":4, "pendingAccounts":1, "accountLimit":64, "uncertainAccounts":0})
    );
    gate.release.notify_one();
    let done = slow.await.unwrap();
    assert!(done["assignmentId"].is_string());
    assert_eq!(done, duplicate.await.unwrap());
    assert_ne!(done["assignmentId"], other["assignmentId"]);
    assert_eq!(
        rounds
            .count_documents(doc! {"tickets.account":"slow"})
            .await
            .unwrap(),
        1
    );
    rounds.insert_one(doc!{"_id":ObjectId::new(),"title":"Lost reply","owner":"writer2",
        "pointCount":0,"points":[],"sourceUrl":"https://example.org/paper","sourceSha256":"b".repeat(64),
        "status":"pending","decisionSlot":"test","approvalThreshold":1,"reviewAuthors":["writer2"]}).await.unwrap();
    assert_eq!(
        claim(&app, "lost").await.unwrap_err().0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let uncertain = snapshot(&app).await.unwrap();
    assert_eq!(uncertain["load"]["uncertainAccounts"], 1);
    assert_eq!(uncertain["load"]["pendingAccounts"], 1);
    assert_eq!(uncertain["load"]["busyWorkers"], 0);
    let row = rounds
        .find_one(doc! {"tickets.account":"lost"})
        .await
        .unwrap()
        .unwrap();
    let original = row
        .get_array("tickets")
        .unwrap()
        .iter()
        .filter_map(|ticket| ticket.as_document())
        .find(|ticket| ticket.get_str("account").ok() == Some("lost"))
        .unwrap()
        .get_str("id")
        .unwrap();
    assert_eq!(claim(&app, "lost").await.unwrap()["assignmentId"], original);
    assert_eq!(snapshot(&app).await.unwrap()["load"]["pendingAccounts"], 0);
    assert_eq!(
        rounds
            .count_documents(doc! {"tickets.account":"lost"})
            .await
            .unwrap(),
        1
    );
    app.paper_dispatch.shutdown(&app).await.unwrap();
    app.store.db.drop().await.unwrap();
}
