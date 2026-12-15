use super::*;
use futures_util::future::join_all;
use std::time::Instant;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated TEST_MONGODB_URI with database profiling"]
async fn contributor_profile_burst_after_invalidation() {
    let readers = std::env::var("CACHE_BURST_READERS").map_or(4, |s| s.parse::<usize>().unwrap());
    let profile = std::env::var("CACHE_PROFILE").as_deref() != Ok("0");
    assert!((1..=32).contains(&readers));
    let store = Arc::new(store::Store::new(&mongo_settings()).await.unwrap());
    let db = store.db.clone();
    seed_honors_scale(&db).await;
    store.initialize_catalog_indexes().await.unwrap();
    honors_projection::initialize_index(&store).await.unwrap();
    store.honors_projection.rebuild(&store).await.unwrap();
    let profiles = contributors::ContributorProfiles::new(store.clone(), 2);
    let load = doc! {"command.find":"proofRecords","command.projection.pullRequestNumber":1,
    "command.filter":{"$eq":{"author.githubId":SCALE_AUTHOR}}};
    let profiler = db.collection::<Document>("system.profile");
    if profile {
        db.run_command(doc! {"profile":2,"filter":&load})
            .await
            .unwrap();
    }
    assert_eq!(profiles.read(SCALE_AUTHOR).await.unwrap().works.len(), 750);
    if profile {
        assert_eq!(profiler.count_documents(load.clone()).await.unwrap(), 1);
    }
    for (phase, expected) in [("warm", 750), ("invalidated", 749), ("rewarmed", 749)] {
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
        let before = if profile {
            profiler.count_documents(load.clone()).await.unwrap()
        } else {
            0
        };
        let started = Instant::now();
        let mut times = join_all((0..readers).map(|_| async {
            let start = Instant::now();
            let index = profiles.read(SCALE_AUTHOR).await.unwrap();
            assert_eq!(index.works.len(), expected);
            start.elapsed().as_micros()
        }))
        .await;
        let elapsed = started.elapsed().as_micros();
        let loads = if profile {
            Some(profiler.count_documents(load.clone()).await.unwrap() - before)
        } else {
            None
        };
        times.sort_unstable();
        println!(
            "cache_burst {}",
            json!({"phase":phase,"readers":readers,"works":expected,
            "receipt_loads":loads,"elapsed_us":elapsed,
            "p95_us":times[(95*readers).div_ceil(100)-1],"max_us":times[readers-1]})
        );
        if let Some(loads) = loads {
            if phase == "invalidated" {
                assert!((1..=readers as u64).contains(&loads));
            } else {
                assert_eq!(loads, 0);
            }
        }
    }
    if profile {
        db.run_command(doc! {"profile":0}).await.unwrap();
    }
    drop(profiles);
    drop(store);
    db.drop().await.unwrap();
    db.client().clone().shutdown().await;
}
