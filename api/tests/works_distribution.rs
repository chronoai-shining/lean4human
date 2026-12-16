use super::*;
use futures_util::future::join_all;
use mongodb::bson::{doc, Document};
use std::time::{Duration, Instant};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated TEST_MONGODB_URI"]
async fn works_visibility_between_pages() {
    let full = std::env::var("WORKS_DISTRIBUTION").as_deref() == Ok("1");
    let (rows_count, rounds, batches) = if full { (350, 3, 3) } else { (50, 1, 1) };
    let (env, db) = mongo_fixture().await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.store.initialize_catalog_indexes().await.unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let mut keys = Vec::new();
    let mut rows = Vec::new();
    for i in 0..rows_count {
        let id = format!("L4H-20261211-145831-{i:04X}-Visibility");
        let mut row = doc! {
            "problemId":&id,"stage":"ready","title":"Question","revision":1,
            "publicEvidence":{"status":"unproved","version":1_i64},
            "tags":[{"category":"source","key":"research-paper"}],
            "references":[{"role":"open-as-of","citation":format!("Article {i}"),
                "url":format!("https://doi.org/10.1234/visibility{i}")}]
        };
        crate::papers::work_sources::write_problem_sources(&mut row);
        let key = row.get_array("workSources").unwrap()[0]
            .as_document()
            .unwrap()
            .get_str("id")
            .unwrap()
            .to_owned();
        keys.push((key, id));
        rows.push(row);
    }
    problems.insert_many(rows).await.unwrap();
    keys.sort_unstable();
    let server = MockServer::start(crate::router(app.clone()).await.unwrap()).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let list = server.url.join("/api/v1/paper-works").unwrap();
    let detail = server
        .url
        .join(&format!("/api/v1/paper-works/{}", keys[20].0))
        .unwrap();
    let client = &client;
    let fetch = |url: reqwest::Url, code: u16| async move {
        let start = Instant::now();
        let response = client.get(url).send().await.unwrap();
        assert_eq!(response.status().as_u16(), code);
        let bytes = response.bytes().await.unwrap();
        let us = start.elapsed().as_micros();
        (serde_json::from_slice::<Value>(&bytes).unwrap(), us)
    };
    let (first, _) = fetch(list.clone(), 200).await;
    assert_eq!(first["nextCursor"], keys[19].0);
    let mut next = list.clone();
    next.query_pairs_mut()
        .append_pair("cursor", first["nextCursor"].as_str().unwrap());
    // Hide the cursor anchor and the next item between batches of readers.
    let targets = [&keys[19].1, &keys[20].1];
    for round in 1..=rounds {
        for hidden in [true, false] {
            // Keep the expanded run below the detail route's rate limit.
            if full && (round > 1 || !hidden) {
                tokio::time::sleep(Duration::from_millis(1050)).await;
            }
            let result = problems.update_many(doc!{"problemId":{"$in":targets.to_vec()}},
                doc!{"$set":{"stage":if hidden {"deleted"} else {"ready"}},"$inc":{"revision":1}}).await.unwrap();
            assert_eq!(result.modified_count, 2);
            let visible: Vec<_> = keys
                .iter()
                .filter(|(_, id)| !hidden || !targets.contains(&id))
                .collect();
            let mut times = [Vec::new(), Vec::new(), Vec::new()];
            for _ in 0..batches {
                let batch = join_all((0..8).map(|_| async {
                    tokio::join!(
                        fetch(list.clone(), 200),
                        fetch(next.clone(), 200),
                        fetch(detail.clone(), if hidden { 404 } else { 200 })
                    )
                }))
                .await;
                for (home, page, (work, us)) in batch {
                    for (slot, (body, duration)) in [home, page].into_iter().enumerate() {
                        assert_eq!(body["total"], visible.len());
                        let start = if slot == 0 {
                            0
                        } else if hidden {
                            19
                        } else {
                            20
                        };
                        let rows = body["works"].as_array().unwrap();
                        assert_eq!(rows.len(), 20);
                        for (row, key) in rows.iter().zip(&visible[start..]) {
                            assert_eq!(row["id"], key.0);
                        }
                        assert_eq!(body["nextCursor"], visible[start + 19].0);
                        times[slot].push(duration);
                    }
                    if !hidden {
                        assert_eq!(work["work"]["id"], keys[20].0);
                    }
                    times[2].push(us);
                }
            }
            let p95 = times.map(|mut v| {
                v.sort_unstable();
                v[(95 * v.len()).div_ceil(100) - 1]
            });
            println!(
                "works_visibility {}",
                json!({"round":round,"hidden":hidden,"n_each":8*batches,
                "home_us":p95[0],"cursor_us":p95[1],"detail_us":p95[2]})
            );
        }
    }
    drop(server);
    db.drop().await.unwrap();
    app.store.db.client().clone().shutdown().await;
    db.client().clone().shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated TEST_MONGODB_URI with profiling"]
async fn works_distribution_comparison() {
    let full = std::env::var("WORKS_DISTRIBUTION").as_deref() == Ok("1");
    let (rows, shared_count, batches) = if full { (2500, 2000, 6) } else { (50, 40, 1) };
    for skew in [false, true] {
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        app.store.initialize_catalog_indexes().await.unwrap();
        let problems = app
            .public_problems
            .evidence_collection(&app.store)
            .await
            .unwrap();
        let server = MockServer::start(crate::router(app.clone()).await.unwrap()).await;
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let problem_id = |i: usize| format!("L4H-20261211-145831-{i:04X}-DistinctArticle");
        let shared = doc! {"role":"open-as-of","citation":"Needle","url":"https://doi.org/10.1234/distinct0"};
        let mut ids = Vec::new();
        let mut refs = 0;
        for base in (0..rows).step_by(500) {
            let mut docs = Vec::new();
            for i in base..rows.min(base + 500) {
                let mut sources = if i == 0 {
                    vec![shared.clone()]
                } else {
                    vec![
                        doc! {"role":"open-as-of","citation":format!("Algebra {i}"),"url":format!("https://doi.org/10.1234/distinct{i}")},
                    ]
                };
                if skew && i < shared_count {
                    if i != 0 {
                        sources.push(shared.clone());
                    }
                    if i < shared_count / 2 {
                        sources.push(shared.clone());
                    }
                }
                let n = sources.len();
                refs += n;
                let mut row = doc! {
                    "problemId":problem_id(i),"stage":"ready","title":"Question","revision":1,
                    "publicEvidence":{"status":"unproved","version":1_i64},
                    "tags":[{"category":"source","key":"research-paper"}],
                    "references":sources
                };
                crate::papers::work_sources::write_problem_sources(&mut row);
                let keys = row.get_array("workSources").unwrap();
                assert_eq!(keys.len(), n);
                ids.push(
                    keys[0]
                        .as_document()
                        .unwrap()
                        .get_str("id")
                        .unwrap()
                        .to_owned(),
                );
                docs.push(row);
            }
            problems.insert_many(docs).await.unwrap();
        }
        let hot = ids[0].clone();
        let count = if skew { shared_count } else { 1 };
        ids.sort_unstable();
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
        for (name, path) in [
            ("list", "/api/v1/paper-works?locale=zh".to_owned()),
            (
                "search",
                "/api/v1/paper-works?locale=zh&q=Needle".to_owned(),
            ),
            ("detail", format!("/api/v1/paper-works/{hot}?locale=zh")),
        ] {
            let url = server.url.join(&path).unwrap();
            let fetch = || async {
                let start = Instant::now();
                let res = client.get(url.clone()).send().await.unwrap();
                let status = res.status();
                let bytes = res.bytes().await.unwrap();
                let us = start.elapsed().as_micros();
                assert_eq!(status.as_u16(), 200, "{name}: {bytes:?}");
                let b: Value = serde_json::from_slice(&bytes).unwrap();
                if name == "detail" {
                    assert_eq!(b["work"]["id"], hot);
                    assert_eq!(b["work"]["problemCounts"]["unproved"], count);
                    let rows = b["problems"].as_array().unwrap();
                    assert_eq!(rows.len(), count.min(20));
                    for (i, row) in rows.iter().enumerate() {
                        assert_eq!(row["problemId"], problem_id(i));
                    }
                    if skew {
                        assert_eq!(b["nextProblemCursor"], problem_id(19));
                    } else {
                        assert!(b["nextProblemCursor"].is_null());
                    }
                } else {
                    let expected = if name == "search" {
                        std::slice::from_ref(&hot)
                    } else {
                        &ids[..]
                    };
                    assert_eq!(b["total"], expected.len());
                    let rows = b["works"].as_array().unwrap();
                    assert_eq!(rows.len(), expected.len().min(20));
                    for (row, key) in rows.iter().zip(expected) {
                        assert_eq!(&row["id"], key);
                        assert_eq!(
                            row["problemCounts"]["unproved"],
                            if *key == hot { count } else { 1 }
                        );
                    }
                    if name == "list" {
                        assert_eq!(b["nextCursor"], ids[19]);
                    } else {
                        assert!(b["nextCursor"].is_null());
                    }
                }
                us
            };
            fetch().await;
            let mut times = Vec::new();
            for _ in 0..batches {
                times.extend(join_all((0..4).map(|_| fetch())).await);
            }
            times.sort_unstable();
            let n = times.len();
            let profiles = db.collection::<Document>("system.profile");
            profiles.drop().await.unwrap();
            db.run_command(doc! {"profile":2,"filter":{"command.aggregate":"proofProblems"}})
                .await
                .unwrap();
            fetch().await;
            db.run_command(doc! {"profile":0}).await.unwrap();
            let plan = profiles
                .find_one(doc! {"command.aggregate":"proofProblems"})
                .sort(doc! {"$natural":-1})
                .await
                .unwrap()
                .unwrap();
            println!(
                "works_distribution {}",
                json!({"skew":skew,"case":name,"rows":ids.len(),"refs":refs,"shared_count":count,"n":n,"concurrency":4,
                "p50_us":times[n/2-1],"p95_us":times[(95*n).div_ceil(100)-1],"max_us":times[n-1],
                "docs":plan.get("docsExamined"),"keys":plan.get("keysExamined"),"plan":plan.get("planSummary"),"db_ms":plan.get("millis")})
            );
        }
        drop(server);
        db.drop().await.unwrap();
        app.store.db.client().clone().shutdown().await;
        db.client().clone().shutdown().await;
    }
}
