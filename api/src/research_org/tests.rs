use super::*;
use crate::{
    auth::tests::{defaults, mongo_fixture},
    test_http::call,
};
use mongodb::bson::oid::ObjectId;

const DIRECTORY: &str = "/api/v1/research-organizations";

async fn public_get(app: &App, path: &str, expected: StatusCode) -> Value {
    let (status, headers, body) = call(
        app,
        axum::http::Method::GET,
        path,
        HeaderMap::new(),
        Value::Null,
    )
    .await;
    assert_eq!(status, expected, "{path}: {body}");
    assert_eq!(headers["cache-control"], "no-store");
    assert!(!body.to_string().contains("private"));
    body
}

#[test]
fn tied_places_use_competition_ranking_and_hidden_teams_do_not_take_places() {
    assert_eq!(
        publication_policy::revisions::contributor_rank(2, 1, true),
        1
    );
    assert_eq!(
        publication_policy::revisions::contributor_rank(3, 1, false),
        3
    );
    assert!(!policy::visible(true, false, true));
    assert!(!policy::visible(false, true, true));
    assert!(!policy::visible(true, true, false));
    assert!(policy::visible(true, true, true));
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn withdrawn_grants_hide_details_and_recompute_places_without_next_snapshot() {
    let (env, db) = mongo_fixture().await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.research_board.wait_for_startup().await;
    // Initial catalog reconciliation would overwrite the synthetic author
    // projection below, which deliberately omits proof records.
    app.hot_problems.wait_for_startup().await;
    let profiles = db.collection::<Document>(PROFILES);
    let affiliations = db.collection::<Document>(AFFILIATIONS);
    let contributions = db.collection::<Document>(CONTRIBUTIONS);
    let problems = db.collection::<Document>("proofProblems");
    let mut ids = vec![];
    for (i, count) in [41, 41, 18].into_iter().enumerate() {
        let id = ObjectId::new().to_hex();
        ids.push(id.clone());
        profiles
            .insert_one(doc! {"_id":&id,"published":true,"listed":true,
            "name":format!("lab {i}"),"issuer":"private","organizationId":&id})
            .await
            .unwrap();
        let github = format!("{}", i + 1);
        affiliations
            .insert_one(doc! {"subject":&github,"issuer":"private","terms":[
            {"id":&id,"publicId":&id,"githubId":&github,"shared":true}]})
            .await
            .unwrap();
        for j in 0..count {
            let problem = format!("L4H-20261209-1200{j:02}-ABC{i}-Formal");
            let receipt = ObjectId::new();
            problems.insert_one(doc!{"stage":"ready","problemId":&problem,
                "acceptedSolution":{"proofId":receipt},"publicEvidence":{"acceptedProof":{"author":{"githubId":&github}}}}).await.unwrap();
            contributions.insert_one(doc! {"_id":problem,"termId":&id,"publicId":&id,"receiptId":receipt,
                "githubId":&github,"login":"discoverer","title":"theorem","verifiedAt":DateTime::now(),
                "verdict":"proved","category":"formalizations"}).await.unwrap();
        }
    }
    app.research_board
        .ask(snapshots::RefreshAt(DateTime::from_millis(
            DateTime::now().timestamp_millis() + snapshots::WINDOW_MS,
        )))
        .await
        .unwrap();
    let board = "/api/v1/research-organizations/leaderboard";
    let path = format!("/api/v1/research-organizations/{}", ids[0]);
    let read = async |path: &str, expected: StatusCode| public_get(&app, path, expected).await;
    let before = read(board, StatusCode::OK).await;
    assert_eq!(before["formalizations"][1]["rank"], 1);
    assert_eq!(before["formalizations"][2]["rank"], 3);
    assert_eq!(before["openResolutions"], json!([]));
    let first = read(&path, StatusCode::OK).await;
    assert_eq!(first["total"], 41);
    assert_eq!(first["entries"].as_array().unwrap().len(), 20);
    assert_eq!(first["nextOffset"], 20);
    let last = read(&format!("{path}?offset=40"), StatusCode::OK).await;
    assert_eq!(last["entries"].as_array().unwrap().len(), 1);
    assert_eq!(last["nextOffset"], Value::Null);
    affiliations
        .update_one(
            doc! {"terms.id":&ids[0]},
            doc! {"$set":{"terms.0.shared":false}},
        )
        .await
        .unwrap();
    use futures_util::{stream, StreamExt};
    let mut delays = stream::iter(0..32)
        .map(|n| {
            let url = if n % 2 == 0 { board } else { path.as_str() };
            let read = &read;
            async move {
                let start = std::time::Instant::now();
                let after = read(url, StatusCode::OK).await;
                let elapsed = start.elapsed();
                if url == board {
                    assert_eq!(after["formalizations"].as_array().unwrap().len(), 2);
                    assert_eq!(after["formalizations"][1]["rank"], 2);
                } else {
                    assert_eq!(after["total"], 0);
                    assert_eq!(after["entries"], json!([]));
                }
                elapsed
            }
        })
        .buffer_unordered(8)
        .collect::<Vec<_>>()
        .await;
    delays.sort_unstable();
    eprintln!(
        "100 receipts, 32 reads, concurrency 8, p95={:?}",
        delays[30]
    );
    assert!(delays[30] < problems::MAX_TIME);
    profiles
        .update_one(doc! {"_id":&ids[0]}, doc! {"$set":{"published":false}})
        .await
        .unwrap();
    read(&path, StatusCode::NOT_FOUND).await;
    db.drop().await.unwrap();
}

// 31 discoverable organizations, one legacy link-only profile and one unpublished
// profile. The first team spans two pages of contributors. The last public team is empty.
async fn directory_fixture(db: &mongodb::Database) -> Vec<String> {
    let mut profiles = vec![];
    let mut grants = vec![];
    let mut works = vec![];
    let mut catalog = vec![];
    let ids = (0..33)
        .map(|_| ObjectId::new().to_hex())
        .collect::<Vec<_>>();
    for (i, id) in ids.iter().enumerate() {
        let mut profile = doc! {
            "_id":id, "name":format!("Lab {i:02}"), "listed":i==31, "published":i!=32,
            "issuer":"private", "organizationId":format!("private-{i}"),
            "description":format!("Group {i}"), "website":"https://example.org/",
            "avatarUrl":"https://example.org/avatar.png",
        };
        if i != 31 {
            profile.insert("discoverable", true);
        }
        profiles.push(profile);
        let count = match i {
            0 => 22,
            30 => 0,
            _ => 10,
        };
        for j in 0..count {
            let author = if i == 0 { j % 21 } else { 0 };
            let github = (1000 + i * 100 + author).to_string();
            let term = format!("private-{github}");
            if j == author {
                grants.push(doc! {"subject":&term, "issuer":"private", "terms":[
                {"id":&term, "publicId":id, "githubId":&github, "shared":true}]});
            }
            let problem = format!("L4H-20261209-12{i:02}{j:02}-ABCD-Formal");
            let subject = match i {
                0 if j % 2 == 0 => "algebra",
                1 => "analysis",
                31 | 32 => "unlisted",
                _ => "physics",
            };
            let receipt = ObjectId::new();
            catalog.push(doc! {
                "stage":"ready", "problemId":&problem, "acceptedSolution":{"proofId":receipt},
                "publicEvidence":{"acceptedProof":{"author":{"githubId":&github}}},
                "subjects":[subject],
                "tags":[{"category":"subject","key":subject},{"category":"form","key":"conjecture"}],
            });
            works.push(doc! {
                "_id":problem, "termId":term,"publicId":id,"receiptId":receipt,"githubId":&github,
                "login":format!("author-{github}"),"title":format!("Title {i}-{j}"),
                "verifiedAt":DateTime::from_millis(1_780_000_000_000 + 1_000 * (100*i+j) as i64),
                "verdict":if j%4==0 {"disproved"} else {"proved"},
                "category":if j%3==0 {"openResolutions"} else {"formalizations"},
            });
        }
    }
    assert_eq!(works.len(), 332);
    db.collection::<Document>(PROFILES)
        .insert_many(profiles)
        .await
        .unwrap();
    db.collection::<Document>(AFFILIATIONS)
        .insert_many(grants)
        .await
        .unwrap();
    db.collection::<Document>("proofProblems")
        .insert_many(catalog)
        .await
        .unwrap();
    db.collection::<Document>(CONTRIBUTIONS)
        .insert_many(works)
        .await
        .unwrap();
    ids
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn directory_pages_filters_and_authorizations_survive_read_failures_and_load() {
    let (env, db) = mongo_fixture().await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.research_board.wait_for_startup().await;
    app.hot_problems.wait_for_startup().await;
    let ids = directory_fixture(&db).await;
    account::indexes(&app).await.unwrap();
    let read = async |url: &str| public_get(&app, url, StatusCode::OK).await;
    let team = |i: usize| format!("{DIRECTORY}/{}", ids[i]);
    let name_order = format!("{DIRECTORY}?sort=name");
    let first = read(&name_order).await;
    assert_eq!(first["total"], 31);
    assert_eq!(first["nextOffset"], 20);
    assert!(!first.to_string().contains("unlisted"));
    assert!(!first.to_string().contains("conjecture"));
    let second = read(&format!("{name_order}&offset=20")).await;
    assert_eq!(second["nextOffset"], Value::Null);
    let returned = [&first, &second]
        .into_iter()
        .flat_map(|p| p["entries"].as_array().unwrap())
        .map(|row| row["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(returned, ids[..31]);
    let empty = &second["entries"][10];
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["latest"], Value::Null);
    assert_eq!(read(&team(31)).await["total"], 10);
    public_get(&app, &team(32), StatusCode::NOT_FOUND).await;
    let by_count = read(&format!("{DIRECTORY}?sort=total")).await;
    assert_eq!(by_count["entries"][0]["id"], ids[0]);
    let recent = read(&format!("{DIRECTORY}?sort=recent")).await;
    assert_eq!(recent["entries"][0]["id"], ids[29]);
    assert_eq!(read(&format!("{DIRECTORY}?q=Ab%200")).await["total"], 10);
    assert_eq!(read(&format!("{DIRECTORY}?q=Lab.")).await["total"], 0);
    let search = read(&format!("{DIRECTORY}?q=Lab%200&subject=algebra")).await;
    assert_eq!(search["total"], 1);
    let result = &search["entries"][0];
    assert_eq!(result["id"], ids[0]);
    assert_eq!(result["description"], "Group 0");
    assert_eq!(result["website"], "https://example.org/");
    assert_eq!(result["avatarUrl"], "https://example.org/avatar.png");
    assert_eq!(result["contributors"], 21);
    assert_eq!(result["latest"]["title"], "Title 0-21");
    for (page, count) in [(&first, 1), (result, 11)] {
        assert!(page["subjects"]
            .as_array()
            .unwrap()
            .contains(&json!({"key":"algebra","count":count})));
    }
    let path = team(0);
    let profile = read(&path).await;
    assert_eq!(profile["total"], 22);
    assert_eq!(profile["matched"], 22);
    assert_eq!(profile["subjects"], result["subjects"]);
    assert_eq!(profile["authors"][0]["githubId"], "1000");
    assert_eq!(profile["authors"][0]["count"], 2);
    assert_eq!(profile["nextContributorOffset"], 20);
    let filtered = read(&format!(
        "{path}?subject=algebra&category=openResolutions&verdict=disproved&contributorOffset=20"
    ))
    .await;
    assert_eq!(filtered["matched"], 2);
    assert_eq!(filtered["entries"][0]["title"], "Title 0-12");
    assert_eq!(filtered["entries"][1]["title"], "Title 0-0");
    assert_eq!(filtered["nextOffset"], Value::Null);
    for key in [
        "total",
        "contributors",
        "subjects",
        "formalizations",
        "openResolutions",
    ] {
        assert_eq!(filtered[key], profile[key], "{key}");
    }
    assert_eq!(filtered["authors"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["nextContributorOffset"], Value::Null);

    // The source can be corrected before the asynchronous contribution row.
    let catalog = db.collection::<Document>("proofProblems");
    let obsolete = "L4H-20261209-120209-ABCD-Formal";
    catalog
        .update_one(
            doc! {"problemId":obsolete},
            doc! {"$set":{"acceptedSolution.proofId":ObjectId::new()}},
        )
        .await
        .unwrap();
    let corrected = read(&team(2)).await;
    assert_eq!(corrected["total"], 9);
    assert!(!corrected.to_string().contains(obsolete));
    let directory_row = read(&format!("{DIRECTORY}?q=Lab%2002")).await;
    assert_eq!(directory_row["entries"][0]["total"], 9);
    assert_eq!(directory_row["entries"][0]["latest"]["title"], "Title 2-8");

    // Corrupt a required field in this isolated fixture. A failed lookup must
    // neither serve the previous page nor erase the rest of the organization's data.
    let profiles = db.collection::<Document>(PROFILES);
    profiles
        .update_one(
            doc! {"_id":&ids[0]},
            doc! {"$set":{"name":{"private":"invalid"}}},
        )
        .await
        .unwrap();
    public_get(&app, &path, StatusCode::SERVICE_UNAVAILABLE).await;
    profiles
        .update_one(doc! {"_id":&ids[0]}, doc! {"$set":{"name":"Lab 00"}})
        .await
        .unwrap();
    assert_eq!(read(&path).await, profile);
    eprintln!("profile name decode fault: 503, restored profile: 200 and identical");

    // A client holding a previously returned link must not retain access to
    // withdrawn author data, including the latest work and subject summaries.
    let revoked_path = team(1);
    assert_eq!(read(&revoked_path).await["total"], 10);
    let affiliations = db.collection::<Document>(AFFILIATIONS);
    let revoke = affiliations.update_one(
        doc! {"terms.publicId":&ids[1]},
        doc! {"$set":{"terms.0.shared":false}},
    );
    let (revoked, independent) = tokio::join!(async { revoke.await.unwrap() }, read(&path));
    assert_eq!(revoked.modified_count, 1);
    assert_eq!(independent, profile);
    use futures_util::{stream, StreamExt};
    let mut times = stream::iter(0..32)
        .map(|index| {
            let directory = index % 2 == 0;
            let url = if directory {
                &name_order
            } else {
                &revoked_path
            };
            let read = &read;
            async move {
                let start = std::time::Instant::now();
                let body = read(url).await;
                let elapsed = start.elapsed();
                let encoded = body.to_string();
                for marker in ["author-1100", "analysis", "Title 1-"] {
                    assert!(!encoded.contains(marker), "withdrawn {marker}");
                }
                let row = if directory {
                    &body["entries"][1]
                } else {
                    &body
                };
                assert_eq!(row["total"], 0);
                assert_eq!(row["contributors"], 0);
                assert_eq!(row["subjects"], json!([]));
                if directory {
                    assert_eq!(row["name"], "Lab 01");
                    assert_eq!(row["latest"], Value::Null);
                } else {
                    assert_eq!(row["authors"], json!([]));
                    assert_eq!(row["entries"], json!([]));
                }
                elapsed
            }
        })
        .buffer_unordered(8)
        .collect::<Vec<_>>()
        .await;
    times.sort_unstable();
    eprintln!("33 organizations, 332 receipts, 16 directory + 16 profile reads, concurrency 8, p50={:?}, p95={:?}, max={:?}, disclosures=0", times[15],times[30],times[31]);
    assert!(times[30] < problems::MAX_TIME);
    db.drop().await.unwrap();
}
