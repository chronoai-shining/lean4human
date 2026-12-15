use super::*;

const PATH: &str = "/api/v1/account/paper-supplements";

fn uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn write(paper: &Value, metadata: Value) -> Value {
    json!({"requestId":uuid(),"expectedVersion":0,"roundId":paper["id"],
        "sourceSha256":paper["sourceSha256"],"metadata":metadata})
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_supplement_recovery_after_lost_response() {
    let env = mongo_settings();
    let (app, _server) = fixture_on(env.clone()).await;
    let author = || agent("author");
    let paper = create(&app, "author", 'a').await;
    let request = write(
        &paper,
        json!({"title":"Bibliography","doi":"doi:10.1234/Case(A)"}),
    );
    let receipt = expect(&app, M::POST, PATH, &author(), request.clone(), 200).await;
    assert_eq!(receipt["version"], 1);
    assert_eq!(receipt["metadata"]["doi"], "10.1234/case(a)");
    drop(app);
    let (fresh, _fresh_server) = fixture_on(env).await;
    let lookup = format!(
        "{PATH}?requestId={}",
        request["requestId"].as_str().unwrap()
    );
    assert_eq!(
        expect(&fresh, M::GET, &lookup, &author(), Value::Null, 200).await,
        receipt
    );
    assert_eq!(
        expect(&fresh, M::POST, PATH, &author(), request, 200).await,
        receipt
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_supplement_owner_version_archive_withdrawal_and_wrong_original() {
    let env = mongo_settings();
    let (a, _s) = fixture_on(env.clone()).await;
    let (b, _t) = fixture_on(env).await;
    let owner = || agent("author");
    let paper = create(&a, "author", 'b').await;
    let input = write(
        &paper,
        json!({"title":"v1","doi":"https://dx.doi.org/10.1234/X?q=0#p3",
        "authors":[{"name":"Éva","orcid":"https://orcid.org/0000-0002-1825-0097"},{"name":"李"}],
        "categories":["math.NT","math.CO"],"subjects":["number-theory"],"submittedDate":"2024-02-29"}),
    );
    let source = format!(
        "{PATH}?roundId={}&sourceSha256={}",
        paper["id"].as_str().unwrap(),
        paper["sourceSha256"].as_str().unwrap()
    );
    let lookup = format!("{PATH}?requestId={}", input["requestId"].as_str().unwrap());
    expect(&a, M::POST, PATH, &agent("other"), input.clone(), 404).await;
    let mut wrong = input.clone();
    wrong["sourceSha256"] = json!("c".repeat(64));
    expect(&a, M::POST, PATH, &owner(), wrong, 400).await;
    let first = expect(&a, M::POST, PATH, &owner(), input.clone(), 200).await;
    assert_eq!(first["metadata"]["doi"], "10.1234/x");
    assert_eq!(
        first["metadata"]["authors"][0]["orcid"],
        "0000-0002-1825-0097"
    );
    assert_eq!(first["doiRegistered"], true);
    for path in [&source, &lookup] {
        expect(&a, M::GET, path, &agent("other"), Value::Null, 404).await;
    }
    let mut changed = input.clone();
    changed["metadata"] = json!({"title":"v2"});
    expect(&b, M::POST, PATH, &owner(), changed.clone(), 409).await;
    changed["requestId"] = json!(uuid());
    expect(&a, M::POST, PATH, &owner(), changed.clone(), 409).await;
    changed["expectedVersion"] = json!(1);
    let mut competing = changed.clone();
    competing["requestId"] = json!(uuid());
    competing["metadata"]["title"] = json!("another v2");
    let (left, right) = tokio::join!(
        call(&a, M::POST, PATH, owner(), changed),
        call(&b, M::POST, PATH, owner(), competing)
    );
    let mut codes = [left.0.as_u16(), right.0.as_u16()];
    codes.sort();
    assert_eq!(codes, [200, 409]);
    let latest = expect(&b, M::GET, &source, &owner(), Value::Null, 200).await;
    assert_eq!(latest["version"], 2);
    assert_eq!(latest["metadata"]["doi"], "10.1234/x");
    let withdraw = json!({"requestId":uuid(),"roundId":paper["id"],"sourceSha256":paper["sourceSha256"],"expectedVersion":2,"withdraw":true});
    let gone = expect(&b, M::POST, PATH, &owner(), withdraw.clone(), 200).await;
    assert_eq!(gone["withdrawn"], true);
    assert!(gone["metadata"].is_null());
    assert_eq!(
        expect(&a, M::GET, &source, &owner(), Value::Null, 200).await,
        gone
    );
    assert_eq!(
        expect(&a, M::POST, PATH, &owner(), withdraw, 200).await,
        gone
    );
    assert_eq!(expect(&b, M::POST, PATH, &owner(), input, 200).await, first);
    assert_eq!(
        expect(&a, M::GET, &lookup, &owner(), Value::Null, 200).await,
        first
    );
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_supplement_competing_dois_have_one_winner_and_no_loser_receipt() {
    let env = mongo_settings();
    let (a, _s) = fixture_on(env.clone()).await;
    let (b, _t) = fixture_on(env).await;
    let first = create(&a, "alpha", 'c').await;
    let mut different = inventory('d');
    different["paperIdentity"] = json!("https://paper.example/another");
    let other = expect(&b, M::POST, PAPERS, &agent("beta"), different, 200).await;
    let p = write(&first, json!({"doi":"10.1234/Mixed.Case"}));
    let q = write(
        &other,
        json!({"doi":"https://doi.org/10.1234/mixed.case#p4"}),
    );
    let (left, right) = tokio::join!(
        call(&a, M::POST, PATH, agent("alpha"), p.clone()),
        call(&b, M::POST, PATH, agent("beta"), q.clone())
    );
    let (win, lose, name, loser, mut retry) = if left.0 == 200 {
        (left, right, "alpha", "beta", q)
    } else {
        (right, left, "beta", "alpha", p)
    };
    assert_eq!(win.0, 200);
    assert_eq!(win.2["doiRegistered"], true);
    assert_eq!(lose.0, 409);
    assert_eq!(lose.2, json!({"error":"doi_in_use"}));
    let lookup = format!("{PATH}?requestId={}", retry["requestId"].as_str().unwrap());
    expect(&a, M::GET, &lookup, &agent(loser), Value::Null, 404).await;
    let clear = json!({"requestId":uuid(),"roundId":win.2["roundId"],"sourceSha256":win.2["sourceSha256"],
        "expectedVersion":1,"metadata":{"title":"corrected"},"clearDoi":true});
    let saved = expect(&a, M::POST, PATH, &agent(name), clear, 200).await;
    assert!(saved["metadata"].get("doi").is_none());
    retry["requestId"] = json!(uuid());
    let claimed = expect(&b, M::POST, PATH, &agent(loser), retry, 200).await;
    assert_eq!(claimed["doiRegistered"], true);
    assert_ne!(claimed["workId"], win.2["workId"]);
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_supplement_private_tree_is_pinned_and_reserves_no_number() {
    let (a, _s) = fixture().await;
    let author = || agent("tree-author");
    let path = "/api/v1/account/paper-trees";
    let tree = expect(
        &a,
        M::POST,
        path,
        &author(),
        json!({"requestId":uuid(),"expectedRevision":0,
        "nodes":[{"key":"root","title":"Private"}],"edit":{"node":"root","text":"Original"}}),
        200,
    )
    .await;
    let mut input = json!({"requestId":uuid(),"expectedVersion":0,"treeId":tree["treeId"],"revision":1,
        "metadata":{"title":"Private entry","doi":"doi:10.1234/test"}});
    let saved = expect(&a, M::POST, PATH, &author(), input.clone(), 200).await;
    assert_eq!(saved["doiRegistered"], false);
    let url = format!(
        "{PATH}?treeId={}&revision=1",
        tree["treeId"].as_str().unwrap()
    );
    assert_eq!(
        expect(&a, M::GET, &url, &author(), Value::Null, 200).await,
        saved
    );
    expect(&a, M::GET, &url, &agent("other"), Value::Null, 404).await;
    expect(&a, M::POST, PATH, &agent("other"), input.clone(), 404).await;
    input["requestId"] = json!(uuid());
    input["revision"] = json!(2);
    expect(&a, M::POST, PATH, &author(), input, 404).await;
    let whole = create(&a, "other", 'a').await;
    let claim = write(&whole, json!({"doi":"10.1234/TEST"}));
    let public = expect(&a, M::POST, PATH, &agent("other"), claim, 200).await;
    assert_eq!(public["doiRegistered"], true);
    assert_ne!(public["workId"], saved["workId"]);
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_supplement_shared_work_rejects_other_owners_correction() {
    let (a, _s) = fixture().await;
    let alpha = create(&a, "alpha", 'a').await;
    let beta = create(&a, "beta", 'b').await;
    let owner = write(&alpha, json!({"doi":"10.1234/TEST"}));
    let registered = expect(&a, M::POST, PATH, &agent("alpha"), owner, 200).await;
    let mut other = write(&beta, json!({"doi":"doi:10.1234/test"}));
    let same = expect(&a, M::POST, PATH, &agent("beta"), other.clone(), 200).await;
    assert_eq!(same["workId"], registered["workId"]);
    assert_eq!(same["doiRegistered"], true);
    other["requestId"] = json!(uuid());
    other["expectedVersion"] = json!(1);
    other["metadata"]["doi"] = json!("10.1234/stolen");
    expect(&a, M::POST, PATH, &agent("beta"), other, 409).await;
    let mut replay = write(&alpha, json!({"doi":"https://doi.org/10.1234/TEST"}));
    replay["requestId"] = registered["requestId"].clone();
    assert_eq!(
        expect(&a, M::POST, PATH, &agent("alpha"), replay, 200).await,
        registered
    );
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_supplement_concurrent_originals_share_registration_without_transferring_it() {
    let env = mongo_settings();
    let (a, _s) = fixture_on(env.clone()).await;
    let (b, _t) = fixture_on(env).await;
    let first = create(&a, "alpha", 'a').await;
    let second = create(&b, "beta", 'b').await;
    let mut p = write(&first, json!({"title":"a"}));
    let mut q = write(&second, json!({"title":"b"}));
    for (app, name, input) in [(&a, "alpha", &p), (&b, "beta", &q)] {
        let initial = expect(app, M::POST, PATH, &agent(name), input.clone(), 200).await;
        assert!(initial["metadata"].get("doi").is_none());
    }
    for input in [&mut p, &mut q] {
        input["requestId"] = json!(uuid());
        input["expectedVersion"] = json!(1);
        input["metadata"]["doi"] = json!("10.1234/SAME");
    }
    let (left, right) = tokio::join!(
        call(&a, M::POST, PATH, agent("alpha"), p),
        call(&b, M::POST, PATH, agent("beta"), q)
    );
    assert_eq!(left.0, 200);
    assert_eq!(right.0, 200);
    assert_eq!(left.2["workId"], right.2["workId"]);
    assert_eq!(left.2["metadata"]["title"], "a");
    assert_eq!(right.2["metadata"]["title"], "b");
    for route in ["/api/openapi.json", "/api/nyxid/openapi.json"] {
        let spec = expect(&a, M::GET, route, &HeaderMap::new(), Value::Null, 200).await;
        assert_eq!(
            spec["paths"][PATH]["post"]["operationId"],
            "savePaperSupplement"
        );
        assert_eq!(
            spec["paths"][PATH]["get"]["operationId"],
            "readPaperSupplement"
        );
    }
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_supplement_archive_failure_keeps_the_old_head_and_can_resume() {
    let (a, _s) = fixture().await;
    let author = || agent("author");
    let original = create(&a, "author", 'a').await;
    let initial = write(&original, json!({"title":"before"}));
    let first = expect(&a, M::POST, PATH, &author(), initial.clone(), 200).await;
    a.store
        .db
        .create_collection("paperSupplementReceipts")
        .validator(doc! {"denyWrites":true})
        .await
        .unwrap();
    let mut change = write(&original, json!({"title":"after"}));
    change["expectedVersion"] = json!(1);
    let lookup = format!("{PATH}?requestId={}", change["requestId"].as_str().unwrap());
    let failed = call(&a, M::POST, PATH, author(), change.clone()).await;
    assert!(failed.0.is_server_error());
    expect(&a, M::GET, &lookup, &author(), Value::Null, 404).await;
    assert_eq!(
        expect(&a, M::POST, PATH, &author(), initial, 200).await,
        first
    );
    a.store
        .db
        .run_command(doc! {"collMod":"paperSupplementReceipts","validator":{}})
        .await
        .unwrap();
    let saved = expect(&a, M::POST, PATH, &author(), change, 200).await;
    assert_eq!(saved["version"], 2);
    assert_eq!(
        expect(&a, M::GET, &lookup, &author(), Value::Null, 200).await,
        saved
    );
    a.store.db.drop().await.unwrap();
}
