use super::*;
use futures_util::future::join_all;
use mongodb::event::{command::CommandEvent, EventHandler};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

#[tokio::test]
#[ignore = "requires isolated TEST_MONGODB_URI"]
async fn repeated_honors_calibration_batches_only_unchanged_rows() {
    let env = mongo_settings();
    let mut store = store::Store::new(&env).await.unwrap();
    let updates = Arc::new(AtomicUsize::new(0));
    let count = updates.clone();
    let mut options = store::client_options(&env).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_str("update").ok() == Some("honorsAcceptedSolutions") {
                count.fetch_add(1, Ordering::SeqCst);
            }
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    store.db.client().clone().shutdown().await;
    store.db = client.database(store.db.name());
    seed_honors_scale(&store.db).await;
    store.initialize_catalog_indexes().await.unwrap();
    honors_projection::initialize_index(&store).await.unwrap();
    let saved = store.durable_collection("honorsAcceptedSolutions");
    let key = doc! {"_id":"L4H-20261209-120000-0001-Scale"};
    for phase in ["initial", "unchanged", "repair"] {
        if phase == "repair" {
            saved
                .update_one(key.clone(), doc! {"$set":{"login":"incorrect"}})
                .await
                .unwrap();
        }
        updates.store(0, Ordering::SeqCst);
        let started = Instant::now();
        let size = store.honors_projection.rebuild(&store).await.unwrap();
        let writes = updates.load(Ordering::SeqCst);
        eprintln!(
            "honors_rebuild {phase} rows={size} updates={writes} elapsed={:?}",
            started.elapsed()
        );
        assert_eq!(size, 753);
        let stamp = honors_projection::stamp(&store).await.unwrap().unwrap();
        let rows = store
            .honors_projection
            .read(&store, None, Some(stamp))
            .await
            .unwrap();
        assert_eq!(rows.len(), size);
        let first = saved.find_one(key.clone()).await.unwrap().unwrap();
        assert_ne!(first.get_str("login").unwrap(), "incorrect");
        let marker = saved
            .find_one(doc! {"_id":"revision"})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            first.get_i64("revision").unwrap(),
            marker.get_i64("floor").unwrap()
        );
        if phase != "initial" {
            assert!(writes <= 5, "{phase} made {writes} update commands");
        }
    }
    store.db.drop().await.unwrap();
    client.shutdown().await;
}

