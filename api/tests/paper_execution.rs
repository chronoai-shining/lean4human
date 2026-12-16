use super::*;
use crate::papers::execution::{execute, run_due};
use crate::provisioning::tests as provider;
use crate::test_http::{call, expect};
use mongodb::bson::{doc, DateTime, Document};
use provider::target_tests::STATEMENT;
use tokio::sync::Mutex as AsyncMutex;

const PAPERS: &str = "/api/v1/papers";
const OLD: &str = "L4H-20261201-235959-CDEF-AddZero";
const TITLE: &str = "Adding zero";

async fn setup() -> (App, MockServer, Arc<AsyncMutex<provider::Mock>>) {
    let github = Arc::new(AsyncMutex::new(provider::Mock::default()));
    let upstream = MockServer::start(
        Router::new().route("/keys", get(jwks)).fallback_service(
            Router::new()
                .fallback(provider::mock_github)
                .with_state(github.clone()),
        ),
    )
    .await;
    let mut env = mongo_settings();
    enable_proxy(&mut env);
    env.extend(provider::settings());
    let mut a = Application::new(defaults(), &env).await.unwrap();
    let state = Arc::get_mut(&mut a).unwrap();
    state
        .identity
        .test_key_url(upstream.url.join("keys").unwrap());
    state
        .problem_provisioner
        .set_test_origin(upstream.url.clone());
    (a, upstream, github)
}

fn point(locator: &str, statement: &str, kind: &str, target: Option<&str>) -> Value {
    let mut d = json!({"kind":kind,"reason":"Checked the result, prior work and its hypotheses.","searchEvidence":"Compared the catalogue and source bibliography."});
    if kind == "external" {
        d["leanDeclaration"] = json!("Example.add_zero");
    }
    if let Some(target) = target {
        d["target"] = json!(target);
    }
    json!({"locator":locator,"quote":statement,"statement":statement,"form":"proved-in-source","disposition":d})
}

fn inventory(statement: &str) -> Value {
    let id = ObjectId::new();
    let url = format!("https://paper.example/{id}/v1.pdf");
    let mut c = fixture(TITLE);
    c["statement"] = json!(statement);
    c["translations"]["zh"] =
        json!({"title":"自然数加零","statement":"给任意自然数加零仍等于原数。"});
    c["source"] = json!("Right identity of addition.");
    c["assumptions"] = json!("n is a natural number.");
    c["statementSlug"] = json!("AddingZeroPreservesN");
    c["targetRegistration"]["locator"] = json!("Theorem 1");
    c["targetRegistration"]["priorCredit"] =
        json!("The source uses the standard right identity for addition.");
    c["targetRegistration"]["value"] = json!({"en":"Computes the sum with a zero second summand.","zh":"给出第二个加数为零时的和。"});
    c["references"] =
        json!([{"citation":"Adding zero, fixed edition","url":url,"locator":"Theorem 1"}]);
    c["leanInputKind"] = json!("proposition");
    c["leanStatement"] = json!("∀ n : Nat, n + 0 = n");
    let mut create = point("Theorem 1", statement, "create", None);
    create["disposition"]["publication"] = c;
    create["disposition"]["proposal"] = review_evidence(statement)["proposal"].clone();
    json!({"title":TITLE, "contentLicense":"CC-BY-4.0","paperIdentity":format!("https://paper.example/{id}"),"sourceUrl":url,
        "sourceSha256":mathesis_verifier::digest(&id.to_hex()),"points":[create,
        point("Corollary 2","The identity holds for n=1.","derived",Some("Theorem 1")),
        point("Lemma 3","The opposite identity holds.","local",Some(OLD)),
        point("Lemma 4","The source records a separate theorem.","external",Some("https://github.com/example/library/blob/900ec6ff98a3e6cd0511f378495b8fc8023bd06c/Example.lean#L10"))]})
}

