use super::*;
use crate::test_http::public_stats::Replica;
use futures_util::{future::join_all, TryStreamExt};
use mongodb::bson::{doc, Document};
use std::time::{Duration, Instant};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires TEST_MONGODB_URI"]
async fn simultaneous_vote_retries_across_replicas_keep_gapless_ballots() {
    const ID: &str = "L4H-20261202-120105-ABCD-VoteRace";
    const ACCOUNTS: usize = 4;
    let rounds = std::env::var("VOTE_RACE_ROUNDS").map_or(2, |s| s.parse::<usize>().unwrap());
    assert!((1..=1000).contains(&rounds));
    let (env, db) = mongo_fixture().await;
    db.collection::<Document>("proofProblems")
        .insert_one(doc! {
            "problemId":ID, "stage":"ready", "title":"Published problem",
            "tags":[], "subjects":[], "references":[]
        })
        .await
        .unwrap();
    let path = format!("/api/v1/problems/{ID}/vote");
    let guest = HeaderMap::new();
    let mut apps = Vec::new();
    let mut replicas = Vec::new();
    for _ in 0..3 {
        let app = Application::new(defaults(), &env).await.unwrap();
        let node = Replica::without_subscriber(app.clone()).await;
        assert_eq!(
            node.request(M::GET, &path, &guest, Value::Null, 200).await,
            json!({"voted":false,"voteCount":0})
        );
        apps.push(app);
        replicas.push(node);
    }
    let ballots = db.collection::<Document>("proofProblemVotes");
    let mut times = Vec::new();
    for round in 0..rounds {
        // Keep reads and writes within each replica's shared vote rate budget.
        if round > 0 {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let users: Vec<_> = (0..ACCOUNTS)
            .map(|i| browser(&apps[0], &format!("vote-race-{round}-{i}"), None))
            .collect();
        let path = &path;
        let attempts = users.iter().flat_map(|user| {
            replicas.iter().map(move |node| async move {
                let start = Instant::now();
                node.request(M::PUT, path, user, Value::Null, 204).await;
                start.elapsed().as_micros()
            })
        });
        times.extend(join_all(attempts).await);
        let count = (round + 1) * ACCOUNTS;
        assert_eq!(
            ballots
                .count_documents(doc! {"problemId":ID})
                .await
                .unwrap(),
            count as u64
        );
        for node in &replicas {
            for user in &users {
                assert_eq!(
                    node.request(M::GET, path, user, Value::Null, 200).await,
                    json!({"voted":true,"voteCount":count})
                );
            }
            assert_eq!(
                node.request(M::GET, path, &guest, Value::Null, 200).await,
                json!({"voted":false,"voteCount":count})
            );
        }
    }
    let mut rows = ballots
        .find(doc! {"problemId":ID})
        .sort(doc! {"voteCount":1})
        .await
        .unwrap();
    for expected in 1..=rounds * ACCOUNTS {
        let row = rows.try_next().await.unwrap().unwrap();
        assert_eq!(row.get_i64("voteCount").unwrap(), expected as i64);
    }
    assert!(rows.try_next().await.unwrap().is_none());
    drop(rows);
    times.sort_unstable();
    let quantiles = [50, 95, 99].map(|p| times[(times.len() * p).div_ceil(100) - 1]);
    eprintln!(
        "vote_race {}",
        json!({"rounds":rounds,"replicas":replicas.len(),"writes":times.len(),
            "ballots":rounds*ACCOUNTS,"p50_p95_p99_us":quantiles})
    );
    join_all(replicas.into_iter().map(Replica::stop)).await;
    for app in apps {
        app.store.db.client().clone().shutdown().await;
    }
    db.drop().await.unwrap();
    db.client().clone().shutdown().await;
}