// Keep a scheduled projection rollover out of the cold-to-warm comparison.
async fn wait_for_cache_window() {
    let now = DateTime::now().timestamp_millis();
    let window = crate::snapshots::WINDOW_MS;
    let left = window - now.rem_euclid(window);
    if left < 30_000 {
        tokio::time::sleep(std::time::Duration::from_millis(left as u64 + 1)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated TEST_MONGODB_URI"]
async fn contributor_profile_burst_after_invalidation() {
    let readers = std::env::var("CACHE_BURST_READERS").map_or(4, |s| s.parse::<usize>().unwrap());
    let profile = std::env::var("CACHE_PROFILE").as_deref() != Ok("0");
    assert!((1..=32).contains(&readers));
    let env = mongo_settings();
    let mut store = store::Store::new(&env).await.unwrap();
    let queries = Arc::new(AtomicUsize::new(0));
    if profile {
        // Observe this client's commands synchronously, independent of server profiling.
        let mut options = store::client_options(&env).await.unwrap();
        let count = queries.clone();
        let filter = doc! {"author.githubId": SCALE_AUTHOR};
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                let command = &event.command;
                if command.get_str("find").ok() == Some("proofRecords")
                    && command.get_document("filter").ok() == Some(&filter)
                    && command
                        .get_document("projection")
                        .and_then(|p| p.get_i32("pullRequestNumber"))
                        .ok()
                        == Some(1)
                {
                    count.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
        let client = mongodb::Client::with_options(options).unwrap();
        store.db.client().clone().shutdown().await;
        store.db = client.database(store.db.name());
    }
    let store = Arc::new(store);
    let db = store.db.clone();
    seed_honors_scale(&db).await;
    store.initialize_catalog_indexes().await.unwrap();
    honors_projection::initialize_index(&store).await.unwrap();
    wait_for_cache_window().await;
    store.honors_projection.rebuild(&store).await.unwrap();
    let profiles = contributors::ContributorProfiles::new(store.clone(), 2);
    for (phase, expected) in [
        ("cold", 750),
        ("warm", 750),
        ("invalidated", 749),
        ("rewarmed", 749),
    ] {
        if phase == "invalidated" {
            let id = "L4H-20261209-120000-0001-Scale";
            let edit = db
                .collection::<Document>("proofProblems")
                .update_one(
                    doc! {"problemId":id},
                    doc! {"$unset":{"acceptedSolution":""}},
                )
                .await
                .unwrap();
            assert_eq!(edit.modified_count, 1);
            store.honors_projection.update(&store, id).await.unwrap();
        }
        let before = queries.load(Ordering::SeqCst);
        let started = Instant::now();
        let mut times = join_all((0..readers).map(|_| async {
            let start = Instant::now();
            let index = profiles.read(SCALE_AUTHOR).await.unwrap();
            assert_eq!(index.works.len(), expected);
            start.elapsed().as_micros()
        }))
        .await;
        let elapsed = started.elapsed().as_micros();
        let loads = profile.then(|| queries.load(Ordering::SeqCst) - before);
        times.sort_unstable();
        println!(
            "cache_burst {}",
            json!({"phase":phase,"readers":readers,"works":expected,
            "receipt_loads":loads,"elapsed_us":elapsed,
            "p95_us":times[(95*readers).div_ceil(100)-1],"max_us":times[readers-1]})
        );
        if let Some(loads) = loads {
            if matches!(phase, "cold" | "invalidated") {
                assert_eq!(loads, 1, "{phase} shared by {readers} readers");
            } else {
                assert_eq!(loads, 0);
            }
        }
    }
    drop(profiles);
    drop(store);
    db.drop().await.unwrap();
    db.client().clone().shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated TEST_MONGODB_URI"]
async fn concurrent_author_reads_survive_whole_cache_turnover() {
    const CAPACITY: usize = 4;
    const READERS: usize = 32;
    let store = Arc::new(store::Store::new(&mongo_settings()).await.unwrap());
    let db = store.db.clone();
    let authors: Vec<_> = (0..2 * CAPACITY).map(|i| (1000 + i).to_string()).collect();
    let problem_id = |i| format!("L4H-20261209-120000-{i:04X}-Turnover");
    let (problems, receipts): (Vec<_>, Vec<_>) = authors
        .iter()
        .enumerate()
        .map(|(i, author)| {
            proof_pair(
                i as u64 + 1,
                1_765_000_000,
                &problem_id(i),
                author,
                &[],
                "proved",
            )
        })
        .unzip();
    db.collection::<Document>("proofProblems")
        .insert_many(problems)
        .await
        .unwrap();
    db.collection::<Document>("proofRecords")
        .insert_many(receipts)
        .await
        .unwrap();
    wait_for_cache_window().await;
    store.honors_projection.rebuild(&store).await.unwrap();
    let profiles = contributors::ContributorProfiles::new(store.clone(), CAPACITY);

    // Each disjoint group fills all slots regardless of cold-read completion order.
    // Retain the previous Arcs to rule out address reuse when a group returns.
    let mut previous = vec![None; authors.len()];
    for (wave, offset) in [0, CAPACITY, 0, CAPACITY].into_iter().enumerate() {
        let group = &authors[offset..offset + CAPACITY];
        let cold = Instant::now();
        let loaded = join_all(group.iter().map(|id| profiles.read(id))).await;
        let cold_us = cold.elapsed().as_micros();
        for (i, result) in loaded.into_iter().enumerate() {
            let index = result.unwrap();
            assert_eq!(index.works.len(), 1);
            assert_eq!(index.works[0].problem_id, problem_id(offset + i));
            if let Some(old) = previous[offset + i].replace(index.clone()) {
                assert!(!Arc::ptr_eq(&old, &index));
            }
        }
        let warm = Instant::now();
        let hits = join_all(
            group
                .iter()
                .cycle()
                .take(READERS)
                .map(|id| profiles.read(id)),
        )
        .await;
        let warm_us = warm.elapsed().as_micros();
        for (i, result) in hits.into_iter().enumerate() {
            let expected = previous[offset + i % CAPACITY].as_ref().unwrap();
            assert!(Arc::ptr_eq(expected, &result.unwrap()));
        }
        println!(
            "cache_authors {}",
            json!({"wave":wave,"authors":CAPACITY,
            "readers":READERS,"cold_batch_us":cold_us,"warm_batch_us":warm_us})
        );
    }
    drop(profiles);
    drop(store);
    db.drop().await.unwrap();
    db.client().clone().shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated TEST_MONGODB_URI"]
async fn contributor_cache_retries_failed_load_after_receipt_repair() {
    let store = Arc::new(store::Store::new(&mongo_settings()).await.unwrap());
    let db = store.db.clone();
    let (problem, receipt) = proof_pair(1, 4, FORMAL, "42", &["proved-in-source"], "proved");
    let source = db.collection::<Document>("receiptSource");
    source.insert_one(receipt).await.unwrap();
    db.collection::<Document>("proofProblems")
        .insert_one(problem)
        .await
        .unwrap();

    // A conversion error in this fixture's view fails the real author query
    // without a server-wide failpoint or a change to the projection revision.
    db.run_command(doc! {
        "create": "proofRecords", "viewOn": "receiptSource",
        "pipeline": [{"$set": {"author.githubId": {"$toString": {"$toInt": "$author.githubId"}}}}]
    })
    .await
    .unwrap();
    wait_for_cache_window().await;
    store.honors_projection.rebuild(&store).await.unwrap();
    let profiles = contributors::ContributorProfiles::new(store.clone(), 2);
    let set_author = |id: &'static str| {
        source.update_one(
            doc! {"problemId": FORMAL},
            doc! {"$set": {"author.githubId": id}},
        )
    };
    assert_eq!(set_author("invalid").await.unwrap().modified_count, 1);
    for result in join_all((0..8).map(|_| profiles.read("42"))).await {
        let err = result.err().expect("a failed receipt query must surface");
        assert_eq!(err.0, axum::http::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(err.1, "database_unavailable");
    }

    assert_eq!(set_author("42").await.unwrap().modified_count, 1);
    let recovered = profiles.read("42").await.unwrap();
    assert_eq!(recovered.receipts.len(), 1);
    assert_eq!(recovered.works.len(), 1);
    assert_eq!(recovered.works[0].problem_id, FORMAL);
    for hit in join_all((0..8).map(|_| profiles.read("42"))).await {
        assert!(Arc::ptr_eq(&recovered, &hit.unwrap()));
    }
    drop(profiles);
    drop(store);
    db.drop().await.unwrap();
    db.client().clone().shutdown().await;
}
