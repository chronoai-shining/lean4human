use super::*;
use futures_util::future::join_all;
use mongodb::event::{command::CommandEvent, EventHandler};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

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
                assert!((1..=readers).contains(&loads));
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
