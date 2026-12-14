use super::*;
use mongodb::bson::{self, oid::ObjectId, DateTime};

#[test]
fn receipt_second_needs_one_unambiguous_confirmed_term() {
    let mut first = Term {
        id: "one".into(),
        public_id: "a".into(),
        github_id: Some("42".into()),
        binding_id: Some(ObjectId::new()),
        shared: true,
        start: DateTime::from_millis(1000),
        end: Some(DateTime::from_millis(3500)),
        confirmed_through: DateTime::from_millis(9000),
    };
    let second = Term {
        id: "two".into(),
        public_id: "b".into(),
        start: DateTime::from_millis(3500),
        end: None,
        ..first.clone()
    };
    let pick = |terms: &[Term], at| selected(terms, at).map(|term| term.public_id.clone());
    let terms = [first.clone(), second.clone()];
    assert_eq!(pick(&terms, 0), None);
    assert_eq!(pick(&terms, 1000).as_deref(), Some("a"));
    assert_eq!(pick(&terms, 3000), None);
    assert_eq!(pick(&terms, 4000).as_deref(), Some("b"));
    assert_eq!(pick(&terms, 8000).as_deref(), Some("b"));
    assert_eq!(pick(&terms, 9000), None);
    first.end = None;
    assert_eq!(pick(&[first.clone(), second], 4000), None);
    first.shared = false;
    assert_eq!(pick(&[first.clone()], 2000), None);
    first.shared = true;
    first.binding_id = None;
    assert_eq!(pick(&[first], 2000), None);
}

#[test]
fn unseen_suffix_skips_duplicates_and_repairs_gaps_or_new_epochs() {
    assert_eq!(policy::suffix(true, 10, 10, 10), Some(0));
    assert_eq!(policy::suffix(true, 10, 15, 15), Some(5));
    assert_eq!(policy::suffix(true, 10, 138, 128), Some(128));
    assert_eq!(policy::suffix(true, 10, 139, 128), None);
    assert_eq!(policy::suffix(true, 10, 9, 9), None);
    assert_eq!(policy::suffix(false, 10, 10, 10), None);
}

#[test]
fn contribution_storage_preserves_typed_receipts_and_times() {
    let id = ObjectId::new();
    let fields = receipt_fields(id);
    let saved = bson::serialize_to_document(&fields).unwrap();
    assert_eq!(saved.get_object_id("receiptId").unwrap(), id);
    assert_eq!(*saved.get_datetime("verifiedAt").unwrap(), id.timestamp());
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn receipt_delivery_recovery_correction_and_withdrawal_use_the_same_source() {
    use crate::auth::tests::{defaults, github_tests, mongo_fixture};
    use mongodb::bson::Document;
    let (env, db) = mongo_fixture().await;
    let app = crate::Application::new(defaults(), &env).await.unwrap();
    let problem_id = "L4H-20261202-120102-ABCD-ProvesItsStatement";
    let problems = db.collection::<Document>("proofProblems");
    let records = db.collection::<Document>("proofRecords");
    let affiliations = db.collection::<Document>(AFFILIATIONS);
    let projected = db.collection::<Document>(CONTRIBUTIONS);
    let receipt = ObjectId::parse_str("000000070000000000000001").unwrap();
    let mut problem = github_tests::problem(problem_id, "ready", "100", "first");
    problem.extend(doc! {
        "proofDecision":receipt, "acceptedSolution":{"proofId":receipt,"mergeSha":"c".repeat(40)},
        "tags":[{"category":"form","key":"conjecture"}],
        "publicEvidence":{"version":1_i64,"status":"proved"},
    });
    problems.insert_one(problem).await.unwrap();
    let mut proof = github_tests::proof("100", "1", "42", "1", 1, &"b".repeat(40));
    proof.extend(doc! {"_id":receipt,"problemId":problem_id});
    records.insert_one(proof).await.unwrap();
    let mut term = doc! {"id":"a","publicId":"old","githubId":"42","bindingId":ObjectId::new(),
    "shared":true,"start":DateTime::from_millis(1000),"end":DateTime::from_millis(9000),
    "confirmedThrough":DateTime::from_millis(7000)};
    let mut later = term.clone();
    later.extend(
        doc! {"id":"b","publicId":"current","start":DateTime::from_millis(9000),
        "end":null,"confirmedThrough":DateTime::from_millis(15000)},
    );
    affiliations
        .insert_one(doc! {"subject":"one", "terms":[term.clone(),later]})
        .await
        .unwrap();
    term.extend(doc! {"id":"c","publicId":"corrected","githubId":"43","confirmedThrough":DateTime::from_millis(9000)});
    affiliations
        .insert_one(doc! {"subject":"two", "terms":[term]})
        .await
        .unwrap();
    let latest = async || {
        projected
            .find_one(doc! {"_id":problem_id})
            .await
            .unwrap()
            .unwrap()
    };
    let feed = &app.public_problems.receipts;
    let windows = feed.windows();
    tokio::pin!(windows);
    let delivery = async {
        let empty = windows.next().await.unwrap().unwrap();
        crate::live::receipts::changed(&app, problem_id).await;
        let event = windows.next().await.unwrap().unwrap();
        (empty, event)
    };
    let (empty, event) = tokio::select! {
        _ = feed.run(&app) => panic!("receipt publication stopped"),
        frames = tokio::time::timeout(Duration::from_secs(5), delivery) => frames.unwrap(),
    };
    assert_eq!(event.problem_ids, [problem_id]);
    advance(&app, Some(&empty), Some(&event)).await.unwrap();
    assert!(!latest().await.contains_key("termId"));
    affiliations
        .update_one(
            doc! {"subject":"one"},
            doc! {"$set":{"terms.0.confirmedThrough":DateTime::from_millis(9000)}},
        )
        .await
        .unwrap();
    update(&app, Scope::Author("42")).await.unwrap();
    let first = latest().await;
    assert_eq!(first.get_str("publicId").unwrap(), "old");
    assert_eq!(first.get_str("category").unwrap(), "openResolutions");
    assert_eq!(first.get_object_id("receiptId").unwrap(), receipt);
    assert_eq!(
        first.get_datetime("verifiedAt").unwrap(),
        &receipt.timestamp()
    );
    advance(&app, Some(&event), Some(&event)).await.unwrap();
    assert_eq!(latest().await, first);
    records
        .update_one(doc! {"_id":receipt}, doc! {"$set":{"author.githubId":"43"}})
        .await
        .unwrap();
    advance(&app, None, Some(&event)).await.unwrap();
    assert_eq!(latest().await.get_str("publicId").unwrap(), "corrected");
    problems
        .update_one(
            doc! {"problemId":problem_id},
            doc! {"$set":{"stage":"archived"}},
        )
        .await
        .unwrap();
    let gap = Window {
        epoch: event.epoch.clone(),
        sequence: 131,
        problem_ids: vec![problem_id.into(); 128],
    };
    advance(&app, Some(&event), Some(&gap)).await.unwrap();
    MongoProjection(projected.clone())
        .put(
            problem_id,
            first.get_i64("revision").unwrap(),
            json!({"termId":"a"}),
        )
        .await
        .unwrap();
    assert!(!latest().await.contains_key("termId"));
    db.drop().await.unwrap();
}