// Source text of the first create item in public round 6b17ecd029676c97f0c62451,
// preserved in the published topic README at b564059fa5524d577aa9144b3788708e8bb413a5.
#[test]
fn stored_review_material_preserves_historical_source_bytes() {
    let source = include_str!("fixtures/dimitrov-product-source.txt").trim_end();
    let mut inventory = inventory(STATEMENT);
    inventory["points"][0]["disposition"]["publication"]["source"] = json!(source);
    let mut round = mongodb::bson::serialize_to_document(&inventory).unwrap();
    round.insert("_id", ObjectId::new());
    round.insert("owner", "submitter");
    let point = round.get_array("points").unwrap()[0].as_document().unwrap();
    let form = crate::tags::source_form_from_key("proved-in-source").unwrap();

    let input = &inventory["points"][0]["disposition"]["publication"];
    let content: crate::publishing::Content = serde_json::from_value(input.clone()).unwrap();
    assert_eq!(
        content.check_display("").unwrap_err().1 .0["path"],
        "/source"
    );
    let rejected =
        crate::publishing::paper_review::material(&round, point, Some(form)).unwrap_err();
    assert_eq!(rejected.1, "invalid_paper_publication");

    let material = crate::publishing::paper_review::material(&round, point, None).unwrap();
    let manuscript = material["manuscript"].as_str().unwrap();
    assert!(manuscript.contains(source));
    assert_eq!(
        material["sourceDigest"],
        mathesis_verifier::digest(manuscript)
    );
    assert_eq!(
        material["targetDigest"],
        mathesis_verifier::digest(material["lean"].as_str().unwrap())
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn stored_review_material_is_optional_only_for_authorized_reading() {
    let (app, _upstream, _) = setup().await;
    let submission = inventory(STATEMENT);
    let owner = agent("paper-author", None);
    let saved = expect(&app, M::POST, PAPERS, &owner, submission, 200).await;
    let id = ObjectId::parse_str(saved["id"].as_str().unwrap()).unwrap();
    let endpoint = format!("{PAPERS}/{id}");
    let rounds = app.store.db.collection::<Document>("papers");
    rounds
        .update_one(
            doc! {"_id": id},
            doc! {"$unset": {"points.0.disposition.proposal": ""}},
        )
        .await
        .unwrap();

    let anonymous = HeaderMap::new();
    let detail = expect(&app, M::GET, &endpoint, &anonymous, Value::Null, 200).await;
    let point = &detail["points"][0];
    assert!(point.get("reviewMaterial").is_none());
    assert_eq!(point["quote"], saved["points"][0]["quote"]);
    assert_eq!(detail["points"][1], saved["points"][1]);
    let blocked = expect(
        &app,
        M::POST,
        "/api/v1/papers/review-task",
        &agent("reviewer", None),
        Value::Null,
        503,
    )
    .await;
    assert_eq!(blocked["error"], "paper_dispatch_unavailable");

    rounds
        .update_one(doc! {"_id": id}, doc! {"$set": {"status": "withdrawn"}})
        .await
        .unwrap();
    expect(&app, M::GET, &endpoint, &anonymous, Value::Null, 404).await;
    let owned = expect(
        &app,
        M::GET,
        &endpoint,
        &agent("paper-author", None),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(owned["isOwner"], true);
    app.store.db.drop().await.unwrap();
}

fn paper_ballot(task: &Value) -> Value {
    let checks:Vec<_>=task["paper"]["points"].as_array().unwrap().iter().map(|point|{
            let mut d=point["disposition"].clone();
            let object=d.as_object_mut().unwrap();
            object.remove("publication");
            object.remove("proposal");
            let mut check=json!({"locator":point["locator"],"faithful":true,"evidence":"Verified the scope and checked the cited pages.","disposition":d});
            if d["kind"]=="create"{
                let material=&point["reviewMaterial"];
                assert!(material["manuscript"].as_str().unwrap().contains(point["quote"].as_str().unwrap()));
                check["sourceDigest"]=material["sourceDigest"].clone();
                check["targetDigest"]=material["targetDigest"].clone();
                check["audit"]=review_evidence(point["quote"].as_str().unwrap())["audit"].clone();
            }
            check
        }).collect();
    json!({"paperId":task["paper"]["id"],"assignmentId":task["assignmentId"],
            "sourceSha256":task["paper"]["sourceSha256"],"complete":true,"coverage":"All four statements and the final appendix were examined.","checks":checks})
}

async fn verified(a: &App, submission: Value) -> ObjectId {
    let bad_excerpt = "This quotation is absent from the source.";
    let mut bad = submission.clone();
    bad["points"][0]["disposition"]["proposal"]["clauses"][0]["excerpt"] = json!(bad_excerpt);
    expect(a, M::POST, PAPERS, &agent("paper-author", None), bad, 400).await;
    let mut formula = submission.clone();
    formula["points"][0]["disposition"]["publication"]["title"] = json!("$$x$$");
    let rejected = expect(
        a,
        M::POST,
        PAPERS,
        &agent("paper-author", None),
        formula,
        400,
    )
    .await;
    assert_eq!(rejected["path"], "/points/0/disposition/publication/title");
    let mut contradictory = submission.clone();
    contradictory["points"][0]["disposition"]["publication"]["tags"] =
        json!([form_tag("conjecture")]);
    let error = expect(
        a,
        M::POST,
        PAPERS,
        &agent("paper-author", None),
        contradictory,
        400,
    )
    .await;
    assert_eq!(error["error"], "source_form_conflict");
    let paper = expect(
        a,
        M::POST,
        PAPERS,
        &agent("paper-author", None),
        submission,
        200,
    )
    .await;
    let id = ObjectId::parse_str(paper["id"].as_str().unwrap()).unwrap();
    for (index, who) in ["reviewer-a", "reviewer-b", "reviewer-c"]
        .iter()
        .enumerate()
    {
        let h = agent(who, None);
        let task = expect(
            a,
            M::POST,
            "/api/v1/papers/review-task",
            &h,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(task["paper"]["id"], id.to_hex());
        let report = paper_ballot(&task);
        if index == 0 {
            let mut wrong = report.clone();
            wrong["checks"][0]["targetDigest"] = json!("f".repeat(64));
            expect(
                a,
                M::POST,
                "/api/v1/papers/reviews",
                &agent(who, None),
                wrong,
                409,
            )
            .await;
        }
        expect(
            a,
            M::POST,
            "/api/v1/papers/reviews",
            &agent(who, None),
            report,
            200,
        )
        .await;
        if index == 1 {
            execute(a, id).await.unwrap();
            assert_eq!(
                a.store
                    .db
                    .collection::<Document>("papers")
                    .find_one(doc! {"_id":id})
                    .await
                    .unwrap()
                    .unwrap()
                    .get_str("status")
                    .unwrap(),
                "pending"
            );
        }
    }
    let rounds = a.store.db.collection::<Document>("papers");
    let verified = rounds.find_one(doc! {"_id":id}).await.unwrap().unwrap();
    assert_eq!(verified.get_str("status").unwrap(), "verified");
    assert!(!verified.contains_key("executeAfter"));
    id
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_execution_preflight_concurrency_recovery_and_target_deduplication() {
    let (a, _upstream, github) = setup().await;
    let rounds = a.store.db.collection::<Document>("papers");
    let problems = a.store.problems().await.unwrap();
    let mut old_submission = inventory(STATEMENT);
    let old_slug = "adding-zero-preserves-n";
    old_submission["points"][0]["disposition"]["publication"]["statementSlug"] = json!(old_slug);
    let denied = expect(
        &a,
        M::POST,
        PAPERS,
        &agent("paper-author", None),
        old_submission,
        400,
    )
    .await;
    assert_eq!(denied["error"], "invalid_statement_slug");

    // A previously approved but unnumbered item must be corrected before its first insert.
    let unnumbered = verified(&a, inventory(STATEMENT)).await;
    rounds
        .update_one(
            doc! {"_id":unnumbered},
            doc! {"$set":{
                "points.0.disposition.publication.statementSlug":old_slug
            }},
        )
        .await
        .unwrap();
    execute(&a, unnumbered).await.unwrap();
    let blocked = rounds
        .find_one(doc! {"_id":unnumbered})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        blocked.get_str("blockedReason").unwrap(),
        "invalid_statement_slug"
    );
    assert_eq!(blocked.get_str("blockedLocator").unwrap(), "Theorem 1");
    assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 0);

    let missing = verified(&a, inventory(STATEMENT)).await;
    // A verified round from the previous release is runnable on the next worker scan.
    rounds.update_one(doc! {"_id":missing},doc! {"$set":{"executeAfter":DateTime::from_millis(DateTime::now().timestamp_millis()+3_600_000)}}).await.unwrap();
    let public = expect(
        &a,
        M::GET,
        &format!("{PAPERS}/{missing}"),
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    assert!(public.get("executeAfter").is_none());
    run_due(&a).await.unwrap();
    let blocked = rounds
        .find_one(doc! {"_id":missing})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(blocked.get_str("blockedLocator").unwrap(), "Lemma 3");
    let history = crate::papers::history(&blocked).unwrap();
    assert_eq!(history["milestones"].as_array().unwrap().len(), 2);
    assert_eq!(history["milestones"][1]["status"], "blocked");
    assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 0);
    problems.insert_one(doc!{"_id":ObjectId::new(),"problemId":OLD,"stage":"ready","statement":"The opposite identity holds."}).await.unwrap();

    let id = verified(&a, inventory(STATEMENT)).await;
    let (x, y) = tokio::join!(execute(&a, id), execute(&a, id));
    x.unwrap();
    y.unwrap();
    let done = rounds.find_one(doc! {"_id":id}).await.unwrap().unwrap();
    assert_eq!(done.get_str("status").unwrap(), "completed");
    let history = crate::papers::history(&done).unwrap();
    let states: Vec<_> = history["milestones"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["status"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["verified", "materializing", "completed"]);
    expect(
        &a,
        M::POST,
        &format!("{PAPERS}/{id}/withdraw"),
        &agent("paper-author", None),
        Value::Null,
        409,
    )
    .await;
    let receipts = done.get_array("planResults").unwrap();
    assert_eq!(receipts.len(), 4);
    assert_eq!(
        receipts[2]
            .as_document()
            .unwrap()
            .get_str("problemId")
            .unwrap(),
        OLD
    );
    let receipt = receipts[0].as_document().unwrap();
    let name = receipt.get_str("problemId").unwrap();
    assert!(crate::problem_ids::valid(name));
    let draft = problems
        .find_one(doc! {"problemId":name})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(draft.get_str("stage").unwrap(), "queued");
    assert_eq!(
        draft.get_object_id("_id").unwrap().to_hex(),
        receipt.get_str("draftId").unwrap()
    );
    assert_eq!(
        draft
            .get_document("frozen")
            .unwrap()
            .get_str("leanStatement")
            .unwrap(),
        "∀ n : Nat, n + 0 = n"
    );
    assert_eq!(
        draft
            .get_document("paperOrigin")
            .unwrap()
            .get_str("roundId")
            .unwrap(),
        id.to_hex()
    );
    assert_eq!(
        problems
            .count_documents(crate::problems::ready())
            .await
            .unwrap(),
        1
    );

    // Recreate a historical insert committed under the previous syntax, with no receipt yet.
    // The editorial change and a later governance pause must both survive exact replay.
    let original_name = format!(
        "{}{}",
        name.strip_suffix("AddingZeroPreservesN").unwrap(),
        old_slug
    );
    problems.update_one(doc! {"problemId":name}, doc! {"$set":{
        "problemId":&original_name, "statementSlug":old_slug,
        "paperOrigin.disposition.publication.statementSlug":old_slug,"title":"Edited after creation"
    }}).await.unwrap();
    let name = original_name.as_str();
    rounds
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{"status":"materializing","planCursor":0,"writingPoint":0,"planResults":[],
            "points.0.disposition.publication.statementSlug":old_slug,"pauseRequested":true}},
        )
        .await
        .unwrap();
    execute(&a, id).await.unwrap();
    let interrupted = rounds.find_one(doc! {"_id":id}).await.unwrap().unwrap();
    assert_eq!(
        interrupted.get_str("blockedReason").unwrap(),
        "paper_execution_paused"
    );
    let mut expected_receipt = receipt.clone();
    expected_receipt.insert("problemId", name);
    assert_eq!(
        interrupted.get_array("planResults").unwrap(),
        &vec![mongodb::bson::Bson::Document(expected_receipt)]
    );
    assert_eq!(
        problems
            .find_one(doc! {"problemId":name})
            .await
            .unwrap()
            .unwrap()
            .get_str("title")
            .unwrap(),
        "Edited after creation"
    );
    assert!(!interrupted.get_bool("active").unwrap());
    assert!(interrupted.get_bool("deliveryPending").unwrap());
    github
        .lock()
        .await
        .expect_repository(name, provider::REPOSITORY);
    run_due(&a).await.unwrap();
    assert_eq!(
        problems
            .find_one(doc! {"problemId":name})
            .await
            .unwrap()
            .unwrap()
            .get_str("stage")
            .unwrap(),
        "provisioning"
    );
    // A subsequent moderator return also keeps the numbered problem's pending work.
    rounds
        .update_one(
            doc! {"_id":id,"status":"blocked"},
            doc! {"$set":{"status":"returned"}},
        )
        .await
        .unwrap();
    run_due(&a).await.unwrap();
    assert!(problems
        .find_one(doc! {"problemId":name})
        .await
        .unwrap()
        .unwrap()
        .contains_key("sourceReview"));
    let other = verified(
        &a,
        inventory("Adding zero on the right preserves every natural number."),
    )
    .await;
    execute(&a, other).await.unwrap();
    assert_eq!(
        rounds
            .find_one(doc! {"_id":other})
            .await
            .unwrap()
            .unwrap()
            .get_str("blockedReason")
            .unwrap(),
        "paper_problem_requires_deduplication"
    );
    assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 2);
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_execution_blocks_broken_progress_and_derived_cycles_before_numbering() {
    let (a, _upstream, _provider) = setup().await;
    let rounds = a.store.db.collection::<Document>("papers");
    let problems = a.store.problems().await.unwrap();
    let legacy = verified(&a, inventory(STATEMENT)).await;
    let paper = "https://arxiv.org/pdf/2104.09406v1#page=2";
    rounds
        .update_one(
            doc! {"_id":legacy},
            doc! {
                "$set":{"status":"materializing","planCursor":3,
                    "planResults":[{"locator":"Theorem 1","kind":"create","problemId":OLD},
                        {"locator":"Corollary 2","kind":"derived","target":"Theorem 1"},
                        {"locator":"Lemma 3","kind":"local","problemId":OLD}],
                    "points.3.disposition.target":paper},
                "$unset":{"points.3.disposition.leanDeclaration":""}
            },
        )
        .await
        .unwrap();
    execute(&a, legacy).await.unwrap();
    let row = rounds.find_one(doc! {"_id":legacy}).await.unwrap().unwrap();
    assert_eq!(
        row.get_str("blockedReason").unwrap(),
        "paper_external_lean_required"
    );
    assert_eq!(row.get_str("blockedLocator").unwrap(), "Lemma 4");
    let path = format!("{PAPERS}/{}", legacy.to_hex());
    let detail = expect(&a, M::GET, &path, &HeaderMap::new(), Value::Null, 200).await;
    assert_eq!(detail["planResults"].as_array().unwrap().len(), 3);
    assert_eq!(detail["planResults"][0]["problemId"], OLD);
    assert_eq!(
        detail["points"][3]["disposition"]["externalEvidence"],
        "reference"
    );
    assert_eq!(detail["points"][3]["disposition"]["target"], paper);
    rounds.update_one(doc! {"_id":legacy}, doc! {"$set":{
        "points.3.disposition.target":"https://github.com/example/library/blob/900ec6ff98a3e6cd0511f378495b8fc8023bd06c/Example.lean#L10"
    }}).await.unwrap();
    let detail = expect(&a, M::GET, &path, &HeaderMap::new(), Value::Null, 200).await;
    assert_eq!(
        detail["points"][3]["disposition"]["externalEvidence"],
        "legacy-lean"
    );
    let id = verified(&a, inventory(STATEMENT)).await;
    // A restored cursor cannot authorize numbering if its prefix has a different length.
    rounds.update_one(doc! {"_id":id}, doc! {"$set":{
        "status":"materializing","planCursor":0,"writingPoint":0,"planResults":[{"locator":"extra"}]
    }}).await.unwrap();
    execute(&a, id).await.unwrap();
    let row = rounds.find_one(doc! {"_id":id}).await.unwrap().unwrap();
    assert_eq!(row.get_str("blockedReason").unwrap(), "paper_plan_invalid");
    assert_eq!(row.get_array("planResults").unwrap().len(), 1);
    assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 0);

    // The submission endpoint rejects a cycle. Exercise recovery of persisted
    // data at the worker boundary, after admission of the original valid plan.
    let cyclic = verified(&a, inventory(STATEMENT)).await;
    rounds
        .update_one(
            doc! {"_id":cyclic},
            doc! {"$set":{
                "points.1.disposition.target":"Lemma 3",
                "points.2.disposition.kind":"derived",
                "points.2.disposition.target":"Corollary 2"
            }},
        )
        .await
        .unwrap();
    execute(&a, cyclic).await.unwrap();
    let row = rounds.find_one(doc! {"_id":cyclic}).await.unwrap().unwrap();
    assert_eq!(row.get_str("blockedReason").unwrap(), "paper_plan_invalid");
    assert!(!row.contains_key("planResults"));
    assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 0);
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn reviewed_tree_leaves_share_one_number_and_publish_from_one_origin() {
    check_leaf_pair(LeafPair::Same).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn reviewed_tree_leaves_distinguish_hypotheses_and_chapter_local_theorem_numbers() {
    check_leaf_pair(LeafPair::DifferentAssumptions).await;
    check_leaf_pair(LeafPair::DifferentTarget).await;
}

enum LeafPair {
    Same,
    DifferentAssumptions,
    DifferentTarget,
}

async fn check_leaf_pair(pair: LeafPair) {
    let (app, server, github) = setup().await;
    let source = inventory(STATEMENT);
    let proposal = &source["points"][0]["disposition"];
    let owner = || agent("paper-author", None);
    let uuid = || uuid::Uuid::new_v4().to_string();
    let base = "/api/v1/account/paper-trees";
    let mut draft = json!({"requestId":uuid(),"expectedRevision":0,"contentLicense":"CC-BY-4.0",
        "nodes":[{"key":"root","title":"Book","children":["left","right"]},
            {"key":"left","title":"First chapter"},{"key":"right","title":"Appendix"}],
        "edit":{"node":"left","text":STATEMENT}});
    if matches!(pair, LeafPair::DifferentTarget) {
        draft["paperIdentity"] = json!("https://doi.org/10.1216/rmj-1985-15-2-353");
        draft["source"] =
            json!({"sourceUrl":source["sourceUrl"],"sourceSha256":source["sourceSha256"]});
        draft["nodes"][0]["pages"] = json!([1, 20]);
        draft["nodes"][1]["pages"] = json!([1, 10]);
        draft["nodes"][2]["pages"] = json!([11, 20]);
    }
    if matches!(pair, LeafPair::Same) {
        draft["nodes"][0]["children"] = json!(["part"]);
        draft["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"key":"part","title":"Part one","children":["left","right"]}));
    }
    let created = expect(&app, M::POST, base, &owner(), draft.clone(), 200).await;
    let tree = created["treeId"].as_str().unwrap();
    for (i, key) in ["left", "right"].iter().enumerate() {
        let mut p = json!({"key":key,"locator":"Theorem 1","form":"proved-in-source",
            "statement":{"en":STATEMENT,"zh":proposal["publication"]["translations"]["zh"]["statement"]},
            "assumptions":"n is a natural number.","quote":STATEMENT,
            "origin":"Original statement","disposition":"create","reason":proposal["reason"],
            "evidence":{"searchEvidence":proposal["searchEvidence"]},
            "publication":proposal["publication"],"proposal":proposal["proposal"]});
        if *key == "right" {
            match pair {
                LeafPair::DifferentAssumptions => {
                    p["assumptions"] = json!("n is strictly positive.")
                }
                LeafPair::DifferentTarget => {
                    let text = "Adding zero on the left preserves every natural number.";
                    let lean = "∀ n : Nat, 0 + n = n";
                    let zh = "任意自然数左加零仍等于原数。";
                    p["statement"] = json!({"en":text,"zh":zh});
                    p["quote"] = json!(text);
                    p["publication"]["statement"] = json!(text);
                    p["publication"]["translations"]["zh"]["statement"] = json!(zh);
                    p["publication"]["leanStatement"] = json!(lean);
                    p["publication"]["statementSlug"] = json!("ZeroPlusNPreservesN");
                    p["proposal"]["clauses"][0] =
                        json!({"id":"identity","excerpt":text,"lean_fragment":lean});
                }
                LeafPair::Same => {}
            }
        }
        let batch = json!({"requestId":uuid(),"expectedRevision":i+1,"contentLicense":"CC-BY-4.0",
            "node":key,"points":[p]});
        let written = expect(
            &app,
            M::POST,
            &format!("{base}/{tree}/points"),
            &owner(),
            batch,
            200,
        )
        .await;
        assert_eq!(written["results"][0]["status"], "saved", "{written}");
    }
    draft["treeId"] = json!(tree);
    draft["expectedRevision"] = json!(3);
    draft["requestId"] = json!(uuid());
    draft["freeze"] = json!(true);
    expect(&app, M::POST, base, &owner(), draft.clone(), 200).await;
    let rounds = crate::papers::collection(&app).await.unwrap();
    let approve = async |node: &str, revision: i64| {
        let url = format!("{base}/{tree}/reviews");
        let request = json!({"node":node,"revision":revision,"public":node=="root"});
        if revision == 4 && matches!(node, "left" | "right") {
            let (status, _, rejected) =
                crate::test_http::raw_call(&app, M::POST, &url, owner(), request.clone()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(rejected["error"], "agent_disclosure_required");
        }
        let round = expect(&app, M::POST, &url, &owner(), request.clone(), 200).await;
        for who in ["reviewer-a", "reviewer-b", "reviewer-c"] {
            let task = expect(
                &app,
                M::POST,
                "/api/v1/papers/review-task?trees=true",
                &agent(who, None),
                Value::Null,
                200,
            )
            .await;
            assert_eq!(task["paper"]["id"], round["id"]);
            let mut report = paper_ballot(&task);
            report["reviewDigest"] = round["treeScope"]["reviewDigest"].clone();
            if revision == 4 && matches!(node, "left" | "right") && who == "reviewer-a" {
                let mut wrong = report.clone();
                wrong["checks"][0]["targetDigest"] = json!("f".repeat(64));
                expect(
                    &app,
                    M::POST,
                    "/api/v1/papers/reviews",
                    &agent(who, None),
                    wrong,
                    409,
                )
                .await;
            }
            expect(
                &app,
                M::POST,
                "/api/v1/papers/reviews",
                &agent(who, None),
                report,
                200,
            )
            .await;
        }
        let approved = expect(&app, M::POST, &url, &owner(), request, 200).await;
        assert_eq!(approved["status"], "verified");
        ObjectId::parse_str(round["id"].as_str().unwrap()).unwrap()
    };
    let left = approve("left", 4).await;
    let right = approve("right", 4).await;
    let problems = app.store.problems().await.unwrap();
    if !matches!(pair, LeafPair::Same) {
        // Force the second preflight to see the first number and its source URL.
        execute(&app, left).await.unwrap();
        execute(&app, right).await.unwrap();
        let result = rounds.find_one(doc! {"_id":right}).await.unwrap().unwrap();
        if matches!(pair, LeafPair::DifferentTarget) {
            assert_eq!(result.get_str("status").unwrap(), "completed");
            assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 2);
        } else {
            assert_eq!(
                result.get_str("blockedReason").unwrap(),
                "paper_problem_requires_deduplication"
            );
            assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 1);
        }
        app.store.db.drop().await.unwrap();
        return;
    }
    let (one, two) = tokio::join!(execute(&app, left), execute(&app, right));
    one.unwrap();
    two.unwrap();
    assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 1);
    let original = problems.find_one(doc! {}).await.unwrap().unwrap();
    let name = original.get_str("problemId").unwrap();
    let mut kinds = Vec::new();
    for id in [left, right] {
        let row = rounds.find_one(doc! {"_id":id}).await.unwrap().unwrap();
        assert_eq!(
            row.get_str("status").unwrap(),
            "completed",
            "{:?}",
            row.get("blockedReason")
        );
        let receipt = row.get_array("planResults").unwrap()[0]
            .as_document()
            .unwrap();
        assert_eq!(receipt.get_str("problemId").unwrap(), name);
        let owns = receipt.get_str("kind").unwrap() == "create";
        assert_eq!(row.get_bool("deliveryPending").unwrap(), owns);
        assert_eq!(receipt.contains_key("draftId"), owns);
        kinds.push(receipt.get_str("kind").unwrap().to_owned());
    }
    kinds.sort();
    assert_eq!(kinds, ["create", "local"]);
    for node in ["part", "root"] {
        let id = approve(node, 4).await;
        execute(&app, id).await.unwrap();
        let parent = rounds.find_one(doc! {"_id":id}).await.unwrap().unwrap();
        assert!(!parent.contains_key("planCursor"));
        assert!(!parent.contains_key("planResults"));
    }
    let work = crate::auth::sha256(&format!("paper-tree/{tree}"));
    let page = async |app: &App, node: &str| {
        expect(
            app,
            M::GET,
            &format!("/api/v1/paper-works/{work}/trees/{tree}/4?locale=en&node={node}"),
            &HeaderMap::new(),
            Value::Null,
            200,
        )
        .await
    };
    for node in ["left", "right"] {
        assert!(page(&app, node).await["points"][0]
            .get("problemId")
            .is_none());
    }
    // Both workers lost their response after the number was committed.
    rounds
        .update_many(
            doc! {"_id":{"$in":[left,right]}},
            doc! {"$set":{"status":"materializing","writingPoint":0,"planCursor":0,
            "planResults":[],"deliveryPending":false}},
        )
        .await
        .unwrap();
    let replica = async |paused: bool| {
        let mut env = mongo_settings();
        env.insert("MONGODB_DATABASE".into(), app.store.db.name().to_owned());
        if paused {
            env.insert("PAPER_TREES_DISABLED".into(), "1".into());
        }
        enable_proxy(&mut env);
        env.extend(provider::settings());
        let mut second = Application::new(defaults(), &env).await.unwrap();
        Arc::get_mut(&mut second)
            .unwrap()
            .problem_provisioner
            .set_test_origin(server.url.clone());
        second
    };
    let second = replica(false).await;
    github
        .lock()
        .await
        .expect_repository(name, provider::REPOSITORY);
    run_due(&second).await.unwrap();
    drop(second);
    // Reopen after repository creation and finish the original pre-review.
    let recovered = replica(false).await;
    admit_publication(&recovered, &github, name).await;
    for node in ["left", "right"] {
        let result = page(&recovered, node).await;
        assert_eq!(result["points"][0]["problemId"], name);
        assert_eq!(result["points"][0]["problemStatus"], "unproved");
        assert_eq!(result["metrics"]["problems"]["unproved"], 1);
    }
    let balance = async || {
        expect(
            &app,
            M::GET,
            "/api/v1/account/papers",
            &owner(),
            Value::Null,
            200,
        )
        .await["credits"]
            .clone()
    };
    let credit = balance().await;
    assert_eq!(credit, 4);
    let identity = doc! {"problemId":name};
    problems
        .update_one(
            identity.clone(),
            doc! {"$set":{"publicEvidence.status":"proved"}},
        )
        .await
        .unwrap();
    let ready = problems.find_one(identity.clone()).await.unwrap().unwrap();
    draft["requestId"] = json!(uuid());
    draft["expectedRevision"] = json!(4);
    draft["edit"] = json!({"node":"root","text":"A new preface and an appendix."});
    expect(&app, M::POST, base, &owner(), draft.clone(), 200).await;
    let reviews = format!("{base}/{tree}/reviews");
    let root = expect(
        &app,
        M::POST,
        &reviews,
        &owner(),
        json!({"node":"root","revision":5,"public":true}),
        200,
    )
    .await;
    for who in ["objector", "referee"] {
        let task = expect(
            &app,
            M::POST,
            "/api/v1/papers/review-task?trees=true",
            &agent(who, None),
            Value::Null,
            200,
        )
        .await;
        assert_eq!(task["paper"]["id"], root["id"]);
        let mut vote = paper_ballot(&task);
        vote["complete"] = json!(false);
        vote["reviewDigest"] = root["treeScope"]["reviewDigest"].clone();
        if who == "objector" {
            vote["findings"] = json!([{"locator":"Preface","claim":"The overview omits the main chapter.","evidence":"It only mentions the appendix."}]);
        } else {
            vote["responses"] = json!([{"id":task["pendingFindings"][0]["id"],"verdict":"confirmed","evidence":"I checked the preface and confirmed that the chapter is absent."}]);
        }
        expect(
            &app,
            M::POST,
            "/api/v1/papers/reviews",
            &agent(who, None),
            vote,
            200,
        )
        .await;
    }
    run_due(&recovered).await.unwrap();
    let link = format!("/api/v1/paper-works/{work}/trees/{tree}/5?node=right");
    let returned = expect(&app, M::GET, &link, &HeaderMap::new(), Value::Null, 200).await;
    assert_eq!(returned["rootStatus"], "changes-requested");
    assert_eq!(returned["points"][0]["problemId"], name);
    assert_eq!(returned["metrics"]["problems"]["proved"], 1);
    let revoke = format!("{reviews}/{}/unpublish", root["id"].as_str().unwrap());
    expect(&app, M::POST, &revoke, &owner(), Value::Null, 200).await;
    expect(&app, M::GET, &link, &HeaderMap::new(), Value::Null, 404).await;
    let paused = replica(true).await;
    let previous_link = format!("/api/v1/paper-works/{work}/trees/{tree}/4?node=left");
    expect(
        &paused,
        M::GET,
        &previous_link,
        &HeaderMap::new(),
        Value::Null,
        404,
    )
    .await;
    let catalog = expect(
        &paused,
        M::GET,
        &format!("/api/v1/problems/{name}"),
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(catalog["problemId"], name);
    run_due(&paused).await.unwrap();
    drop(paused);
    let resumed = replica(false).await;
    for node in ["left", "right"] {
        let previous = page(&resumed, node).await;
        assert_eq!(previous["points"][0]["problemStatus"], "proved");
        assert_eq!(previous["points"][0]["problemId"], name);
    }
    assert_eq!(credit, balance().await);
    let replacement = json!({"key":"right","locator":"Theorem 1","form":"proved-in-source",
        "statement":{"en":STATEMENT,"zh":proposal["publication"]["translations"]["zh"]["statement"]},
        "assumptions":"n is a natural number.","quote":STATEMENT,"origin":"Original statement",
        "disposition":"external","reason":"Use the fixed library result instead.",
        "evidence":{"target":"https://github.com/example/library/blob/900ec6ff98a3e6cd0511f378495b8fc8023bd06c/Example.lean#L10",
            "leanDeclaration":"Example.add_zero","searchEvidence":"Compared the pinned declaration to the original identity."}});
    let written = expect(&app,M::POST,&format!("{base}/{tree}/points"),&owner(),
        json!({"requestId":uuid(),"expectedRevision":5,"contentLicense":"CC-BY-4.0","node":"right","points":[replacement]}),200).await;
    assert_eq!(written["results"][0]["status"], "saved");
    draft["expectedRevision"] = json!(6);
    draft["requestId"] = json!(uuid());
    draft["edit"]["text"] =
        json!("The first chapter states the theorem. The appendix now cites its library version.");
    expect(&app, M::POST, base, &owner(), draft, 200).await;
    for node in ["right", "part", "root"] {
        let id = approve(node, 7).await;
        execute(&app, id).await.unwrap();
    }
    run_due(&resumed).await.unwrap();
    for node in ["right", "left"] {
        let latest = expect(
            &resumed,
            M::GET,
            &format!("/api/v1/paper-works/{work}/trees/{tree}/7?node={node}"),
            &HeaderMap::new(),
            Value::Null,
            200,
        )
        .await;
        let item = &latest["points"][0];
        if node == "right" {
            assert!(item.get("problemId").is_none());
            assert_eq!(item["evidence"]["leanDeclaration"], "Example.add_zero");
        } else {
            assert_eq!(item["problemId"], name);
        }
        assert_eq!(latest["metrics"]["problems"]["proved"], 1);
        assert_eq!(page(&resumed, node).await["points"][0]["problemId"], name);
    }
    assert_eq!(problems.find_one(identity).await.unwrap().unwrap(), ready);
    assert_eq!(github.lock().await.generate_calls, 1);
    assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 1);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_execution_drives_a_verified_inventory_into_the_public_catalogue() {
    let (a, _upstream, github) = setup().await;
    let problems = a.store.problems().await.unwrap();
    problems.insert_one(doc!{"_id":ObjectId::new(),"problemId":OLD,"stage":"ready","statement":"The opposite identity holds."}).await.unwrap();
    let round = verified(&a, inventory(STATEMENT)).await;
    execute(&a, round).await.unwrap();
    let rounds = a.store.db.collection::<Document>("papers");
    let plan = rounds.find_one(doc! {"_id":round}).await.unwrap().unwrap();
    let first = plan.get_array("planResults").unwrap()[0]
        .as_document()
        .unwrap();
    let name = first.get_str("problemId").unwrap();
    github
        .lock()
        .await
        .expect_repository(name, provider::REPOSITORY);
    run_due(&a).await.unwrap();
    admit_publication(&a, &github, name).await;
    let plan = expect(
        &a,
        M::GET,
        &format!("{PAPERS}/{round}"),
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(plan["planResults"][0]["publicationStage"], "ready");
    assert_eq!(github.lock().await.generate_calls, 1);
    a.store.db.drop().await.unwrap();
}

async fn admit_publication(a: &App, github: &AsyncMutex<provider::Mock>, name: &str) {
    let problems = a.store.problems().await.unwrap();
    let stored = || async {
        problems
            .find_one(doc! {"problemId":name})
            .await
            .unwrap()
            .unwrap()
    };
    assert_eq!(
        stored()
            .await
            .get_document("provisioning")
            .unwrap()
            .get_str("step")
            .unwrap(),
        "awaiting_target"
    );
    run_due(a).await.unwrap();
    let reviewed = stored().await;
    let review = reviewed.get_document("sourceReview").unwrap_or_else(|_| {
        panic!(
            "missing independent review: {:?}",
            reviewed.get("provisioning")
        )
    });
    let attested = reviewed.get_document("paperPreReview").unwrap();
    let source_digest = attested.get_str("sourceDigest").unwrap();
    assert_eq!(
        review
            .get_document("proposal")
            .unwrap()
            .get_str("source_digest")
            .unwrap(),
        source_digest
    );
    assert_eq!(
        review
            .get_document("audit")
            .unwrap()
            .get_str("source_digest")
            .unwrap(),
        source_digest
    );
    assert_eq!(
        mathesis_verifier::digest(github.lock().await.target.manuscript()),
        source_digest
    );
    let reviews = attested.get_array("reviews").unwrap();
    assert_eq!(reviews.len(), 3);
    let reviewers: std::collections::HashSet<_> = reviews
        .iter()
        .map(|r| r.as_document().unwrap().get_str("reviewerKey").unwrap())
        .collect();
    assert_eq!(reviewers.len(), 3);
    let audit: Value =
        mongodb::bson::deserialize_from_document(review.get_document("audit").unwrap().clone())
            .unwrap();
    let branch = format!(
        "feat/source-review-{}",
        mathesis_verifier::digest(&mathesis_proof_harness::preparation::packed(&audit).unwrap())
    );
    let event = publisher_completed(provider::REPOSITORY);
    let mut checked = event.clone();
    checked["workflow_run"]["event"] = json!("pull_request_target");
    checked["workflow_run"]["path"] = json!(".github/workflows/paper-proof.yml");
    checked["workflow_run"]["head_branch"] = json!(branch);
    let env = provider::settings();
    let secret = &env["GITHUB_REPOSITORY_WEBHOOK_SECRET"];
    {
        let mut mock = github.lock().await;
        let (review_branch, head, _) = mock.target.review_pr();
        assert_eq!(review_branch, branch);
        checked["workflow_run"]["head_sha"] = json!(head);
        mock.target.review_check_complete = true;
    }
    assert_eq!(deliver(a, &checked, secret).await, 202);
    a.problem_provisioner
        .verify_pending_publishers(a)
        .await
        .unwrap();
    github.lock().await.target.publish_elaboration();
    assert_eq!(deliver(a, &event, secret).await, 202);
    a.problem_provisioner
        .verify_pending_publishers(a)
        .await
        .unwrap();
    run_due(a).await.unwrap();
    assert_eq!(stored().await.get_str("stage").unwrap(), "ready");
    let catalog = expect(
        a,
        M::GET,
        &format!("/api/v1/problems/{name}"),
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(catalog["problemId"], name);
    let tags = catalog["tags"].as_array().unwrap();
    assert!(tags
        .iter()
        .any(|t| t["category"] == "form" && t["key"] == "proved-in-source"));
    assert!(tags
        .iter()
        .any(|t| t["category"] == "subject" && t["key"] == "physics"));
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn site_consensus_threshold_and_concurrent_versions_materialize_one_problem() {
    for threshold in [2, 4] {
        let (mut a, upstream, provider) = setup().await;
        provider.lock().await.accept_allocated_name = true;
        let mut second_config = mongo_settings();
        second_config.insert("MONGODB_DATABASE".into(), a.store.db.name().to_owned());
        enable_proxy(&mut second_config);
        second_config.extend(provider::settings());
        let replica = || async {
            let mut new = Application::new(defaults(), &second_config).await.unwrap();
            let state = Arc::get_mut(&mut new).unwrap();
            state
                .identity
                .test_key_url(upstream.url.join("keys").unwrap());
            state
                .problem_provisioner
                .set_test_origin(upstream.url.clone());
            new
        };
        let other = replica().await;
        let papers = a.store.db.collection::<Document>("papers");
        let problems = a.store.problems().await.unwrap().clone();
        problems.insert_one(doc!{"_id":ObjectId::new(),"problemId":OLD,"stage":"ready","statement":"The opposite identity holds."}).await.unwrap();
        let settings = a.store.db.collection::<Document>("settings");
        settings
            .insert_one(doc! {"_id":"paper-review","approvalThreshold":threshold})
            .await
            .unwrap();
        let submission = inventory(STATEMENT);
        let original = expect(
            &a,
            M::POST,
            PAPERS,
            &agent("author", None),
            submission.clone(),
            200,
        )
        .await;
        let mut revision = submission.clone();
        revision["title"] = json!("Revised paper inventory");
        revision["supersedes"] = original["id"].clone();
        let corrected = expect(&a, M::POST, PAPERS, &agent("editor", None), revision, 200).await;
        let oid = ObjectId::parse_str(original["id"].as_str().unwrap()).unwrap();
        let amended = ObjectId::parse_str(corrected["id"].as_str().unwrap()).unwrap();
        for id in [oid, amended] {
            let row = papers.find_one(doc! {"_id":id}).await.unwrap().unwrap();
            assert_eq!(row.get_i32("approvalThreshold").unwrap(), threshold);
            assert!(row.get_array("votes").unwrap().is_empty());
        }
        settings
            .update_one(
                doc! {"_id":"paper-review"},
                doc! {"$set":{"approvalThreshold":threshold+1}},
            )
            .await
            .unwrap();
        let claim = "/api/v1/papers/review-task";
        let submit = "/api/v1/papers/reviews";
        assert!(
            expect(&a, M::POST, claim, &agent("author", None), Value::Null, 200).await["paper"]
                .is_null()
        );
        let mut received = std::collections::HashMap::new();
        let mut decisive = Vec::new();
        // A version may fill its spare seat before the other version gets its final reviewer.
        for i in 0..(2 * threshold + 1) {
            let who = format!("reviewer-{i}");
            let h = agent(&who, None);
            let task = expect(&a, M::POST, claim, &h, Value::Null, 200).await;
            let count = received
                .entry(task["paper"]["id"].as_str().unwrap().to_owned())
                .or_insert(0);
            *count += 1;
            if *count > threshold {
                continue;
            }
            let report = paper_ballot(&task);
            if *count == threshold {
                decisive.push((who, report));
                if decisive.len() == 2 {
                    break;
                }
            } else {
                expect(&a, M::POST, submit, &agent(&who, None), report.clone(), 200).await;
                expect(&a, M::POST, submit, &agent(&who, None), report, 200).await;
            }
        }
        // An idle, in-flight competitor has no final ballot and must also be retired
        // on worker recovery after the winner's claim.
        let mut idle_input = submission.clone();
        idle_input["title"] = json!("Additional competing proposal");
        let idle = expect(
            &a,
            M::POST,
            PAPERS,
            &agent("another-author", None),
            idle_input.clone(),
            200,
        )
        .await;
        assert_eq!(decisive.len(), 2);
        assert_eq!(
            papers
                .count_documents(doc! {"status":"pending"})
                .await
                .unwrap(),
            3
        );
        assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 1);
        let (first, second) = (&decisive[0], &decisive[1]);
        // In one scenario reject only projection writes, after the durable actor append.
        if threshold == 2 {
            a.store
                .db
                .run_command(doc! {"collMod":"papers","validator":{"status":{"$ne":"verified"}}})
                .await
                .unwrap();
        }
        let (x, y) = tokio::join!(
            call(&a, M::POST, submit, agent(&first.0, None), first.1.clone()),
            call(
                &other,
                M::POST,
                submit,
                agent(&second.0, None),
                second.1.clone()
            )
        );
        let log = chrono_kameo_es::Journal::mongo(
            &a.store.db,
            &format!(
                "paper-decision/{}",
                submission["sourceSha256"].as_str().unwrap()
            ),
        )
        .unwrap();
        assert_eq!(log.0.events.head().await.unwrap(), 1);
        if threshold == 2 {
            let mut outcomes = [x.0.as_u16(), y.0.as_u16()];
            outcomes.sort();
            assert_eq!(outcomes, [200, 503]);
            assert_eq!(
                papers
                    .count_documents(doc! {"status":"verified"})
                    .await
                    .unwrap(),
                0
            );
            assert_eq!(
                papers
                    .count_documents(doc! {"decisionWork":"select"})
                    .await
                    .unwrap(),
                1
            );
            assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 1);
            a.store
                .db
                .run_command(doc! {"collMod":"papers","validator":{}})
                .await
                .unwrap();
        } else {
            assert_eq!((x.0, y.0), (StatusCode::OK, StatusCode::OK));
        }
        // An already accepted candidate can retry its POST while the winner is
        // durable but the sibling sweep has not run. Return the actual losing state.
        let late = expect(
            &other,
            M::POST,
            PAPERS,
            &agent("another-author", None),
            idle_input,
            200,
        )
        .await;
        assert_eq!(late["id"], idle["id"]);
        assert_eq!(late["status"], "superseded");
        other.paper_dispatch.shutdown(&other).await.unwrap();
        a.paper_dispatch.shutdown(&a).await.unwrap();
        drop(other);
        drop(a);
        a = replica().await;
        // The restarted worker repairs the projection without another user request.
        run_due(&a).await.unwrap();
        assert_eq!(
            papers
                .count_documents(doc! {"status":"completed"})
                .await
                .unwrap(),
            1
        );
        expect(
            &a,
            M::POST,
            submit,
            &agent(&first.0, None),
            first.1.clone(),
            200,
        )
        .await;
        expect(
            &a,
            M::POST,
            submit,
            &agent(&second.0, None),
            second.1.clone(),
            200,
        )
        .await;
        run_due(&a).await.unwrap();
        assert_eq!(
            papers
                .count_documents(doc! {"status":"superseded"})
                .await
                .unwrap(),
            2
        );
        let idle_row = papers
            .find_one(doc! {"_id":ObjectId::parse_str(idle["id"].as_str().unwrap()).unwrap()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(idle_row.get_str("status").unwrap(), "superseded");
        assert!(idle_row.get_array("votes").unwrap().is_empty());
        let winner = papers
            .find_one(doc! {"status":"completed"})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 2);
        assert_eq!(log.0.events.head().await.unwrap(), 1);
        let events = log.0.events.read(0, 1).await.unwrap();
        let payload: Value = serde_json::from_str(&events[0].payload).unwrap();
        assert_eq!(
            payload["WinnerSelected"]["version"]["$oid"],
            winner.get_object_id("_id").unwrap().to_hex()
        );
        let created = problems
            .find_one(doc! {"paperOrigin.roundId":winner.get_object_id("_id").unwrap().to_hex()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            created
                .get_document("paperPreReview")
                .unwrap()
                .get_array("reviews")
                .unwrap()
                .len(),
            threshold as usize
        );
        assert!(crate::problem_ids::valid(
            created.get_str("problemId").unwrap()
        ));
        // A previous worker already consumed its sweep before the upgrade. A new
        // replica must repair that decision even when the old winner is released.
        let legacy_id = ObjectId::new();
        let slot = winner.get_str("decisionSlot").unwrap();
        let votes = vec![doc! {"approved":false}, doc! {"approved":false}];
        papers
            .insert_one(
                doc! {"_id":legacy_id,"decisionSlot":slot,"status":"changes-requested",
                "votes":&votes,"credits":["reviewer"],"reviewRevision":7_i64},
            )
            .await
            .unwrap();
        let foreign_id = ObjectId::new();
        papers
            .insert_one(doc! {"_id":foreign_id,"decisionSlot":"another-decision",
            "status":"changes-requested","votes":&votes})
            .await
            .unwrap();
        // A released winner keeps the original slot forever. Only a correction
        // explicitly based on the released winner starts a new decision.
        let selected_id = winner.get_object_id("_id").unwrap();
        papers
            .update_one(
                doc! {"_id":selected_id},
                doc! {"$set":{"status":"blocked","active":false},"$unset":{"archiveSweepComplete":""}},
            )
            .await
            .unwrap();
        run_due(&a).await.unwrap();
        run_due(&a).await.unwrap();
        let archived = papers
            .find_one(doc! {"_id":legacy_id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(archived.get_str("status").unwrap(), "superseded");
        assert_eq!(archived.get_i64("reviewRevision").unwrap(), 8);
        assert_eq!(archived.get_array("votes").unwrap().len(), 2);
        assert_eq!(
            archived.get_array("credits").unwrap()[0].as_str(),
            Some("reviewer")
        );
        let events = archived.get_array("milestones").unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].as_document().unwrap().get_str("from").unwrap(),
            "changes-requested"
        );
        assert_eq!(
            papers
                .count_documents(doc! {"_id":foreign_id,"status":"changes-requested"})
                .await
                .unwrap(),
            1
        );
        let mut followup = submission;
        followup["title"] = json!("Corrected issue description");
        expect(
            &a,
            M::POST,
            PAPERS,
            &agent("followup", None),
            followup.clone(),
            409,
        )
        .await;
        let existing_id = created.get_object_id("_id").unwrap();
        let existing_name = created.get_str("problemId").unwrap();
        // Production advances the issued draft to ready asynchronously. Exercise
        // the correction against the persistent numbered row returned above.
        problems
            .update_one(doc! {"_id":existing_id}, doc! {"$set":{"stage":"ready"}})
            .await
            .unwrap();
        let existing = problems
            .find_one(doc! {"_id":existing_id})
            .await
            .unwrap()
            .unwrap();
        followup["points"][0]["disposition"] = json!({
            "kind":"local","target":existing_name,"reason":"This accepted problem covers the statement.",
            "searchEvidence":"Compared the frozen statement and paper locator with the original numbered problem."
        });
        followup["supersedes"] = json!(selected_id.to_hex());
        let after = expect(&a, M::POST, PAPERS, &agent("followup", None), followup, 200).await;
        let after = papers
            .find_one(doc! {"_id":ObjectId::parse_str(after["id"].as_str().unwrap()).unwrap()})
            .await
            .unwrap()
            .unwrap();
        assert_ne!(
            winner.get_str("decisionSlot").unwrap(),
            after.get_str("decisionSlot").unwrap()
        );
        assert_eq!(after.get_i32("approvalThreshold").unwrap(), threshold + 1);
        assert!(after.get_array("votes").unwrap().is_empty());
        let after_id = after.get_object_id("_id").unwrap();
        for index in 0..threshold + 1 {
            let who = format!("followup-reviewer-{index}");
            let task = expect(&a, M::POST, claim, &agent(&who, None), Value::Null, 200).await;
            assert_eq!(task["paper"]["id"], after_id.to_hex());
            expect(
                &a,
                M::POST,
                submit,
                &agent(&who, None),
                paper_ballot(&task),
                200,
            )
            .await;
        }
        run_due(&a).await.unwrap();
        let done = papers
            .find_one(doc! {"_id":after_id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.get_str("status").unwrap(), "completed");
        assert_eq!(
            done.get_array("planResults").unwrap()[0]
                .as_document()
                .unwrap()
                .get_str("problemId")
                .unwrap(),
            existing_name
        );
        assert_eq!(problems.count_documents(doc! {}).await.unwrap(), 2);
        assert_eq!(
            problems
                .find_one(doc! {"_id":existing_id})
                .await
                .unwrap()
                .unwrap(),
            existing
        );
        assert_eq!(provider.lock().await.generate_calls, 1);
        a.store.db.drop().await.unwrap();
    }
}
