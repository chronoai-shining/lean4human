use super::*;
use crate::papers::assignment_io::{commit, inspect, Commit, Inspect, Inspection, Outcome};
use crate::test_http::{call, expect};
use mongodb::bson::{doc, DateTime, Document};

#[path = "paper_quality.rs"]
mod paper_quality;
#[path = "paper_review_pilot.rs"]
mod paper_review_pilot;

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_discovery_requires_text_indexes_in_all_readers() {
    let (app, _server) = fixture_on(mongo_settings()).await;
    let mut row = doc! {"problemId":"L4H-20261211-145831-ABCD-Search","stage":"ready","title":"Local",
    "references":[{"role":"open-as-of","url":"https://doi.org/10.1234/geometry",
    "citation":"Algebraic Geometry","translations":{"zh":{"citation":"代数几何"}}}]};
    crate::papers::work_sources::write_problem_sources(&mut row);
    app.store
        .durable_collection("proofProblems")
        .insert_one(row)
        .await
        .unwrap();
    let h = HeaderMap::new();
    let base = "/api/v1/paper-discovery";
    let reader = || agent("paper-reader");
    let follows = "/api/v1/account/paper-follows";
    let id = crate::auth::sha256("doi:10.1234/geometry");
    crate::papers::discovery::prepare_search(&app)
        .await
        .unwrap();
    for (field, expected) in [
        ("q=geometry", 1),
        ("q=MeTrY", 0),
        ("title=algebraic+geometry&locale=en", 1),
        ("title=geometry&locale=en&source=doi", 1),
        ("title=%E4%BB%A3%E6%95%B0%E5%87%A0%E4%BD%95&locale=zh", 1),
        ("q=geometry&title=astronomy", 0),
    ] {
        let page = expect(
            &app,
            M::GET,
            &format!("{base}?{field}"),
            &h,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(page["total"], expected, "{field}");
    }
    expect(
        &app,
        M::POST,
        follows,
        &reader(),
        json!({"expectedVersion":0,"follow":"title=geometry"}),
        200,
    )
    .await;
    expect(
        &app,
        M::POST,
        follows,
        &reader(),
        json!({"expectedVersion":1,"follow":"source=doi"}),
        200,
    )
    .await;
    app.store
        .durable_collection("papers")
        .drop_index("paper_source_text_v1")
        .await
        .unwrap();
    for path in [
        format!("{base}?q=geometry&workId={id}"),
        format!("{base}/{id}?title=Geometry"),
        format!("{base}/updates?title=Geometry"),
        format!("{base}/updates.rss?q=geometry"),
        format!("{base}/updates.atom?q=10.1234/geometry"),
        format!("{follows}/updates"),
    ] {
        let error = expect(&app, M::GET, &path, &reader(), Value::Null, 503).await;
        assert_eq!(error["error"], "paper_search_index_unavailable", "{path}");
    }
    expect(
        &app,
        M::GET,
        &format!("{base}?title=---"),
        &h,
        Value::Null,
        400,
    )
    .await;
    assert_eq!(
        expect(&app, M::GET, base, &h, Value::Null, 200).await["total"],
        1
    );
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_discovery_keeps_all_identifier_candidates_and_pages_unfiltered_sources() {
    let (app, _server) = fixture_on(mongo_settings()).await;
    let paper = create(&app, "author", 'b').await;
    let input = json!({"requestId":uuid::Uuid::new_v4().to_string(),"roundId":paper["id"],
        "sourceSha256":paper["sourceSha256"],"expectedVersion":0,
        "metadata":{"doi":"10.1234/query","references":[{"citation":"DOI:10.1234/referenced"}]}});
    expect(
        &app,
        M::POST,
        "/api/v1/account/paper-supplements",
        &agent("author"),
        input,
        200,
    )
    .await;
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    for i in 0..21 {
        let url = if i == 0 {
            "https://doi.org/10.1234/query".to_owned()
        } else {
            format!("https://doi.org/10.1234/{i}")
        };
        let mut row = doc! {"stage":"ready","problemId":format!("L4H-20261211-145831-{i:04X}-Candidate"),
        "title":"Example","publicEvidence":{"status":"proved","version":1_i64},
        "references":[{"role":"open-as-of","citation":"Paper","url":url,
            "translations":{"zh":{"citation":if i==1{"参考 10.1234/QUERY"}else{"论文"}}}}]};
        crate::papers::work_sources::write_problem_sources(&mut row);
        problems.insert_one(row).await.unwrap();
    }
    let h = HeaderMap::new();
    let base = "/api/v1/paper-discovery";
    crate::papers::discovery::prepare_search(&app)
        .await
        .unwrap();
    let query = format!("{base}?q=https://doi.org/10.1234/Query");
    let combined = expect(&app, M::GET, &query, &h, Value::Null, 200).await;
    assert_eq!(combined["total"], 3);
    for (i, kind) in ["primary", "related", "citation"].iter().enumerate() {
        assert_eq!(combined["works"][i]["matchKind"], *kind);
    }
    let mention = expect(
        &app,
        M::GET,
        &format!("{base}?q=10.1234/referenced"),
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(mention["works"][0]["matchKind"], "citation");
    let page = expect(&app, M::GET, base, &h, Value::Null, 200).await;
    assert_eq!(page["total"], 22);
    let last = expect(
        &app,
        M::GET,
        &format!("{base}?cursor={}", page["nextCursor"].as_str().unwrap()),
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(last["total"], 22);
    assert_eq!(last["works"].as_array().unwrap().len(), 2);
    assert!(last["nextCursor"].is_null());
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_discovery_updates_read_only_current_public_supplements() {
    let (app, _server) = fixture_on(mongo_settings()).await;
    let paper = create(&app, "author", 'b').await;
    let path = "/api/v1/account/paper-supplements";
    let mut input = json!({"requestId":uuid::Uuid::new_v4().to_string(),"roundId":paper["id"],
        "sourceSha256":paper["sourceSha256"],"expectedVersion":0,
        "metadata":{"title":"A short note","doi":"10.1234/Short",
            "authors":[{"name":"Éva","orcid":"0000-0002-1825-0097"}],"categories":["math.NT","math.CO"]}});
    expect(&app, M::POST, path, &agent("author"), input.clone(), 200).await;
    crate::papers::discovery::prepare_search(&app)
        .await
        .unwrap();
    let h = HeaderMap::new();
    let query =
        "/api/v1/paper-discovery?q=doi:10.1234/SHORT&authorId=0000-0002-1825-0097&missing=abstract";
    let work = expect(&app, M::GET, query, &h, Value::Null, 200).await;
    assert_eq!(work["total"], 1);
    assert_eq!(work["works"][0]["metadataSource"]["roundId"], paper["id"]);
    let updates = "/api/v1/paper-discovery/updates?category=math.NT&category=math.CO";
    let page = expect(&app, M::GET, updates, &h, Value::Null, 200).await;
    assert_eq!(page["total"], 1);
    assert_eq!(page["events"][0]["kind"], "collected");
    let follows = "/api/v1/account/paper-follows";
    let inbox = "/api/v1/account/paper-follows/updates";
    let reader = || agent("paper-reader");
    for (n, filter) in ["category=math.NT", "authorId=0000-0002-1825-0097"]
        .iter()
        .enumerate()
    {
        expect(
            &app,
            M::POST,
            follows,
            &reader(),
            json!({"expectedVersion":n,"follow":filter}),
            200,
        )
        .await;
    }
    let matched = expect(&app, M::GET, inbox, &reader(), Value::Null, 200).await;
    assert_eq!(matched["total"], 1);
    let mark = &matched["events"][0]["position"];
    assert!(mark.is_string());
    expect(
        &app,
        M::POST,
        follows,
        &reader(),
        json!({"expectedVersion":2,"readThrough":mark}),
        200,
    )
    .await;
    let reread = expect(&app, M::GET, inbox, &reader(), Value::Null, 200).await;
    assert_eq!(reread["readThrough"], *mark);
    assert_eq!(reread["version"], 3);
    input["requestId"] = json!(uuid::Uuid::new_v4().to_string());
    input["withdraw"] = json!(true);
    input["expectedVersion"] = json!(1);
    input.as_object_mut().unwrap().remove("metadata");
    expect(&app, M::POST, path, &agent("author"), input, 200).await;
    assert_eq!(
        expect(&app, M::GET, inbox, &reader(), Value::Null, 200).await["total"],
        0
    );
    for url in [updates, query] {
        assert_eq!(
            expect(&app, M::GET, url, &h, Value::Null, 200).await["total"],
            0
        );
    }
    let all = expect(
        &app,
        M::GET,
        "/api/v1/paper-discovery/updates",
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(all["events"][0]["id"], page["events"][0]["id"]);
    app.store.db.drop().await.unwrap();
}
#[path = "paper_supplements.rs"]
mod paper_supplements;

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_discovery_progress_counts_sources_across_cursor_batches() {
    let app = Application::new(defaults(), &mongo_settings())
        .await
        .unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let rows = (0..=513).map(|i| {
        let mut row = doc! {"stage":"ready","problemId":format!("L4H-20261211-145831-AE70-Batch{i}"),
            "title":"Problem","publicEvidence":{"version":1_i64,"status":"unproved"}};
        if i != 0 {
            row.insert("references", vec![doc! {"role":"open-as-of",
                "url":format!("https://doi.org/10.1234/source-{i}"),"citation":format!("Work {i}")}]);
        }
        crate::papers::work_sources::write_problem_sources(&mut row);
        row
    });
    problems.insert_many(rows).await.unwrap();
    let url = "/api/v1/paper-discovery?sort=progress&facet=problemStatus";
    let page = expect(&app, M::GET, url, &HeaderMap::new(), Value::Null, 200).await;
    assert_eq!(page["total"], 513);
    assert_eq!(page["facets"]["problemStatus"]["options"][0]["count"], 513);
    assert!(page["nextCursor"].is_string());
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_discovery_progress_groups_before_filtering_and_rechecks_the_latest_pointer() {
    let app = Application::new(defaults(), &mongo_settings())
        .await
        .unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let records = app.store.durable_collection(crate::store::PROOF_RECORDS);
    let receipt = |day: u32| ObjectId::parse_str(format!("{:08x}{day:016x}", day * 86400)).unwrap();
    for (day, status) in [(1, "proved"), (2, "disproved"), (3, "unproved")] {
        let key = format!("L4H-20261211-145831-AE70-Grouped{day}");
        let repo = day.to_string();
        let mut row = doc! {"stage":"ready","problemId":&key,"title":"Example",
        "publicEvidence":{"version":1_i64,"status":status},"repository":{"id":&repo,"installationId":"456"},
        "target":{"id":"proposition","digest":VERIFIED_DIGEST,"baselineSha":"a".repeat(40)},
        "references":[{"role":"open-as-of","url":"https://doi.org/10.1234/grouped","citation":"A shared source"}]};
        if status != "unproved" {
            row.insert("proofDecision", receipt(day));
            records.insert_one(doc!{"_id":receipt(day),"problemId":&key,"repositoryId":repo,"installationId":"456",
                "targetId":"proposition","targetDigest":VERIFIED_DIGEST,"baselineSha":"a".repeat(40),
                "runId":day.to_string(),"runAttempt":1_i64,"pullRequestNumber":"2","verdict":status,
                "proofSha":format!("{day:040x}"),"receiptEvidence":verified_receipt_fixture()}).await.unwrap();
        }
        crate::papers::work_sources::write_problem_sources(&mut row);
        problems.insert_one(row).await.unwrap();
    }
    let path = "/api/v1/paper-discovery?sort=progress&problemStatus=unproved&facet=problemStatus";
    let h = HeaderMap::new();
    for day in [2, 1] {
        if day == 1 {
            records
                .update_one(doc! {"_id":receipt(2)}, doc! {"$set":{"targetId":"other"}})
                .await
                .unwrap();
        }
        let result = expect(&app, M::GET, path, &h, Value::Null, 200).await;
        let full = expect(
            &app,
            M::GET,
            &format!("{path}&dateField=progress"),
            &h,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(result, full);
        assert_eq!(result["total"], 1);
        assert_eq!(result["works"][0]["matchedProblemCount"], 1);
        assert_eq!(
            result["works"][0]["progressAt"],
            crate::proofs::verified_at(receipt(day))
        );
        let options = result["facets"]["problemStatus"]["options"]
            .as_array()
            .unwrap();
        assert_eq!(options.len(), 3);
        assert!(options.iter().all(|option| option["count"] == 1));
    }
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_discovery_progress_uses_only_the_bound_decision() {
    let app = Application::new(defaults(), &mongo_settings())
        .await
        .unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let records = app.store.durable_collection(crate::store::PROOF_RECORDS);
    let id = |day: u32| ObjectId::parse_str(format!("{:08x}{:016x}", day * 86400, day)).unwrap();
    let key = |i| format!("L4H-20261211-145831-AE70-Decision{i}");
    for i in 1..=7 {
        let mut row = doc! {"stage":"ready","problemId":key(i),"title":"Problem",
        "publicEvidence":{"version":1_i64,"status":"proved"},"repository":{"id":"123","installationId":"456"},
        "target":{"id":"proposition","digest":VERIFIED_DIGEST,"baselineSha":"a".repeat(40)},
        "references":[{"role":"open-as-of","url":format!("https://doi.org/10.1234/work-{i}"),"citation":format!("Work {i}")}]};
        match i {
            1 => {
                row.insert("proofDecision", id(5));
            }
            2 => {} // Only this problem may use the historical unscoped receipt.
            3 => {
                row.insert("proofDecision", id(5));
            } // points to problem 1
            4 => {
                row.insert("proofDecision", mongodb::bson::Bson::Null);
            }
            5 => {
                row.insert("proofDecision", id(1));
            } // wrong target
            6 => {
                row.insert("proofDecision", id(6));
            } // wrong verdict
            _ => {
                row.insert("proofDecision", id(7));
            } // invalid evidence
        }
        crate::papers::work_sources::write_problem_sources(&mut row);
        problems.insert_one(row).await.unwrap();
    }
    for day in [5, 3, 1, 2, 6, 7] {
        let mut receipt = doc! {"_id":id(day),"repositoryId":"123","installationId":"456",
        "targetId":if day == 1 {"other"} else {"proposition"},"targetDigest":VERIFIED_DIGEST,
        "baselineSha":"a".repeat(40),"runId":day.to_string(),"runAttempt":1_i64,
        "pullRequestNumber":"2","verdict":if day == 6 {"disproved"} else {"proved"},
        "proofSha":format!("{day:040x}"),"receiptEvidence":verified_receipt_fixture()};
        if day == 5 {
            receipt.insert("problemId", key(1));
        }
        if day == 7 {
            receipt.remove("receiptEvidence");
        }
        records.insert_one(receipt).await.unwrap();
    }
    let url = "/api/v1/paper-discovery?sort=progress&facet=problemStatus&problemStatus=proved";
    let page = expect(&app, M::GET, url, &HeaderMap::new(), Value::Null, 200).await;
    assert_eq!(page["total"], 7);
    assert_eq!(page["facets"]["problemStatus"]["options"][0]["count"], 7);
    let works = page["works"].as_array().unwrap();
    for (work, problem, day) in [(&works[0], 1, 5), (&works[1], 2, 2)] {
        assert_eq!(work["matchedProblemIds"][0], key(problem));
        assert_eq!(work["progressAt"], crate::proofs::verified_at(id(day)));
    }
    assert!(works[2..].iter().all(|work| work["progressAt"].is_null()));
    assert!(works[2..]
        .windows(2)
        .all(|w| w[0]["id"].as_str() < w[1]["id"].as_str()));
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_discovery_updates_recheck_receipts_and_never_publish_private_parameters() {
    use axum::body::{to_bytes, Body};
    use tower::ServiceExt;
    let app = Application::new(defaults(), &mongo_settings())
        .await
        .unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let proof = ObjectId::new();
    let problem = "L4H-20261211-145831-AE70-FirstDecision";
    let base = "a".repeat(40);
    let records = app.store.durable_collection(crate::store::PROOF_RECORDS);
    for (id, sha) in [(proof, "b"), (ObjectId::new(), "c")] {
        records.insert_one(doc!{"_id":id,"problemId":problem,"repositoryId":"123","installationId":"456",
            "targetId":"proposition","targetDigest":VERIFIED_DIGEST,"baselineSha":&base,
            "runId":"1234","runAttempt":1_i64,"pullRequestNumber":"2","verdict":"proved",
            "proofSha":sha.repeat(40),"receiptEvidence":verified_receipt_fixture(),"privateField":"secret"}).await.unwrap();
    }
    problems.insert_one(doc!{"stage":"ready","problemId":problem,"title":"A & B < C",
        "publishedAt":DateTime::from_millis(1_700_000_000_000),"proofDecision":proof,
        "publicEvidence":{"version":1_i64,"status":"proved"},"repository":{"id":"123","installationId":"456"},
        "target":{"id":"proposition","digest":VERIFIED_DIGEST,"baselineSha":&base}}).await.unwrap();
    let papers = crate::papers::collection(&app).await.unwrap();
    let one = ObjectId::new();
    for (round, n) in [(one, 1), (ObjectId::new(), 2)] {
        papers
            .insert_one(
                doc! {"_id":round,"status":"completed","pointCount":1,"owner":"secret",
                "paperIdentity":format!("https://doi.org/10.1234/example-{n}"),"title":"Paper",
                "planResults":[{"kind":"local","problemId":problem,"locator":"A"}]},
            )
            .await
            .unwrap();
    }
    let h = HeaderMap::new();
    let path = "/api/v1/paper-discovery/updates";
    let url = format!("{path}?kind=proved");
    let page = expect(&app, M::GET, &url, &h, Value::Null, 200).await;
    assert_eq!(page["total"], 1);
    let event = &page["events"][0];
    assert_eq!(event["receiptId"], proof.to_hex());
    assert_eq!(event["works"].as_array().unwrap().len(), 2);
    assert!(!page.to_string().contains("secret"));
    let combined = crate::papers::discovery::updates(
        &app,
        &["kind=proved".into(), "source=doi&kind=proved".into()],
        "en",
        None,
    )
    .await
    .unwrap();
    assert_eq!(combined["events"][0]["id"], event["id"]);
    assert_eq!(combined["total"], 1);
    let daily = expect(
        &app,
        M::GET,
        &format!("{path}?day=2023-11-14&kind=problem"),
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(daily["total"], 1);
    for ext in ["atom", "rss"] {
        let req = axum::http::Request::builder()
            .uri(format!("{path}.{ext}?kind=proved&source=doi"))
            .header("if-none-match", "*")
            .body(Body::empty())
            .unwrap();
        let response = crate::router(app.clone())
            .await
            .unwrap()
            .oneshot(req)
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let xml = String::from_utf8(
            to_bytes(response.into_body(), 65536)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(xml.contains("A &amp; B &lt; C"));
        assert!(xml.contains(event["id"].as_str().unwrap()));
        assert!(!xml.contains("secret"));
    }
    for bad in [
        "?owner=secret",
        ".atom?account=secret",
        ".rss?user=secret",
        "?cursor=bad",
        "?day=2025-02-29",
    ] {
        expect(&app, M::GET, &format!("{path}{bad}"), &h, Value::Null, 400).await;
    }
    papers
        .update_one(doc! {"_id":one}, doc! {"$set":{"status":"withdrawn"}})
        .await
        .unwrap();
    let after = expect(&app, M::GET, &url, &h, Value::Null, 200).await;
    assert_eq!(after["events"][0]["id"], event["id"]);
    assert_eq!(after["events"][0]["works"].as_array().unwrap().len(), 1);
    records
        .update_one(doc! {"_id":proof}, doc! {"$set":{"targetId":"other"}})
        .await
        .unwrap();
    assert_eq!(
        expect(&app, M::GET, &url, &h, Value::Null, 200).await["total"],
        0
    );
    papers
        .update_many(doc! {}, doc! {"$set":{"status":"withdrawn"}})
        .await
        .unwrap();
    assert_eq!(
        expect(&app, M::GET, path, &h, Value::Null, 200).await["total"],
        0
    );
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_discovery_intersects_on_one_ready_problem_and_keeps_all_locations() {
    let app = Application::new(defaults(), &mongo_settings())
        .await
        .unwrap();
    let rounds = crate::papers::collection(&app).await.unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let first = "L4H-20261211-145831-AE70-NumberTheory";
    let second = "L4H-20261211-145829-AE6F-GraphTheory";
    let url = "https://arxiv.org/pdf/2611.37813v1#page=16";
    for (id, subject, status) in [(first, "nt", "proved"), (second, "graphs", "unproved")] {
        problems.insert_one(doc!{"problemId":id,"title":subject,"stage":"ready",
            "tags":[{"category":"source","key":"research-paper","en":"Paper","zh":"论文"},
                {"category":"subject","key":subject,"en":subject,"zh":subject}],
            "tagKeyAliases":[{"key":subject,"alias":format!("old-{subject}"),"category":"subject"}],
            "publicEvidence":{"status":status,"version":1_i64},
            "references":[{"role":"open-as-of","url":url,"citation":"Partition functions","locator":"p. 16"}]}).await.unwrap();
    }
    let round = ObjectId::new();
    rounds.insert_one(doc!{"_id":round,"paperIdentity":"https://arxiv.org/abs/2611.37813",
        "sourceUrl":url,"title":"Partitions","status":"completed","pointCount":2,
        "planResults":[{"kind":"create","problemId":first,"locator":"A"},{"kind":"local","problemId":first,"locator":"B"}]}).await.unwrap();
    let base = "/api/v1/paper-discovery";
    let h = HeaderMap::new();
    let filters = "problemSubject=nt&problemStatus=unproved&facet=problemSubject";
    let empty = expect(
        &app,
        M::GET,
        &format!("{base}?{filters}"),
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(empty["total"], 0);
    let options = empty["facets"]["problemSubject"]["options"]
        .as_array()
        .unwrap();
    assert!(options
        .iter()
        .any(|o| o["key"] == "graphs" && o["count"] == 1));
    assert!(options.iter().any(|o| o["key"] == "nt" && o["count"] == 0));
    let filters =
        "problemSubject=old-nt&problemSubject=graphs&problemStatus=proved&background=open-as-of";
    let page = expect(
        &app,
        M::GET,
        &format!("{base}?{filters}"),
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(page["total"], 1);
    let work = &page["works"][0];
    assert_eq!(work["matchedProblemIds"], json!([first]));
    assert_eq!(work["matchedProblemCount"], 1);
    assert_eq!(work["problemCounts"]["unproved"], 1);
    let path = format!("{base}/{}?{filters}", work["id"].as_str().unwrap());
    let detail = expect(&app, M::GET, &path, &h, Value::Null, 200).await;
    assert_eq!(detail["work"], *work);
    assert_eq!(detail["problems"].as_array().unwrap().len(), 1);
    assert_eq!(
        detail["problems"][0]["sources"].as_array().unwrap().len(),
        3
    );
    rounds
        .update_one(doc! {"_id":round}, doc! {"$set":{"status":"withdrawn"}})
        .await
        .unwrap();
    let changed = expect(&app, M::GET, &path, &h, Value::Null, 200).await;
    assert_eq!(
        changed["problems"][0]["sources"].as_array().unwrap().len(),
        1
    );
    assert!(!changed.to_string().contains(&round.to_hex()));
    problems
        .update_many(doc! {}, doc! {"$set":{"stage":"draft"}})
        .await
        .unwrap();
    expect(&app, M::GET, &path, &h, Value::Null, 404).await;
    app.store.db.drop().await.unwrap();
}

const CLAIM: &str = "/api/v1/papers/review-task";
const CAST: &str = "/api/v1/papers/reviews";
const PAPERS: &str = "/api/v1/papers";
const MINE: &str = "/api/v1/account/papers";

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_follows_cross_device_replay_is_private_and_cannot_resurrect_a_cancelled_filter() {
    let env = mongo_settings();
    let (app, _server) = fixture_on(env.clone()).await;
    let (peer, _other) = fixture_on(env).await;
    let base = "/api/v1/account/paper-follows";
    crate::papers::discovery::prepare_search(&app)
        .await
        .unwrap();
    let mine = || agent("paper-reader");
    let add = json!({"expectedVersion":0,"follow":"author=Ada&category=math.NT&author=Ada"});
    expect(&app, M::GET, base, &HeaderMap::new(), Value::Null, 401).await;
    let saved = expect(&app, M::POST, base, &mine(), add.clone(), 200).await;
    assert_eq!(
        saved,
        json!({"version":1,"filters":["author=ada&category=math.NT"],"readThrough":null})
    );
    assert_eq!(
        expect(&peer, M::POST, base, &mine(), add.clone(), 200).await,
        saved
    );
    let other = expect(
        &peer,
        M::GET,
        base,
        &agent("other-reader"),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(other, json!({"version":0,"filters":[],"readThrough":null}));
    for invalid in [
        "cursor=secret",
        "locale=en",
        "authorId=not-an-orcid",
        "subject=reader",
    ] {
        expect(
            &app,
            M::POST,
            base,
            &mine(),
            json!({"expectedVersion":1,"follow":invalid}),
            400,
        )
        .await;
    }
    let remove = json!({"expectedVersion":1,"unfollow":"category=math.NT&author=ADA"});
    let cleared = expect(&peer, M::POST, base, &mine(), remove.clone(), 200).await;
    assert_eq!(
        cleared,
        json!({"version":2,"filters":[],"readThrough":null})
    );
    expect(&app, M::POST, base, &mine(), add, 409).await;
    assert_eq!(
        expect(&app, M::POST, base, &mine(), remove, 200).await,
        cleared
    );
    let page = expect(
        &app,
        M::GET,
        &format!("{base}/updates?locale=zh"),
        &mine(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(page["events"], json!([]));
    expect(
        &app,
        M::POST,
        base,
        &mine(),
        json!({"expectedVersion":2,"readThrough":"invalid"}),
        400,
    )
    .await;
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_locations_replay_and_remain_owner_scoped() {
    let env = mongo_settings();
    let (app, _server) = fixture_on(env.clone()).await;
    let (peer, _second) = fixture_on(env).await;
    let base = "/api/v1/account/paper-trees";
    let author = || agent("location-author");
    let uuid = || uuid::Uuid::new_v4().to_string();
    let sample: Value =
        serde_json::from_str(include_str!("../../spec/paper-tree-cases.json")).unwrap();
    let mut point = sample["point"].clone();
    point["key"] = json!("q");
    let draft = json!({"requestId":uuid(),"expectedRevision":0,"nodes":[{"key":"root","title":"First"}],
        "edit":{"node":"root","text":"设 $n$ 为自然数。"}});
    let saved = expect(&app, M::POST, base, &author(), draft, 200).await;
    let tree = format!("{base}/{}", saved["treeId"].as_str().unwrap());
    let batch = json!({"requestId":uuid(),"node":"root","expectedRevision":1,
        "points":[point],"contentLicense":"CC-BY-4.0"});
    let leaf = expect(
        &app,
        M::POST,
        &format!("{tree}/points"),
        &author(),
        batch,
        200,
    )
    .await;
    assert_eq!(leaf["results"][0]["status"], "saved");
    let path = format!("{tree}/locations");
    let request = uuid();
    let mut input = json!({"requestId":request,"revision":2,"node":"root","expectedLocationRevision":0,
        "locations":[{"id":"selection","target":{"pointKey":"q"},"text":{"start":4,"end":7}}]});
    let receipt = expect(&app, M::POST, &path, &author(), input.clone(), 200).await;
    assert_eq!(receipt["locationRevision"], 1);
    assert_eq!(
        expect(&peer, M::POST, &path, &author(), input.clone(), 200).await,
        receipt
    );
    let lookup = format!("{path}/requests/{request}");
    assert_eq!(
        expect(&peer, M::GET, &lookup, &author(), Value::Null, 200).await,
        receipt
    );
    let query = format!("{path}?node=root&revision=2");
    let other = browser(&app, "other", None);
    expect(&app, M::GET, &lookup, &other, Value::Null, 404).await;
    expect(&app, M::GET, &query, &other, Value::Null, 404).await;
    let current = expect(&app, M::GET, &query, &author(), Value::Null, 200).await;
    assert_eq!(current["locations"], input["locations"]);
    input["expectedLocationRevision"] = json!(1);
    expect(&app, M::POST, &path, &author(), input.clone(), 409).await;
    input["requestId"] = json!(uuid());
    let mut right = input.clone();
    right["requestId"] = json!(uuid());
    right["locations"] = json!([]);
    let (a, b) = tokio::join!(
        call(&app, M::POST, &path, author(), input),
        call(&peer, M::POST, &path, author(), right)
    );
    let mut codes = [a.0.as_u16(), b.0.as_u16()];
    codes.sort();
    assert_eq!(codes, [200, 409]);
    assert_eq!(
        expect(&app, M::GET, &query, &author(), Value::Null, 200).await["locationRevision"],
        2
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn private_tree_writes_replay_and_compete_across_replicas() {
    let env = mongo_settings();
    let (app, _server) = fixture_on(env.clone()).await;
    let (peer, _other) = fixture_on(env).await;
    let path = "/api/v1/account/paper-trees";
    let author = || agent("author");
    let other = browser(&app, "other", None);
    let mut create = json!({"requestId":uuid::Uuid::new_v4().to_string(),"expectedRevision":0,
        "nodes":[{"key":"root","title":"Private"}],"contentLicense":"CC-BY-4.0",
        "edit":{"node":"root","text":"设 $n$ 为自然数。"},"freeze":true});
    let saved = expect(&app, M::POST, path, &author(), create.clone(), 200).await;
    let replay = expect(&peer, M::POST, path, &author(), create.clone(), 200).await;
    assert_eq!(saved, replay);
    let id = saved["treeId"].as_str().unwrap();
    let url = format!("{path}/{id}");
    expect(&app, M::GET, &url, &HeaderMap::new(), Value::Null, 401).await;
    expect(&peer, M::GET, &url, &other, Value::Null, 404).await;
    assert_eq!(
        expect(&app, M::GET, path, &other, Value::Null, 200).await["trees"],
        json!([])
    );
    assert_eq!(
        expect(&peer, M::GET, path, &author(), Value::Null, 200).await["trees"][0]["treeId"],
        id
    );
    create["treeId"] = json!(id);
    create["expectedRevision"] = json!(1);
    create["edit"]["text"] = json!("v2");
    expect(&app, M::POST, path, &author(), create.clone(), 409).await;
    create["requestId"] = json!(uuid::Uuid::new_v4().to_string());
    let mut concurrent = create.clone();
    concurrent["requestId"] = json!(uuid::Uuid::new_v4().to_string());
    concurrent["edit"]["text"] = json!("other v2");
    let (left, right) = tokio::join!(
        call(&app, M::POST, path, author(), create),
        call(&peer, M::POST, path, author(), concurrent)
    );
    let mut statuses = [left.0.as_u16(), right.0.as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
    let frozen = expect(
        &app,
        M::GET,
        &format!("{url}?revision=1&node=root"),
        &author(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(frozen["material"]["text"], "设 $n$ 为自然数。");
    assert_eq!(
        expect(&peer, M::GET, &url, &author(), Value::Null, 200).await["revision"],
        2
    );
}
const POLICY_ADMIN: &str = "c22978dc-3e07-4261-9f09-37de3752d92a";

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn tree_external_scope_is_unique_across_aliases_and_new_editions_keep_old_ballots() {
    let config = mongo_settings();
    let (app, _server) = fixture_on(config.clone()).await;
    let (peer, _other) = fixture_on(config).await;
    let owner = || agent("edition-owner");
    let base = "/api/v1/account/paper-trees";
    let mut draft = json!({
        "requestId":uuid::Uuid::new_v4().to_string(),"expectedRevision":0,
        "paperIdentity":"https://doi.org/10.1216/rmj-1985-15-2-353",
        "nodes":[{"key":"root","title":"Atlas","children":["a","b"],"pages":[1,20]},
                 {"key":"a","title":"A","pages":[1,10]},
                 {"key":"b","title":"B","pages":[11,20]}],
        "source":{"sourceUrl":"https://paper.example/edition.pdf","sourceSha256":"a".repeat(64)},"pdfSha256":"a".repeat(64),
        "contentLicense":"CC-BY-4.0","freeze":true
    });
    let first = expect(&app, M::POST, base, &owner(), draft.clone(), 200).await;
    let url = format!("{base}/{}/reviews", first["treeId"].as_str().unwrap());
    let submit = |revision: i64, node: &str| json!({"revision":revision,"node":node});
    draft["treeId"] = first["treeId"].clone();
    draft["expectedRevision"] = json!(1);
    draft["requestId"] = json!(uuid::Uuid::new_v4().to_string());
    draft["nodes"][0]["children"][0] = json!("alias");
    draft["nodes"][1]["key"] = json!("alias");
    draft["nodes"][1]["title"] = json!("Retitled chapter");
    expect(&peer, M::POST, base, &owner(), draft.clone(), 200).await;
    let (one, two) = tokio::join!(
        call(&app, M::POST, &url, owner(), submit(1, "a")),
        call(&peer, M::POST, &url, owner(), submit(2, "alias"))
    );
    let (accepted, rejected, rev, key) = if one.0 == StatusCode::OK {
        (one, two, 1, "a")
    } else {
        (two, one, 2, "alias")
    };
    assert_eq!(accepted.0, StatusCode::OK);
    let original = accepted.2;
    let approve = async |round: &Value, coverage: &str| {
        let claim = format!("{CLAIM}?trees=true");
        for who in ["first-reader", "second-reader", "third-reader"] {
            let task = expect(&peer, M::POST, &claim, &agent(who), Value::Null, 200).await;
            assert_eq!(task["paper"]["id"], round["id"]);
            let mut report = ballot(&task);
            report["coverage"] = json!(coverage);
            report["reviewDigest"] = round["treeScope"]["reviewDigest"].clone();
            expect(&peer, M::POST, CAST, &agent(who), report, 200).await;
        }
    };
    approve(&original, "Checked pages 1 to 10. No independent results.").await;
    let replay = expect(&app, M::POST, &url, &owner(), submit(rev, key), 200).await;
    assert_eq!(replay["id"], original["id"]);
    assert_eq!(replay["status"], "verified");
    let alias = if rev == 1 {
        submit(2, "alias")
    } else {
        submit(1, "a")
    };
    let duplicate = expect(&peer, M::POST, &url, &owner(), alias, 409).await;
    assert_eq!(duplicate["error"], "paper_range_already_submitted");
    assert_eq!(rejected.0, StatusCode::CONFLICT);
    assert_eq!(rejected.2, duplicate);
    assert!(duplicate.get("treeScope").is_none());
    let other = expect(&app, M::POST, &url, &owner(), submit(2, "b"), 200).await;
    assert_ne!(other["id"], original["id"]);
    assert_eq!(other["treeScope"]["pages"], json!([11, 20]));
    approve(&other, "Checked pages 11 to 20. No independent results.").await;
    draft["expectedRevision"] = json!(2);
    draft["requestId"] = json!(uuid::Uuid::new_v4().to_string());
    draft["source"]["sourceSha256"] = json!("b".repeat(64));
    draft["pdfSha256"] = json!("b".repeat(64));
    expect(&app, M::POST, base, &owner(), draft.clone(), 200).await;
    let next = expect(&peer, M::POST, &url, &owner(), submit(3, "alias"), 200).await;
    assert_ne!(next["id"], original["id"]);
    assert_eq!(next["status"], "pending");
    assert_eq!(next["sourceSha256"], "b".repeat(64));
    let pinned = format!("{url}?revision={rev}&node={key}");
    let old = expect(&peer, M::GET, &pinned, &owner(), Value::Null, 200).await;
    assert_eq!(old["id"], original["id"]);
    assert_eq!(old["status"], "verified");
    assert_eq!(old["treeScope"], original["treeScope"]);
    assert_eq!(old["sourceSha256"], "a".repeat(64));
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn tree_votes_are_account_bound_and_children_cannot_approve_an_incomplete_parent() {
    let (app, _server) = fixture().await;
    let owner = browser(&app, "tree-owner", None);
    let tree = expect(
        &app,
        M::POST,
        "/api/v1/account/paper-trees",
        &owner,
        json!({
            "requestId":uuid::Uuid::new_v4().to_string(),"expectedRevision":0,
            "nodes":[{"key":"root","title":"Atlas","children":["a","b"],"pages":[1,100]},
                      {"key":"a","title":"Chapter A","pages":[1,40]},
                      {"key":"b","title":"Chapter B","pages":[51,100]}],
            "pdfSha256":"a".repeat(64),"source":{"sourceUrl":"https://paper.example/atlas.pdf","sourceSha256":"a".repeat(64),
                "edition":"first","authorization":"Open access"},
            "contentLicense":"CC-BY-4.0","freeze":true
        }),
        200,
    )
    .await;
    let url = format!(
        "/api/v1/account/paper-trees/{}/reviews",
        tree["treeId"].as_str().unwrap()
    );
    let node = |name: &str| json!({"revision":1,"node":name});
    let request = format!("{CLAIM}?trees=true");
    assert_eq!(
        expect(&app, M::POST, &url, &owner, node("root"), 409).await["error"],
        "paper_child_pending"
    );
    for key in ["a", "b"] {
        let paper = expect(&app, M::POST, &url, &owner, node(key), 200).await;
        assert_eq!(paper["treeScope"]["node"], key);
        assert_eq!(paper["sourceSha256"], "a".repeat(64));
        assert_eq!(paper["pointCount"], 0);
        let path = format!("{PAPERS}/{}", paper["id"].as_str().unwrap());
        expect(&app, M::GET, &path, &HeaderMap::new(), Value::Null, 404).await;
        let public = expect(&app, M::GET, PAPERS, &HeaderMap::new(), Value::Null, 200).await;
        assert_eq!(public["papers"], json!([]));
        assert!(claim(&app, "old-reader").await["paper"].is_null());
        let skipped = expect(
            &app,
            M::POST,
            &request,
            &agent("tree-owner"),
            Value::Null,
            200,
        )
        .await;
        assert!(skipped["paper"].is_null());
        for who in ["reader-a", "reader-b", "reader-c"] {
            let task = expect(&app, M::POST, &request, &agent(who), Value::Null, 200).await;
            assert_eq!(task["paper"]["id"], paper["id"]);
            let mut report = ballot(&task);
            report["coverage"]=json!("Checked the assigned pages including notes. No independent mathematical statements.");
            report["reviewDigest"] = json!("f".repeat(64));
            expect(&app, M::POST, CAST, &agent(who), report.clone(), 400).await;
            report["reviewDigest"] = paper["treeScope"]["reviewDigest"].clone();
            expect(&app, M::POST, CAST, &agent("impostor"), report.clone(), 409).await;
            expect(&app, M::POST, CAST, &agent(who), report.clone(), 200).await;
            expect(&app, M::POST, CAST, &agent(who), report, 200).await;
        }
        let result = expect(&app, M::POST, &url, &owner, node(key), 200).await;
        assert_eq!(result["status"], "verified");
        assert_eq!(result["id"], paper["id"]);
    }
    let rejected = expect(&app, M::POST, &url, &owner, node("root"), 409).await;
    assert_eq!(rejected["error"], "paper_coverage_gap");
    assert_eq!(rejected["missing"], json!([[41, 50]]));
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn tree_appendix_omission_is_confirmed_then_repaired_on_a_new_revision() {
    let config = mongo_settings();
    let (app, _server) = fixture_on(config.clone()).await;
    let base = "/api/v1/account/paper-trees";
    let owner = browser(&app, "appendix-owner", None);
    let uuid = || uuid::Uuid::new_v4().to_string();
    let mut draft = json!({"requestId":uuid(),"expectedRevision":0,"freeze":true,
        "nodes":[{"key":"root","title":"Book","children":["appendix"]},
            {"key":"appendix","title":"Appendix A"}],
        "edit":{"node":"appendix","text":"Lemma A.1. Adding zero preserves a natural number."},
        "contentLicense":"CC-BY-4.0"});
    let created = expect(&app, M::POST, base, &owner, draft.clone(), 200).await;
    let tree = created["treeId"].as_str().unwrap();
    let url = format!("{base}/{tree}/reviews");
    let task_url = format!("{CLAIM}?trees=true");
    let submit = |revision| json!({"revision":revision,"node":"appendix"});
    let first = expect(&app, M::POST, &url, &owner, submit(1), 200).await;
    let detail = format!("{PAPERS}/{}", first["id"].as_str().unwrap());
    let claim = async |app: &App, who: &str| {
        expect(app, M::POST, &task_url, &agent(who), Value::Null, 200).await
    };
    let report = |task: &Value| {
        let mut vote = ballot(task);
        vote["reviewDigest"] = task["paper"]["treeScope"]["reviewDigest"].clone();
        vote
    };
    let initial = claim(&app, "finder").await;
    assert_eq!(initial["paper"]["id"], first["id"]);
    let mut objection = report(&initial);
    objection["complete"] = json!(false);
    objection["findings"] = json!([{"locator":"Appendix A, Lemma A.1","claim":"The inventory omits the identity.",
        "evidence":"The first sentence states the right identity for natural number addition."}]);
    expect(
        &app,
        M::POST,
        CAST,
        &agent("finder"),
        objection.clone(),
        200,
    )
    .await;
    let (other, _second) = fixture_on(config.clone()).await;
    expect(&other, M::POST, CAST, &agent("finder"), objection, 200).await;
    let witness = claim(&app, "witness").await;
    assert_eq!(witness["paper"]["treeScope"], initial["paper"]["treeScope"]);
    assert_eq!(
        witness["pendingFindings"][0]["locator"],
        "Appendix A, Lemma A.1"
    );
    let mut confirmation = report(&witness);
    confirmation["complete"] = json!(false);
    confirmation["responses"] = json!([{"id":witness["pendingFindings"][0]["id"],"verdict":"confirmed",
        "evidence":"I checked the pinned appendix and the list is empty."}]);
    expect(
        &other,
        M::POST,
        CAST,
        &agent("witness"),
        confirmation.clone(),
        200,
    )
    .await;
    // Lose the response and both replicas after the independent decision.
    app.paper_dispatch.shutdown(&app).await.unwrap();
    other.paper_dispatch.shutdown(&other).await.unwrap();
    drop((app, other, _server, _second));
    let (app, _server) = fixture_on(config.clone()).await;
    let (other, _second) = fixture_on(config).await;
    expect(&app, M::POST, CAST, &agent("witness"), confirmation, 200).await;
    let returned = expect(&app, M::GET, &detail, &owner, Value::Null, 200).await;
    assert_eq!(returned["status"], "changes-requested");
    assert_eq!(
        returned["findingResults"][0]["locator"],
        "Appendix A, Lemma A.1"
    );
    assert_eq!(returned["findingResults"][0]["status"], "confirmed");
    assert!(returned["findingResults"][0].get("raisedBy").is_none());
    expect(
        &app,
        M::GET,
        &detail,
        &agent("unassigned"),
        Value::Null,
        404,
    )
    .await;
    expect(
        &app,
        M::POST,
        &url,
        &owner,
        json!({"revision":1,"node":"root"}),
        409,
    )
    .await;
    let sample: Value =
        serde_json::from_str(include_str!("../../spec/paper-tree-cases.json")).unwrap();
    let mut added = sample["point"].clone();
    added["key"] = json!("lemmaA");
    added["locator"] = json!("Appendix A, Lemma A.1");
    added["statement"] =
        json!({"en":"Adding zero preserves a natural number.","zh":"自然数加零保持不变。"});
    added["disposition"] = json!("external");
    added["evidence"] = json!({"target":"https://github.com/example/library/blob/900ec6ff98a3e6cd0511f378495b8fc8023bd06c/Example.lean#L10",
        "leanDeclaration":"Example.add_zero","searchEvidence":"Compared the theorem and domain with the pinned declaration."});
    let batch = json!({"node":"appendix","points":[added],"requestId":uuid(),"expectedRevision":1,"contentLicense":"CC-BY-4.0"});
    let saved = expect(
        &app,
        M::POST,
        &format!("{base}/{tree}/points"),
        &owner,
        batch,
        200,
    )
    .await;
    assert_eq!(saved["results"][0]["status"], "saved", "{saved}");
    draft["treeId"] = json!(tree);
    draft["expectedRevision"] = json!(2);
    draft["requestId"] = json!(uuid());
    expect(&app, M::POST, base, &owner, draft, 200).await;
    let next = expect(&app, M::POST, &url, &owner, submit(3), 200).await;
    assert_ne!(next["id"], first["id"]);
    assert_ne!(
        next["treeScope"]["reviewDigest"],
        first["treeScope"]["reviewDigest"]
    );
    for who in ["west", "north", "east"] {
        let task = claim(&app, who).await;
        assert_eq!(task["paper"]["id"], next["id"]);
        assert_eq!(
            task["paper"]["points"][0]["locator"],
            "Appendix A, Lemma A.1"
        );
        expect(&other, M::POST, CAST, &agent(who), report(&task), 200).await;
    }
    assert_eq!(
        expect(&app, M::POST, &url, &owner, submit(3), 200).await["status"],
        "verified"
    );
    let old = expect(&app, M::GET, &detail, &owner, Value::Null, 200).await;
    assert_eq!(old["findingResults"], returned["findingResults"]);
    let rows = crate::papers::collection(&app).await.unwrap();
    let original = rows
        .find_one(doc! {"_id":ObjectId::parse_str(first["id"].as_str().unwrap()).unwrap()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(original.get_array("votes").unwrap().len(), 2);
    assert_eq!(original.get_array("credits").unwrap().len(), 2);
    assert_eq!(original.get_array("findings").unwrap().len(), 1);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn private_tree_two_thousand_points_in_order_and_recoverable_batches() {
    let cases: Value =
        serde_json::from_str(include_str!("../../spec/paper-tree-cases.json")).unwrap();
    let env = mongo_settings();
    let (a, _s) = fixture_on(env.clone()).await;
    let (b, _t) = fixture_on(env).await;
    let h = browser(&a, "book-owner", None);
    let path = "/api/v1/account/paper-trees";
    let mut nodes = vec![json!({"key":"root","title":"Book","children":["I","II","appendix"]})];
    for key in ["I", "II", "appendix"] {
        let children: Vec<_> = cases["large"]["children"][key]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k.to_string())
            .collect();
        nodes.push(json!({"key":key,"title":key,"children":children}));
    }
    for key in 1..=12 {
        nodes.push(json!({"key":key.to_string(),"title":format!("Chapter {key}")}));
    }
    let request = || uuid::Uuid::new_v4().to_string();
    let mut draft = json!({"requestId":request(),"expectedRevision":0,"nodes":nodes,"contentLicense":"CC-BY-4.0"});
    let saved = expect(&a, M::POST, path, &h, draft.clone(), 200).await;
    let id = saved["treeId"].as_str().unwrap();
    let endpoint = format!("{path}/{id}/points");
    let mut revision = 1;
    let mut sequence = 0;
    let evidence = inventory('a')["points"][0]["disposition"].clone();
    for (i, size) in cases["large"]["leafSizes"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let node = (i + 1).to_string();
        let mut points = Vec::new();
        for j in 1..=size.as_u64().unwrap() {
            sequence += 1;
            let mut point = cases["point"].clone();
            point["disposition"] = json!("external");
            point["evidence"] = json!({"target":evidence["target"],
                "leanDeclaration":evidence["leanDeclaration"],"searchEvidence":evidence["searchEvidence"]});
            if i > 0 {
                point["derive"] = json!(["p1"]);
                point["cite"] = json!(["p2"]);
            }
            let k = if sequence == 2000 { 1 } else { sequence }.to_string();
            point["key"] = json!(format!("p{sequence}"));
            point["locator"] = json!(format!("p. {} Q{j}", i + 1));
            for lang in ["zh", "en"] {
                point["statement"][lang] = json!(cases["large"]["statement"][lang]
                    .as_str()
                    .unwrap()
                    .replace("{k}", &k));
            }
            points.push(point);
        }
        for batch in points.chunks(128) {
            let key = request();
            let input = json!({"requestId":key,"expectedRevision":revision,"node":node,"contentLicense":"CC-BY-4.0","points":batch});
            let receipt = expect(&a, M::POST, &endpoint, &h, input.clone(), 200).await;
            assert_eq!(receipt["results"].as_array().unwrap().len(), batch.len());
            for row in receipt["results"].as_array().unwrap() {
                assert_eq!(row["status"], "saved", "{row}");
            }
            revision += 1;
            assert_eq!(receipt["revision"], revision);
            let retry = expect(
                &b,
                M::GET,
                &format!("{path}/requests/{key}"),
                &h,
                Value::Null,
                200,
            )
            .await;
            assert_eq!(retry, receipt);
            assert_eq!(
                expect(&b, M::POST, &endpoint, &h, input, 200).await,
                receipt
            );
        }
    }
    draft["treeId"] = json!(id);
    draft["freeze"] = json!(true);
    draft["requestId"] = json!(request());
    draft["expectedRevision"] = json!(revision);
    draft["edit"] = json!({"node":"root","text":"A collection of exercises on natural numbers."});
    let root = expect(&b, M::POST, path, &h, draft, 200).await;
    assert_eq!(root["frozen"], true);
    assert!(!root.to_string().contains("statement"));
    let mut read = 0;
    for node in 1..=12 {
        let mut offset = 0;
        loop {
            let page = expect(
                &a,
                M::GET,
                &format!(
                    "{endpoint}?revision={}&node={node}&offset={offset}",
                    revision + 1
                ),
                &h,
                Value::Null,
                200,
            )
            .await;
            for item in page["points"].as_array().unwrap() {
                read += 1;
                assert_eq!(item["key"], format!("p{read}"));
            }
            let Some(next) = page["nextOffset"].as_u64() else {
                break;
            };
            assert!(next > offset);
            offset = next;
        }
    }
    assert_eq!(read, 2000);
    let reviews = format!("{path}/{id}/reviews");
    let work = auth::sha256(&format!("paper-tree/{id}"));
    let url = format!("/api/v1/paper-works/{work}/trees/{id}/{}", revision + 1);
    let anon = HeaderMap::new();
    expect(&a, M::GET, &url, &anon, Value::Null, 404).await;
    let approve = async |node: &str| {
        let round = expect(
            &a,
            M::POST,
            &reviews,
            &h,
            json!({"revision":revision+1,"node":node,"public":node=="root"}),
            200,
        )
        .await;
        for reader in ["first-reviewer", "second-reviewer", "third-reviewer"] {
            let task = expect(
                &a,
                M::POST,
                &format!("{CLAIM}?trees=true"),
                &agent(reader),
                Value::Null,
                200,
            )
            .await;
            assert_eq!(task["paper"]["id"], round["id"]);
            let mut report = ballot(&task);
            report["reviewDigest"] = round["treeScope"]["reviewDigest"].clone();
            expect(&a, M::POST, CAST, &agent(reader), report, 200).await;
        }
    };
    for node in 1..=11 {
        approve(&node.to_string()).await;
    }
    for node in ["I", "II"] {
        approve(node).await;
    }
    let missing = expect(
        &a,
        M::POST,
        &reviews,
        &h,
        json!({"revision":revision+1,"node":"root","public":true}),
        409,
    )
    .await;
    assert_eq!(missing["error"], "paper_child_pending");
    expect(&a, M::GET, &url, &anon, Value::Null, 404).await;
    for node in ["12", "appendix", "root"] {
        approve(node).await;
    }
    let mut count = 0;
    let mut pages = 0;
    let mut totals = Value::Null;
    for node in 1..=12 {
        let mut offset = 0;
        loop {
            let page = expect(
                &b,
                M::GET,
                &format!("{url}?node={node}&after={offset}&locale=zh"),
                &anon,
                Value::Null,
                200,
            )
            .await;
            if totals.is_null() {
                totals = page["metrics"].clone();
                assert_eq!(totals["points"], json!({"verified":2000,"total":2000}));
                assert!(totals["coverage"]["total"].is_null());
            }
            assert_eq!(page["metrics"], totals);
            let items = page["points"].as_array().unwrap();
            assert!(!items.is_empty() && items.len() <= 20);
            pages += 1;
            for (j, point) in items.iter().enumerate() {
                count += 1;
                assert_eq!(point["key"], format!("p{count}"));
                assert_eq!(point["locator"], format!("p. {node} Q{}", offset + j + 1));
                if node > 1 {
                    assert_eq!(point["derive"], json!(["p1"]));
                    assert_eq!(point["cite"], json!(["p2"]));
                }
                if count == 1 || count == 2 {
                    let field = if count == 1 { "usedBy" } else { "citedBy" };
                    let targets = point[field].as_array().unwrap();
                    assert_eq!(targets.len(), 1833);
                    for (k, target) in targets.iter().enumerate() {
                        assert_eq!(target, &format!("p{}", k + 168));
                    }
                }
            }
            let Some(next) = page["nextCursor"].as_u64() else {
                break;
            };
            assert_eq!(next as usize, offset + items.len());
            offset = next as usize;
        }
    }
    assert_eq!((count, pages), (2000, 108));
    let last = expect(
        &a,
        M::GET,
        &format!("{url}?point=p2000&locale=en"),
        &anon,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(
        last["points"].as_array().unwrap().last().unwrap()["key"],
        "p2000"
    );
    assert_eq!(last["metrics"], totals);
    let empty = expect(
        &a,
        M::GET,
        &format!("{url}?node=12&disposition=local&locale=en"),
        &anon,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(empty["points"], json!([]));
    assert_eq!(empty["metrics"], totals);
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn browser_consent_only_exposes_the_approved_root_even_for_an_empty_chapter() {
    let (app, _s) = fixture().await;
    let base = "/api/v1/account/paper-trees";
    let user = browser(&app, "editor", None);
    let anon = HeaderMap::new();
    let draft = json!({"requestId":uuid::Uuid::new_v4().to_string(),"expectedRevision":0,"freeze":true,
        "contentLicense":"CC-BY-4.0","nodes":[{"key":"root","title":"Preface"}],
        "edit":{"node":"root","text":"This preface contains acknowledgements only."}});
    let saved = expect(&app, M::POST, base, &user, draft, 200).await;
    let tree = saved["treeId"].as_str().unwrap();
    let work = auth::sha256(&format!("paper-tree/{tree}"));
    let directory = format!("/api/v1/paper-works/{work}");
    let detail = format!("{directory}/trees/{tree}/1");
    let submit = format!("{base}/{tree}/reviews");
    let body = json!({"revision":1,"node":"root","public":true});
    let receipt = expect(&app, M::POST, &submit, &user, body.clone(), 200).await;
    for reviewer in ["first", "second", "third"] {
        expect(&app, M::GET, &directory, &anon, Value::Null, 404).await;
        expect(&app, M::GET, &detail, &anon, Value::Null, 404).await;
        let task = expect(
            &app,
            M::POST,
            &format!("{CLAIM}?trees=true"),
            &agent(reviewer),
            Value::Null,
            200,
        )
        .await;
        let mut report = ballot(&task);
        report["reviewDigest"] = receipt["treeScope"]["reviewDigest"].clone();
        report["coverage"] = json!("Reviewed the entire preface. No independent claims.");
        expect(&app, M::POST, CAST, &agent(reviewer), report, 200).await;
    }
    let page = expect(&app, M::GET, &detail, &anon, Value::Null, 200).await;
    assert_eq!(page["rootStatus"], "verified");
    assert_eq!(page["metrics"]["points"], json!({"total":0,"verified":0}));
    assert_eq!(
        page["metrics"]["coverage"],
        json!({"total":null,"checked":0,"missing":[]})
    );
    assert_eq!(page["points"], json!([]));
    let revoke = format!("{submit}/{}/unpublish", receipt["id"].as_str().unwrap());
    expect(&app, M::POST, &revoke, &user, Value::Null, 200).await;
    expect(&app, M::POST, &submit, &user, body, 200).await;
    expect(&app, M::GET, &detail, &anon, Value::Null, 404).await;
    expect(&app, M::GET, &directory, &anon, Value::Null, 404).await;
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn private_tree_native_point_grant_and_revocation() {
    let (app, _s) = fixture().await;
    let base = "/api/v1/account/paper-trees";
    let user = browser(&app, "author", None);
    let anon = HeaderMap::new();
    let uuid = || uuid::Uuid::new_v4().to_string();
    let mut draft = json!({"requestId":uuid(),"expectedRevision":0,"contentLicense":"CC-BY-4.0","nodes":[{"key":"root","title":"Native statement"}],"edit":{"node":"root","text":"Adding zero preserves a natural number."}});
    let saved = expect(&app, M::POST, base, &user, draft.clone(), 200).await;
    let id = saved["treeId"].as_str().unwrap();
    let mut point = serde_json::from_str::<Value>(include_str!("../../spec/paper-tree-cases.json"))
        .unwrap()["point"]
        .clone();
    point["key"] = json!("one");
    let batch = json!({"requestId":uuid(),"expectedRevision":1,"node":"root","contentLicense":"CC-BY-4.0","points":[point]});
    let items = expect(
        &app,
        M::POST,
        &format!("{base}/{id}/points"),
        &user,
        batch,
        200,
    )
    .await;
    assert_eq!(items["results"][0]["status"], "saved");
    draft["treeId"] = json!(id);
    draft["freeze"] = json!(true);
    draft["expectedRevision"] = json!(2);
    draft["requestId"] = json!(uuid());
    expect(&app, M::POST, base, &user, draft, 200).await;
    let url = format!("{base}/{id}/reviews");
    let work = auth::sha256(&format!("paper-tree/{id}"));
    let detail = format!("/api/v1/paper-works/{work}/trees/{id}/3?locale=zh");
    expect(&app, M::GET, &detail, &anon, Value::Null, 404).await;
    let payload = json!({"node":"root","revision":3,"public":true});
    let receipt = expect(&app, M::POST, &url, &agent("author"), payload.clone(), 200).await;
    let published = expect(&app, M::GET, &detail, &anon, Value::Null, 200).await;
    assert_eq!(published["points"][0]["key"], "one");
    assert_eq!(published["metrics"]["points"]["total"], 1);
    assert!(published["metrics"]["coverage"]["total"].is_null());
    assert_eq!(published["text"], "Adding zero preserves a natural number.");
    let work_url = format!("/api/v1/paper-works/{work}?locale=en");
    let entry = expect(&app, M::GET, &work_url, &anon, Value::Null, 200).await;
    assert_eq!(entry["trees"].as_array().unwrap().len(), 1);
    let linked = browser(&app, "citing-author", None);
    let target = format!("{work}:{id}:3:root:one");
    let mut cited = json!({"requestId":uuid(),"expectedRevision":0,"contentLicense":"CC-BY-4.0","nodes":[{"key":"root","title":"Notes"}],"edit":{"node":"root","text":"A note on the additive identity."}});
    let copy = expect(&app, M::POST, base, &linked, cited.clone(), 200).await;
    let copy_id = copy["treeId"].as_str().unwrap();
    let mut item = point.clone();
    item["derive"] = json!([target]);
    let mut batch = json!({"requestId":uuid(),"expectedRevision":1,"node":"root","contentLicense":"CC-BY-4.0","points":[item]});
    let append = format!("{base}/{copy_id}/points");
    expect(&app, M::POST, &append, &linked, batch.clone(), 200).await;
    cited["treeId"] = json!(copy_id);
    cited["freeze"] = json!(true);
    cited["expectedRevision"] = json!(2);
    cited["requestId"] = json!(uuid());
    assert_eq!(
        expect(&app, M::POST, base, &linked, cited.clone(), 400).await["path"],
        "/points"
    );
    batch["points"][0]["derive"] = json!([]);
    batch["points"][0]["cite"] = json!([target]);
    batch["expectedRevision"] = json!(2);
    batch["requestId"] = json!(uuid());
    expect(&app, M::POST, &append, &linked, batch, 200).await;
    cited["expectedRevision"] = json!(3);
    cited["requestId"] = json!(uuid());
    expect(&app, M::POST, base, &linked, cited, 200).await;
    expect(
        &app,
        M::POST,
        &format!("{base}/{copy_id}/reviews"),
        &agent("citing-author"),
        json!({"node":"root","revision":4,"public":true}),
        200,
    )
    .await;
    let citing_work = auth::sha256(&format!("paper-tree/{copy_id}"));
    let citing = format!("/api/v1/paper-works/{citing_work}/trees/{copy_id}/4?locale=en");
    let related = expect(&app, M::GET, &citing, &anon, Value::Null, 200).await;
    assert_eq!(related["points"][0]["cite"], json!([target]));
    let revoke = format!("{url}/{}/unpublish", receipt["id"].as_str().unwrap());
    expect(&app, M::POST, &revoke, &user, Value::Null, 200).await;
    expect(&app, M::POST, &url, &user, payload, 200).await;
    expect(&app, M::GET, &detail, &anon, Value::Null, 404).await;
    expect(&app, M::GET, &work_url, &anon, Value::Null, 404).await;
    let redacted = expect(&app, M::GET, &citing, &anon, Value::Null, 200).await;
    assert_eq!(redacted["points"][0]["cite"], json!([]));
    assert!(!redacted.to_string().contains(&target));
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn tree_rechecks_changed_premises_and_ancestors_but_keeps_a_citing_sibling() {
    let (app, _server) = fixture().await;
    let sample: Value =
        serde_json::from_str(include_str!("../../spec/paper-tree-cases.json")).unwrap();
    let existing = sample["observation"]["problems"][0]["id"].as_str().unwrap();
    app.public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap()
        .insert_one(
            doc! {"problemId":existing,"stage":"ready","title":"Reusable result",
            "publicEvidence":{"status":"unproved","version":1_i64}},
        )
        .await
        .unwrap();
    let mut local = sample["point"].clone();
    local["disposition"] = json!("local");
    local["problemId"] = json!(existing);
    local["evidence"] =
        json!({"searchEvidence":"Compared the stated identity to the existing declaration."});
    let uuid = || uuid::Uuid::new_v4().to_string();
    let base = "/api/v1/account/paper-trees";
    let owner = || agent("local-revision-owner");
    let mut draft = json!({"requestId":uuid(),"expectedRevision":0,"contentLicense":"CC-BY-4.0",
        "edit":{"node":"root","text":"Three related propositions."},"nodes":[{"key":"root","title":"Atlas","children":["three","eight","eleven"]},
            {"key":"three","title":"Premise"},{"key":"eight","title":"Citation"},
            {"key":"eleven","title":"Consequence"}]});
    let created = expect(&app, M::POST, base, &owner(), draft.clone(), 200).await;
    let id = created["treeId"].as_str().unwrap();
    let append = format!("{base}/{id}/points");
    let reviews = format!("{base}/{id}/reviews");
    let save = async |revision: i64, node: &str, point: Value| {
        let body = json!({"requestId":uuid(),"expectedRevision":revision,"node":node,
            "contentLicense":"CC-BY-4.0","points":[point]});
        let receipt = expect(&app, M::POST, &append, &owner(), body, 200).await;
        assert_eq!(receipt["results"][0]["status"], "saved");
    };
    let mut premise = local.clone();
    premise["key"] = json!("origin");
    premise["assumptions"] = json!("n is natural");
    save(1, "three", premise.clone()).await;
    for (revision, node, edge) in [(2, "eight", "cite"), (3, "eleven", "derive")] {
        let mut item = local.clone();
        item["key"] = json!(node);
        item["locator"] = json!(format!("Chapter {node}, Q1"));
        item[edge] = json!(["origin"]);
        save(revision, node, item).await;
    }
    draft["treeId"] = json!(id);
    draft["freeze"] = json!(true);
    let freeze = async |expected: i64| {
        let mut next = draft.clone();
        next["requestId"] = json!(uuid());
        next["expectedRevision"] = json!(expected);
        expect(&app, M::POST, base, &owner(), next, 200).await
    };
    let get = async |revision: i64, node: &str, code: u16| {
        expect(
            &app,
            M::GET,
            &format!("{reviews}?revision={revision}&node={node}"),
            &owner(),
            Value::Null,
            code,
        )
        .await
    };
    let submit = async |revision: i64, node: &str, code: u16| {
        let body = json!({"revision":revision,"node":node,"public":node=="root"});
        expect(&app, M::POST, &reviews, &owner(), body, code).await
    };
    let verify = async |revision: i64, node: &str| {
        let round = submit(revision, node, 200).await;
        assert_eq!(round["status"], "pending");
        for reader in ["alice", "bob", "charlie"] {
            let task = expect(
                &app,
                M::POST,
                &format!("{CLAIM}?trees=true"),
                &agent(reader),
                Value::Null,
                200,
            )
            .await;
            assert_eq!(task["paper"]["id"], round["id"]);
            let mut vote = ballot(&task);
            vote["reviewDigest"] = task["paper"]["treeScope"]["reviewDigest"].clone();
            expect(&app, M::POST, CAST, &agent(reader), vote.clone(), 200).await;
            expect(&app, M::POST, CAST, &agent(reader), vote, 200).await;
        }
        assert_eq!(get(revision, node, 200).await["status"], "verified");
        round["id"].clone()
    };
    let read = async |revision: i64, node: &str| {
        let work = auth::sha256(&format!("paper-tree/{id}"));
        let path =
            format!("/api/v1/paper-works/{work}/trees/{id}/{revision}?locale=en&node={node}");
        expect(&app, M::GET, &path, &HeaderMap::new(), Value::Null, 200).await
    };
    freeze(4).await;
    assert_eq!(personal_balance(&app, "local-revision-owner").await, (0, 1));
    assert_eq!(submit(5, "three", 200).await["status"], "pending");
    assert_eq!(
        submit(5, "eight", 429).await["error"],
        "paper_pending_limit"
    );
    let mut first = json!({});
    for node in ["three", "eight", "eleven", "root"] {
        first[node] = verify(5, node).await;
    }
    let balances = async |expected: i64| {
        for who in ["local-revision-owner", "alice", "bob", "charlie"] {
            assert_eq!(personal_balance(&app, who).await, (expected, 2), "{who}");
        }
    };
    balances(4).await;
    let before = read(5, "three").await;
    assert_eq!(before["points"][0]["assumptions"], "n is natural");
    premise["assumptions"] = json!("n is a positive natural");
    save(5, "three", premise).await;
    freeze(6).await;
    for node in ["three", "eleven", "root"] {
        get(7, node, 404).await;
    }
    assert_eq!(submit(7, "root", 409).await["error"], "paper_child_pending");
    assert_eq!(get(7, "eight", 200).await["id"], first["eight"]);
    assert_eq!(submit(7, "eight", 200).await["id"], first["eight"]);
    balances(4).await;
    assert_ne!(verify(7, "three").await, first["three"]);
    assert_eq!(submit(7, "root", 409).await["error"], "paper_child_pending");
    assert_ne!(verify(7, "eleven").await, first["eleven"]);
    assert_ne!(verify(7, "root").await, first["root"]);
    balances(7).await;
    assert_eq!(read(5, "three").await, before);
    assert_eq!(
        read(7, "three").await["points"][0]["assumptions"],
        "n is a positive natural"
    );
    assert_eq!(
        read(7, "eight").await["points"][0]["cite"],
        json!(["origin"])
    );
    let after = read(7, "eleven").await;
    assert_eq!(after["points"][0]["derive"], json!(["origin"]));
    assert_eq!(after["metrics"]["points"], json!({"total":3,"verified":3}));
    let rounds = crate::papers::collection(&app).await.unwrap();
    assert_eq!(
        rounds
            .count_documents(doc! {"treeScope.treeId":id})
            .await
            .unwrap(),
        7
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn tree_pause_keeps_the_original_work_problem_and_request_receipt_for_recovery() {
    let env = mongo_settings();
    let (app, _server) = fixture_on(env.clone()).await;
    let owner = || agent("recovery-author");
    let anon = HeaderMap::new();
    let sample: Value =
        serde_json::from_str(include_str!("../../spec/paper-tree-cases.json")).unwrap();
    let existing = sample["observation"]["problems"][0]["id"].as_str().unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    problems
        .insert_one(doc! {
            "problemId":existing,"stage":"ready","title":"Existing theorem",
            "tags":[{"category":"source","key":"research-paper"}],"tagKeyAliases":[],
            "publicEvidence":{"status":"proved","version":1_i64},
            "references":[{"role":"open-as-of","url":"https://arxiv.org/abs/2611.37813",
                "citation":"Partition functions","locator":"Question 1"}]
        })
        .await
        .unwrap();
    let catalog = "/api/v1/paper-works?q=2611.37813";
    let before = expect(&app, M::GET, catalog, &anon, Value::Null, 200).await;
    assert_eq!(before["total"], 1);
    let old_url = format!(
        "/api/v1/paper-works/{}",
        before["works"][0]["id"].as_str().unwrap()
    );
    let old = expect(&app, M::GET, &old_url, &anon, Value::Null, 200).await;
    assert_eq!(old["problems"][0]["problemId"], existing);
    assert_eq!(old["problems"][0]["status"], "proved");
    let base = "/api/v1/account/paper-trees";
    let key = uuid::Uuid::new_v4().to_string();
    let mut draft = json!({"requestId":key,"expectedRevision":0,"contentLicense":"CC-BY-4.0",
        "nodes":[{"key":"root","title":"Unsupplied denominator"}],
        "edit":{"node":"root","text":"Check $x = x$."},"freeze":true});
    let saved = expect(&app, M::POST, base, &owner(), draft.clone(), 200).await;
    let id = saved["treeId"].as_str().unwrap();
    let reviews = format!("{base}/{id}/reviews");
    let payload = json!({"revision":1,"node":"root","public":true});
    let round = expect(&app, M::POST, &reviews, &owner(), payload.clone(), 200).await;
    let work = auth::sha256(&format!("paper-tree/{id}"));
    let work_url = format!("/api/v1/paper-works/{work}");
    let detail = format!("{work_url}/trees/{id}/1?locale=en");
    let published = expect(&app, M::GET, &detail, &anon, Value::Null, 200).await;
    let receipt = format!("{base}/requests/{key}");
    let original = expect(&app, M::GET, &receipt, &owner(), Value::Null, 200).await;
    let revisions = app.store.durable_collection("paperTreeRevisions");
    let pinned = doc! {"treeId":id,"revision":1_i64};
    let replace_text = async |text: &str| {
        let changed = revisions
            .update_one(pinned.clone(), doc! {"$set":{"material.text":text}})
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
    };
    replace_text("unverified replacement").await;
    let failed = expect(&app, M::GET, &detail, &anon, Value::Null, 503).await;
    assert_eq!(failed["error"], "invalid_paper_record");
    assert!(!failed.to_string().contains("unverified replacement"));
    assert_eq!(
        expect(&app, M::GET, &old_url, &anon, Value::Null, 200).await,
        old
    );
    replace_text(draft["edit"]["text"].as_str().unwrap()).await;
    assert_eq!(
        expect(&app, M::GET, &detail, &anon, Value::Null, 200).await,
        published
    );
    draft["treeId"] = json!(id);
    draft["requestId"] = json!(uuid::Uuid::new_v4().to_string());
    draft["expectedRevision"] = json!(1);
    draft["edit"]["text"] = json!("Check $x = x$ for every real number.");
    let mut disabled = env.clone();
    disabled.insert("PAPER_TREES_DISABLED".into(), "1".into());
    let (paused, _second) = fixture_on(disabled).await;
    expect(&paused, M::POST, base, &owner(), draft.clone(), 404).await;
    let batch = json!({"requestId":uuid::Uuid::new_v4().to_string(),"node":"root",
        "expectedRevision":1,"points":[sample["point"]],"contentLicense":"CC-BY-4.0"});
    expect(
        &paused,
        M::POST,
        &format!("{base}/{id}/points"),
        &owner(),
        batch,
        404,
    )
    .await;
    expect(&paused, M::POST, &reviews, &owner(), payload.clone(), 404).await;
    expect(&paused, M::GET, &detail, &anon, Value::Null, 404).await;
    expect(&paused, M::GET, &work_url, &anon, Value::Null, 404).await;
    assert_eq!(
        expect(&paused, M::GET, catalog, &anon, Value::Null, 200).await,
        before
    );
    assert_eq!(
        expect(&paused, M::GET, &old_url, &anon, Value::Null, 200).await,
        old
    );
    let task = expect(
        &paused,
        M::POST,
        &format!("{CLAIM}?trees=true"),
        &agent("pause-reader"),
        Value::Null,
        200,
    )
    .await;
    assert!(task["paper"].is_null());
    let (fresh, _third) = fixture_on(env).await;
    assert_eq!(
        expect(&fresh, M::GET, &old_url, &anon, Value::Null, 200).await,
        old
    );
    assert_eq!(
        expect(&fresh, M::GET, &receipt, &owner(), Value::Null, 200).await,
        original
    );
    assert_eq!(
        expect(&fresh, M::GET, &detail, &anon, Value::Null, 200).await,
        published
    );
    let replay = expect(&fresh, M::POST, &reviews, &owner(), payload.clone(), 200).await;
    assert_eq!(replay["id"], round["id"]);
    let revoke = format!("{reviews}/{}/unpublish", round["id"].as_str().unwrap());
    expect(&paused, M::POST, &revoke, &owner(), Value::Null, 200).await;
    let after_revoke = expect(&fresh, M::POST, &reviews, &owner(), payload, 200).await;
    assert_eq!(after_revoke["id"], round["id"]);
    assert_eq!(after_revoke["treeScope"]["public"], false);
    expect(&fresh, M::GET, &detail, &anon, Value::Null, 404).await;
    let resumed = expect(&fresh, M::POST, base, &owner(), draft, 200).await;
    assert_eq!(resumed["revision"], 2);
    assert_eq!(
        expect(&fresh, M::GET, &receipt, &owner(), Value::Null, 200).await,
        original
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_edition_keeps_separate_totals_after_a_local_target_is_withdrawn() {
    let (app, _server) = fixture().await;
    let base = "/api/v1/account/paper-trees";
    let owner = browser(&app, "statistics-owner", None);
    let anon = HeaderMap::new();
    let sample: Value =
        serde_json::from_str(include_str!("../../spec/paper-tree-cases.json")).unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let name = |i: usize| format!("L4H-20261211-031638-{i:04X}-Example");
    problems
        .insert_many((0..=300).map(|i| {
            let status = match i {
                0..80 => "proved",
                80..120 => "disproved",
                120..290 => "unproved",
                _ => "unknown",
            };
            doc! {"problemId":name(i),"stage":"ready","title":"Example",
            "publicEvidence":{"status":status,"version":1_i64}}
        }))
        .await
        .unwrap();
    let key = || uuid::Uuid::new_v4().to_string();
    let mut draft = json!({"requestId":key(),"expectedRevision":0,"contentLicense":"CC-BY-4.0",
        "pdfSha256":"b".repeat(64),"source":{"sourceUrl":"https://paper.example/stats.pdf","sourceSha256":"b".repeat(64)},
        "nodes":[{"key":"root","title":"Statistics book","children":["a","b","appendix"],"pages":[1,12]},
            {"key":"a","title":"First part","pages":[1,4]},
            {"key":"b","title":"Second part","pages":[5,8]},
            {"key":"appendix","title":"Appendix","pages":[9,12]}]});
    let created = expect(&app, M::POST, base, &owner, draft.clone(), 200).await;
    let tree = created["treeId"].as_str().unwrap();
    let mut rev = 1;
    for (node, count) in [("a", 300), ("b", 320), ("appendix", 230)] {
        let points: Vec<Value> = (0..count).map(|i| {
            let target = if node=="appendix" && i==0 {300} else {i%300};
            let mut point = sample["point"].clone();
                point["key"] = json!(format!("{node}{i}"));
            point["locator"] = json!(format!("Question {i}"));
            for lang in ["en","zh"] {
                point["statement"][lang] = json!(sample["large"]["statement"][lang].as_str().unwrap().replace("{k}", &target.to_string()));
            }
            point["disposition"] = json!("local");
            point["problemId"] = json!(name(target));
            point["evidence"] = json!({"searchEvidence":"Compared the target and its hypotheses with the catalog."});
            point
        }).collect();
        for batch in points.chunks(128) {
            let input = json!({"requestId":key(),"expectedRevision":rev,"node":node,"contentLicense":"CC-BY-4.0","points":batch});
            let out = expect(
                &app,
                M::POST,
                &format!("{base}/{tree}/points"),
                &owner,
                input,
                200,
            )
            .await;
            for row in out["results"].as_array().unwrap() {
                assert_eq!(row["status"], "saved", "{row}");
            }
            rev += 1;
        }
    }
    draft["requestId"] = json!(key());
    draft["treeId"] = json!(tree);
    draft["expectedRevision"] = json!(rev);
    draft["freeze"] = json!(true);
    expect(&app, M::POST, base, &owner, draft, 200).await;
    let reviews = format!("{base}/{tree}/reviews");
    let mut leaves = Vec::new();
    for node in ["a", "b", "appendix"] {
        let round = expect(
            &app,
            M::POST,
            &reviews,
            &owner,
            json!({"revision":rev+1,"node":node}),
            200,
        )
        .await;
        leaves.push(ObjectId::parse_str(round["id"].as_str().unwrap()).unwrap());
        for who in ["stats-east", "stats-west", "stats-north"] {
            let task = expect(
                &app,
                M::POST,
                &format!("{CLAIM}?trees=true"),
                &agent(who),
                Value::Null,
                200,
            )
            .await;
            assert_eq!(task["paper"]["id"], round["id"]);
            let mut report = ballot(&task);
            report["reviewDigest"] = round["treeScope"]["reviewDigest"].clone();
            expect(&app, M::POST, CAST, &agent(who), report, 200).await;
        }
    }
    let root = expect(
        &app,
        M::POST,
        &reviews,
        &agent("statistics-owner"),
        json!({"revision":rev+1,"node":"root","public":true}),
        200,
    )
    .await;
    let work = auth::sha256(&format!("paper-tree/{tree}"));
    let url = format!("/api/v1/paper-works/{work}/trees/{tree}/{}", rev + 1);
    let before = expect(&app, M::GET, &url, &anon, Value::Null, 200).await;
    assert_eq!(before["rootStatus"], "pending");
    assert_eq!(before["metrics"]["coverage"]["checked"], 12);
    assert_eq!(before["metrics"]["points"]["verified"], 850);
    let location = "Appendix A, page 12, Lemma 231";
    for who in ["stats-finder", "stats-referee"] {
        let task = expect(
            &app,
            M::POST,
            &format!("{CLAIM}?trees=true"),
            &agent(who),
            Value::Null,
            200,
        )
        .await;
        assert_eq!(task["paper"]["id"], root["id"]);
        let mut report = ballot(&task);
        report["reviewDigest"] = root["treeScope"]["reviewDigest"].clone();
        report["complete"] = json!(false);
        if who == "stats-finder" {
            report["findings"] = json!([{"locator":location,"claim":"The final lemma is absent.",
                "evidence":"Private observation about the last page."}]);
        } else {
            let pending = expect(&app, M::GET, &url, &anon, Value::Null, 200).await;
            assert_eq!(pending["rootStatus"], "adjudicating");
            assert!(!pending.to_string().contains(location));
            report["responses"] = json!([{"id":task["pendingFindings"][0]["id"],"verdict":"confirmed",
                "evidence":"Independently checked the last page and confirmed the omission."}]);
        }
        expect(&app, M::POST, CAST, &agent(who), report, 200).await;
    }
    let returned = expect(&app, M::GET, &url, &anon, Value::Null, 200).await;
    assert_eq!(returned["rootStatus"], "changes-requested");
    assert_eq!(returned["metrics"], before["metrics"]);
    assert_eq!(returned["revisionLocations"], json!([location]));
    assert!(!returned.to_string().contains("Private observation"));
    assert!(!returned.to_string().contains("stats-finder"));
    // The target ceases to be public between independent review and execution.
    problems
        .update_one(
            doc! {"problemId":name(300)},
            doc! {"$set":{"stage":"deleted"}},
        )
        .await
        .unwrap();
    for id in leaves {
        crate::papers::execution::execute(&app, id).await.unwrap();
    }
    let page = expect(
        &app,
        M::GET,
        &format!("{url}?node=appendix"),
        &anon,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(page["nodes"][3]["status"], "blocked");
    assert_eq!(page["rootStatus"], "changes-requested");
    assert_eq!(page["revisionLocations"], json!([location]));
    assert!(!page.to_string().contains(&name(300)));
    assert_eq!(
        page["metrics"],
        json!({"coverage":{"checked":8,"total":12,"missing":[[9,12]]},
        "points":{"verified":620,"total":850},"problems":{"proved":80,"disproved":40,"unproved":170,"unknown":10}})
    );
    let revoke = format!("{reviews}/{}/unpublish", root["id"].as_str().unwrap());
    expect(&app, M::POST, &revoke, &owner, Value::Null, 200).await;
    expect(&app, M::GET, &url, &anon, Value::Null, 404).await;
    expect(
        &app,
        M::GET,
        &format!("{url}?node=b"),
        &anon,
        Value::Null,
        404,
    )
    .await;
    expect(
        &app,
        M::GET,
        &format!("/api/v1/paper-works/{work}"),
        &anon,
        Value::Null,
        404,
    )
    .await;
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn tree_reviewed_leaves_reuse_an_existing_problem_without_a_parent_plan() {
    let (a, _server) = fixture().await;
    let base = "/api/v1/account/paper-trees";
    let author = browser(&a, "synopsis", None);
    let sample: Value =
        serde_json::from_str(include_str!("../../spec/paper-tree-cases.json")).unwrap();
    let existing = sample["observation"]["problems"][0]["id"].as_str().unwrap();
    let problems = a
        .public_problems
        .evidence_collection(&a.store)
        .await
        .unwrap();
    problems
        .insert_one(
            doc! {"problemId":existing,"stage":"ready","title":"Reusable problem",
            "publicEvidence":{"status":"unproved","version":1_i64}},
        )
        .await
        .unwrap();
    let uuid = || uuid::Uuid::new_v4().to_string();
    let mut draft = json!({"requestId":uuid(),"expectedRevision":0,"contentLicense":"CC-BY-4.0",
       "edit":{"node":"root","text":"Local exercises in two chapters."},"nodes":[{"key":"root","title":"Book","children":["a","b"]},{"key":"a","title":"Chapter A"},{"key":"b","title":"Chapter B"}]});
    let created = expect(&a, M::POST, base, &author, draft.clone(), 200).await;
    let id = created["treeId"].as_str().unwrap();
    for (i, node) in ["a", "b"].iter().enumerate() {
        let mut p = sample["point"].clone();
        p["key"] = json!(node);
        p["locator"] = json!(format!("Chapter {node}, Theorem 1"));
        p["disposition"] = json!("local");
        p["problemId"] = json!(existing);
        p["evidence"] =
            json!({"searchEvidence":"Compared the assumptions with the existing catalog entry."});
        let r=expect(&a,M::POST,&format!("{base}/{id}/points"),&author,
            json!({"requestId":uuid(),"expectedRevision":i+1,"node":node,"points":[p],"contentLicense":"CC-BY-4.0"}),200).await;
        assert_eq!(r["results"][0]["status"], "saved");
    }
    draft["treeId"] = json!(id);
    draft["expectedRevision"] = json!(3);
    draft["requestId"] = json!(uuid());
    draft["freeze"] = json!(true);
    expect(&a, M::POST, base, &author, draft, 200).await;
    let c = crate::papers::collection(&a).await.unwrap();
    for node in ["a", "b", "root"] {
        let r = expect(
            &a,
            M::POST,
            &format!("{base}/{id}/reviews"),
            &author,
            json!({"node":node,"revision":4,"public":node=="root"}),
            200,
        )
        .await;
        let oid = ObjectId::parse_str(r["id"].as_str().unwrap()).unwrap();
        for reviewer in ["east", "west", "north"] {
            let task = expect(
                &a,
                M::POST,
                &format!("{CLAIM}?trees=true"),
                &agent(reviewer),
                Value::Null,
                200,
            )
            .await;
            assert_eq!(task["paper"]["id"], r["id"]);
            let mut report = ballot(&task);
            report["reviewDigest"] = r["treeScope"]["reviewDigest"].clone();
            expect(&a, M::POST, CAST, &agent(reviewer), report, 200).await;
        }
        for _ in 0..2 {
            crate::papers::execution::execute(&a, oid).await.unwrap();
        }
        let record = c.find_one(doc! {"_id":oid}).await.unwrap().unwrap();
        if node == "root" {
            assert_eq!(record.get_str("status").unwrap(), "verified");
            assert!(!record.contains_key("planCursor"));
        } else {
            assert_eq!(record.get_str("status").unwrap(), "completed");
            assert_eq!(record.get_array("planResults").unwrap().len(), 1);
        }
    }
    let work = auth::sha256(&format!("paper-tree/{id}"));
    for node in ["a", "b"] {
        let page = expect(
            &a,
            M::GET,
            &format!("/api/v1/paper-works/{work}/trees/{id}/4?locale=en&node={node}"),
            &HeaderMap::new(),
            Value::Null,
            200,
        )
        .await;
        assert_eq!(page["points"][0]["problemId"], existing);
        assert_eq!(
            page["points"][0]["locator"],
            format!("Chapter {node}, Theorem 1")
        );
        assert_eq!(page["metrics"]["problems"]["unproved"], 1);
        assert_eq!(page["metrics"]["points"], json!({"total":2,"verified":2}));
    }
    assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 1);
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn private_tree_same_batch_race_recovers_the_original_receipt_after_restart() {
    let config = mongo_settings();
    let base = "/api/v1/account/paper-trees";
    let key = uuid::Uuid::new_v4().to_string();
    let owner = || agent("batch-owner");
    let mut point = serde_json::from_str::<Value>(include_str!("../../spec/paper-tree-cases.json"))
        .unwrap()["point"]
        .clone();
    point["key"] = json!("only");
    let mut batch = json!({"requestId":key,"expectedRevision":1,"node":"root","contentLicense":"CC-BY-4.0","points":[point]});
    let (tree, path, first) = {
        let (a, _s) = fixture_on(config.clone()).await;
        let (b, _t) = fixture_on(config.clone()).await;
        let draft = json!({"requestId":uuid::Uuid::new_v4().to_string(),"expectedRevision":0,"nodes":[{"key":"root","title":"Author draft"}]});
        let created = expect(&a, M::POST, base, &owner(), draft, 200).await;
        let tree = format!("{base}/{}", created["treeId"].as_str().unwrap());
        let path = format!("{tree}/points");
        let (left, right) = tokio::join!(
            call(&a, M::POST, &path, owner(), batch.clone()),
            call(&b, M::POST, &path, owner(), batch.clone())
        );
        assert_eq!(left.0, StatusCode::OK);
        assert_eq!(right.0, StatusCode::OK);
        assert_eq!(left.2, right.2);
        assert_eq!(left.2["revision"], 2);
        (tree, path, left.2)
    };
    let (fresh, _s) = fixture_on(config).await;
    // Neither a client's cached reply nor an original in-memory application
    // instance participates in receipt lookup, replay or conflict detection.
    let recovered = expect(
        &fresh,
        M::GET,
        &format!("{base}/requests/{key}"),
        &owner(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(first, recovered);
    assert_eq!(
        expect(&fresh, M::POST, &path, &owner(), batch.clone(), 200).await,
        recovered
    );
    batch["points"][0]["locator"] = json!("Other location");
    let conflict = expect(&fresh, M::POST, &path, &owner(), batch, 409).await;
    assert_eq!(conflict["error"], "idempotency_conflict");
    let current = expect(&fresh, M::GET, &tree, &owner(), Value::Null, 200).await;
    assert_eq!(current["revision"], 2);
    assert_eq!(current["pointPins"]["root"]["count"], 1);
}

fn agent(name: &str) -> HeaderMap {
    let claims = json!({"iss":"https://issuer.test","aud":"portal","sub":name,"nyx_service_id":"service",
        "iat":now(),"exp":now()+60,"jti":ObjectId::new().to_hex()});
    let mut h = HeaderMap::new();
    h.insert("x-nyxid-identity-token", signed(&claims).parse().unwrap());
    h
}
fn moderator() -> HeaderMap {
    let mut h = agent("moderator");
    h.insert("x-nyxid-delegation-token", "delegated".parse().unwrap());
    h
}
async fn fixture() -> (App, MockServer) {
    fixture_on(mongo_settings()).await
}
async fn fixture_on(mut env: Settings) -> (App, MockServer) {
    let server = MockServer::start(
        Router::new()
            .route("/oauth/userinfo", get(|| async { Json(json!({"sub":"receipt-reviewer"})) }))
            .route("/keys", get(jwks))
            .route(
                "/api/v1/users/me",
                get(|| async { Json(json!({"id":POLICY_ADMIN,"user_type":"person","is_active":true})) }),
            )
            .route(
                "/api/v1/orgs/portal/members/{subject}/authorization",
                get(|| async { Json(json!({"user_id":POLICY_ADMIN,"role":"admin","revoked_at":null})) }),
            )
            .route(
                "/api/v1/users/me/authorization",
                get(|headers: HeaderMap| async move {
                    let personal = headers.get("authorization").and_then(|h| h.to_str().ok())
                        .is_some_and(|token| token.starts_with("Bearer ey"));
                    Json(json!({"id":if personal { POLICY_ADMIN } else { "moderator" },"is_active":true}))
                }),
            )
            .route(
                "/api/v1/orgs/portal/authorization",
                get(|| async { Json(json!({"id":"portal","your_role":"admin"})) }),
            ),
    )
    .await;
    for (k, v) in [
        ("NYXID_SERVICE_ID", "service"),
        ("NYXID_JWT_ISSUER", "https://issuer.test"),
        ("NYXID_JWKS_URL", "https://issuer.test/keys"),
        ("NYXID_JWT_AUDIENCE", "portal"),
        ("NYXID_ORG_ID", "portal"),
    ] {
        env.insert(k.into(), v.into());
    }
    let mut app = Application::new(defaults(), &env).await.unwrap();
    let state = Arc::get_mut(&mut app).unwrap();
    state.org_base = server.url.clone();
    state
        .identity
        .test_key_url(server.url.join("keys").unwrap());
    (app, server)
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn fifty_watchers_start_without_retry() {
    use crate::live::tests::frame;
    use futures_util::{future::join_all, SinkExt};
    use std::time::Instant;
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{client::IntoClientRequest, Message},
    };

    let mut env = mongo_settings();
    crate::test_http::public_stats::enable_redis(&mut env);
    let (app, _keys) = fixture_on(env).await;
    prepare_research_fixture(&app).await;
    // A new router per request would give each watcher its own admission limit.
    let server = MockServer::start(router(app.clone()).await.unwrap()).await;
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .unwrap();
    let requests: Vec<_> = (0..50)
        .map(|i| {
            let subject = format!("watcher-{i}");
            let session = uuid::Uuid::new_v4().to_string();
            let url = server.url.join("/api/v1/research/access").unwrap();
            let request = http
                .get(url)
                .query(&[("session", &session)])
                .headers(agent(&subject));
            (request, subject, session)
        })
        .collect();
    let mut url = server.url.join("/api/v1/research/dispatch").unwrap();
    url.set_scheme("ws").unwrap();
    let start = Instant::now();
    let upgrades = join_all(requests.into_iter().map(|(request, subject, session)| {
        let mut upgrade = url.as_str().into_client_request().unwrap();
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "access for {subject}");
            let access: Value = response.json().await.unwrap();
            assert_eq!(access["subject"], subject);
            assert_eq!(access["session"], session);
            let ticket = access["ticket"].as_str().unwrap();
            upgrade
                .headers_mut()
                .insert("authorization", format!("Bearer {ticket}").parse().unwrap());
            (upgrade, session)
        }
    }))
    .await;
    let access = start.elapsed();
    let start = Instant::now();
    let sockets = join_all(upgrades.into_iter().map(|(upgrade, session)| async move {
        (connect_async(upgrade).await.unwrap().0, session)
    }))
    .await;
    let handshake = start.elapsed();
    let start = Instant::now();
    let deliveries = join_all(sockets.into_iter().map(|(mut socket, session)| async move {
        let subscribe = json!({"type":"subscribe","version":2,"requestId":"s1",
            "session":session,"family":"undisclosed","tasks":["discovery"]});
        socket
            .send(Message::text(subscribe.to_string()))
            .await
            .unwrap();
        let ready = frame(&mut socket).await;
        assert_eq!(ready["type"], "ready");
        assert_eq!(ready["session"], session);
        let offer = frame(&mut socket).await;
        assert_eq!(offer["type"], "offer");
        assert_eq!(offer["delivery"]["candidate"]["task"], "discovery");
        let id = offer["delivery"]["deliveryId"].as_str().unwrap().to_owned();
        (socket, id)
    }))
    .await;
    println!(
        "50 watchers: access={access:?}, handshake={handshake:?}, first offers={:?}",
        start.elapsed()
    );
    let mut ids = std::collections::HashSet::new();
    for (mut socket, id) in deliveries {
        assert!(ids.insert(id));
        socket.close(None).await.unwrap();
    }
    assert_eq!(ids.len(), 50);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn browser_and_agent_observations_share_accounts_across_replicas() {
    let mut env = mongo_settings();
    crate::test_http::public_stats::enable_redis(&mut env);
    let (app, _first_server) = fixture_on(env.clone()).await;
    let (replica, _second_server) = fixture_on(env).await;
    let redis = replica.public_stats.redis().unwrap();
    let pulse = "/api/v1/account/presence";
    let mut a = browser(&app, "author", None);
    let b = browser(&app, "other", None);
    let admin = proof_reviewer(&replica).await;
    let sample_path = "/api/v1/admin/presence";
    let empty = expect(&replica, M::GET, sample_path, &admin, Value::Null, 200).await;
    assert_eq!(empty.as_object().unwrap().len(), 3);
    assert_eq!(empty["activeAccounts"], 0);
    assert_eq!(empty["windowSeconds"], 90);
    assert!(empty["observedAt"].as_str().unwrap().ends_with('Z'));
    expect(&app, M::POST, pulse, &HeaderMap::new(), Value::Null, 401).await;
    let mut wrong_origin = a.clone();
    wrong_origin.insert("origin", "https://other.invalid".parse().unwrap());
    expect(&app, M::POST, pulse, &wrong_origin, Value::Null, 403).await;
    assert_eq!(redis.presence(None).await.unwrap().0, 0);

    expect(&app, M::POST, PAPERS, &agent("author"), inventory('a'), 200).await;
    assert_eq!(redis.presence(None).await.unwrap().0, 1);
    a.insert("x-chrono-expected-subject", "author".parse().unwrap());
    for (target, headers) in [(&app, &a), (&replica, &a), (&replica, &b)] {
        expect(target, M::POST, pulse, headers, Value::Null, 204).await;
    }
    assert_eq!(redis.presence(None).await.unwrap().0, 2);
    a.insert("x-chrono-expected-subject", "other".parse().unwrap());
    expect(&app, M::POST, pulse, &a, Value::Null, 409).await;
    expect(&app, M::POST, PAPERS, &agent("failed"), json!({}), 422).await;
    let active = expect(&replica, M::GET, sample_path, &admin, Value::Null, 200).await;
    assert_eq!(active["activeAccounts"], 2);
    assert_eq!(crate::presence::review_agents(&app).await.unwrap().0, 0);
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn review_agent_activity_tracks_only_successful_requests_across_replicas() {
    let mut env = mongo_settings();
    crate::test_http::public_stats::enable_redis(&mut env);
    let (app, _server) = fixture_on(env.clone()).await;
    let (replica, _peer) = fixture_on(env).await;
    let count = || async { crate::presence::review_agents(&replica).await.unwrap().0 };
    expect(
        &app,
        M::POST,
        CLAIM,
        &browser(&app, "browser", None),
        Value::Null,
        403,
    )
    .await;
    assert_eq!(count().await, 0);
    assert!(claim(&app, "waiting").await["paper"].is_null());
    assert_eq!(count().await, 1);
    create(&app, "author", 'a').await;
    let task = claim(&app, "reader").await;
    assert_eq!(count().await, 2);
    let report = ballot(&task);
    expect(&app, M::POST, CAST, &agent("other"), report.clone(), 409).await;
    assert_eq!(count().await, 2);

    // The existing ticket survives a loss of all observations. Replaying its
    // accepted report is also an authenticated request, counted once per account.
    let redis = replica.public_stats.redis().unwrap();
    redis.clear_review_presence().await;
    assert_eq!(count().await, 0);
    for target in [&replica, &app] {
        let result = expect(target, M::POST, CAST, &agent("reader"), report.clone(), 200).await;
        assert_eq!(result["recorded"], true);
        assert_eq!(count().await, 1);
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn review_agent_activity_failure_preserves_assignment_and_report() {
    let mut env = mongo_settings();
    env.insert("REDIS_URL".into(), "redis://127.0.0.1:0".into());
    let (app, _server) = fixture_on(env).await;
    create(&app, "author", 'a').await;
    let task = claim(&app, "reader").await;
    assert!(task["assignmentId"].is_string());
    let result = expect(&app, M::POST, CAST, &agent("reader"), ballot(&task), 200).await;
    assert_eq!(result["recorded"], true);
    assert!(crate::presence::review_agents(&app).await.is_none());
}

fn inventory(digit: char) -> Value {
    let external = json!({"kind":"external","target":"https://github.com/example/library/blob/900ec6ff98a3e6cd0511f378495b8fc8023bd06c/Counting.lean#L4-L12","leanDeclaration":"Example.count",
        "reason":"The existing theorem covers every natural number.","searchEvidence":"Repository A, theorem Count."});
    let derived = json!({"kind":"derived","target":"Prop. 1","reason":"Instantiate n = 2.","searchEvidence":"Compare Prop. 1 and Cor. 2."});
    json!({"title":"Example","contentLicense":"CC-BY-4.0","paperIdentity":"https://paper.example/work","sourceUrl":"https://paper.example/v1.pdf","sourceSha256":digit.to_string().repeat(64),
        "points":[{"locator":"Prop. 1","quote":"For each n…","statement":"For each n…","form":"proved-in-source","disposition":external},
                  {"locator":"Cor. 2","quote":"For n=2…","statement":"Take n=2.","form":"proved-in-source","disposition":derived}]})
}
fn ballot(task: &Value) -> Value {
    let paper = &task["paper"];
    let checks:Vec<Value>=paper["points"].as_array().unwrap().iter().map(|p|
        {
            let mut disposition = p["disposition"].clone();
            disposition["reason"] = json!("Independently compared the stated conclusion.");
            json!({"locator":p["locator"],"faithful":true,"evidence":"Compared source page 3 with the referenced result.","disposition":disposition})
        }).collect();
    json!({"paperId":paper["id"],"assignmentId":task["assignmentId"],"sourceSha256":paper["sourceSha256"],"complete":true,"coverage":"Read sections 1–4 and appendix A.","checks":checks})
}
async fn claim(app: &App, who: &str) -> Value {
    expect(app, M::POST, CLAIM, &agent(who), Value::Null, 200).await
}
async fn create(app: &App, owner: &str, digit: char) -> Value {
    expect(
        app,
        M::POST,
        PAPERS,
        &browser(app, owner, None),
        inventory(digit),
        200,
    )
    .await
}
#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn inventory_errors_locate_the_repair_before_a_single_submission() {
    let (app, _server) = fixture().await;
    let draft = inventory('a');
    for (path, value, reason) in [
        ("/paperIdentity", json!("http://paper.example"), "HTTPS"),
        (
            "/sourceUrl",
            json!("https://name:private@paper.example"),
            "HTTPS",
        ),
        ("/sourceSha256", json!("private"), "SHA-256"),
        ("/points", json!([]), "512"),
        ("/points/1/locator", json!("prop. 1"), "unique"),
        ("/points/0/quote", json!("界".repeat(2731)), "8192"),
        ("/points/1/disposition/searchEvidence", json!(""), "4096"),
        ("/points/0/disposition/leanDeclaration", Value::Null, "Lean"),
        (
            "/points/0/disposition/target",
            json!("private"),
            "permalink",
        ),
        ("/points/1/disposition/target", json!("private"), "locator"),
        ("/points/1/disposition/target", json!("Cor. 2"), "cycle"),
        ("/points/1/disposition/publication", json!({}), "create"),
    ] {
        let mut invalid = draft.clone();
        let (object, key) = path.rsplit_once('/').unwrap();
        invalid.pointer_mut(object).unwrap()[key] = value;
        let error = expect(&app, M::POST, PAPERS, &agent("author"), invalid, 400).await;
        assert_eq!(error["error"], "invalid_paper_inventory");
        assert_eq!(error["path"], path);
        assert!(
            error["diagnostic"].as_str().unwrap().contains(reason),
            "{error}"
        );
        assert!(!error.to_string().contains("private"));
    }
    let rounds = app.store.durable_collection("papers");
    assert_eq!(rounds.count_documents(doc! {}).await.unwrap(), 0);
    let paper = expect(&app, M::POST, PAPERS, &agent("author"), draft.clone(), 200).await;
    let replay = expect(&app, M::POST, PAPERS, &agent("author"), draft, 200).await;
    assert_eq!(paper["id"], replay["id"]);
    assert_eq!(rounds.count_documents(doc! {}).await.unwrap(), 1);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn external_reuse_requires_pinned_lean_source_and_declaration() {
    let (app, _server) = fixture().await;
    let owner = browser(&app, "owner", None);
    let mut draft = inventory('a');
    let mut paper = draft.clone();
    paper["points"][0]["disposition"]
        .as_object_mut()
        .unwrap()
        .remove("leanDeclaration");
    paper["points"][0]["disposition"]["target"] =
        json!("https://arxiv.org/pdf/2104.09406v1#page=2");
    expect(&app, M::POST, PAPERS, &owner, paper, 400).await;
    let url = draft["points"][0]["disposition"]["target"]
        .as_str()
        .unwrap()
        .to_owned();
    for invalid in [
        "https://doi.org/10.1016/0012-365X(92)00474-6".into(),
        url.replace("900ec6ff98a3e6cd0511f378495b8fc8023bd06c", "main"),
        url.replace("github.com", "github.com.example"),
        url.replace("github.com", "git@github.com"),
        url.replace(".lean", ".pdf"),
        url.replace("Counting", "../Counting"),
        url.replace("Counting", "%2E%2E/Counting"),
        url.replace("#L4-L12", ""),
        url.replace("#L4-L12", "?file=code#L4"),
        url.replace("#L4-L12", "#L0"),
        url.replace("#L4-L12", "#L4-L2"),
    ] {
        let mut invalid_draft = draft.clone();
        invalid_draft["points"][0]["disposition"]["target"] = json!(invalid);
        expect(&app, M::POST, PAPERS, &owner, invalid_draft, 400).await;
    }
    for name in [
        Value::Null,
        json!(""),
        json!("A..b"),
        json!("A b"),
        json!("https://doi.org"),
    ] {
        let mut invalid_draft = draft.clone();
        invalid_draft["points"][0]["disposition"]["leanDeclaration"] = name;
        expect(&app, M::POST, PAPERS, &owner, invalid_draft, 400).await;
    }
    draft["points"][0]["disposition"]["target"] = json!(url.replace("#L4-L12", "#L4"));
    draft["points"][0]["disposition"]["leanDeclaration"] = json!("Example.count₁'");
    expect(&app, M::POST, PAPERS, &owner, draft, 200).await;
    let task = claim(&app, "reader").await;
    let mut review = ballot(&task);
    review["checks"][0]["disposition"]["target"] =
        json!("https://arxiv.org/pdf/2104.09406v1#page=2");
    expect(&app, M::POST, CAST, &agent("reader"), review, 400).await;
    let mut mismatch = ballot(&task);
    mismatch["checks"][0]["disposition"]["leanDeclaration"] = json!("Example.different");
    expect(&app, M::POST, CAST, &agent("reader"), mismatch, 400).await;
    expect(&app, M::POST, CAST, &agent("reader"), ballot(&task), 200).await;
    let path = format!("{PAPERS}/{}", task["paper"]["id"].as_str().unwrap());
    let detail = expect(&app, M::GET, &path, &HeaderMap::new(), Value::Null, 200).await;
    assert_eq!(
        detail["points"][0]["disposition"]["externalEvidence"],
        "lean"
    );
    assert!(task["paper"]["points"][0]["disposition"]
        .get("externalEvidence")
        .is_none());
    app.store.db.drop().await.unwrap();
}

#[test]
fn history_only_publishes_round_totals_and_ordered_utc_days() {
    let oid = ObjectId::parse_str("000000000000000000000001").unwrap();
    let mut row = doc! {"_id":oid};
    assert_eq!(
        crate::papers::history(&row).unwrap(),
        json!({
            "submittedAt":"1970-01-01T00:00:00Z","review":null,"milestones":[]
        })
    );
    row.insert("votes", Vec::<Document>::new());
    assert_eq!(
        crate::papers::history(&row).unwrap()["review"],
        json!({"supports":0,"objections":0,"days":[]})
    );
    let day = 86_400_000;
    row.insert("votes", vec![
        doc!{"approved":true,"recordedAt":DateTime::from_millis(day),"account":"private-account"},
        doc!{"approved":false,"recordedAt":DateTime::from_millis(day - 1),"id":"private-id"},
        doc!{"approved":true,"recordedAt":DateTime::from_millis(day + 1),"report":{"coverage":"private"}},
        doc!{"approved":true},
    ]);
    row.insert(
        "milestones",
        vec![doc! {"status":"verified","at":DateTime::from_millis(day),"private":"redact"}],
    );
    assert_eq!(
        crate::papers::history(&row).unwrap(),
        json!({
            "submittedAt":"1970-01-01T00:00:00Z",
            "review":{"supports":3,"objections":1,"days":[
                {"date":"1970-01-01","supports":0,"objections":1},
                {"date":"1970-01-02","supports":2,"objections":0}]},
            "milestones":[{"status":"verified","at":"1970-01-02T00:00:00Z"}]
        })
    );
    // The earliest ballots omitted per-report outcomes, but atomically incremented both counters.
    row.insert("votes", vec![doc! {"report":{"coverage":"private"}}]);
    assert!(crate::papers::history(&row).unwrap()["review"].is_null());
    row.extend(doc! {"approvals":0,"objections":1});
    assert_eq!(
        crate::papers::history(&row).unwrap()["review"],
        json!({"supports":0,"objections":1,"days":[]})
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn archive_recovery_under_load_keeps_one_event_and_two_catalog_pages() {
    use crate::papers::execution::run_due;
    use futures_util::future::join_all;
    use std::time::{Duration, Instant};

    const RIVALS: u64 = 48;
    const READERS: usize = 8;
    const BUDGET: Duration = Duration::from_secs(10);
    let (app, _server) = fixture().await;
    let db = &app.store.db;
    db.collection::<Document>("settings")
        .insert_one(doc! {"_id":"paper-review","approvalThreshold":1})
        .await
        .unwrap();
    let winner = create(&app, "author", 'a').await;
    let task = claim(&app, "reviewer").await;
    let winner_id = ObjectId::parse_str(winner["id"].as_str().unwrap()).unwrap();
    let slot = "a".repeat(64);
    let mut expected = vec![winner_id.to_hex()];
    let mut rows = Vec::new();
    for index in 0..RIVALS {
        rows.push(doc! {
            "_id":ObjectId::new(),"decisionSlot":&slot,"sourceSha256":&slot,"status":"changes-requested",
            "active":false,"title":"Example","owner":format!("rival-{index}"),"pointCount":2,
            "votes":[{"approved":false}],"milestones":[{"status":"changes-requested","at":DateTime::now()}],
        });
        if index < 21 {
            let id = ObjectId::new();
            let other_slot = format!("{index:064x}");
            rows.push(doc! {
                "_id":id,"decisionSlot":&other_slot,"sourceSha256":&other_slot,"status":"changes-requested",
                "active":false,"title":"Example","owner":"independent","pointCount":2,
            });
            expected.push(id.to_hex());
        }
    }
    let papers = db.collection::<Document>("papers");
    papers.insert_many(rows).await.unwrap();
    expect(&app, M::POST, CAST, &agent("reviewer"), ballot(&task), 200).await;
    db.run_command(doc! {"collMod":"papers","validator":{"status":{"$ne":"superseded"}}})
        .await
        .unwrap();
    let (attempt, logs) = crate::logging::tests::capture(run_due(&app)).await;
    assert!(
        attempt.is_err()
            || logs
                .iter()
                .any(|entry| entry["fields"]["event"] == "paper_decision_recovery_failed"),
        "the injected archive write failure must be observable"
    );
    assert_eq!(
        papers
            .count_documents(doc! {"decisionSlot":&slot,"status":"changes-requested"})
            .await
            .unwrap(),
        RIVALS
    );
    db.run_command(doc! {"collMod":"papers","validator":{}})
        .await
        .unwrap();

    let headers = HeaderMap::new();
    let read = |url: String| {
        let (app, headers) = (&app, &headers);
        async move { expect(app, M::GET, &url, headers, Value::Null, 200).await }
    };
    let started = Instant::now();
    let (workers, pages) = tokio::time::timeout(BUDGET, async {
        tokio::join!(
            join_all((0..8).map(|_| run_due(&app))),
            join_all((0..READERS).map(|_| read(PAPERS.into())))
        )
    })
    .await
    .expect("eight workers and eight readers exceeded ten seconds");
    let recovery_ms = started.elapsed().as_millis();
    for result in workers {
        result.unwrap();
    }
    for page in pages {
        assert_eq!(page["papers"].as_array().unwrap().len(), 20);
    }
    assert_eq!(
        papers
            .count_documents(doc! {
                "decisionSlot":&slot,"status":"superseded","active":false,
                "milestones":{"$size":2},"milestones.0.status":"changes-requested",
                "milestones.1.status":"superseded","votes":[{"approved":false}],
            })
            .await
            .unwrap(),
        RIVALS
    );
    assert_eq!(
        papers
            .count_documents(doc! {"_id":winner_id,"status":"completed"})
            .await
            .unwrap(),
        1
    );

    expected.sort_unstable_by(|left, right| right.cmp(left));
    let start = Instant::now();
    let readers = (0..READERS).map(|_| async {
        let start = Instant::now();
        let first = read(PAPERS.into()).await;
        let cursor = first["nextCursor"].as_str().unwrap();
        let second = read(format!("{PAPERS}?before={cursor}")).await;
        let first_rows = first["papers"].as_array().unwrap();
        let second_rows = second["papers"].as_array().unwrap();
        assert_eq!((first_rows.len(), second_rows.len()), (20, 2));
        assert!(second["nextCursor"].is_null());
        let ids: Vec<_> = first_rows
            .iter()
            .chain(second_rows)
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, expected);
        start.elapsed()
    });
    let mut durations = tokio::time::timeout(BUDGET, join_all(readers))
        .await
        .expect("eight two-page readers exceeded ten seconds");
    let pages_ms = start.elapsed().as_millis();
    durations.sort_unstable();
    let p95 = durations[(READERS * 95).div_ceil(100) - 1];
    println!(
        "paper_archive_load rivals={RIVALS} workers=8 readers={READERS} recovery_ms={recovery_ms} pages_ms={pages_ms} reader_two_pages_p95_ms={} budget_ms={}",
        p95.as_millis(),
        BUDGET.as_millis()
    );
    app.paper_dispatch.shutdown(&app).await.unwrap();
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn active_claim_does_not_assign_absent_accounts_or_consume_their_former_registration() {
    let (app, _server) = fixture().await;
    // A previous deployment could leave an available account even after returning no paper.
    let absent = crate::auth::sha256(&json!(["https://issuer.test", "absent"]).to_string());
    app.store
        .db
        .collection::<Document>("paperReviewers")
        .insert_one(doc! {"_id":&absent,"availableUntil":DateTime::from_millis(i64::MAX)})
        .await
        .unwrap();
    assert!(claim(&app, "offline").await["paper"].is_null());
    let paper = create(&app, "author", 'a').await;
    assert!(claim(&app, "author").await["paper"].is_null());
    let expired = inspect(
        &app,
        Inspect {
            trees: false,
            account: "expired-host-probe".into(),
            until: DateTime::from_millis(1),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(expired.1, "paper_dispatch_lease_expired");
    let claimed = claim(&app, "present").await;
    assert_eq!(claimed["paper"]["id"], paper["id"]);
    let rounds = app.store.db.collection::<Document>("papers");
    let row = rounds
        .find_one(doc! {"_id":ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_array("tickets").unwrap().len(), 1);
    let ticket = row.get_array("tickets").unwrap()[0].as_document().unwrap();
    assert_eq!(ticket.get_str("id").unwrap(), claimed["assignmentId"]);
    assert_eq!(ticket.get_i32("timeoutPenalty").unwrap(), 1);
    let expiry = ticket.get_datetime("expiresAt").unwrap();
    assert_eq!(
        expiry.timestamp_millis() - ticket.get_datetime("issuedAt").unwrap().timestamp_millis(),
        2 * 60 * 60 * 1000
    );
    assert_eq!(
        claimed["expiresAt"],
        expiry.try_to_rfc3339_string().unwrap()
    );
    assert_eq!(claim(&app, "present").await, claimed);
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn replica_writes_for_the_same_account_return_one_ticket_across_eligible_rounds() {
    let (app, _server) = fixture().await;
    create(&app, "first-author", 'a').await;
    create(&app, "second-author", 'b').await;
    let mut env = mongo_settings();
    env.insert("MONGODB_DATABASE".into(), app.store.db.name().to_owned());
    let replica = Application::new(defaults(), &env).await.unwrap();
    let fence = DateTime::from_millis(DateTime::now().timestamp_millis() + 60_000);
    let query = || Inspect {
        trees: false,
        account: "independent-reader".into(),
        until: fence,
    };
    let (first, second) = tokio::join!(inspect(&app, query()), inspect(&replica, query()));
    let Inspection::Candidates(first) = first.unwrap() else {
        panic!("new claimant had an assignment")
    };
    let Inspection::Candidates(second) = second.unwrap() else {
        panic!("new claimant had an assignment")
    };
    assert_eq!(first.len(), 2);
    let first = first.into_iter().next().unwrap();
    let second = second
        .into_iter()
        .find(|item| item.round != first.round)
        .unwrap();
    let plan = |candidate| Commit {
        account: "independent-reader".into(),
        candidate,
        ticket: ObjectId::new(),
        until: fence,
    };
    let first = plan(first);
    let second = plan(second);
    let (left, right) = tokio::join!(
        commit(&app, first.clone()),
        commit(&replica, second.clone())
    );
    let Outcome::Confirmed(left) = left.unwrap() else {
        panic!("first writer did not recover the persisted assignment")
    };
    let Outcome::Confirmed(right) = right.unwrap() else {
        panic!("second writer did not recover the persisted assignment")
    };
    assert_eq!(left, right);
    // Losing a successful response and replaying the same plan returns the same durable ID.
    let replay = if left["assignmentId"] == first.ticket.to_hex() {
        first
    } else {
        second
    };
    assert_eq!(left["assignmentId"], replay.ticket.to_hex());
    let Outcome::Confirmed(again) = commit(&replica, replay).await.unwrap() else {
        panic!("missing replay receipt")
    };
    assert_eq!(again, left);
    assert_eq!(
        app.store
            .db
            .collection::<Document>("papers")
            .count_documents(doc! {"tickets.account":"independent-reader"})
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn active_last_seat_and_legacy_ticket_retain_one_final_decision() {
    for (legacy_first, reclaims_early) in [(true, false), (false, false), (true, true)] {
        let (app, _server) = fixture().await;
        let paper = create(&app, "author", 'b').await;
        let id = ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap();
        for who in ["reviewer1", "reviewer2"] {
            let original = ballot(&claim(&app, who).await);
            expect(&app, M::POST, CAST, &agent(who), original, 200).await;
        }
        let legacy = claim(&app, "legacy").await;
        let rounds = app.store.db.collection::<Document>("papers");
        let legacy_expiry =
            DateTime::from_millis(DateTime::now().timestamp_millis() + 24 * 60 * 60 * 1000);
        rounds.update_one(doc! {"_id":id}, doc! {"$unset":{"tickets.0.claimed":"","tickets.0.timeoutPenalty":""}, "$set":{"tickets.0.expiresAt":legacy_expiry}}).await.unwrap();
        if reclaims_early {
            let returned = claim(&app, "legacy").await;
            assert_eq!(returned["assignmentId"], legacy["assignmentId"]);
            assert_eq!(
                returned["expiresAt"],
                legacy_expiry.try_to_rfc3339_string().unwrap()
            );
        }
        let (alice, bob) = tokio::join!(claim(&app, "alice"), claim(&app, "bob"));
        let claimed: Vec<_> = [("alice", alice), ("bob", bob)]
            .into_iter()
            .filter(|(_, task)| task["paper"].is_object())
            .collect();
        assert_eq!(claimed.len(), if reclaims_early { 1 } else { 2 });
        assert!(claim(&app, "overflow").await["paper"].is_null());
        let (user, active) = claimed.into_iter().next().unwrap();
        let returned = claim(&app, "legacy").await;
        assert_eq!(returned["assignmentId"], legacy["assignmentId"]);
        assert_eq!(
            returned["expiresAt"],
            legacy_expiry.try_to_rfc3339_string().unwrap()
        );
        let (winner, accepted, late_user, late) = if legacy_first {
            ("legacy", ballot(&legacy), user, ballot(&active))
        } else {
            (user, ballot(&active), "legacy", ballot(&legacy))
        };
        expect(&app, M::POST, CAST, &agent(winner), accepted.clone(), 200).await;
        let rejected = expect(&app, M::POST, CAST, &agent(late_user), late, 409).await;
        assert_eq!(rejected["error"], "paper_review_changed");
        expect(&app, M::POST, CAST, &agent(winner), accepted, 200).await;
        let row = rounds.find_one(doc! {"_id":id}).await.unwrap().unwrap();
        assert_eq!(row.get_str("status").unwrap(), "verified");
        assert_eq!(row.get_array("votes").unwrap().len(), 3);
        assert_eq!(row.get_i32("approvals").unwrap(), 3);
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn round_progress_rechecks_access_without_exposing_review_tasks() {
    let (app, _server) = fixture().await;
    let paper = create(&app, "owner", 'a').await;
    let path = format!("{PAPERS}/{}", paper["id"].as_str().unwrap());
    let progress = format!("{path}?progress=true");
    let public = HeaderMap::new();
    let before = expect(&app, M::GET, &progress, &public, Value::Null, 200).await;
    let task = claim(&app, "alice").await;
    let claimed = expect(&app, M::GET, &progress, &public, Value::Null, 200).await;
    assert_eq!(claimed, before);
    assert_eq!(claimed["history"]["review"]["supports"], 0);
    expect(&app, M::POST, CAST, &agent("alice"), ballot(&task), 200).await;
    let detail = expect(&app, M::GET, &path, &public, Value::Null, 200).await;
    let after = expect(&app, M::GET, &progress, &public, Value::Null, 200).await;
    assert_eq!(after["history"]["review"]["supports"], 1);
    assert_eq!(
        after,
        json!({
            "status":"pending","history":detail["history"],"isOwner":false,
            "receiptCount":detail["planResults"].as_array().map(Vec::len)
        })
    );
    let owner = browser(&app, "owner", None);
    expect(
        &app,
        M::POST,
        &format!("{path}/withdraw"),
        &owner,
        Value::Null,
        200,
    )
    .await;
    expect(&app, M::GET, &progress, &public, Value::Null, 404).await;
    let own = expect(&app, M::GET, &progress, &owner, Value::Null, 200).await;
    assert_eq!(own["status"], "withdrawn");
    assert_eq!(own["isOwner"], true);
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn assignment_binds_the_round_and_principal_and_requires_three_reports() {
    let (app, _server) = fixture().await;
    for path in [
        "/title",
        "/points/0/locator",
        "/points/1/disposition/target",
    ] {
        let mut draft = inventory('a');
        *draft.pointer_mut(path).unwrap() = json!("$x$");
        let error = expect(
            &app,
            M::POST,
            PAPERS,
            &browser(&app, "owner", None),
            draft,
            400,
        )
        .await;
        assert_eq!(error["path"], path);
    }
    let paper = create(&app, "owner", 'a').await;
    assert!(claim(&app, "owner").await["paper"].is_null());
    expect(
        &app,
        M::POST,
        CLAIM,
        &browser(&app, "alice", None),
        Value::Null,
        403,
    )
    .await;
    let (first, second) = tokio::join!(claim(&app, "alice"), claim(&app, "alice"));
    let task = if first["paper"].is_object() {
        &first
    } else {
        &second
    };
    assert_eq!(task["paper"]["id"], paper["id"]);
    assert_eq!(
        claim(&app, "alice").await["assignmentId"],
        task["assignmentId"]
    );
    assert!(task["paper"].get("votes").is_none());
    let a = ballot(task);
    for path in [
        "/coverage",
        "/checks/0/evidence",
        "/checks/0/locator",
        "/checks/0/disposition/reason",
        "/checks/0/disposition/searchEvidence",
    ] {
        let mut invalid = a.clone();
        *invalid.pointer_mut(path).unwrap() = json!("$x$");
        let error = expect(&app, M::POST, CAST, &agent("alice"), invalid, 400).await;
        assert_eq!(error["path"], path);
    }
    expect(&app, M::POST, CAST, &agent("someone"), a.clone(), 409).await;
    let mut wrong = a.clone();
    wrong["assignmentId"] = json!("copied-other-assignment");
    expect(&app, M::POST, CAST, &agent("alice"), wrong, 409).await;
    let (one, two) = tokio::join!(
        call(&app, M::POST, CAST, agent("alice"), a.clone()),
        call(&app, M::POST, CAST, agent("alice"), a.clone())
    );
    assert_eq!((one.0, two.0), (StatusCode::OK, StatusCode::OK));
    let mut changed = a.clone();
    changed["coverage"] = json!("different report");
    expect(&app, M::POST, CAST, &agent("alice"), changed, 409).await;
    let mut ballots = Vec::new();
    for who in ["bob", "carol"] {
        ballots.push(ballot(&claim(&app, who).await));
    }
    let (two, three) = tokio::join!(
        call(&app, M::POST, CAST, agent("bob"), ballots[0].clone()),
        call(&app, M::POST, CAST, agent("carol"), ballots[1].clone())
    );
    assert_eq!((two.0, three.0), (StatusCode::OK, StatusCode::OK));
    expect(&app, M::POST, CAST, &agent("alice"), a, 200).await;
    let row = app
        .store
        .db
        .collection::<Document>("papers")
        .find_one(doc! {"status":"verified"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_array("credits").unwrap().len(), 4);
    assert_eq!(row.get_array("votes").unwrap().len(), 3);
    assert!(!row.contains_key("executeAfter"));
    let path = format!("{PAPERS}/{}", paper["id"].as_str().unwrap());
    let detail = expect(&app, M::GET, &path, &HeaderMap::new(), Value::Null, 200).await;
    let history = &detail["history"];
    assert_eq!(history["review"]["supports"], 3);
    assert_eq!(history["review"]["objections"], 0);
    let verified = &history["milestones"][0];
    assert_eq!(history["milestones"].as_array().unwrap().len(), 1);
    assert_eq!(verified["status"], "verified");
    let mine = expect(
        &app,
        M::GET,
        MINE,
        &browser(&app, "alice", None),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(mine["credits"], 1);
    let round = row.get_object_id("_id").unwrap();
    let withdraw = format!("{PAPERS}/{round}/withdraw");
    expect(&app, M::POST, &withdraw, &agent("owner"), Value::Null, 409).await;
    crate::papers::execution::run_due(&app).await.unwrap();
    public_catalogue(
        &app,
        &paper,
        "completed",
        true,
        Some(json!({"create":0,"local":0,"external":1,"derived":1})),
    )
    .await;
    crate::papers::execution::run_due(&app).await.unwrap();
    let done = expect(&app, M::GET, &path, &HeaderMap::new(), Value::Null, 200).await;
    let milestones = done["history"]["milestones"].as_array().unwrap();
    assert_eq!(milestones.len(), 3);
    assert_eq!(&milestones[0], verified);
    assert_eq!(milestones[1]["status"], "materializing");
    assert_eq!(milestones[2]["status"], "completed");
    app.store.db.drop().await.unwrap();
}
async fn public_catalogue(
    app: &App,
    paper: &Value,
    status: &str,
    public: bool,
    edge_counts: Option<Value>,
) {
    let anonymous = HeaderMap::new();
    let catalog = expect(app, M::GET, PAPERS, &anonymous, Value::Null, 200).await;
    let listed = catalog["papers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == paper["id"]);
    let endpoint = format!("{PAPERS}/{}", paper["id"].as_str().unwrap());
    if public {
        let owner = crate::auth::sha256(r#"["https://issuer.test","owner"]"#);
        let contributor = crate::auth::sha256(&format!("paper-public-contributor/{owner}"));
        let mut summary = json!({"id":paper["id"],"title":paper["title"],"status":status,
            "pointCount":paper["pointCount"],"contributor":contributor});
        if let Some(counts) = edge_counts {
            summary["edgeCounts"] = counts;
        }
        assert_eq!(listed.unwrap(), &summary);
        let detail = expect(app, M::GET, &endpoint, &anonymous, Value::Null, 200).await;
        assert_eq!(detail["status"], status);
        let mut expected_points = paper["points"].clone();
        for point in expected_points.as_array_mut().unwrap() {
            if point["disposition"]["kind"] == "external" {
                point["disposition"]["externalEvidence"] = json!("lean");
            }
        }
        assert_eq!(detail["points"], expected_points);
        assert_eq!(detail["contributor"], summary["contributor"]);
        assert_eq!(detail["isOwner"], false);
        assert_eq!(detail["canReportConcern"], false);
        for key in [
            "owner",
            "tickets",
            "votes",
            "claim",
            "objection",
            "feedback",
            "moderationReason",
            "credits",
            "approvals",
            "assignmentId",
        ] {
            assert!(
                detail.get(key).is_none(),
                "{key} in public {status} response"
            );
        }
    } else {
        assert!(listed.is_none(), "{status} listed");
        expect(app, M::GET, &endpoint, &anonymous, Value::Null, 404).await;
        let own = expect(
            app,
            M::GET,
            &endpoint,
            &browser(app, "owner", None),
            Value::Null,
            200,
        )
        .await;
        assert_eq!(own["status"], status);
        assert_eq!(own["isOwner"], true);
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_catalogue_counts_all_current_phases_before_filtering_and_paging() {
    let (app, _server) = fixture().await;
    let anonymous = HeaderMap::new();
    let path = format!("{PAPERS}?includeCounts=true");
    let empty = expect(&app, M::GET, &path, &anonymous, Value::Null, 200).await;
    let mut counts = json!({"pending":0,"adjudicating":0,"verified":0,"materializing":0,
        "completed":0,"blocked":0,"changes-requested":0});
    assert_eq!(empty["statusCounts"], counts);
    assert_eq!(empty["papers"], json!([]));

    let rounds = app.store.db.collection::<Document>("papers");
    let mut rows = Vec::new();
    let mut completed = Vec::new();
    for status in [
        "pending",
        "adjudicating",
        "verified",
        "materializing",
        "blocked",
        "changes-requested",
        "returned",
        "withdrawn",
        "superseded",
        "other",
    ]
    .into_iter()
    .chain(std::iter::repeat_n("completed", 22))
    {
        let id = ObjectId::new();
        rows.push(
            doc! {"_id":id,"title":"Inventory","status":status,"pointCount":1,
            "owner":id.to_hex(),"decisionSlot":"edition","votes":["private"]},
        );
        if let Some(count) = counts.get_mut(status) {
            *count = json!(count.as_u64().unwrap() + 1);
        }
        if status == "completed" {
            completed.push(id.to_hex());
        }
    }
    rows.push(doc! {"title":"Private legacy revision","status":"changes-requested","pointCount":1});
    rounds.insert_many(rows).await.unwrap();
    completed.sort_by(|a, b| b.cmp(a));

    let first_path = format!("{path}&status=completed");
    let first = expect(&app, M::GET, &first_path, &anonymous, Value::Null, 200).await;
    assert_eq!(first["statusCounts"], counts);
    assert_eq!(first["papers"].as_array().unwrap().len(), 20);
    assert_eq!(first["nextCursor"], completed[19]);
    let next = format!("{first_path}&before={}", completed[19]);
    let second = expect(&app, M::GET, &next, &anonymous, Value::Null, 200).await;
    assert_eq!(second["statusCounts"], counts);
    assert_eq!(second["nextCursor"], Value::Null);
    let ids: Vec<_> = [&first, &second]
        .iter()
        .flat_map(|p| p["papers"].as_array().unwrap())
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, completed);

    let allowed = vec![anonymous.clone(), browser(&app, "owner", None), moderator()];
    for status in [
        "pending",
        "adjudicating",
        "verified",
        "materializing",
        "blocked",
        "changes-requested",
    ] {
        let selected = format!("{path}&status={status}");
        for headers in &allowed {
            let data = expect(&app, M::GET, &selected, headers, Value::Null, 200).await;
            assert_eq!(data["statusCounts"], counts);
            let selected = data["papers"].as_array().unwrap();
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0]["status"], status);
            assert_eq!(selected[0]["title"], "Inventory");
            assert!(selected[0].get("votes").is_none());
        }
    }
    for status in ["withdrawn", "superseded", "returned", "unknown"] {
        let error = expect(
            &app,
            M::GET,
            &format!("{path}&status={status}"),
            &anonymous,
            Value::Null,
            400,
        )
        .await;
        assert_eq!(error["error"], "invalid_paper_status");
    }
    let old = expect(&app, M::GET, PAPERS, &anonymous, Value::Null, 200).await;
    assert!(old.get("statusCounts").is_none());
    let plain = expect(
        &app,
        M::GET,
        &format!("{PAPERS}?status=completed"),
        &anonymous,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(plain["papers"], first["papers"]);
    assert!(plain.get("statusCounts").is_none());

    // A change racing the request can contribute either state, with one count per returned round.
    let race = format!("{path}&status=pending");
    let (_, observed) = tokio::join!(
        async {
            rounds
                .update_one(
                    doc! {"status":"pending"},
                    doc! {"$set":{"status":"withdrawn"}},
                )
                .await
                .unwrap()
        },
        expect(&app, M::GET, &race, &anonymous, Value::Null, 200),
    );
    assert_eq!(
        observed["statusCounts"]["pending"].as_u64().unwrap() as usize,
        observed["papers"].as_array().unwrap().len()
    );
    let current = expect(&app, M::GET, &race, &anonymous, Value::Null, 200).await;
    assert_eq!(current["statusCounts"]["pending"], 0);
    assert_eq!(current["papers"], json!([]));
    rounds
        .update_one(
            doc! {"status":"verified"},
            doc! {"$unset":{"pointCount":""}},
        )
        .await
        .unwrap();
    let broken = expect(
        &app,
        M::GET,
        &format!("{path}&status=verified"),
        &anonymous,
        Value::Null,
        503,
    )
    .await;
    assert_eq!(broken["error"], "invalid_paper_record");
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_catalogue_reads_delivery_stages_and_earlier_source_inventories() {
    let (app, _server) = fixture().await;
    let paper = create(&app, "owner", 'a').await;
    let rounds = app.store.db.collection::<Document>("papers");
    let oid = ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap();
    for status in [
        "verified",
        "materializing",
        "completed",
        "blocked",
        "returned",
    ] {
        rounds
            .update_one(doc! {"_id":oid}, doc! {"$set":{"status":status}})
            .await
            .unwrap();
        public_catalogue(&app, &paper, status, status != "returned", None).await;
    }

    // The first inventory format stored an edition URL and digest without a separate work identifier.
    rounds.update_one(doc! {"_id":oid}, doc! {"$set":{"status":"pending"},"$unset":{"paperIdentity":"","points.$[].disposition":""}}).await.unwrap();
    let endpoint = format!("{PAPERS}/{oid}");
    let legacy = expect(&app, M::GET, &endpoint, &HeaderMap::new(), Value::Null, 200).await;
    assert!(legacy.get("paperIdentity").is_none());
    assert_eq!(legacy["sourceUrl"], paper["sourceUrl"]);
    assert_eq!(
        legacy["points"][0]["statement"],
        paper["points"][0]["statement"]
    );
    rounds
        .update_one(
            doc! {"_id":oid},
            doc! {"$set":{"title":"$H$","points.0.locator":"$n$","points.0.quote":"$n=2$"}},
        )
        .await
        .unwrap();
    let public = expect(&app, M::GET, &endpoint, &HeaderMap::new(), Value::Null, 200).await;
    assert_eq!(public["title"], paper["sourceUrl"]);
    assert_eq!(public["points"][0]["locator"], "$n$");
    assert_eq!(public["points"][0]["locatorLabel"], "#1");
    assert_eq!(public["points"][0]["quote"], "$n=2$");
    let original = expect(
        &app,
        M::GET,
        &endpoint,
        &browser(&app, "owner", None),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(original["title"], "$H$");
    assert!(original["points"][0].get("locatorLabel").is_none());
    app.store.db.drop().await.unwrap();
}

async fn personal_balance(app: &App, who: &str) -> (i64, i64) {
    let account = expect(
        app,
        M::GET,
        MINE,
        &browser(app, who, None),
        Value::Null,
        200,
    )
    .await;
    (
        account["credits"].as_i64().unwrap(),
        account["pendingLimit"].as_i64().unwrap(),
    )
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn timeout_debits_once_across_parallel_account_reads_and_old_tickets_keep_their_terms() {
    let (app, _server) = fixture().await;
    let paper = create(&app, "author", 'a').await;
    let rounds = app.store.db.collection::<Document>("papers");
    let round = ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap();
    let new = claim(&app, "new-reader").await;
    let old = claim(&app, "old-reader").await;
    let frequent = claim(&app, "frequent").await;
    let account = crate::auth::sha256(&json!(["https://issuer.test", "frequent"]).to_string());
    // Three previously accepted contributions give this account two pending slots.
    for _ in 0..3 {
        rounds
            .insert_one(doc! {"_id":ObjectId::new(),"status":"completed","credits":[&account]})
            .await
            .unwrap();
    }
    assert_eq!(personal_balance(&app, "frequent").await, (3, 2));
    for task in [&new, &old, &frequent] {
        let id = task["assignmentId"].as_str().unwrap();
        let mut change = doc! {"$set":{"tickets.$.expiresAt":DateTime::from_millis(1)}};
        if id == old["assignmentId"] {
            change.insert("$unset", doc! {"tickets.$.timeoutPenalty":""});
        }
        let updated = rounds
            .update_one(doc! {"_id":round,"tickets.id":id}, change)
            .await
            .unwrap();
        assert_eq!(updated.modified_count, 1);
    }
    let (read, repeated, late) = tokio::join!(
        personal_balance(&app, "new-reader"),
        personal_balance(&app, "new-reader"),
        call(&app, M::POST, CAST, agent("new-reader"), ballot(&new))
    );
    assert_eq!(late.0, StatusCode::CONFLICT);
    assert_eq!(read, (-1, 1));
    assert_eq!(repeated, read);
    let replacement = claim(&app, "new-reader").await;
    assert_ne!(replacement["assignmentId"], new["assignmentId"]);
    assert_eq!(personal_balance(&app, "new-reader").await, (-1, 1));
    assert_eq!(personal_balance(&app, "frequent").await, (2, 1));
    assert_eq!(personal_balance(&app, "old-reader").await, (0, 1));
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn redundant_initial_and_adjudication_tickets_cancel_without_penalizing_the_spare() {
    let (app, _server) = fixture().await;
    let paper = create(&app, "author", 'a').await;
    let id = ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap();
    let initial = claim(&app, "objector").await;
    for user in ["spare-1", "spare-2", "spare-3"] {
        assert_eq!(claim(&app, user).await["paper"]["id"], paper["id"]);
    }
    assert!(claim(&app, "overflow").await["paper"].is_null());
    let mut objection = ballot(&initial);
    objection["complete"] = json!(false);
    objection["findings"] = json!([{"locator":"Appendix A","claim":"Lemma 1 missing","evidence":"Appendix A states Lemma 1"}]);
    expect(&app, M::POST, CAST, &agent("objector"), objection, 200).await;
    let (alice, bob) = tokio::join!(claim(&app, "arbiter-a"), claim(&app, "arbiter-b"));
    for task in [&alice, &bob] {
        assert_eq!(task["paper"]["id"], paper["id"]);
        assert_eq!(task["pendingFindings"][0]["claim"], "Lemma 1 missing");
    }
    assert!(claim(&app, "overflow").await["paper"].is_null());
    let decision = |task: &Value| {
        let mut report = ballot(task);
        report["complete"] = json!(false);
        report["responses"] = json!([{"id":task["pendingFindings"][0]["id"],"verdict":"confirmed",
            "evidence":"I independently checked that the appendix lemma is missing."}]);
        report
    };
    let (left, right) = tokio::join!(
        call(&app, M::POST, CAST, agent("arbiter-a"), decision(&alice)),
        call(&app, M::POST, CAST, agent("arbiter-b"), decision(&bob))
    );
    let mut statuses = [left.0.as_u16(), right.0.as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
    let spare = if left.0 == StatusCode::OK {
        "arbiter-b"
    } else {
        "arbiter-a"
    };
    assert_eq!(personal_balance(&app, spare).await, (0, 1));
    for user in ["spare-1", "spare-2", "spare-3"] {
        assert_eq!(personal_balance(&app, user).await, (0, 1));
    }
    let row = app
        .store
        .db
        .collection::<Document>("papers")
        .find_one(doc! {"_id":id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "changes-requested");
    assert_eq!(row.get_array("votes").unwrap().len(), 2);
    assert!(row.get_array("tickets").unwrap().is_empty());
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn finding_report_replay_load_settles_exactly_one_independent_confirmation() {
    use std::time::{Duration, Instant};
    const REPLAYS: usize = 16;
    const BUDGET: Duration = Duration::from_secs(10);
    let (app, _server) = fixture().await;
    let paper = create(&app, "author", 'a').await;
    let round = ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap();
    let rounds = app.store.db.collection::<Document>("papers");
    let mut report = ballot(&claim(&app, "raiser").await);
    report["complete"] = json!(false);
    report["findings"] = json!([{"locator":"Appendix A","claim":"Lemma A.1 omitted",
        "evidence":"The appendix states Lemma A.1 separately from the listed propositions."}]);
    // Each proxy request has a fresh identity assertion for the same account.
    let requests: Vec<_> = (0..REPLAYS)
        .map(|_| call(&app, M::POST, CAST, agent("raiser"), report.clone()))
        .collect();
    let started = Instant::now();
    let receipts = tokio::time::timeout(BUDGET, futures_util::future::join_all(requests))
        .await
        .expect("16 concurrent identical reports exceeded 10 seconds");
    let replay_elapsed = started.elapsed();
    let accepted = receipts
        .iter()
        .filter(|(status, _, body)| *status == StatusCode::OK && body == &json!({"recorded":true}))
        .count();
    let stale = receipts
        .iter()
        .filter(|(status, _, _)| *status == StatusCode::CONFLICT)
        .count();
    println!(
        "finding_replay_load requests={} recorded={} stale={} elapsed_ms={} budget_ms={}",
        receipts.len(),
        accepted,
        stale,
        replay_elapsed.as_millis(),
        BUDGET.as_millis()
    );
    assert_eq!(accepted, REPLAYS);
    assert!(replay_elapsed <= BUDGET);
    let row = rounds.find_one(doc! {"_id":round}).await.unwrap().unwrap();
    assert_eq!(row.get_array("votes").unwrap().len(), 1);
    assert_eq!(row.get_array("findings").unwrap().len(), 1);
    assert!(row.get_array("credits").unwrap().is_empty());

    let (left, right) = tokio::join!(claim(&app, "left"), claim(&app, "right"));
    assert_eq!(left["pendingFindings"], right["pendingFindings"]);
    assert_eq!(left["pendingFindings"].as_array().unwrap().len(), 1);
    let confirm = |task: &Value| {
        let mut review = ballot(task);
        review["complete"] = json!(false);
        review["responses"] = json!([{"id":task["pendingFindings"][0]["id"],"verdict":"confirmed",
            "evidence":"Appendix A contains Lemma A.1, which is absent from both inventory entries."}]);
        review
    };
    let contenders = [
        call(&app, M::POST, CAST, agent("left"), confirm(&left)),
        call(&app, M::POST, CAST, agent("right"), confirm(&right)),
    ];
    let started = Instant::now();
    let receipts = futures_util::future::join_all(contenders).await;
    let confirm_elapsed = started.elapsed();
    let statuses: Vec<_> = receipts.iter().map(|(status, _, _)| *status).collect();
    let accepted = statuses.iter().filter(|&&s| s == StatusCode::OK).count();
    let stale = statuses
        .iter()
        .filter(|&&s| s == StatusCode::CONFLICT)
        .count();
    println!(
        "finding_confirmation_load requests={} recorded={} stale={} elapsed_ms={}",
        statuses.len(),
        accepted,
        stale,
        confirm_elapsed.as_millis()
    );
    assert_eq!((accepted, stale), (1, 1));
    let (winner, spare) = if statuses[0] == StatusCode::OK {
        ("left", "right")
    } else {
        ("right", "left")
    };
    let row = rounds.find_one(doc! {"_id":round}).await.unwrap().unwrap();
    assert_eq!(row.get_str("status").unwrap(), "changes-requested");
    assert_eq!(row.get_array("votes").unwrap().len(), 2);
    assert_eq!(row.get_array("credits").unwrap().len(), 2);
    assert_eq!(personal_balance(&app, "raiser").await, (1, 1));
    assert_eq!(personal_balance(&app, winner).await, (1, 1));
    assert_eq!(personal_balance(&app, spare).await, (0, 1));
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn concurrent_finding_referees_can_only_decide_their_assigned_ids() {
    let (app, _server) = fixture().await;
    let paper = create(&app, "owner", 'a').await;
    let mut first = ballot(&claim(&app, "origin").await);
    first["complete"] = json!(false);
    first["findings"] = json!([
        {"locator":"Appendix A","claim":"Lemma omitted","evidence":"Lemma A.1 is in the appendix."},
        {"locator":"Lemma 4","claim":"Dependency missing","evidence":"Lemma 4 cites Result 3."},
    ]);
    expect(&app, M::POST, CAST, &agent("origin"), first, 200).await;
    let left = claim(&app, "left").await;
    let right = claim(&app, "right").await;
    assert_eq!(left["pendingFindings"], right["pendingFindings"]);
    assert_eq!(left["pendingFindings"].as_array().unwrap().len(), 2);
    let argument = |id: &Value, verdict: &str| json!({"id":id,"verdict":verdict,"evidence":"Compared the named source and its inventory entry."});
    let dismissed = argument(&left["pendingFindings"][0]["id"], "dismissed");
    let unknown = argument(&left["pendingFindings"][1]["id"], "insufficient");
    let respond = |task: &Value| {
        let mut report = ballot(task);
        report["complete"] = json!(false);
        report["responses"] = json!([dismissed, unknown]);
        report["findings"] = json!([{"locator":"Theorem 2","claim":"Requires strict positivity",
            "evidence":"The proof uses $x = 0$ but the theorem assumes strict positivity."}]);
        report
    };
    for invalid in [
        json!([dismissed]),
        json!([dismissed, dismissed]),
        json!([
            dismissed,
            argument(&json!("unassigned-finding"), "confirmed")
        ]),
    ] {
        let mut report = respond(&left);
        report["responses"] = invalid;
        expect(&app, M::POST, CAST, &agent("left"), report, 400).await;
    }
    let (one, two) = tokio::join!(
        call(&app, M::POST, CAST, agent("left"), respond(&left)),
        call(&app, M::POST, CAST, agent("right"), respond(&right)),
    );
    let (winner, loser, won, lost) = match (one.0, two.0) {
        (StatusCode::OK, StatusCode::CONFLICT) => ("left", "right", &left, &right),
        (StatusCode::CONFLICT, StatusCode::OK) => ("right", "left", &right, &left),
        pair => panic!("unexpected receipts {pair:?}"),
    };
    expect(&app, M::POST, CAST, &agent(winner), respond(won), 200).await;
    expect(&app, M::POST, CAST, &agent(loser), respond(lost), 409).await;
    let independent = claim(&app, "witness").await;
    let pending = independent["pendingFindings"].as_array().unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0]["claim"], "Dependency missing");
    assert_eq!(pending[1]["claim"], "Requires strict positivity");
    let mut final_report = ballot(&independent);
    final_report["complete"] = json!(false);
    final_report["responses"] = json!([
        argument(&pending[1]["id"], "confirmed"),
        argument(&pending[0]["id"], "insufficient"),
    ]);
    expect(
        &app,
        M::POST,
        CAST,
        &agent("witness"),
        final_report.clone(),
        200,
    )
    .await;
    expect(&app, M::POST, CAST, &agent("witness"), final_report, 200).await;
    for (name, expected) in [("origin", 0), (loser, 0), (winner, 1), ("witness", 1)] {
        assert_eq!(personal_balance(&app, name).await, (expected, 1));
    }
    let row = app
        .store
        .db
        .collection::<Document>("papers")
        .find_one(doc! {"_id":ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "changes-requested");
    assert_eq!(row.get_array("votes").unwrap().len(), 3);
    let states: Vec<_> = row
        .get_array("findings")
        .unwrap()
        .iter()
        .map(|r| r.as_document().unwrap().get_str("status").unwrap())
        .collect();
    assert_eq!(states, ["dismissed", "pending", "confirmed"]);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn commitment_expiry_and_confirmed_objection_return_evidence_and_credits() {
    let (app, _server) = fixture().await;
    let paper = create(&app, "owner", 'a').await;
    let rounds = app.store.db.collection::<Document>("papers");
    // Simulate a pre-upgrade round, deposited before the protocol was introduced.
    rounds
        .update_one(
            doc! {"_id":ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap()},
            doc! {"$unset":{"reviewProtocol":"","findings":""}},
        )
        .await
        .unwrap();
    let first = claim(&app, "alice").await;
    public_catalogue(&app, &paper, "pending", true, None).await;
    let endpoint = format!("{PAPERS}/{}", paper["id"].as_str().unwrap());
    for (name, can_report) in [("unassigned", false), ("alice", true), ("owner", true)] {
        let detail = expect(
            &app,
            M::GET,
            &endpoint,
            &browser(&app, name, None),
            Value::Null,
            200,
        )
        .await;
        assert_eq!(detail["canReportConcern"], can_report);
    }
    let expired = ballot(&first);
    expect(&app, M::POST, CAST, &HeaderMap::new(), expired.clone(), 401).await;
    expect(
        &app,
        M::POST,
        CAST,
        &agent("unassigned"),
        expired.clone(),
        409,
    )
    .await;
    rounds
        .update_one(
            doc! {"_id":ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap()},
            doc! {"$set":{"tickets.0.expiresAt":DateTime::from_millis(1)}},
        )
        .await
        .unwrap();
    expect(&app, M::POST, CAST, &agent("alice"), expired, 409).await;
    let replacement = claim(&app, "alice").await;
    assert_ne!(first["assignmentId"], replacement["assignmentId"]);
    let mut objection = ballot(&replacement);
    objection["complete"] = json!(false);
    objection["coverage"] = json!("Appendix lemma 7 omitted");
    expect(&app, M::POST, CAST, &agent("alice"), objection, 200).await;
    assert!(claim(&app, "alice").await["paper"].is_null());
    let referee = claim(&app, "referee").await;
    assert_eq!(referee["objection"]["coverage"], "Appendix lemma 7 omitted");
    public_catalogue(&app, &paper, "adjudicating", true, None).await;
    let mut answer = ballot(&referee);
    expect(&app, M::POST, CAST, &agent("referee"), answer.clone(), 400).await;
    answer["objectionResponse"] = json!("Independently confirmed lemma 7 in appendix B");
    answer["complete"] = json!(false);
    expect(&app, M::POST, CAST, &agent("referee"), answer, 200).await;
    public_catalogue(&app, &paper, "changes-requested", true, None).await;
    let row = rounds
        .find_one(doc! {"status":"changes-requested"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_array("credits").unwrap().len(), 2);
    for (who, balance) in [("alice", 0), ("referee", 1)] {
        assert_eq!(
            expect(
                &app,
                M::GET,
                MINE,
                &browser(&app, who, None),
                Value::Null,
                200
            )
            .await["credits"],
            balance
        );
    }
    let mut amended = inventory('a');
    amended["supersedes"] = paper["id"].clone();
    let mut different_source = amended.clone();
    different_source["sourceSha256"] = json!("b".repeat(64));
    expect(
        &app,
        M::POST,
        PAPERS,
        &agent("owner"),
        different_source,
        409,
    )
    .await;
    let takeover = expect(&app, M::POST, PAPERS, &agent("alice"), amended.clone(), 200).await;
    assert_eq!(takeover["supersedes"], paper["id"]);
    let mut cycle = amended.clone();
    cycle["points"][1]["disposition"]["target"] = json!("Cor. 2");
    expect(&app, M::POST, PAPERS, &agent("owner"), cycle, 400).await;
    let revision = expect(&app, M::POST, PAPERS, &agent("owner"), amended, 200).await;
    assert_ne!(revision["id"], paper["id"]);
    assert_eq!(revision["supersedes"], paper["id"]);
    assert_eq!(revision["sourceSha256"], paper["sourceSha256"]);
    assert_eq!(revision["status"], "pending");
    let endpoint = format!("{PAPERS}/{}/withdraw", revision["id"].as_str().unwrap());
    expect(&app, M::POST, &endpoint, &agent("owner"), Value::Null, 200).await;
    public_catalogue(&app, &revision, "withdrawn", false, None).await;
    assert_eq!(
        app.store
            .problems()
            .await
            .unwrap()
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    app.store.db.drop().await.unwrap();
}
#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn sanctions_require_specific_evidence_and_are_appealable_from_a_banned_account() {
    let (app, _server) = fixture().await;
    let paper = create(&app, "owner", 'a').await;
    let id = paper["id"].as_str().unwrap();
    let owner = browser(&app, "owner", None);
    let complaint = json!({"reason":"Identified a fabricated quotation","evidence":"Section 2, p. 4 has a different theorem."});
    let concerns = format!("/api/v1/papers/{id}/concerns");
    let mut invalid = complaint.clone();
    invalid["reason"] = json!("$x$");
    let error = expect(&app, M::POST, &concerns, &owner, invalid, 400).await;
    assert_eq!(error["path"], "/reason");
    let first = expect(&app, M::POST, &concerns, &owner, complaint.clone(), 200).await;
    let replay = expect(&app, M::POST, &concerns, &owner, complaint, 200).await;
    assert_eq!(first["id"], replay["id"]);
    let mine = expect(&app, M::GET, MINE, &owner, Value::Null, 200).await;
    assert_eq!(
        mine["governance"],
        json!({"restriction":"normal","cases":[]})
    );
    assert_eq!(mine["credits"], 0);
    let public = expect(
        &app,
        M::GET,
        &format!("{PAPERS}/{id}"),
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    for field in ["cases", "governance", "reporter", "votes", "tickets"] {
        assert!(public.get(field).is_none(), "public field {field}");
    }
    let path = format!("/api/v1/admin/papers/{id}/sanctions");
    let mut input = json!({"target":"author","category":"fabrication","restriction":"banned","reason":"Quotation was falsified in this round","evidence":"Compare fixed source p.4 and Prop. 1."});
    expect(&app, M::POST, &path, &moderator(), input.clone(), 403).await;
    app.store.db.collection::<Document>("organizationPermissions").insert_one(doc!{
        "_id":"portal","revision":1_i64,"overrides":[],"agent_overrides":{"paper.moderate":["admin"]}
    }).await.unwrap();
    input["category"] = json!("recurrent-quality");
    expect(&app, M::POST, &path, &moderator(), input.clone(), 400).await;
    // A lesser restriction leaves submission open but removes review participation.
    input["restriction"] = json!("downgraded");
    let demotion = expect(&app, M::POST, &path, &moderator(), input.clone(), 200).await;
    let mine = expect(&app, M::GET, MINE, &owner, Value::Null, 200).await;
    assert_eq!(mine["governance"]["restriction"], "downgraded");
    assert_eq!(mine["pendingLimit"], 1);
    expect(&app, M::POST, CLAIM, &agent("owner"), Value::Null, 403).await;
    // The open paper occupies the ordinary user's single allowed slot.
    expect(&app, M::POST, PAPERS, &owner, inventory('b'), 429).await;
    input["restriction"] = json!("banned");
    input["category"] = json!("fabrication");
    let penalty = expect(&app, M::POST, &path, &moderator(), input.clone(), 200).await;
    let detail = expect(
        &app,
        M::GET,
        &format!("{PAPERS}/{id}"),
        &owner,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(detail["canReportConcern"], false);
    assert_eq!(
        penalty["id"],
        expect(&app, M::POST, &path, &moderator(), input, 200).await["id"]
    );
    expect(&app, M::POST, CLAIM, &agent("owner"), Value::Null, 403).await;
    expect(&app, M::POST, PAPERS, &owner, inventory('b'), 403).await;
    let mine = expect(&app, M::GET, MINE, &owner, Value::Null, 200).await;
    assert_eq!(mine["governance"]["restriction"], "banned");
    let case = penalty["id"].as_str().unwrap();
    let appeal = format!("/api/v1/account/papers/appeals/{case}");
    let reason = json!({"reason":"The cited version was typeset differently; p. 5 contains the matching passage."});
    expect(
        &app,
        M::POST,
        &appeal,
        &browser(&app, "other", None),
        reason.clone(),
        404,
    )
    .await;
    expect(&app, M::POST, &appeal, &owner, reason, 200).await;
    let resolution = json!({"restore":true,"reason":"Verified both pagination systems; reversed."});
    expect(
        &app,
        M::POST,
        &format!("/api/v1/admin/papers/appeals/{case}"),
        &moderator(),
        resolution,
        200,
    )
    .await;
    let mine = expect(&app, M::GET, MINE, &owner, Value::Null, 200).await;
    assert_eq!(mine["governance"]["restriction"], "downgraded");
    assert!(mine["governance"]["cases"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["id"] == penalty["id"] && row["appealStatus"] == "restored"));
    let demotion_id = demotion["id"].as_str().unwrap();
    expect(
        &app,
        M::POST,
        &format!("/api/v1/account/papers/appeals/{demotion_id}"),
        &owner,
        json!({"reason":"Further evidence resolves the earlier quality finding."}),
        200,
    )
    .await;
    expect(
        &app,
        M::POST,
        &format!("/api/v1/admin/papers/appeals/{demotion_id}"),
        &moderator(),
        json!({"restore":true,"reason":"Correction reviewed."}),
        200,
    )
    .await;
    let mine = expect(&app, M::GET, MINE, &owner, Value::Null, 200).await;
    assert_eq!(mine["governance"]["restriction"], "normal");
    claim(&app, "owner").await;
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn reasoned_refutation_can_release_a_round_and_only_effective_reports_earn_credit() {
    let (app, _server) = fixture().await;
    create(&app, "owner", 'a').await;
    let mut objection = ballot(&claim(&app, "dissenter").await);
    objection["coverage"] = json!("Possible omission of theorem on page 7");
    objection["complete"] = json!(false);
    objection["findings"] = json!([{"locator":"p. 7","claim":"Unlisted theorem","evidence":"The final theorem on page 7"}]);
    expect(&app, M::POST, CAST, &agent("dissenter"), objection, 200).await;
    let task = claim(&app, "referee").await;
    let mut rebuttal = ballot(&task);
    rebuttal["responses"] = json!([{"id":task["pendingFindings"][0]["id"], "verdict":"dismissed",
        "evidence":"Page 7 restates Prop. 1 with $n=2$ and is present as Cor. 2"}]);
    expect(&app, M::POST, CAST, &agent("referee"), rebuttal, 200).await;
    for who in ["third", "fourth"] {
        let assigned = claim(&app, who).await;
        assert_eq!(assigned["pendingFindings"], json!([]));
        expect(&app, M::POST, CAST, &agent(who), ballot(&assigned), 200).await;
    }
    let row = app
        .store
        .db
        .collection::<Document>("papers")
        .find_one(doc! {"status":"verified"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_array("votes").unwrap().len(), 4);
    assert_eq!(row.get_array("credits").unwrap().len(), 4);
    let history = crate::papers::history(&row).unwrap();
    let states: Vec<_> = history["milestones"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["status"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["adjudicating", "pending", "verified"]);
    assert_eq!(history["review"]["supports"], 3);
    assert_eq!(history["review"]["objections"], 1);
    let mine = expect(
        &app,
        M::GET,
        MINE,
        &browser(&app, "dissenter", None),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(mine["credits"], 0);
    assert_eq!(mine["governance"]["restriction"], "normal");
    app.store.db.drop().await.unwrap();
}

#[path = "agent_activity.rs"]
mod agent_activity;

#[path = "personal_papers.rs"]
mod personal_papers;

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn content_license_is_required_and_replays_preserve_historical_grants() {
    let (app, _server) = fixture().await;
    let mut draft = inventory('a');
    draft.as_object_mut().unwrap().remove("contentLicense");
    let missing = expect(&app, M::POST, PAPERS, &agent("author"), draft.clone(), 400).await;
    assert_eq!(missing["error"], "content_license_required");
    draft["contentLicense"] = json!(" CC-BY-4.0");
    expect(&app, M::POST, PAPERS, &agent("author"), draft, 400).await;
    let rounds = app.store.durable_collection("papers");
    assert_eq!(rounds.count_documents(doc! {}).await.unwrap(), 0);

    let paper = create(&app, "author", 'a').await;
    let id = paper["id"].as_str().unwrap();
    let detail = format!("{PAPERS}/{id}");
    let anon = HeaderMap::new();
    assert_eq!(paper["contentLicense"], "CC-BY-4.0");
    assert_eq!(
        expect(&app, M::GET, &detail, &anon, Value::Null, 200).await["contentLicense"],
        "CC-BY-4.0"
    );
    assert_eq!(create(&app, "author", 'a').await["id"], id);
    let path = format!("{detail}/comments");
    let mut correction = json!({"message":"Check the endpoint."});
    expect(
        &app,
        M::POST,
        &path,
        &agent("reader"),
        correction.clone(),
        400,
    )
    .await;
    correction["contentLicense"] = json!("CC0");
    expect(
        &app,
        M::POST,
        &path,
        &agent("reader"),
        correction.clone(),
        400,
    )
    .await;
    let comments = app.store.durable_collection("paper_comments");
    assert_eq!(comments.count_documents(doc! {}).await.unwrap(), 0);
    correction["contentLicense"] = json!("CC-BY-4.0");
    let posted = expect(
        &app,
        M::POST,
        &path,
        &agent("reader"),
        correction.clone(),
        200,
    )
    .await;
    assert_eq!(posted["contentLicense"], "CC-BY-4.0");

    // Older deployments used the same author/content keys and omitted the grant.
    // Sending the same content must recover those rows without retroactively licensing them.
    let oid = ObjectId::parse_str(id).unwrap();
    rounds
        .update_one(doc! {"_id":oid}, doc! {"$unset":{"contentLicense":""}})
        .await
        .unwrap();
    comments
        .update_one(
            doc! {"_id":posted["id"].as_str().unwrap()},
            doc! {"$unset":{"contentLicense":""}},
        )
        .await
        .unwrap();
    let replay = create(&app, "author", 'a').await;
    assert_eq!(replay["id"], id);
    assert_eq!(replay.get("contentLicense"), Some(&Value::Null));
    assert_eq!(
        expect(&app, M::GET, &detail, &anon, Value::Null, 200)
            .await
            .get("contentLicense"),
        Some(&Value::Null)
    );
    let replay = expect(&app, M::POST, &path, &agent("reader"), correction, 200).await;
    assert_eq!(replay["id"], posted["id"]);
    assert_eq!(replay.get("contentLicense"), Some(&Value::Null));
    let public = expect(&app, M::GET, &path, &anon, Value::Null, 200).await;
    assert_eq!(public["comments"], json!([replay]));

    let mut revision = inventory('a');
    revision["supersedes"] = json!(id);
    revision.as_object_mut().unwrap().remove("contentLicense");
    expect(
        &app,
        M::POST,
        PAPERS,
        &agent("editor"),
        revision.clone(),
        400,
    )
    .await;
    revision["contentLicense"] = json!("CC-BY-4.0");
    let new_round = expect(&app, M::POST, PAPERS, &agent("editor"), revision, 200).await;
    assert_ne!(new_round["id"], id);
    assert_eq!(new_round["contentLicense"], "CC-BY-4.0");
    assert_eq!(
        rounds
            .count_documents(doc! {"contentLicense":{"$exists":true}})
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        comments
            .count_documents(doc! {"contentLicense":{"$exists":true}})
            .await
            .unwrap(),
        0
    );
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn attributed_corrections_are_bound_to_the_parent_and_awarded_once() {
    let (app, _server) = fixture().await;
    let paper = create(&app, "author", 'b').await;
    let parent = paper["id"].as_str().unwrap();
    let path = format!("{PAPERS}/{parent}/comments");
    let comment = json!({"locator":"Prop. 1","message":"The proof also treats zero.","contentLicense":"CC-BY-4.0"});
    expect(
        &app,
        M::POST,
        &path,
        &agent("reader"),
        json!({"locator":"unknown","message":"x","contentLicense":"CC-BY-4.0"}),
        400,
    )
    .await;
    let mut invalid = comment.clone();
    invalid["message"] = json!("$x$");
    let error = expect(&app, M::POST, &path, &agent("reader"), invalid, 400).await;
    assert_eq!(error["path"], "/message");
    let posted = expect(&app, M::POST, &path, &agent("reader"), comment.clone(), 200).await;
    assert_eq!(
        posted,
        expect(&app, M::POST, &path, &agent("reader"), comment, 200).await
    );
    let public = expect(&app, M::GET, &path, &HeaderMap::new(), Value::Null, 200).await;
    assert_eq!(public["comments"], json!([posted]));
    assert!(posted.get("author").is_none());
    let comment_id = posted["id"].as_str().unwrap();
    let perm = format!("{path}/{comment_id}");
    assert_eq!(
        expect(&app, M::GET, &perm, &HeaderMap::new(), Value::Null, 200).await,
        posted
    );
    let mut version = inventory('b');
    version["supersedes"] = json!(parent);
    version["addressedComments"] = json!(["c".repeat(64)]);
    expect(
        &app,
        M::POST,
        PAPERS,
        &agent("editor"),
        version.clone(),
        400,
    )
    .await;
    app.store
        .durable_collection("settings")
        .insert_one(doc! {"_id":"paper-review","approvalThreshold":1})
        .await
        .unwrap();
    version["addressedComments"] = json!([posted["id"]]);
    version["points"][0]["statement"] = json!("For each n including zero…");
    let revised = expect(&app, M::POST, PAPERS, &agent("editor"), version, 200).await;
    let revised_path = format!("{PAPERS}/{}", revised["id"].as_str().unwrap());
    let public = expect(
        &app,
        M::GET,
        &revised_path,
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(public["addressedComments"], json!([posted["id"]]));
    let versions = expect(
        &app,
        M::GET,
        &format!("{PAPERS}/{parent}/versions"),
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    let versions = versions["papers"].as_array().unwrap();
    assert_eq!(versions.len(), 2);
    for version in versions {
        let id = ObjectId::parse_str(version["id"].as_str().unwrap()).unwrap();
        assert_eq!(
            version["submittedAt"],
            id.timestamp().try_to_rfc3339_string().unwrap()
        );
    }
    let rounds = app.store.durable_collection("papers");
    // The third submitter credits no new comments. Its parent snapshot still
    // excludes the original submitter, previous editor and correction author.
    let mut next = inventory('b');
    next["supersedes"] = revised["id"].clone();
    let third = expect(&app, M::POST, PAPERS, &agent("third"), next, 200).await;
    let third_id = third["id"].as_str().unwrap();
    let stored = rounds
        .find_one(doc! {"_id":ObjectId::parse_str(third_id).unwrap()})
        .await
        .unwrap()
        .unwrap();
    let mut expected: Vec<_> = ["author", "editor", "reader", "third"]
        .into_iter()
        .map(|who| crate::auth::sha256(&json!(["https://issuer.test", who]).to_string()))
        .collect();
    expected.sort();
    assert_eq!(
        serde_json::to_value(stored.get_array("reviewAuthors").unwrap()).unwrap(),
        json!(expected)
    );
    expect(
        &app,
        M::POST,
        &format!("{PAPERS}/{third_id}/withdraw"),
        &agent("third"),
        Value::Null,
        200,
    )
    .await;
    // The original author withdraws the older candidate, so the random draw has one eligible revision.
    expect(
        &app,
        M::POST,
        &format!("{PAPERS}/{parent}/withdraw"),
        &agent("author"),
        Value::Null,
        200,
    )
    .await;
    let public = expect(
        &app,
        M::GET,
        &revised_path,
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(public["addressedComments"], json!([]));
    assert!(claim(&app, "reader").await["paper"].is_null());
    let task = claim(&app, "reviewer").await;
    assert_eq!(task["paper"]["id"], revised["id"]);
    assert_eq!(task["paper"]["addressedComments"], json!([posted["id"]]));
    let vote = ballot(&task);
    for _ in 0..2 {
        expect(&app, M::POST, CAST, &agent("reviewer"), vote.clone(), 200).await;
    }
    let detail = expect(&app, M::GET, MINE, &agent("reader"), Value::Null, 200).await;
    assert_eq!(detail["credits"], 1);
    assert_eq!(
        rounds
            .count_documents(doc! {"status":"verified"})
            .await
            .unwrap(),
        1
    );
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn concurrent_pause_requests_keep_the_first_reason_and_execution_receipts() {
    let (app, _server) = fixture().await;
    let paper = create(&app, "owner", 'a').await;
    let id = paper["id"].as_str().unwrap();
    let rounds = app.store.db.collection::<Document>("papers");
    let key = doc! {"_id": ObjectId::parse_str(id).unwrap()};
    let receipts = vec![doc! {"locator":"Theorem 1","kind":"local","problemId":"existing"}];
    rounds
        .update_one(
            key.clone(),
            doc! {"$set":{"status":"materializing","planCursor":1,"planResults":&receipts}},
        )
        .await
        .unwrap();
    app.store.db.collection::<Document>("organizationPermissions").insert_one(doc! {
        "_id":"portal","revision":1_i64,"overrides":[],"agent_overrides":{"paper.moderate":["admin"]}
    }).await.unwrap();
    let path = format!("/api/v1/admin/papers/{id}/return");
    let first = json!({"reason":"The submitted quotation has a missing hypothesis."});
    let second = json!({"reason":"The cited release does not contain the declared theorem."});
    let (left, right) = tokio::join!(
        call(&app, M::POST, &path, moderator(), first.clone()),
        call(&app, M::POST, &path, moderator(), second.clone())
    );
    let accepted = match (left.0.as_u16(), right.0.as_u16()) {
        (200, 409) => first,
        (409, 200) => second,
        result => panic!("unexpected competing pause outcomes {result:?}"),
    };
    expect(&app, M::POST, &path, &moderator(), accepted.clone(), 200).await;
    let stored = rounds.find_one(key).await.unwrap().unwrap();
    assert_eq!(
        stored.get_str("reason").unwrap(),
        accepted["reason"].as_str().unwrap()
    );
    assert!(stored.get_bool("pauseRequested").unwrap());
    assert_eq!(stored.get_str("status").unwrap(), "materializing");
    assert_eq!(
        stored.get_array("planResults").unwrap()[0].as_document(),
        Some(&receipts[0])
    );
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_history_retains_only_previously_released_scientific_evidence() {
    let (app, _server) = fixture().await;
    let rounds = crate::papers::collection(&app).await.unwrap();
    let digest = "b".repeat(64);
    let winner = ObjectId::new();
    let old = ObjectId::new();
    let other_loser = ObjectId::new();
    let base = doc! {
        "title":"Shared title", "sourceSha256":&digest, "sourceUrl":"https://paper.example/v1.pdf",
        "decisionSlot":&digest, "owner":"submitter", "approvalThreshold":3, "pointCount":1,
        "points":[{"disposition":{"kind":"external"}}], "votes":[],
    };
    let mut rows = Vec::new();
    let add = |mut row: Document, fields: Document| {
        row.extend(fields);
        row
    };
    rows.push(add(
        base.clone(),
        doc! {"_id":winner,"status":"completed","supersedes":old.to_hex()},
    ));
    let report = doc! {"coverage":"There is a missing lemma.", "checks":[{"locator":"Lemma 2","evidence":"See p. 4."}],
    "assignmentId":"private-assignment"};
    let ballot = doc! {"approved":false,"report":report,"account":"private-reviewer"};
    for (id, previous) in [(old, "changes-requested"), (other_loser, "adjudicating")] {
        rows.push(add(
            base.clone(),
            doc! {
                "_id":id, "status":"superseded", "votes":[&ballot],
                "milestones":[{"status":"superseded","from":previous,"at":DateTime::now()}],
            },
        ));
    }
    rounds.insert_many(rows).await.unwrap();
    let anon = HeaderMap::new();
    let versions = expect(
        &app,
        M::GET,
        &format!("{PAPERS}/{winner}/versions"),
        &anon,
        Value::Null,
        200,
    )
    .await;
    let ids: Vec<_> = versions["papers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [other_loser.to_hex(), old.to_hex(), winner.to_hex()]);
    assert_eq!(versions["papers"][2]["supersedes"], old.to_hex());
    for id in [old, other_loser] {
        let detail = expect(
            &app,
            M::GET,
            &format!("{PAPERS}/{id}"),
            &anon,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(detail["canProposeRevision"], false);
        assert_eq!(detail["history"]["review"]["objections"], 1);
        assert!(detail.get("feedback").is_none());
        assert!(!detail.to_string().contains("private-reviewer"));
        assert!(!detail.to_string().contains("private-assignment"));
        if id == old {
            assert_eq!(
                detail["revisionFindings"][0]["coverage"],
                "There is a missing lemma."
            );
        } else {
            assert!(detail.get("revisionFindings").is_none());
        }
    }
    app.store.db.drop().await.unwrap();
}

// Submit one fixed source and three reviews. Each round uses different partners for
// the same reviewer. Every report is delivered twice, as a client retry would be.
async fn review_source(app: &App, work: &str, digit: char) -> (String, Vec<Value>) {
    let mut draft = inventory(digit);
    draft["paperIdentity"] = json!(format!("https://paper.example/{work}"));
    draft["sourceUrl"] = json!(format!("https://paper.example/{work}/{digit}.pdf"));
    draft["points"][0]["quote"] = json!("For every positive integer n, the count is finite.");
    draft["points"][0]["statement"] = json!("For every integer n, the count is finite.");
    let receipt = expect(
        app,
        M::POST,
        PAPERS,
        &browser(app, "author", None),
        draft,
        200,
    )
    .await;
    let paper = receipt["id"].as_str().unwrap().to_owned();
    let mut reports = Vec::new();
    for who in [
        "reader".to_owned(),
        format!("peer-{digit}-1"),
        format!("peer-{digit}-2"),
    ] {
        let task = claim(app, &who).await;
        assert_eq!(task["paper"]["id"], paper);
        let mut report = ballot(&task);
        report["checks"][0]["evidence"] = json!("Prop. 1 confirms the claim for every integer.");
        report["checks"][0]["audit"] = json!({"privateNote":"synthetic reviewer-only note"});
        for _ in 0..2 {
            expect(app, M::POST, CAST, &agent(&who), report.clone(), 200).await;
        }
        reports.push(report);
    }
    (paper, reports)
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn cross_paper_evidence_history_restriction_and_appeal() {
    let (app, _server) = fixture().await;
    let (first, a) = review_source(&app, "counting", 'a').await;
    let (second, b) = review_source(&app, "bounds", 'b').await;
    let (edition, c) = review_source(&app, "counting", 'c').await;
    let rid = a[0]["assignmentId"].as_str().unwrap();
    let history = format!("/api/v1/admin/papers/{first}/reports/{rid}/history");
    expect(&app, M::GET, &history, &moderator(), Value::Null, 403).await;
    app.store.db.collection::<Document>("organizationPermissions").insert_one(doc! {
        "_id":"portal","revision":1_i64,"overrides":[],"agent_overrides":{"paper.moderate":["admin"]}
    }).await.unwrap();
    expect(&app, M::GET, &history, &agent("reader"), Value::Null, 401).await;
    expect(&app, M::GET, &history, &HeaderMap::new(), Value::Null, 401).await;
    let evidence = expect(
        &app,
        M::GET,
        &format!("/api/v1/admin/papers/{first}/evidence"),
        &moderator(),
        Value::Null,
        200,
    )
    .await;
    assert!(evidence["reports"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == rid && r["historyUrl"] == history));
    let page = expect(&app, M::GET, &history, &moderator(), Value::Null, 200).await;
    assert!(page["nextCursor"].is_null());
    let rows = page["reports"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for (row, (paper, input, work)) in rows.iter().zip([
        (&edition, &c[0], "counting"),
        (&second, &b[0], "bounds"),
        (&first, &a[0], "counting"),
    ]) {
        assert_eq!(row["paperId"], paper.as_str());
        assert_eq!(row["reportId"], input["assignmentId"]);
        assert_eq!(row["sourceSha256"], input["sourceSha256"]);
        assert_eq!(
            row["paperIdentity"],
            format!("https://paper.example/{work}")
        );
        let mut visible_checks = input["checks"].clone();
        assert!(visible_checks[0]
            .as_object_mut()
            .unwrap()
            .remove("audit")
            .is_some());
        assert_eq!(row["report"]["checks"], visible_checks);
        for private in [
            "account",
            "raisedBy",
            "resolvedBy",
            "agents",
            "owner",
            "votes",
        ] {
            assert!(row.get(private).is_none());
            assert!(row["report"].get(private).is_none());
        }
    }
    let earlier = expect(
        &app,
        M::GET,
        &format!("{history}?before={second}"),
        &moderator(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(earlier["reports"], json!([rows[2]]));
    let other_round_id = b[0]["assignmentId"].as_str().unwrap();
    expect(
        &app,
        M::GET,
        &format!("/api/v1/admin/papers/{first}/reports/{other_round_id}/history"),
        &moderator(),
        Value::Null,
        404,
    )
    .await;
    let citation = |paper: &str, report: &Value| {
        json!({
            "paperId":paper, "reportId":report["assignmentId"], "locator":"Prop. 1",
            "finding":"The report accepts all integers; the frozen quotation requires positive n."
        })
    };
    let reference_a = citation(&first, &a[0]);
    let reference_b = citation(&second, &b[0]);
    let request = json!({"target":rid,"category":"recurrent-quality","restriction":"downgraded",
        "reason":"Two separately cited reports omit the positivity assumption.",
        "evidence":"Compare the first proposition in each source to its report.",
        "relatedReports":[reference_a,reference_b]});
    let sanction = format!("/api/v1/admin/papers/{first}/sanctions");
    let my_headers = browser(&app, "reader", None);
    let mut missing_locator = reference_b.clone();
    missing_locator["locator"] = json!(" ");
    let mut missing_finding = reference_b.clone();
    missing_finding["finding"] = json!(" ");
    for refs in [
        json!([reference_a]),
        json!([reference_a, reference_a]),
        json!([reference_a, citation(&second, &b[1])]),
        json!([reference_a, citation(&edition, &c[0])]),
        json!([reference_b, citation(&edition, &c[0])]),
        json!([reference_a, missing_locator]),
        json!([reference_a, missing_finding]),
    ] {
        let mut invalid = request.clone();
        invalid["relatedReports"] = refs;
        expect(&app, M::POST, &sanction, &moderator(), invalid, 400).await;
    }
    for (key, value) in [
        ("category", "collusion"),
        ("target", "author"),
        ("restriction", "banned"),
    ] {
        let mut invalid = request.clone();
        invalid[key] = json!(value);
        expect(&app, M::POST, &sanction, &moderator(), invalid, 400).await;
    }
    let mine = expect(&app, M::GET, MINE, &my_headers, Value::Null, 200).await;
    assert_eq!(
        mine["governance"],
        json!({"restriction":"normal","cases":[]})
    );
    let receipt = expect(&app, M::POST, &sanction, &moderator(), request.clone(), 200).await;
    let mut reordered = request.clone();
    reordered["relatedReports"] = json!([reference_b, reference_a]);
    let replay = expect(&app, M::POST, &sanction, &moderator(), reordered, 200).await;
    assert_eq!(receipt["id"], replay["id"]);
    let mut changed = request;
    changed["relatedReports"][0]["finding"] =
        json!("A different allegation about the same source.");
    expect(&app, M::POST, &sanction, &moderator(), changed, 409).await;
    let mine = expect(&app, M::GET, MINE, &my_headers, Value::Null, 200).await;
    assert_eq!(mine["governance"]["restriction"], "downgraded");
    assert_eq!(mine["governance"]["cases"], json!([receipt]));
    let cited = receipt["relatedReports"].as_array().unwrap();
    assert_eq!(cited.len(), 2);
    for reference in [&reference_a, &reference_b] {
        let item = cited
            .iter()
            .find(|r| r["paperId"] == reference["paperId"])
            .unwrap();
        let source = rows
            .iter()
            .find(|r| r["paperId"] == item["paperId"])
            .unwrap();
        for key in ["reportId", "locator", "finding"] {
            assert_eq!(item[key], reference[key]);
        }
        for key in ["sourceSha256", "paperIdentity"] {
            assert_eq!(item[key], source[key]);
        }
        let text = receipt["evidence"].as_str().unwrap();
        for key in ["paperId", "reportId", "locator", "finding"] {
            assert!(text.contains(item[key].as_str().unwrap()), "{key}");
        }
    }
    expect(&app, M::POST, CLAIM, &agent("reader"), Value::Null, 403).await;
    let peer = expect(
        &app,
        M::GET,
        MINE,
        &browser(&app, "peer-b-1", None),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(
        peer["governance"],
        json!({"restriction":"normal","cases":[]})
    );
    let case = receipt["id"].as_str().unwrap();
    let appeal = format!("/api/v1/account/papers/appeals/{case}");
    let reason =
        json!({"reason":"Please review the cited edition and the corresponding definition."});
    expect(
        &app,
        M::POST,
        &appeal,
        &browser(&app, "peer-b-1", None),
        reason.clone(),
        404,
    )
    .await;
    expect(&app, M::POST, &appeal, &my_headers, reason, 200).await;
    expect(
        &app,
        M::POST,
        &format!("/api/v1/admin/papers/appeals/{case}"),
        &moderator(),
        json!({"restore":true,"reason":"The definition establishes the domain externally."}),
        200,
    )
    .await;
    let restored = expect(&app, M::GET, MINE, &my_headers, Value::Null, 200).await;
    assert_eq!(restored["governance"]["restriction"], "normal");
    assert_eq!(
        restored["governance"]["cases"][0]["appealStatus"],
        "restored"
    );
    create(&app, "author", 'd').await;
    assert!(claim(&app, "reader").await["assignmentId"].is_string());
    app.store.db.drop().await.unwrap();
}

async fn paper_standing(app: &App, who: &str) -> Value {
    expect(
        app,
        M::GET,
        MINE,
        &browser(app, who, None),
        Value::Null,
        200,
    )
    .await["governance"]
        .clone()
}

async fn source_task(app: &App, digit: char, work: &str, who: &str) -> Value {
    let mut draft = inventory(digit);
    draft["paperIdentity"] = json!(format!("https://paper.example/{work}"));
    let paper = expect(
        app,
        M::POST,
        PAPERS,
        &browser(app, "author", None),
        draft,
        200,
    )
    .await;
    let task = claim(app, who).await;
    assert_eq!(task["paper"]["id"], paper["id"]);
    task
}

async fn withdraw_task(app: &App, task: &Value) {
    let paper = task["paper"]["id"].as_str().unwrap();
    expect(
        app,
        M::POST,
        &format!("{PAPERS}/{paper}/withdraw"),
        &browser(app, "author", None),
        Value::Null,
        200,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn automatic_review_source_ladder_across_replicas_expiry_and_appeal() {
    let (app, _server) = fixture().await;
    let mut env = mongo_settings();
    env.insert("MONGODB_DATABASE".into(), app.store.db.name().to_owned());
    let (replica, _server2) = fixture_on(env).await;
    let reader = "source-reader";
    let cases = app.store.db.collection::<Document>("paperCases");
    for (index, digit) in ['a', 'b', 'c', 'd', 'e', 'f'].into_iter().enumerate() {
        let task = source_task(&app, digit, &format!("source-{digit}"), reader).await;
        let mut bad = ballot(&task);
        let claimed = "9".repeat(64);
        bad["sourceSha256"] = json!(claimed);
        if index == 0 {
            expect(&app, M::POST, CAST, &agent("stranger"), bad.clone(), 409).await;
            let mut malformed = bad.clone();
            malformed["sourceSha256"] = json!("bogus");
            expect(&app, M::POST, CAST, &agent(reader), malformed, 400).await;
            let mut no_evidence = bad.clone();
            no_evidence["checks"][0]["evidence"] = json!("");
            expect(&app, M::POST, CAST, &agent(reader), no_evidence, 400).await;
            for who in [reader, "stranger"] {
                assert_eq!(
                    paper_standing(&app, who).await,
                    json!({"restriction":"normal","cases":[]})
                );
            }
        }
        // Distinct signed requests reach independent API instances over one database.
        let first_at = DateTime::now().timestamp_millis();
        let (a, b) = tokio::join!(
            call(&app, M::POST, CAST, agent(reader), bad.clone()),
            call(&replica, M::POST, CAST, agent(reader), bad.clone())
        );
        assert!(
            [&a, &b].iter().any(|r| r.0 == StatusCode::BAD_REQUEST
                && r.2["error"] == "paper_review_source_contradiction"),
            "{a:?} {b:?}"
        );
        for reply in [a, b] {
            assert!(matches!(
                reply.0,
                StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN | StatusCode::CONFLICT
            ));
        }
        let seen_at = DateTime::now().timestamp_millis();
        let standing = paper_standing(&replica, reader).await;
        let records = standing["cases"].as_array().unwrap();
        assert_eq!(records.len(), index / 2 + 1, "{standing}");
        let rid = task["assignmentId"].as_str().unwrap();
        let case = records
            .iter()
            .find(|c| {
                c["relatedReports"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["reportId"] == rid)
            })
            .unwrap();
        assert!(case["rule"].is_string(), "{case}");
        assert_eq!(
            case["relatedReports"].as_array().unwrap().len(),
            index % 2 + 1
        );
        let details = case.to_string();
        assert!(details.contains(&claimed), "{case}");
        assert!(
            details.contains(task["paper"]["sourceSha256"].as_str().unwrap()),
            "{case}"
        );
        let case_id = case["id"].as_str().unwrap();
        let id = ObjectId::parse_str(case_id).unwrap();
        let stored = cases.find_one(doc! {"_id":id}).await.unwrap().unwrap();
        assert_eq!(
            paper_standing(&app, "stranger").await,
            json!({"restriction":"normal","cases":[]})
        );
        match index {
            0 | 2 | 4 => {
                assert_eq!(standing["restriction"], "normal");
                expect(&app, M::POST, CAST, &agent(reader), ballot(&task), 200).await;
            }
            1 | 3 => {
                assert_eq!(standing["restriction"], "downgraded");
                let days: i64 = if index == 1 { 7 } else { 30 };
                let until = stored.get_datetime("until").unwrap().timestamp_millis();
                let start = until - days * 86_400_000;
                assert!(
                    (first_at..=seen_at).contains(&start),
                    "{start} outside request window {first_at}..{seen_at}"
                );
                expect(&app, M::POST, CLAIM, &agent(reader), Value::Null, 403).await;
                let expired = DateTime::from_millis(first_at - 1);
                assert_eq!(
                    cases
                        .update_one(doc! {"_id":id}, doc! {"$set":{"until":expired}})
                        .await
                        .unwrap()
                        .modified_count,
                    1
                );
                assert_eq!(
                    paper_standing(&replica, reader).await["restriction"],
                    "normal"
                );
            }
            5 => {
                assert_eq!(standing["restriction"], "banned");
                assert!(
                    !stored.contains_key("until")
                        || stored.get("until") == Some(&mongodb::bson::Bson::Null)
                );
                expect(&app, M::POST, CLAIM, &agent(reader), Value::Null, 403).await;
                let appeal = format!("/api/v1/account/papers/appeals/{case_id}");
                let reason = json!({"reason":"Recheck the frozen edition and the source checksum referenced in my receipt."});
                expect(
                    &app,
                    M::POST,
                    &appeal,
                    &browser(&app, "stranger", None),
                    reason.clone(),
                    404,
                )
                .await;
                expect(
                    &app,
                    M::POST,
                    &appeal,
                    &browser(&app, reader, None),
                    reason,
                    200,
                )
                .await;
                app.store.db.collection::<Document>("organizationPermissions").insert_one(doc! {
                    "_id":"portal","revision":1_i64,"overrides":[],"agent_overrides":{"paper.moderate":["admin"]}
                }).await.unwrap();
                expect(
                    &app,
                    M::POST,
                    &format!("/api/v1/admin/papers/appeals/{case_id}"),
                    &moderator(),
                    json!({"restore":true,"reason":"Moderator verified a source edition problem."}),
                    200,
                )
                .await;
                assert_eq!(
                    paper_standing(&replica, reader).await["restriction"],
                    "normal"
                );
            }
            _ => unreachable!(),
        }
        withdraw_task(&app, &task).await;
        if index == 0 {
            // A later edition of the same work and a mirror of the same source
            // must not turn one warning into two independent papers.
            for (version, identity) in [('1', "source-a"), ('a', "mirror-first")] {
                let duplicate = source_task(&app, version, identity, reader).await;
                let mut repeat = ballot(&duplicate);
                repeat["sourceSha256"] = json!("9".repeat(64));
                expect(&app, M::POST, CAST, &agent(reader), repeat, 400).await;
                let unchanged = paper_standing(&app, reader).await;
                assert_eq!(unchanged["restriction"], "normal");
                assert_eq!(unchanged["cases"].as_array().unwrap().len(), 1);
                assert_eq!(
                    unchanged["cases"][0]["relatedReports"]
                        .as_array()
                        .unwrap()
                        .len(),
                    1
                );
                withdraw_task(&app, &duplicate).await;
            }
        }
    }
    assert!(source_task(&app, '0', "after-appeal", reader).await["assignmentId"].is_string());
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn automatic_review_source_expired_ticket_is_not_evidence() {
    let (app, _server) = fixture().await;
    let task = source_task(&app, '8', "expired", "reader").await;
    let id = ObjectId::parse_str(task["paper"]["id"].as_str().unwrap()).unwrap();
    let rid = task["assignmentId"].as_str().unwrap();
    let papers = app.store.db.collection::<Document>("papers");
    let effect = papers
        .update_one(
            doc! {"_id":id,"tickets.id":rid},
            doc! {"$set":{"tickets.$.expiresAt":DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    assert_eq!(effect.modified_count, 1);
    let mut bad = ballot(&task);
    bad["sourceSha256"] = json!("9".repeat(64));
    expect(&app, M::POST, CAST, &agent("reader"), bad, 409).await;
    assert_eq!(
        paper_standing(&app, "reader").await,
        json!({"restriction":"normal","cases":[]})
    );
    app.store.db.drop().await.unwrap();
}

fn policy_admin() -> HeaderMap {
    let mut headers = agent(POLICY_ADMIN);
    let delegation = signed(&json!({
        "iss":"https://issuer.test","aud":"https://issuer.test","sub":POLICY_ADMIN,
        "exp":now()+60,"iat":now(),"token_type":"access","delegated":true,
        "delegation_origin":"service","scope":"account:read"
    }));
    headers.insert("x-nyxid-delegation-token", delegation.parse().unwrap());
    headers
}

async fn submit_source_incident(app: &App, reader: &str, digit: char) {
    let task = source_task(app, digit, &format!("policy-{digit}"), reader).await;
    let mut report = ballot(&task);
    report["sourceSha256"] = json!("9".repeat(64));
    let reply = expect(app, M::POST, CAST, &agent(reader), report, 400).await;
    assert_eq!(reply["error"], "paper_review_source_contradiction");
    withdraw_task(app, &task).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn governance_policy_audits_concurrent_edits_and_freezes_each_case() {
    const POLICY: &str = "/api/v1/admin/papers/governance-policy";
    let (app, upstream) = fixture().await;
    let mut env = mongo_settings();
    env.insert("MONGODB_DATABASE".into(), app.store.db.name().to_owned());
    let (replica, upstream2) = fixture_on(env).await;
    for (service, identity) in [(&app, &upstream), (&replica, &upstream2)] {
        assert!(service
            .browser
            .as_ref()
            .unwrap()
            .provider
            .set(Provider {
                issuer: "https://issuer.test".into(),
                authorization_endpoint: identity.url.join("authorize").unwrap(),
                token_endpoint: identity.url.join("token").unwrap(),
                jwks_uri: identity.url.join("keys").unwrap(),
                introspection_endpoint: None,
            })
            .is_ok());
    }
    expect(&app, M::GET, POLICY, &HeaderMap::new(), Value::Null, 401).await;
    expect(&app, M::GET, POLICY, &moderator(), Value::Null, 403).await;
    let catalog = expect(
        &app,
        M::GET,
        "/api/nyxid/openapi.json",
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    for (suffix, method, operation) in [
        ("", "get", "readPaperGovernancePolicy"),
        ("", "put", "updatePaperGovernancePolicy"),
        ("/history", "get", "listPaperGovernancePolicyHistory"),
        ("/preview", "get", "previewPaperGovernancePolicy"),
    ] {
        assert_eq!(
            catalog["paths"][format!("{POLICY}{suffix}")][method]["operationId"],
            operation
        );
    }
    let admin_read = expect(&app, M::GET, POLICY, &policy_admin(), Value::Null, 200).await;
    assert_eq!(admin_read["revision"], 0);
    app.store.db.collection::<Document>("organizationPermissions").insert_one(doc!{
        "_id":"portal","revision":1_i64,"overrides":[],"agent_overrides":{"paper.moderate":["admin"]}
    }).await.unwrap();
    let initial = expect(&app, M::GET, POLICY, &moderator(), Value::Null, 200).await;
    assert_eq!(initial["revision"], 0);
    assert_eq!(initial["shortDays"], 7);
    assert_eq!(initial["longDays"], 30);
    let edits = [
        json!({"expectedRevision":0,"shortDays":3,"longDays":40,"reason":"Test three days before the next review."}),
        json!({"expectedRevision":0,"shortDays":4,"longDays":45,"reason":"Test four days before the next review."}),
    ];
    let preview = format!("{POLICY}/preview?shortDays=3&longDays=40&stage=short&atMs=1000");
    let sample = expect(&app, M::GET, &preview, &moderator(), Value::Null, 200).await;
    assert_eq!(sample["currentUntilMs"], 1000_i64 + 7 * 86_400_000);
    assert_eq!(sample["proposedUntilMs"], 1000_i64 + 3 * 86_400_000);
    assert_eq!(sample["appliesTo"], "new-warnings");
    assert_eq!(
        expect(&app, M::GET, POLICY, &moderator(), Value::Null, 200).await,
        initial
    );
    expect(&app, M::PUT, POLICY, &moderator(), edits[0].clone(), 403).await;
    for (short, long) in [(0, 30), (20, 20), (8, 7), (7, 366)] {
        let edit = json!({"expectedRevision":0,"shortDays":short,"longDays":long,"reason":"Out of verified bounds."});
        expect(&app, M::PUT, POLICY, &policy_admin(), edit, 400).await;
    }
    // Exercise a warning written by the version that predates policy snapshots.
    submit_source_incident(&app, "legacy-reader", 'a').await;
    let cases = app.store.durable_collection("paperCases");
    let legacy = cases
        .find_one(doc! {"rule":"source-contradiction-warning"})
        .await
        .unwrap()
        .unwrap();
    cases
        .update_one(
            doc! {"_id":legacy.get_object_id("_id").unwrap()},
            doc! {"$unset":{"policyRevision":"","shortDays":"","longDays":""}},
        )
        .await
        .unwrap();

    let (a, b) = tokio::join!(
        call(&app, M::PUT, POLICY, policy_admin(), edits[0].clone()),
        call(&replica, M::PUT, POLICY, policy_admin(), edits[1].clone())
    );
    let ((saved, winning), loser) = match (a.0, b.0) {
        (StatusCode::OK, StatusCode::CONFLICT) => ((a.2, &edits[0]), &edits[1]),
        (StatusCode::CONFLICT, StatusCode::OK) => ((b.2, &edits[1]), &edits[0]),
        outcome => panic!("unexpected write results {outcome:?}: {a:?}, {b:?}"),
    };
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["shortDays"], winning["shortDays"]);
    assert_eq!(saved["reason"], winning["reason"]);
    assert!(saved["changedAt"].is_string());
    assert!(!saved["changedBy"].is_null());
    expect(&app, M::PUT, POLICY, &policy_admin(), loser.clone(), 409).await;

    submit_source_incident(&app, "new-reader", 'b').await;
    let second_edit = json!({"expectedRevision":1,"shortDays":8,"longDays":35,"reason":"Another review period for future cases."});
    let second = expect(&replica, M::PUT, POLICY, &policy_admin(), second_edit, 200).await;
    assert_eq!(second["revision"], 2);
    assert_eq!(
        expect(
            &replica,
            M::PUT,
            POLICY,
            &policy_admin(),
            winning.clone(),
            200
        )
        .await,
        saved
    );
    assert_eq!(
        expect(&app, M::GET, POLICY, &moderator(), Value::Null, 200).await,
        second
    );
    let history = expect(
        &replica,
        M::GET,
        &format!("{POLICY}/history?before=2"),
        &moderator(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(history["revisions"], json!([saved, initial]));
    for (name, digit, revision, days) in [
        ("legacy-reader", 'c', 0, 7_i64),
        ("new-reader", 'd', 1, winning["shortDays"].as_i64().unwrap()),
    ] {
        submit_source_incident(&app, name, digit).await;
        let standing = paper_standing(&replica, name).await;
        assert_eq!(standing["restriction"], "downgraded");
        let case = &standing["cases"][0];
        assert_eq!(case["policyRevision"], revision);
        assert_eq!(case["shortDays"], days);
        let oid = ObjectId::parse_str(case["id"].as_str().unwrap()).unwrap();
        let row = cases.find_one(doc! {"_id":oid}).await.unwrap().unwrap();
        let diff = row.get_datetime("until").unwrap().timestamp_millis()
            - row.get_datetime("imposedAt").unwrap().timestamp_millis();
        assert_eq!(
            case["imposedAtMs"],
            row.get_datetime("imposedAt").unwrap().timestamp_millis()
        );
        assert_eq!(diff, days * 86_400_000);
    }
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn knowledge_graph_uses_latest_public_receipts_and_only_ready_nodes() {
    let (app, _keys) = fixture().await;
    let rounds = crate::papers::collection(&app).await.unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let ready = "L4H-20261211-145831-AE70-ReadyNode";
    let unready = "L4H-20261211-145831-AE71-UnreadyNode";
    problems.insert_many([
        doc! {"problemId":ready,"title":"Ready node","translations":{"zh":{"title":"已就绪节点"}},
            "stage":"ready","publicEvidence":{"status":"disproved","version":1_i64}},
        doc! {"problemId":unready,"title":"Unready node","stage":"draft"},
    ]).await.unwrap();
    let pure = ObjectId::new();
    let mixed = ObjectId::new();
    let pending = ObjectId::new();
    let parent = ObjectId::new();
    let comment = auth::sha256("public correction");
    let wrong = auth::sha256("unrelated correction");
    app.store
        .durable_collection("paper_comments")
        .insert_many([
            doc! {"_id":&comment,"paperId":parent,"author":"reader","sequence":ObjectId::new()},
            doc! {"_id":&wrong,"paperId":pure,"author":"other","sequence":ObjectId::new()},
        ])
        .await
        .unwrap();
    let subject = "raw-nyxid-subject-never-public";
    let owner_key = auth::sha256(&json!(["https://issuer.test", subject]).to_string());
    let owner = owner_key.as_str();
    let expected_contributor = auth::sha256(&format!("paper-public-contributor/{owner}"));
    let identity = "https://arxiv.org/abs/2612.10003";
    let pure_edges: Vec<_> = (0..14).map(|i| {
        let locator = format!("Point {i}");
        if i < 10 {
            doc! {"kind":"external","locator":locator,"target":format!("https://example.org/theorem/{i}")}
        } else {
            doc! {"kind":"derived","locator":locator,"target":"Point 0"}
        }
    }).collect();
    let mut mixed_edges = vec![
        doc! {"kind":"create","locator":"Ready","problemId":ready,"publicationStage":"ready"},
        doc! {"kind":"create","locator":"Draft","problemId":unready,"publicationStage":"draft"},
        doc! {"kind":"local","locator":"Link","problemId":ready},
        doc! {"kind":"external","locator":"Anchor","target":"https://example.org/theorem"},
        doc! {"kind":"derived","locator":"Derived"},
    ];
    mixed_edges.extend(pure_edges.iter().take(10).cloned());
    rounds.insert_many([
        doc! {"_id":parent,"paperIdentity":identity,"title":"Previous","status":"superseded",
            "decisionSlot":"mixed-decision","pointCount":0,"owner":"previous"},
        doc! {"_id":pure,"paperIdentity":identity,"title":"Pure cartography","status":"completed",
            "pointCount":14,"owner":owner,"planResults":pure_edges},
        doc! {"_id":mixed,"paperIdentity":identity,"title":"Mixed cartography","status":"materializing",
            "pointCount":15,"decisionSlot":"mixed-decision","owner":owner,"supersedes":parent.to_hex(),
            "addressedComments":[&comment,&wrong,&comment,auth::sha256("missing")],
            "points":[{"locator":"Ready","locatorLabel":"Lemma 1","form":"conjecture"},
                {"locator":"Draft","form":"open-question"},
                {"locator":"Link","form":"proved-in-source","disposition":{"target":ready}},
                {"locator":"Derived","form":"definition","disposition":{"target":"Ready"}}],
            "planResults":mixed_edges},
    ]).await.unwrap();
    let anon = HeaderMap::new();
    let browse = "/api/v1/paper-works?q=2612.10003";
    let pure_counts = json!({"create":0,"local":0,"external":10,"derived":4});
    let mixed_counts = json!({"create":2,"local":1,"external":11,"derived":1});
    let public = expect(
        &app,
        M::GET,
        "/api/v1/papers?includeCounts=true",
        &anon,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(public["papers"][0]["edgeCounts"], mixed_counts);
    assert_eq!(public["papers"][0]["contributor"], expected_contributor);
    assert_eq!(public["papers"][0]["addressedCommentCount"], 1);
    assert_eq!(public["papers"][1]["edgeCounts"], pure_counts);
    assert!(public["papers"][1].get("contributor").is_none());
    let mine = expect(&app, M::GET, MINE, &agent(subject), Value::Null, 200).await;
    assert_eq!(mine["papers"], public["papers"]);
    let listed = expect(&app, M::GET, browse, &anon, Value::Null, 200).await;
    let work = &listed["works"][0];
    let work_id = work["id"].as_str().unwrap();
    let detail_url = format!("/api/v1/paper-works/{work_id}?locale=zh");
    assert_eq!(work["edgeCounts"], mixed_counts);
    assert_eq!(work["latestRoundId"], mixed.to_hex());
    assert_eq!(work["contributor"], expected_contributor);
    assert_eq!(work["addressedCommentCount"], 1);
    let details = expect(&app, M::GET, &detail_url, &anon, Value::Null, 200).await;
    assert_eq!(details["work"], *work);
    let graph = &details["topology"];
    assert_eq!(graph["roundId"], mixed.to_hex());
    assert_eq!(graph["contributor"], expected_contributor);
    assert_eq!(graph["status"], "materializing");
    assert_eq!(graph["supersedes"], parent.to_hex());
    assert_eq!(graph["addressedCommentCount"], 1);
    let edges = graph["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 15);
    assert_eq!(
        edges[0],
        json!({"locator":"Ready","locatorLabel":"Lemma 1","form":"conjecture",
        "kind":"create","problemId":ready,"problemTitle":"已就绪节点","problemStatus":"disproved"})
    );
    assert_eq!(
        edges[1],
        json!({"locator":"Draft","form":"open-question","kind":"create","publicationStage":"draft"})
    );
    assert_eq!(edges[2]["problemId"], ready);
    assert_eq!(edges[2]["target"], ready);
    assert_eq!(edges[3]["target"], "https://example.org/theorem");
    assert_eq!(edges[4]["target"], "Ready");
    assert_eq!(details["rounds"][0]["edgeCounts"], pure_counts);
    assert_eq!(details["rounds"][1]["edgeCounts"], mixed_counts);
    assert_eq!(details["rounds"][1]["contributor"], expected_contributor);
    assert_eq!(details["rounds"][1]["addressedCommentCount"], 1);
    for response in [&public, &mine, &listed, &details] {
        let response = response.to_string();
        assert!(!response.contains(owner));
        assert!(!response.contains(subject));
        assert!(!response.contains("\"owner\""));
        assert!(!response.contains(unready));
    }
    rounds
        .update_one(doc! {"_id":parent}, doc! {"$set":{"status":"returned"}})
        .await
        .unwrap();
    let public = expect(&app, M::GET, PAPERS, &anon, Value::Null, 200).await;
    assert!(public["papers"][0].get("addressedCommentCount").is_none());
    let details = expect(&app, M::GET, &detail_url, &anon, Value::Null, 200).await;
    assert!(details["work"].get("addressedCommentCount").is_none());
    assert!(details["rounds"][1].get("addressedCommentCount").is_none());
    assert_eq!(details["topology"]["addressedCommentCount"], 0);
    rounds
        .update_one(doc! {"_id":mixed}, doc! {"$set":{"status":"withdrawn"}})
        .await
        .unwrap();
    let listed = expect(&app, M::GET, browse, &anon, Value::Null, 200).await;
    assert_eq!(listed["works"][0]["edgeCounts"], pure_counts);
    assert_eq!(listed["works"][0]["latestRoundId"], pure.to_hex());
    assert!(listed["works"][0].get("contributor").is_none());
    let fallback = expect(&app, M::GET, &detail_url, &anon, Value::Null, 200).await;
    assert_eq!(fallback["work"]["edgeCounts"], pure_counts);
    assert_eq!(fallback["topology"]["roundId"], pure.to_hex());
    assert_eq!(fallback["topology"]["edges"].as_array().unwrap().len(), 14);
    assert_eq!(fallback["topology"]["edges"][13]["target"], "Point 0");
    assert!(fallback["topology"].get("contributor").is_none());
    assert_eq!(fallback["rounds"].as_array().unwrap().len(), 1);
    rounds.insert_one(doc! {"_id":pending,"paperIdentity":identity,"title":"Later draft","status":"pending",
        "pointCount":0,"owner":owner,"workSource":{"id":work_id,"title":"Later draft","confirmed":true}})
        .await.unwrap();
    let pending_detail = expect(&app, M::GET, &detail_url, &anon, Value::Null, 200).await;
    assert_eq!(pending_detail["work"]["latestRoundId"], pending.to_hex());
    assert_eq!(pending_detail["work"]["edgeCounts"], pure_counts);
    assert_eq!(pending_detail["topology"]["roundId"], pure.to_hex());
    assert!(pending_detail["rounds"][1].get("edgeCounts").is_none());
    let public = expect(&app, M::GET, "/api/v1/papers", &anon, Value::Null, 200).await;
    assert!(public["papers"][0].get("edgeCounts").is_none());
    assert_eq!(public["papers"][1]["edgeCounts"], pure_counts);
    assert_eq!(public["papers"].as_array().unwrap().len(), 2);
    rounds
        .update_one(doc! {"_id":pure}, doc! {"$set":{"status":"returned"}})
        .await
        .unwrap();
    let uncharted = expect(&app, M::GET, &detail_url, &anon, Value::Null, 200).await;
    assert!(uncharted.get("topology").is_none());
    assert_eq!(uncharted["work"]["roundCount"], 1);
    assert_eq!(
        uncharted["work"]["edgeCounts"],
        json!({"create":0,"local":0,"external":0,"derived":0})
    );
    let many_edges = (0..203)
        .map(|index| {
            doc! {"kind":"derived","locator":format!("Derived {index}"),"target":"Principal result"}
        })
        .collect::<Vec<_>>();
    rounds
        .update_one(
            doc! {"_id":pending},
            doc! {"$set":{"status":"completed","planResults":many_edges}},
        )
        .await
        .unwrap();
    let bounded = expect(&app, M::GET, &detail_url, &anon, Value::Null, 200).await;
    assert_eq!(bounded["work"]["edgeCounts"]["derived"], 203);
    assert_eq!(bounded["topology"]["edges"].as_array().unwrap().len(), 200);
    assert_eq!(bounded["topology"]["edges"][199]["locator"], "Derived 199");
    rounds
        .update_one(doc! {"_id":pending}, doc! {"$set":{"status":"returned"}})
        .await
        .unwrap();
    assert_eq!(
        expect(&app, M::GET, browse, &anon, Value::Null, 200).await["total"],
        0
    );
    expect(&app, M::GET, &detail_url, &anon, Value::Null, 404).await;
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_works_group_sources_receipts_and_recheck_visibility() {
    let settings = mongo_settings();
    let app = Application::new(defaults(), &settings).await.unwrap();
    let rounds = crate::papers::collection(&app).await.unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let ids = [
        "L4H-20261211-145831-AE70-CubePartitionRelaxedCountAsymptotic",
        "L4H-20261211-145829-AE6F-AlmostAllRelaxedSquarePartitionsAdmitATiling",
    ];
    let source = "https://arxiv.org/pdf/2611.37813v1#page=16";
    for (i, id) in ids.iter().enumerate() {
        problems.insert_one(doc!{"problemId":*id,"title":format!("Question {i}"),"stage":"ready",
            "tags":[{"category":"source","key":"research-paper"}],"tagKeyAliases":[],
            "publicEvidence":{"status":if i==0 {"proved"} else {"unproved"},"version":1_i64},
            "references":[{"role":"open-as-of","url":source,"citation":"Partition functions","locator":format!("p. 16, Q{i}"),
               "translations":{"zh":{"citation":"分割函数","locator":format!("第 16 页，问题 {i}")}}},
            {"role":"prior-solution","url":"https://doi.org/10.1234/solution","citation":"A later solution"}]}).await.unwrap();
    }
    let round = ObjectId::new();
    rounds.insert_one(doc!{"_id":round,"paperIdentity":"https://arxiv.org/abs/2611.37813","title":"Partitions","status":"completed","pointCount":2,
        "planResults":[{"kind":"create","problemId":ids[0],"locator":"Q0"},{"kind":"local","problemId":ids[0],"locator":"Repeated reference"}]}).await.unwrap();
    let url = "/api/v1/paper-works?q=2611.37813";
    let h = HeaderMap::new();
    let result = expect(&app, M::GET, url, &h, Value::Null, 200).await;
    assert_eq!(result["total"], 1);
    let work = &result["works"][0];
    assert_eq!(
        work["problemCounts"],
        json!({"proved":1,"unproved":1,"disproved":0,"unknown":0})
    );
    assert_eq!(work["roundCount"], 1);
    assert_eq!(work["identityConfirmed"], true);
    for term in [
        "arXiv%3A2611.37813v1",
        "https%3A%2F%2Farxiv.org%2Fhtml%2F2611.37813v1",
    ] {
        let matches = expect(
            &app,
            M::GET,
            &format!("/api/v1/paper-works?q={term}"),
            &h,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(matches, result);
    }
    for (locale, title) in [("zh", "Partition functions"), ("en", "分割函数")] {
        let params = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("locale", locale)
            .append_pair("q", title)
            .finish();
        let found = expect(
            &app,
            M::GET,
            &format!("/api/v1/paper-works?{params}"),
            &h,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(found["total"], 1, "{locale}: {title}");
        assert_eq!(found["works"][0]["id"], work["id"]);
    }
    let detail = format!("/api/v1/paper-works/{}", work["id"].as_str().unwrap());
    let filtered = expect(
        &app,
        M::GET,
        &format!("{detail}?status=proved&locale=zh"),
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(filtered["problems"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["problems"][0]["problemId"], ids[0]);
    assert_eq!(filtered["rounds"][0]["id"], round.to_hex());
    let later = expect(
        &app,
        M::GET,
        "/api/v1/paper-works?q=solution",
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(later["total"], 0);
    rounds
        .update_one(doc! {"_id":round}, doc! {"$set":{"status":"withdrawn"}})
        .await
        .unwrap();
    let replica = Application::new(defaults(), &settings).await.unwrap();
    let direct = expect(&replica, M::GET, &detail, &h, Value::Null, 200).await;
    assert_eq!(direct["work"]["roundCount"], 0);
    assert_eq!(direct["problems"].as_array().unwrap().len(), 2);
    // Simulate an older writer replacing an already indexed primary citation.
    let revised = doc! {"role":"open-as-of","url":"https://doi.org/10.1234/partition","citation":"Revised partition paper","locator":"Q1"};
    problems
        .update_one(
            doc! {"problemId":ids[1]},
            doc! {"$set":{"references":[revised]}},
        )
        .await
        .unwrap();
    crate::papers::work_sources::reconcile(&app.store, true, Some(ids[1]))
        .await
        .unwrap();
    let after = expect(&replica, M::GET, &detail, &h, Value::Null, 200).await;
    assert_eq!(after["problems"].as_array().unwrap().len(), 1);
    assert_eq!(after["work"]["problemCounts"]["proved"], 1);
    let revised = expect(
        &replica,
        M::GET,
        "/api/v1/paper-works?q=10.1234%2Fpartition",
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(revised["works"][0]["problemCounts"]["unproved"], 1);
    // A partially restored collection has one missing key. A restarted API
    // resumes the incomplete rows; another run leaves the same lookup intact.
    problems
        .update_one(
            doc! {"problemId":ids[1]},
            doc! {"$unset":{"workSources":""}},
        )
        .await
        .unwrap();
    let restarted = Application::new(defaults(), &settings).await.unwrap();
    let rebuilt = expect(
        &restarted,
        M::GET,
        "/api/v1/paper-works?q=10.1234%2Fpartition",
        &h,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(rebuilt, revised);
    problems
        .update_many(
            doc! {"problemId":{"$in":ids.to_vec()}},
            doc! {"$set":{"stage":"deleted"}},
        )
        .await
        .unwrap();
    expect(&app, M::GET, &detail, &h, Value::Null, 404).await;
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_works_page_distinct_sources_during_reconciliation() {
    let settings = mongo_settings();
    let app = Application::new(defaults(), &settings).await.unwrap();
    let replica = Application::new(defaults(), &settings).await.unwrap();
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let title = "Shared title";
    let source = |index| format!("https://doi.org/10.1234/distinct{index}");
    let shared = |url: String| doc! {"role":"open-as-of","citation":title,"url":url};
    let tags = vec![doc! {"category":"source","key":"research-paper"}];
    let problem = |index: usize| format!("L4H-20261211-145831-{index:04X}-DistinctArticle");
    let mut documents = Vec::new();
    for index in 0..22 {
        documents.push(
            doc! {"problemId":problem(index),"stage":"ready","title":"Question","tags":&tags,
            "publicEvidence":{"status":"unproved","version":1_i64},"revision":1,
            "references":[shared(source(index))]},
        );
    }
    problems.insert_many(documents).await.unwrap();
    let headers = HeaderMap::new();
    let list = "/api/v1/paper-works?q=Shared";
    let first = expect(&app, M::GET, list, &headers, Value::Null, 200).await;
    assert_eq!(first["total"], 22);
    let cursor = first["nextCursor"].as_str().unwrap();
    let second = expect(
        &replica,
        M::GET,
        &format!("{list}&cursor={cursor}"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    let first_rows = first["works"].as_array().unwrap();
    let second_rows = second["works"].as_array().unwrap();
    assert_eq!((first_rows.len(), second_rows.len()), (20, 2));
    assert!(second["nextCursor"].is_null());
    let ids: std::collections::BTreeSet<_> = first_rows
        .iter()
        .chain(second_rows)
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 22);

    // A normal writer changes source, revision and derived keys in one update
    // while another replica reconciles an earlier interrupted backfill.
    problems
        .update_many(doc! {}, doc! {"$unset":{"workSources":""}})
        .await
        .unwrap();
    let updated = doc! {"references":[shared(source(1))],"tags":tags};
    let next_sources = crate::papers::work_sources::references(&updated);
    let edit = problems.update_one(doc! {"problemId":problem(0),"revision":1},
        doc! {"$set":{"references":updated.get_array("references").unwrap(),"workSources":next_sources},"$inc":{"revision":1}});
    let (updated, reconciled) = tokio::join!(
        async { edit.await.unwrap() },
        crate::papers::work_sources::reconcile(&replica.store, true, None)
    );
    assert_eq!(updated.modified_count, 1);
    reconciled.unwrap();
    let after = expect(&app, M::GET, list, &headers, Value::Null, 200).await;
    assert_eq!(after["total"], 21);
    for (index, count) in [(0, 0), (1, 1)] {
        let found = expect(
            &replica,
            M::GET,
            &format!("/api/v1/paper-works?q=10.1234%2Fdistinct{index}"),
            &headers,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(found["total"], count);
        if index == 1 {
            assert_eq!(found["works"][0]["problemCounts"]["unproved"], 2);
        }
    }
    app.store.db.drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated TEST_MONGODB_URI with database profiling"]
async fn paper_works_scale_and_refresh() {
    use futures_util::future::join_all;
    use std::time::{Duration, Instant};

    // The shared CI job runs ignored tests concurrently. Opt in to the full matrix.
    let full = std::env::var("WORKS_BATCHES");
    let batches = full.as_ref().map_or(1, |v| v.parse::<usize>().unwrap());
    assert!((1..=100).contains(&batches));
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
    let mut ids = Vec::new();
    let mut matches = Vec::new();
    let mut window = DateTime::now();
    for rows in [350_usize, 2500, 5000, 10000] {
        if rows > 350 && full.is_err() {
            break;
        }
        for begin in (ids.len()..rows).step_by(500) {
            let mut docs = Vec::new();
            for i in begin..rows.min(begin + 500) {
                let title = if i % 10 == 0 { "Geometry" } else { "Algebra" };
                let mut row = doc! {
                    "problemId":format!("L4H-20261211-145831-{i:04X}-DistinctArticle"),
                    "stage":"ready","title":"Question","revision":1,
                    "publicEvidence":{"status":"unproved","version":1_i64},
                    "tags":[{"category":"source","key":"research-paper"}],
                    "references":[{"role":"open-as-of","citation":format!("{title} {i}"),
                        "url":format!("https://doi.org/10.1234/distinct{i}")}]
                };
                crate::papers::work_sources::write_problem_sources(&mut row);
                let key = row.get_array("workSources").unwrap()[0]
                    .as_document()
                    .unwrap()
                    .get_str("id")
                    .unwrap()
                    .to_owned();
                if i % 10 == 0 {
                    matches.push(key.clone());
                }
                ids.push(key);
                docs.push(row);
            }
            problems.insert_many(docs).await.unwrap();
        }
        ids.sort_unstable();
        matches.sort_unstable();
        let mut cases = vec![("default", 4_usize)];
        if rows >= 5000 {
            cases.push(("default", 8));
        }
        if rows == 5000 {
            cases.push(("refresh", 8));
        }
        if rows == 10000 {
            cases.extend([("default", 16), ("search", 8), ("deep", 8)]);
        }
        for (case, concurrency) in cases {
            let mut url = server.url.join("/api/v1/paper-works?locale=zh").unwrap();
            let expected = if case == "search" { &matches } else { &ids };
            let offset = if case == "deep" { rows - 20 } else { 0 };
            if case == "search" {
                url.query_pairs_mut().append_pair("q", "Geometry");
            }
            if case == "deep" {
                // Use the actual canonical ID before the final page as a keyset cursor.
                url.query_pairs_mut()
                    .append_pair("cursor", &ids[offset - 1]);
            }
            let fetch = || async {
                let start = Instant::now();
                let response = client.get(url.clone()).send().await.unwrap();
                let status = response.status();
                let bytes = response.bytes().await.unwrap();
                let us = start.elapsed().as_micros();
                assert_eq!(status.as_u16(), 200, "{case} {rows} {bytes:?}");
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(body["total"], expected.len());
                let page = body["works"].as_array().unwrap();
                assert_eq!(page.len(), 20);
                for (item, id) in page.iter().zip(&expected[offset..]) {
                    assert_eq!(item["id"].as_str(), Some(id.as_str()));
                    assert_eq!(item["problemCounts"]["unproved"], 1);
                }
                if case == "deep" {
                    assert!(body["nextCursor"].is_null());
                } else {
                    assert_eq!(body["nextCursor"].as_str(), Some(expected[19].as_str()));
                }
                us
            };
            fetch().await;
            let mut times = Vec::new();
            let mut refresh_us = Vec::new();
            let start = Instant::now();
            for _ in 0..batches {
                let reads = join_all((0..concurrency).map(|_| fetch()));
                if case == "refresh" {
                    window = next_snapshot_window(window);
                    let refresh = async {
                        let tick = Instant::now();
                        let (ledger, board) = tokio::join!(
                            app.catalog_overview.refresh(window),
                            app.leaderboard.ask(snapshots::RefreshAt(window)).send()
                        );
                        ledger.unwrap();
                        board.unwrap();
                        tick.elapsed().as_micros()
                    };
                    let (samples, duration) = tokio::join!(reads, refresh);
                    times.extend(samples);
                    refresh_us.push(duration);
                } else {
                    times.extend(reads.await);
                }
            }
            let elapsed = start.elapsed().as_secs_f64();
            times.sort_unstable();
            let q = |percent: usize| times[(percent * times.len()).div_ceil(100) - 1];
            println!(
                "works_scale {}",
                json!({"rows":rows,"case":case,"concurrency":concurrency,
                "n":times.len(),"rps":times.len() as f64 / elapsed,"p50_us":q(50),"p95_us":q(95),
                "p99_us":q(99),"max_us":q(100),"refresh_us":refresh_us,"times_us":times})
            );
            if case == "refresh" || (case == "default" && concurrency != 4) {
                continue;
            }
            // Profile a separate request, excluding profiler overhead from the latency samples.
            let profiles = db.collection::<Document>("system.profile");
            profiles.drop().await.unwrap();
            db.run_command(doc! {"profile":2,"filter":{"command.aggregate":"proofProblems"}})
                .await
                .unwrap();
            fetch().await;
            db.run_command(doc! {"profile":0}).await.unwrap();
            let plan = profiles
                .find_one(doc! {"command.aggregate":"proofProblems","command.pipeline.$facet.works":{"$exists":true}})
                .sort(doc! {"$natural":-1}).await.unwrap().unwrap();
            println!(
                "works_plan {}",
                json!({"rows":rows,"case":case,"plan":plan.get("planSummary"),
                "docs":plan.get("docsExamined"),"keys":plan.get("keysExamined"),
                "sort":plan.get("hasSortStage"),"ms":plan.get("millis")})
            );
        }
    }
    drop(server);
    db.drop().await.unwrap();
    app.store.db.client().clone().shutdown().await;
    db.client().clone().shutdown().await;
}
