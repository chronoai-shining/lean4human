use super::*;
use crate::catalog_policy::{honor_category, proof_honors_totals_consistent, HonorCategory};
use mongodb::bson::{doc, DateTime, Document};

#[path = "cache_burst.rs"]
mod cache_burst;

const HONORS: &str = "/api/v1/account/honors";
const PROFILE: &str = "/api/v1/contributors";
const ISSUER: &str = "https://issuer.test";
const FORMAL: &str = "L4H-20261209-120000-ABCD-Formal";
const OPEN: &str = "L4H-20261209-120000-ABCE-Open";
const CONFLICT: &str = "L4H-20261209-120000-ABCF-Conflict";
const OTHER_FORM: &str = "L4H-20261209-120000-ABDA-Other";

#[test]
fn verified_honor_policies_cover_conflicting_forms_and_conservation() {
    use crate::catalog_policy::portal::{SourceForm, SourceFormSelection};
    use HonorCategory::*;
    for (selection, expected, other) in [
        (
            SourceFormSelection::One(SourceForm::ProvedInSource),
            Formalization,
            false,
        ),
        (
            SourceFormSelection::One(SourceForm::OpenQuestion),
            OpenResolution,
            false,
        ),
        (
            SourceFormSelection::One(SourceForm::Conjecture),
            OpenResolution,
            false,
        ),
        (
            SourceFormSelection::One(SourceForm::Definition),
            Uncategorized,
            true,
        ),
        (
            SourceFormSelection::One(SourceForm::Other),
            Uncategorized,
            true,
        ),
        (SourceFormSelection::Conflict, Uncategorized, false),
        (SourceFormSelection::Missing, Uncategorized, false),
    ] {
        let classification = honor_category(selection);
        assert_eq!(
            (classification.category, classification.other_source_form),
            (expected, other)
        );
    }
    assert!(proof_honors_totals_consistent(3, 1, 1, 1, 1, 2, 1));
    assert!(!proof_honors_totals_consistent(3, 1, 1, 1, 2, 2, 1));
    assert!(!proof_honors_totals_consistent(3, 1, 1, 1, 0, 1, 1));
    assert!(!proof_honors_totals_consistent(3, 1, 1, 0, 0, 2, 1));
    assert!(!proof_honors_totals_consistent(0, u64::MAX, 1, 0, 0, 0, 0));
    for changed in [true, false] {
        for earned in [true, false] {
            for against in [true, false] {
                for finding in [None, Some(false), Some(true)] {
                    for material_only in [true, false] {
                        assert_eq!(
                            publication_policy::review_honors(
                                material_only,
                                changed,
                                earned,
                                against,
                                finding
                            ),
                            (
                                !material_only,
                                !material_only && changed && earned && finding.unwrap_or(against)
                            )
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn graph_policy_keeps_cartography_and_limits_honor_evidence() {
    use crate::catalog_policy::{
        milestone_evidence_policy, MilestoneKind::*, MilestoneTargetKind::*,
    };
    use crate::publication_policy::{
        edge_counts_summary, has_charted_knowledge_edges, round_pseudonym_visible,
    };
    assert_eq!(edge_counts_summary(0, 0, 10, 4), Some(14));
    assert_eq!(edge_counts_summary(u64::MAX, 0, 0, 1), None);
    assert!(has_charted_knowledge_edges(0, 0, 10, 4));
    assert!(!has_charted_knowledge_edges(0, 0, 0, 0));
    for context in [false, true] {
        assert_eq!(round_pseudonym_visible(context), context);
        for public in [false, true] {
            for kind in [FirstIndependentReview, FirstConfirmedObjection] {
                assert_eq!(
                    milestone_evidence_policy(kind, context, public),
                    (PaperActivity, context)
                );
            }
            for kind in [FirstAcceptedPaper, FirstCreditedCorrection] {
                let target = if context && public {
                    PaperRound
                } else {
                    PaperActivity
                };
                assert_eq!(
                    milestone_evidence_policy(kind, context, public),
                    (target, context)
                );
            }
            for kind in [
                FirstVerifiedProof,
                FirstAcceptedSolution,
                FirstOpenResolution,
                FirstFormalization,
            ] {
                assert_eq!(milestone_evidence_policy(kind, context, public).0, Problem);
            }
        }
    }
}

#[tokio::test]
async fn honors_http_boundaries_and_discovery() {
    let app = Application::new(defaults(), &settings()).await.unwrap();
    let guest = HeaderMap::new();
    for id in [
        "0",
        "01",
        "-1",
        "%2B1",
        "x",
        "18446744073709551616",
        "%20",
        "%FF",
    ] {
        let path = format!("{PROFILE}/{id}");
        assert_eq!(
            expect(&app, M::GET, &path, &guest, Value::Null, 400).await,
            json!({"error":"invalid_contributor_id"})
        );
    }
    for query in [
        "limit=0",
        "limit=51",
        "limit=01",
        "limit=1&limit=2",
        "limit=%2b1",
        "locale=xx",
        "before=garbage",
        "before=-1:L4H-20261209-120000-ABCD-Formal",
        "before=01:L4H-20261209-120000-ABCD-Formal",
        "before=1:not-a-problem",
    ] {
        let path = format!("{PROFILE}/1?{query}");
        assert_eq!(
            expect(&app, M::GET, &path, &guest, Value::Null, 400).await,
            json!({"error":"invalid_contributor_query"})
        );
    }
    let (status, headers, _) = call(&app, M::GET, HONORS, guest.clone(), Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(headers["cache-control"], "no-store");
    let full = expect(&app, M::GET, "/api/openapi.json", &guest, Value::Null, 200).await;
    let nyx = expect(
        &app,
        M::GET,
        "/api/nyxid/openapi.json",
        &guest,
        Value::Null,
        200,
    )
    .await;
    for document in [&full, &nyx] {
        assert_eq!(
            document["paths"]["/api/v1/contributors/{githubId}"]["get"]["operationId"],
            "getPublicContributorProfile"
        );
    }
    let operation = &full["paths"][HONORS]["get"];
    assert_eq!(operation["operationId"], "readMyAccountHonors");
    assert_eq!(operation["security"], json!([{"BrowserSession":[]}]));
    assert!(nyx["paths"].get(HONORS).is_none());
    let work_response = full["paths"]["/api/v1/paper-works/{id}"]["get"]["responses"]["200"]
        ["description"]
        .as_str()
        .unwrap();
    assert!(work_response.contains("topology"));
    assert!(work_response.contains("edgeCounts"));
    for schema in [
        "PublicContributorProfile",
        "ContributorWork",
        "AccountHonors",
        "ProofHonors",
        "PaperHonors",
        "PaperLatestEvidence",
        "PaperEdgeCounts",
        "HonorEvidenceRef",
        "MilestoneTargetKind",
        "ChartedWorkRef",
        "HonorRestriction",
        "HonorCategory",
        "MilestoneKind",
        "MilestoneVisibility",
        "RepresentativeSolution",
        "RecentHighlight",
        "LeaderboardTotals",
    ] {
        assert!(
            full["components"]["schemas"][schema].is_object(),
            "{schema}"
        );
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn honors_rejects_an_authenticated_nyxid_proxy() {
    let (mut env, db) = mongo_fixture().await;
    env.extend([
        ("NYXID_SERVICE_ID".into(), "service".into()),
        ("NYXID_JWT_ISSUER".into(), ISSUER.into()),
        ("NYXID_JWKS_URL".into(), format!("{ISSUER}/keys")),
        ("NYXID_JWT_AUDIENCE".into(), "portal".into()),
    ]);
    let mut keys = MockServer::start(Router::new().route("/keys", get(jwks))).await;
    let mut app = Application::new(defaults(), &env).await.unwrap();
    Arc::get_mut(&mut app)
        .unwrap()
        .identity
        .test_key_url(keys.url.join("keys").unwrap());

    let claims = json!({"iss":ISSUER, "aud":"portal", "sub":"ada", "nyx_service_id":"service",
        "iat":now(), "exp":now()+60, "jti":ObjectId::new().to_hex()});
    let token: axum::http::HeaderValue = signed(&claims).parse().unwrap();
    let mut proxy = HeaderMap::new();
    proxy.insert("x-nyxid-identity-token", token.clone());
    expect(&app, M::GET, HONORS, &proxy, Value::Null, 401).await;
    let mut mixed = browser(&app, "ada", None);
    mixed.insert("x-nyxid-identity-token", token);
    expect(&app, M::GET, HONORS, &mixed, Value::Null, 401).await;
    assert_eq!(
        expect(&app, M::GET, "/api/v1/me", &proxy, Value::Null, 200).await,
        json!({"subject":"ada", "serviceId":"service"})
    );
    keys.task.abort();
    assert!((&mut keys.task).await.unwrap_err().is_cancelled());
    db.drop().await.unwrap();
}

fn proof_pair(
    seq: u64,
    second: u32,
    problem_id: &str,
    author: &str,
    tags: &[&str],
    verdict: &str,
) -> (Document, Document) {
    let repository_id = seq.to_string();
    let mut problem =
        super::github_tests::problem(problem_id, "ready", &repository_id, &format!("proof-{seq}"));
    let id = ObjectId::parse_str(format!("{second:08x}{seq:016x}")).unwrap();
    let mut proof = super::github_tests::proof(
        &repository_id,
        "42",
        author,
        &repository_id,
        1,
        &"b".repeat(40),
    );
    proof.extend(doc! {"_id":id, "problemId":problem_id, "verdict":verdict,
        "author":{"githubId":author, "login":format!("user-{author}"), "subject":"private-proof-marker"}});
    problem.extend(doc! {
        "proofDecision":id, "acceptedSolution":{"proofId":id,"mergeSha":"c".repeat(40)},
        "tags":tags.iter().map(|key| doc! {"category":"form", "key":*key}).collect::<Vec<_>>(),
        "translations":{"en":{"title":"English title"},"zh":{"title":"中文题名"}},
        "publishedAt":DateTime::from_millis(1000),
    });
    (problem, proof)
}

async fn seed_proofs(db: &mongodb::Database) {
    let mut pairs = vec![
        proof_pair(1, 4, FORMAL, "42", &["proved-in-source"], "proved"),
        proof_pair(2, 4, OPEN, "42", &["conjecture", "extremal"], "disproved"),
        proof_pair(
            3,
            4,
            CONFLICT,
            "42",
            &["conjecture", "proved-in-source"],
            "proved",
        ),
        proof_pair(4, 3, OTHER_FORM, "43", &["definition"], "proved"),
    ];
    pairs[0].0.insert(
        "references",
        [doc! {
            "citation": "Source", "locator": "Theorem 1", "role": "written-proof",
            "contribution": {"kind": "formalized-proof", "proofSha": "b".repeat(40),
                "explanation": {"en": "Formalized the proof", "zh": "形式化了原证明"}},
        }],
    );
    pairs[0]
        .1
        .insert("pullRequestCreatedAt", "2026-12-09T04:00:00z");
    // These published titles predate validation of public display fields.
    pairs[1]
        .0
        .get_document_mut("translations")
        .unwrap()
        .get_document_mut("en")
        .unwrap()
        .insert("title", r"old $x^2$");
    pairs[2].0.insert(
        "translations",
        doc! {"en":{"title":""},"zh":{"title":" \t"}},
    );
    for (offset, bad_field) in [
        "url",
        "baseline",
        "merge",
        "pointer",
        "draft",
        "missing-decision",
        "invalid-decision",
    ]
    .into_iter()
    .enumerate()
    {
        let problem_id = format!("L4H-20261209-120000-{:04X}-Excluded", offset + 32);
        let (mut problem, mut proof) =
            proof_pair(10 + offset as u64, 10, &problem_id, "44", &[], "proved");
        match bad_field {
            "url" => problem
                .get_document_mut("repository")
                .unwrap()
                .insert("url", "https://github.com.attacker.invalid/lean4human/repo"),
            "baseline" => proof.insert("baselineSha", "d".repeat(40)),
            "merge" => problem
                .get_document_mut("acceptedSolution")
                .unwrap()
                .insert("mergeSha", "invalid"),
            "pointer" => problem.remove("acceptedSolution"),
            "draft" => problem.insert("stage", "draft"),
            "missing-decision" => problem.remove("proofDecision"),
            "invalid-decision" => problem.insert("proofDecision", ObjectId::new()),
            _ => unreachable!(),
        };
        pairs.push((problem, proof));
    }
    let (problems, mut proofs): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
    let mut duplicate = proofs[0].clone();
    duplicate.insert(
        "_id",
        ObjectId::parse_str("000000050000000000000001").unwrap(),
    );
    duplicate.insert("runId", "90");
    duplicate.insert("proofSha", "d".repeat(40));
    proofs.push(duplicate);
    db.collection::<Document>("proofProblems")
        .insert_many(problems)
        .await
        .unwrap();
    db.collection::<Document>("proofRecords")
        .insert_many(proofs)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_honors_share_the_verified_receipts_and_page_stably() {
    let (env, db) = mongo_fixture().await;
    seed_proofs(&db).await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.leaderboard.wait_for_startup().await;
    let guest = HeaderMap::new();
    let board = expect(
        &app,
        M::GET,
        "/api/v1/leaderboard",
        &guest,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(
        board["totals"],
        json!({"discoverers":2, "acceptedSolutions":4,
        "formalizations":1,"openResolutions":1,"uncategorized":2,"otherSourceForms":1})
    );
    assert_eq!(
        board["entries"][1]["representative"],
        json!({"problemId":OTHER_FORM,
        "titleEn":"English title","titleZh":"中文题名","verifiedAt":"1970-01-01T00:00:03Z","verdict":"proved"})
    );
    let highlights = board["recentHighlights"].as_array().unwrap();
    assert_eq!(
        highlights
            .iter()
            .map(|row| row["problemId"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [FORMAL, OPEN, CONFLICT]
    );
    assert_eq!(highlights[2]["category"], "uncategorized");
    assert_eq!(highlights[2]["otherSourceForm"], false);
    assert_eq!(board["entries"][1]["otherSourceForms"], 1);
    let third = expect(
        &app,
        M::GET,
        &format!("{PROFILE}/43"),
        &guest,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(third["works"][0]["category"], "uncategorized");
    assert_eq!(third["works"][0]["otherSourceForm"], true);
    assert_eq!(third["summary"]["otherSourceForms"], 1);
    assert_eq!(
        highlights[2]["author"],
        json!({"githubId":"42","login":"user-42"})
    );
    assert_eq!(highlights[0]["proofSha"], "b".repeat(40));
    assert_eq!(highlights[0]["pullRequestNumber"], "42");
    assert!(highlights[1].get("titleEn").is_none());
    assert_eq!(highlights[1]["titleZh"], "中文题名");
    assert!(highlights[2].get("titleEn").is_none());
    assert!(highlights[2].get("titleZh").is_none());

    let absent = format!("{PROFILE}/44");
    // Only the HTTP requests below should contribute commands to the profiler.
    app.catalog_taxonomy.stop_gracefully().await.unwrap();
    app.hot_problems.stop_gracefully().await.unwrap();
    tokio::join!(
        app.catalog_taxonomy.wait_for_shutdown(),
        app.hot_problems.wait_for_shutdown(),
    );
    db.run_command(doc! {"profile":2}).await.unwrap();
    assert_eq!(
        expect(&app, M::GET, &absent, &guest, Value::Null, 404).await,
        json!({"error":"contributor_not_found"})
    );
    let profile = format!("{PROFILE}/42");
    let first = expect(
        &app,
        M::GET,
        &format!("{profile}?limit=2"),
        &guest,
        Value::Null,
        200,
    )
    .await;
    db.run_command(doc! {"profile":0}).await.unwrap();
    let logged = db.collection::<Document>("system.profile");
    assert_eq!(
        logged
            .count_documents(
                doc! {"command.createIndexes":{"$in":["proofProblems", "proofRecords"]}}
            )
            .await
            .unwrap(),
        0
    );
    let command = logged
        .find_one(doc! {"command.find":"proofRecords"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        command
            .get_document("command")
            .unwrap()
            .get_document("readConcern")
            .unwrap()
            .get_str("level")
            .unwrap(),
        "majority"
    );
    assert_eq!(
        logged
            .count_documents(doc! {"command.aggregate":{"$in":["proofProblems","proofRecords"]}})
            .await
            .unwrap(),
        0
    );
    let private_namespaces = ["papers", "paperCases", "githubBindings", "githubIdentities"]
        .map(|name| format!("{}.{name}", db.name()));
    assert_eq!(
        logged
            .count_documents(doc! {"ns":{"$in":private_namespaces}})
            .await
            .unwrap(),
        0,
    );
    assert_eq!(first["githubId"], "42");
    assert_eq!(first["login"], "user-42");
    assert_eq!(
        first["summary"],
        json!({"acceptedSolutions":3,"formalizations":1,"openResolutions":1,
        "uncategorized":1,"otherSourceForms":0,"proved":2,"disproved":1})
    );
    assert_eq!(first["works"][0]["problemId"], FORMAL);
    assert_eq!(first["works"][0]["title"], "English title");
    assert_eq!(
        first["works"][0]["literature"]["contribution"]["explanation"],
        "Formalized the proof"
    );
    let localized = expect(
        &app,
        M::GET,
        &format!("{profile}?locale=zh&limit=1"),
        &guest,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(localized["works"][0]["problemId"], FORMAL);
    assert_eq!(localized["works"][0]["title"], "中文题名");
    assert_eq!(
        localized["works"][0]["literature"]["contribution"]["explanation"],
        "形式化了原证明"
    );
    assert_eq!(first["works"][0]["category"], "formalization");
    assert_eq!(first["works"][0]["inscription"]["proofSha"], "b".repeat(40));
    assert_eq!(
        first["works"][0]["inscription"]["pullRequestCreatedAt"],
        "2026-12-09T04:00:00Z"
    );
    assert_eq!(first["works"][1]["problemId"], OPEN);
    assert_eq!(first["works"][1]["title"], "Proof problem");
    assert_eq!(first["works"][1]["status"], "disproved");
    assert_eq!(first["works"][1]["category"], "open-resolution");
    assert!(!first.to_string().contains("private-proof-marker"));
    let next = format!(
        "{profile}?limit=2&before={}",
        first["nextBefore"].as_str().unwrap()
    );
    let tail = expect(&app, M::GET, &next, &guest, Value::Null, 200).await;
    assert_eq!(tail["summary"], first["summary"]);
    assert_eq!(tail["works"].as_array().unwrap().len(), 1);
    assert_eq!(tail["works"][0]["problemId"], CONFLICT);
    assert_eq!(tail["works"][0]["category"], "uncategorized");
    assert!(tail.get("nextBefore").is_none());
    app.store.initialize_catalog_indexes().await.unwrap();
    for (collection, index) in [
        ("proofProblems", "acceptedSolution.proofId_1"),
        (
            "proofRecords",
            "author.githubId_1_repositoryId_1_pullRequestNumber_1",
        ),
    ] {
        let indexes = db
            .collection::<Document>(collection)
            .list_index_names()
            .await
            .unwrap();
        assert!(indexes.iter().any(|name| name == index), "{indexes:?}");
    }
    app.catalog_overview.refresh(DateTime::now()).await.unwrap();
    let overview = expect(
        &app,
        M::GET,
        "/api/v1/problems/overview",
        &guest,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(overview["unprovedProblems"], 3);
    assert_eq!(overview["inscribedDiscoverers"], 2);
    db.drop().await.unwrap();
}

const PAPER_BOARD: &str = "/api/v1/paper-contributors";

fn paper_alias(account: &str) -> String {
    auth::sha256(&format!("paper-public-contributor/{account}"))
}

async fn paper_board(app: &App, suffix: &str) -> Value {
    let path = format!("{PAPER_BOARD}{suffix}");
    let (status, headers, data) = call(app, M::GET, &path, HeaderMap::new(), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{path} {data}");
    assert_eq!(headers["cache-control"], "no-store");
    data
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_contributor_attribution_requires_public_round_and_original_comment() {
    let (env, db) = mongo_fixture().await;
    let app = Application::new(defaults(), &env).await.unwrap();
    let rounds = papers::collection(&app).await.unwrap();
    let author = "private-organizer";
    let reviewer = "private-reviewer";
    let corrector = "private-corrector";
    let original = ObjectId::new();
    let revision = ObjectId::new();
    let other = ObjectId::new();
    let comment = auth::sha256("adopted comment");
    let wrong = auth::sha256("comment on unrelated round");
    db.collection::<Document>("paper_comments")
        .insert_many([
            doc! {"_id":&comment, "paperId":original, "author":corrector, "sequence":ObjectId::new()},
            doc! {"_id":&wrong, "paperId":other, "author":"unrelated", "sequence":ObjectId::new()},
        ])
        .await
        .unwrap();
    db.collection::<Document>("proofProblems")
        .insert_many([
            doc! {"problemId":FORMAL, "stage":"ready"},
            doc! {"problemId":OPEN, "stage":"draft"},
        ])
        .await
        .unwrap();
    // A competing version, a newer submission and raw private claims are not attributions.
    rounds.insert_many([
        doc! {"_id":original,"decisionSlot":"a","title":"Previous","status":"superseded","owner":"first"},
        doc! {"_id":revision,"decisionSlot":"a","title":"$x$","status":"completed","owner":author,
            "paperIdentity":"https://doi.org/10.2307/2323918","pointCount":2,
            "supersedes":original.to_hex(),"addressedComments":[&comment,&comment,&wrong],
            "credits":[author,corrector,reviewer],"commentAuthors":[corrector],
            "votes":[{"account":reviewer,"report":{"coverage":"restricted report"}}],
            "planResults":[{"kind":"external","locator":"source"},{"kind":"derived","locator":"lemma"}]},
        doc! {"_id":other,"decisionSlot":"b","title":"Mixed","status":"materializing","owner":"other",
            "planResults":[{"kind":"create","problemId":FORMAL,"locator":"ready"},
                {"kind":"local","problemId":OPEN,"locator":"draft"}]},
        doc! {"decisionSlot":"c","title":"Awaiting","status":"pending","owner":"pending-owner"},
        doc! {"decisionSlot":"d","title":"Removed","status":"returned","owner":author},
        doc! {"title":"Unattributed","status":"completed","owner":author},
        doc! {"decisionSlot":"e","title":"Chapter","status":"verified","owner":"chapter",
            "treeScope":{"public":false,"node":"root"}},
    ]).await.unwrap();

    let credited = paper_alias(author);
    let corrected = paper_alias(corrector);
    let list = paper_board(&app, "").await;
    assert_eq!(list["totalContributors"], 2);
    assert_eq!(list["sort"], "accepted");
    assert!(list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["rank"] == 1));
    let edges = paper_board(&app, "?sort=edges").await;
    let entries = edges["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["contributor"], credited);
    assert_eq!(entries[0]["acceptedRounds"], 1);
    assert_eq!(entries[0]["adoptedCorrections"], 0);
    assert_eq!(entries[0]["representative"]["roundId"], revision.to_hex());
    assert_eq!(
        entries[0]["representative"]["title"],
        "https://doi.org/10.2307/2323918"
    );
    assert_eq!(
        entries[0]["edgeCounts"],
        json!({"create":0,"local":0,"external":1,"derived":1})
    );
    assert_eq!(
        entries[1]["edgeCounts"],
        json!({"create":1,"local":0,"external":0,"derived":0})
    );
    let profile = paper_board(&app, &format!("/{credited}")).await;
    assert_eq!(profile["contributions"].as_array().unwrap().len(), 1);
    assert_eq!(
        profile["contributions"][0]["edgeCounts"],
        entries[0]["edgeCounts"]
    );
    let corrections = paper_board(&app, "?sort=corrections").await;
    assert_eq!(corrections["totalContributors"], 1);
    let entry = &corrections["entries"][0];
    assert_eq!(entry["contributor"], corrected);
    assert_eq!(entry["acceptedRounds"], 0);
    assert_eq!(entry["adoptedCorrections"], 1);
    let evidence = json!({"roundId":revision.to_hex(),"title":"https://doi.org/10.2307/2323918",
        "commentId":comment,"previousRoundId":original.to_hex()});
    assert_eq!(entry["representative"], evidence);
    let corrector_path = format!("/{corrected}");
    let details = paper_board(&app, &corrector_path).await;
    assert_eq!(details["contributions"], json!([evidence]));
    for page in [list, edges, corrections, profile, details] {
        let body = page.to_string();
        for private in [
            author,
            corrector,
            reviewer,
            "restricted report",
            "credits",
            "votes",
            "decisionSlot",
            "treeScope",
        ] {
            assert!(!body.contains(private), "{private} in {body}");
        }
        assert!(!body.contains(&paper_alias(reviewer)));
    }

    db.collection::<Document>("proofProblems")
        .update_one(doc! {"problemId":OPEN}, doc! {"$set":{"stage":"ready"}})
        .await
        .unwrap();
    let mixed = paper_board(&app, &format!("/{}", paper_alias("other"))).await;
    assert_eq!(
        mixed["edgeCounts"],
        json!({"create":1,"local":1,"external":0,"derived":0})
    );

    // Re-evaluate each source independently, including the comment's parent.
    rounds
        .update_one(doc! {"_id":original}, doc! {"$set":{"status":"withdrawn"}})
        .await
        .unwrap();
    assert_eq!(
        paper_board(&app, "?sort=corrections").await["entries"],
        json!([])
    );
    expect(
        &app,
        M::GET,
        &format!("{PAPER_BOARD}{corrector_path}"),
        &HeaderMap::new(),
        Value::Null,
        404,
    )
    .await;
    assert_eq!(paper_board(&app, "").await["totalContributors"], 2);
    rounds
        .update_one(doc! {"_id":revision}, doc! {"$set":{"status":"returned"}})
        .await
        .unwrap();
    assert_eq!(paper_board(&app, "").await["totalContributors"], 1);
    expect(
        &app,
        M::GET,
        &format!("{PAPER_BOARD}/{credited}"),
        &HeaderMap::new(),
        Value::Null,
        404,
    )
    .await;
    // A second winner has no safe attribution. Do not silently choose a newer result.
    rounds
        .insert_one(doc! {"decisionSlot":"b","owner":author,"title":"Conflict","status":"verified"})
        .await
        .unwrap();
    expect(
        &app,
        M::GET,
        PAPER_BOARD,
        &HeaderMap::new(),
        Value::Null,
        503,
    )
    .await;
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_contributor_ties_and_profile_cross_page_boundaries() {
    let (env, db) = mongo_fixture().await;
    let app = Application::new(defaults(), &env).await.unwrap();
    let mut rows = Vec::new();
    let mut expected = Vec::new();
    for i in 0..22 {
        let owner = format!("curator-{i}");
        let count = if i < 2 { 21 } else { 1 };
        expected.push((if i < 2 { 1 } else { 3 }, paper_alias(&owner)));
        for j in 0..count {
            rows.push(
                doc! {"decisionSlot":format!("decision-{i}-{j}"),"owner":&owner,
                "status":if j==0 {"blocked"} else {"verified"},"title":format!("Paper {i}-{j}")},
            );
        }
    }
    expected.sort();
    papers::collection(&app)
        .await
        .unwrap()
        .insert_many(rows)
        .await
        .unwrap();
    let first = paper_board(&app, "").await;
    assert_eq!(first["totalContributors"], 22);
    assert_eq!(first["entries"].as_array().unwrap().len(), 20);
    assert_eq!(first["nextOffset"], 20);
    let last = paper_board(&app, "?offset=20").await;
    assert_eq!(last["totalContributors"], 22);
    assert_eq!(last.get("nextOffset"), Some(&Value::Null));
    let actual = [&first, &last]
        .into_iter()
        .flat_map(|p| p["entries"].as_array().unwrap())
        .map(|e| {
            (
                e["rank"].as_i64().unwrap(),
                e["contributor"].as_str().unwrap().to_owned(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
    let path = format!("/{}", expected[0].1);
    let first = paper_board(&app, &path).await;
    let last = paper_board(&app, &format!("{path}?offset=20")).await;
    assert_eq!(first["nextOffset"], 20);
    assert_eq!(last.get("nextOffset"), Some(&Value::Null));
    assert_eq!(last["acceptedRounds"], 21);
    let ids = [&first, &last]
        .into_iter()
        .flat_map(|p| p["contributions"].as_array().unwrap())
        .map(|c| c["roundId"].as_str().unwrap())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), 21);
    db.drop().await.unwrap();
}

fn binding() -> Document {
    doc! {"issuer":ISSUER,"subject":"ada","githubId":"42","login":"bound-ada"}
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn private_honors_preserve_paper_balance_and_dated_receipt_privacy() {
    let (env, db) = mongo_fixture().await;
    seed_proofs(&db).await;
    let app = Application::new(defaults(), &env).await.unwrap();
    let browser = browser(&app, "ada", None);
    let key = auth::sha256(&json!([ISSUER, "ada"]).to_string());
    let other = auth::sha256(&json!([ISSUER, "someone-else"]).to_string());
    let base = |owner: &str, status: &str, title: &str| {
        doc! {
            "_id":ObjectId::new(), "title":title, "pointCount":0, "status":status, "owner":owner,
            "votes":[], "tickets":[], "credits":[],
        }
    };
    let merged = DateTime::from_millis(15_000);
    let mut accepted = base(&key, "completed", "My completed paper");
    accepted.extend(
        doc! {"credits":[&key], "milestones":[{"status":"verified","at":merged}],
        "planResults":[{"kind":"external"},{"kind":"external"},{"kind":"derived"}]},
    );
    let accepted_id = accepted.get_object_id("_id").unwrap().to_hex();
    let earlier_review_at = DateTime::from_millis(3000);
    let mut review_id = None;
    let mut correction = base(&other, "returned", "Restricted correction title");
    correction.extend(doc! {"credits":[&key], "commentAuthors":[&key],
    "milestones":[{"status":"verified","at":DateTime::from_millis(1000)}]});
    let correction_oid = correction.get_object_id("_id").unwrap().to_hex();
    let mut round_rows = vec![accepted, correction];
    for (status, credit, approved) in [
        ("changes-requested", true, Some(false)),
        ("changes-requested", false, Some(false)),
        ("changes-requested", true, Some(true)),
        ("completed", true, Some(false)),
        ("changes-requested", true, None),
    ] {
        let mut review = base(&other, status, "Confidential review title");
        let mut vote = doc! {"account": &key, "report":{"coverage":"Private review content"}};
        if let Some(value) = approved {
            vote.insert("approved", value);
        }
        if !credit {
            vote.insert("recordedAt", earlier_review_at);
            review_id = Some(review.get_object_id("_id").unwrap().to_hex());
        }
        review.insert("votes", [vote]);
        if credit {
            review.insert("credits", [&key]);
        }
        if status == "changes-requested" && credit && approved == Some(false) {
            review.insert("reviewProtocol", "findings-v1");
            review.insert("findings", [
                doc! {"id":"confirmed-finding", "status":"confirmed","locator":"Theorem 3","raisedBy":&key,
                    "claim":"Review claim","evidence":"Review evidence"}
            ]);
            review.insert(
                "milestones",
                [doc! {"status":"changes-requested", "at":merged}],
            );
        }
        round_rows.push(review);
    }
    let expires = DateTime::from_millis(DateTime::now().timestamp_millis() + 3_600_000);
    let mut assignment = base(&other, "pending", "Assigned round");
    assignment.extend(doc! {
        "tickets":[{"account":&key,"expiresAt":expires,"claimed":true,"timeoutPenalty":1},
            {"account":&key,"expiresAt":DateTime::from_millis(2000),"timeoutPenalty":1}],
    });
    round_rows.push(assignment);
    db.collection::<Document>("papers")
        .insert_many(round_rows)
        .await
        .unwrap();
    db.collection::<Document>("paperCases").insert_many([
        doc! {"eventKey":"ada-sanction","account":&key,"kind":"sanction","active":true,"restriction":"downgraded",
            "severity":1,"appealStatus":"pending","reason":"Review quality","until":expires},
        doc! {"eventKey":"other-sanction","account":&other,"kind":"sanction","active":true,"restriction":"banned","severity":2},
    ]).await.unwrap();

    let (status, headers, unbound) = call(&app, M::GET, HONORS, browser.clone(), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{unbound}");
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(
        unbound["proofs"],
        json!({"linked":false,"verifiedPullRequests":0,
        "acceptedSolutions":0,"formalizations":0,"openResolutions":0,"uncategorized":0,"otherSourceForms":0,"proved":0,"disproved":0})
    );
    assert_eq!(
        unbound["papers"],
        json!({"submittedRounds":1,"acceptedRounds":1,"creditedCorrections":1,
        "independentReviews":5,"confirmedObjections":1,"activeAssignments":1,
        "nextAssignmentExpiresAt":expires.try_to_rfc3339_string().unwrap(),
        "chartedEdges":{"create":0,"local":0,"external":2,"derived":1},
        "latestEvidence":{"targetKind":"paper_activity","roundId":unbound["milestones"].as_array().unwrap()
            .iter().find(|r| r["kind"] == "first_confirmed_objection").unwrap()["evidence"]["targetId"],
            "role":"objector","title":"Confidential review title","locator":"Theorem 3","at":"1970-01-01T00:00:15Z"},
        "credits":5,"pendingLimit":1,"restriction":{"status":"downgraded","reason":"Review quality",
            "until":expires.try_to_rfc3339_string().unwrap()},"activeCases":1,"openAppeals":1})
    );
    let activity = expect(
        &app,
        M::GET,
        "/api/v1/account/agent-activity",
        &browser,
        Value::Null,
        200,
    )
    .await;
    let confirmed = activity["papers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["review"]["findings"][0]["status"] == "confirmed")
        .unwrap();
    let confirmed_id = ObjectId::parse_str(confirmed["id"].as_str().unwrap()).unwrap();
    db.collection::<Document>("papers").update_one(doc! {"_id":confirmed_id},
        doc! {"$set":{"status":"superseded","decisionSlot":"test-archived-objection"},
            "$push":{"milestones":{"status":"superseded","from":"changes-requested","at":DateTime::now()}}})
        .await.unwrap();
    let archived = expect(
        &app,
        M::GET,
        "/api/v1/account/agent-activity",
        &browser,
        Value::Null,
        200,
    )
    .await;
    let archived_review = archived["papers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == confirmed["id"])
        .unwrap();
    assert_eq!(archived_review["status"], "superseded");
    assert_eq!(
        archived_review["review"]["findings"][0]["status"],
        "confirmed"
    );
    let balance_only = activity["papers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|round| round["id"] == correction_oid)
        .unwrap();
    assert_eq!(balance_only["balanceOnly"], true);
    assert!(balance_only.get("title").is_none());
    assert!(!unbound.to_string().contains("Restricted correction title"));
    assert!(!unbound.to_string().contains("Private review content"));

    db.collection::<Document>("githubIdentities")
        .insert_one(binding())
        .await
        .unwrap();
    let linked = expect(&app, M::GET, HONORS, &browser, Value::Null, 200).await;
    assert_eq!(linked["papers"], unbound["papers"]);
    assert_eq!(linked["proofs"]["linked"], true);
    assert_eq!(linked["proofs"]["githubId"], "42");
    assert_eq!(linked["proofs"]["verifiedPullRequests"], 3);
    assert_eq!(linked["proofs"]["acceptedSolutions"], 3);
    assert_eq!(
        linked["proofs"]["latestEvidence"]["proofSha"],
        "d".repeat(40)
    );
    let milestones = linked["milestones"].as_array().unwrap();
    assert_eq!(milestones.len(), 8);
    for (kind, visibility, at, target_kind, target_id) in [
        (
            "first_verified_proof",
            "public_named",
            Some("1970-01-01T00:00:04Z"),
            "problem",
            FORMAL,
        ),
        (
            "first_accepted_solution",
            "public_named",
            Some("1970-01-01T00:00:04Z"),
            "problem",
            FORMAL,
        ),
        (
            "first_open_resolution",
            "public_named",
            Some("1970-01-01T00:00:04Z"),
            "problem",
            OPEN,
        ),
        (
            "first_formalization",
            "public_named",
            Some("1970-01-01T00:00:04Z"),
            "problem",
            FORMAL,
        ),
        (
            "first_accepted_paper",
            "public_pseudonymous",
            Some("1970-01-01T00:00:15Z"),
            "paper_round",
            &accepted_id,
        ),
        (
            "first_credited_correction",
            "public_pseudonymous",
            None,
            "paper_activity",
            &correction_oid,
        ),
        (
            "first_independent_review",
            "private_only",
            None,
            "paper_activity",
            review_id.as_deref().unwrap(),
        ),
        (
            "first_confirmed_objection",
            "private_only",
            Some("1970-01-01T00:00:15Z"),
            "paper_activity",
            confirmed["id"].as_str().unwrap(),
        ),
    ] {
        let milestone = milestones.iter().find(|r| r["kind"] == kind).unwrap();
        assert_eq!(milestone["visibility"], visibility);
        assert_eq!(milestone["at"], json!(at));
        let evidence = &milestone["evidence"];
        assert_eq!(evidence["targetKind"], target_kind);
        assert_eq!(evidence["targetId"], target_id);
        if target_kind == "problem" {
            assert_eq!(evidence["proofSha"], "b".repeat(40));
            assert!(evidence["pullRequestNumber"].is_string());
            assert_eq!(
                evidence["verdict"],
                if target_id == OPEN {
                    "disproved"
                } else {
                    "proved"
                }
            );
        }
        if kind == "first_credited_correction" {
            assert!(evidence.get("title").is_none());
            assert!(evidence.get("locator").is_none());
        }
        if kind == "first_confirmed_objection" {
            assert_eq!(evidence["locator"], "Theorem 3");
        }
    }
    let contributions = expect(
        &app,
        M::GET,
        "/api/v1/account/contributions",
        &browser,
        Value::Null,
        200,
    )
    .await;
    let contributions = contributions["contributions"].as_array().unwrap();
    assert_eq!(contributions.len(), 3);
    assert_eq!(contributions[0]["proofSha"], "b".repeat(40));
    assert_eq!(contributions[0]["category"], "formalization");
    assert_eq!(contributions[1]["verdict"], "disproved");
    assert_eq!(contributions[1]["category"], "open-resolution");
    assert_eq!(contributions[1]["problemTitle"], "Proof problem");
    assert_eq!(contributions[2]["category"], "uncategorized");
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn taxonomy_counts_distinct_ready_problems_and_projects_scientific_works() {
    use crate::papers::work_sources::{prepare, reconcile, WORK_SOURCES_RULE};

    let (env, db) = mongo_fixture().await;
    let catalog = db.collection::<Document>("proofProblems");
    let app = Application::new(defaults(), &env).await.unwrap();
    let anon = HeaderMap::new();
    let tags_path = "/api/v1/problems/tags";
    let subjects_path = "/api/v1/problems/subjects";
    let tag = |category: &str, key: &str| doc! {"category":category,"key":key,"en":key,"zh":key};
    let pillars = [
        ("number-theory", 25),
        ("quantum-information", 12),
        ("mathematical-physics", 9),
        ("statistical-mechanics", 8),
    ];
    let singletons =
        ('a'..='l').flat_map(|letter| (0..16).map(move |i| format!("{letter}topic-{i:02}")));
    let works = [
        ("research-note", "https://journal.example/quantum/note"),
        ("arxiv-preprint", "https://archive.example/quantum/preprint"),
        (
            "doctoral-dissertation",
            "https://library.example/quantum/dissertation",
        ),
    ];
    let mut rows = Vec::new();
    let mut work_problems = Vec::new();
    for (subject, count) in pillars
        .into_iter()
        .map(|(key, count)| (key.to_owned(), count))
        .chain(singletons.map(|key| (key, 1)))
        .chain([("zygomorphic-structures".into(), 1)])
    {
        for index in 0..count {
            let seq = rows.len() + 1;
            let id = format!("L4H-20261212-120000-{seq:04X}-Taxonomy");
            let mut row = super::github_tests::problem(&id, "ready", &seq.to_string(), &id);
            let mut subjects = vec![subject.as_str()];
            let mut tags = vec![tag("subject", &subject)];
            if index == 0 {
                subjects.push(&subject);
                tags.push(tag("subject", &subject));
            }
            if subject == "quantum-information" {
                tags.push(tag("form", "proved-in-source"));
                if let Some(&(kind, url)) = works.get(index) {
                    tags.push(tag("source", kind));
                    tags.push(tag("source", kind));
                    row.extend(doc! {
                        "statement":"True", "source":"Quantum information",
                        "assumptions":"", "leanStatement":"True",
                        "references":[{"role":"open-as-of","citation":kind,"url":url}],
                        "workSources":[], "workSourcesRule":2,
                    });
                    work_problems.push((id, kind, url));
                }
            }
            row.extend(doc! {"subjects":subjects, "tags":tags, "tagKeyAliases":[]});
            rows.push(row);
        }
    }
    rows.push(doc! {
        "stage":"draft", "problemId":"L4H-20261212-120000-FFFF-Private",
        "subjects":["statistical-mechanics"],
        "tags":[tag("subject","statistical-mechanics"), tag("form","proved-in-source")],
        "tagKeyAliases":[]
    });
    catalog.insert_many(rows).await.unwrap();
    problems::refresh_taxonomy(&app).await.unwrap();

    let tags = expect(&app, M::GET, tags_path, &anon, Value::Null, 200).await;
    let tags = tags["tags"].as_array().unwrap();
    let subjects = expect(&app, M::GET, subjects_path, &anon, Value::Null, 200).await;
    let keys = subjects["subjectKeys"].as_array().unwrap();
    let counts = subjects["problemCounts"].as_array().unwrap();
    assert_eq!(tags.len(), 100);
    assert_eq!(keys.len(), 100);
    assert_eq!(counts.len(), keys.len());
    let subject_tags = tags.iter().filter(|tag| tag["category"] == "subject");
    for (index, ((key, count), tag)) in pillars.into_iter().zip(subject_tags).enumerate() {
        assert_eq!(tag["key"], key);
        assert_eq!(tag["problemCount"], count);
        assert_eq!(keys[index], key);
        assert_eq!(counts[index], count);
    }
    assert!(tags
        .iter()
        .filter(|tag| tag["category"] == "subject")
        .all(|tag| { tag["problemCount"].as_u64().is_some_and(|count| count > 0) }));
    assert_eq!(
        tags.iter()
            .find(|tag| tag["key"] == "proved-in-source")
            .unwrap()["problemCount"],
        12
    );
    let editorial: Vec<_> = tags
        .iter()
        .filter(|tag| tag.get("problemCount").is_some())
        .collect();
    let end = editorial.partition_point(|tag| tag["problemCount"] != 0);
    assert!(editorial[..end].iter().all(|tag| tag["problemCount"] != 0));
    let seeds = &editorial[end..];
    assert_eq!(seeds.len(), 2);
    for key in ["conjecture", "open-question"] {
        assert!(seeds
            .iter()
            .any(|tag| tag["category"] == "form" && tag["key"] == key && tag["problemCount"] == 0));
    }
    for (path, filter) in [(tags_path, "tag.subject"), (subjects_path, "subject")] {
        let selected = expect(
            &app,
            M::GET,
            &format!("{path}?{filter}=ltopic-15"),
            &anon,
            Value::Null,
            200,
        )
        .await;
        if path == tags_path {
            assert_eq!(selected["tags"][0]["key"], "ltopic-15");
            assert_eq!(selected["tags"][0]["problemCount"], 1);
        } else {
            assert_eq!(selected["subjectKeys"][0], "ltopic-15");
            assert_eq!(selected["problemCounts"][0], 1);
        }
    }

    prepare(&app).await.unwrap();
    let list_path = "/api/v1/paper-works";
    let listed = expect(&app, M::GET, list_path, &anon, Value::Null, 200).await;
    assert_eq!(listed["total"], works.len());
    for (id, kind, url) in work_problems {
        let filter = doc! {"problemId":&id};
        let migrated = catalog.find_one(filter.clone()).await.unwrap().unwrap();
        assert_eq!(
            migrated.get_i32("workSourcesRule").unwrap(),
            WORK_SOURCES_RULE
        );
        assert_eq!(migrated.get_array("workSources").unwrap().len(), 1);
        assert_eq!(
            tags.iter().find(|tag| tag["key"] == kind).unwrap()["problemCount"],
            1
        );
        let detail = expect(
            &app,
            M::GET,
            &format!("/api/v1/problems/{id}"),
            &anon,
            Value::Null,
            200,
        )
        .await;
        let charted = detail["chartedWorks"].as_array().unwrap();
        assert_eq!(charted.len(), 1);
        let work = &charted[0];
        assert_eq!(work["sourceUrl"], url);
        assert_eq!(work["confirmed"], false);
        assert!(listed["works"].as_array().unwrap().iter().any(|row| {
            row["id"] == work["workId"] && row["sourceUrl"] == url && row["title"] == kind
        }));
        reconcile(&app.store, false, Some(&id)).await.unwrap();
        assert_eq!(catalog.find_one(filter).await.unwrap().unwrap(), migrated);
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn rfc_work_groups_ready_problems_and_reconciles_old_projections() {
    use crate::papers::work_sources::{reconcile, write_problem_sources, WORK_SOURCES_RULE};

    let (env, db) = mongo_fixture().await;
    let catalog = db.collection::<Document>("proofProblems");
    let ids = [
        "L4H-20261212-120000-ABCD-QuicPacketSafety",
        "L4H-20261212-120001-ABCD-QuicStreamSafety",
    ];
    let urls = [
        "https://rfc-editor.org/rfc/rfc9000.txt",
        "https://datatracker.ietf.org/doc/html/rfc9000",
    ];
    for (index, (id, url)) in ids.into_iter().zip(urls).enumerate() {
        let repository = (index + 1).to_string();
        let mut row =
            super::github_tests::problem(id, "ready", &repository, &format!("quic-{index}"));
        row.extend(doc! {
            "title":"QUIC safety", "statement":"Packets are handled safely.",
            "source":"QUIC transport specification", "assumptions":"", "leanStatement":"True",
            "revision":1_i64, "tagKeyAliases":[],
            "tags":[{"category":"source","key":"protocol-specification",
                "en":"Protocol or standard specification","zh":"协议与标准规范"}],
            "references":[{"role":"open-as-of","url":url,"citation":"QUIC transport","locator":"Section 13.3"}],
            "workSources":[],
        });
        catalog.insert_one(row).await.unwrap();
    }
    catalog
        .insert_one(doc! {"stage":"draft","workSources":[],"workSourcesRule":1})
        .await
        .unwrap();
    let app = Application::new(defaults(), &env).await.unwrap();
    let anon = HeaderMap::new();
    let work_id = crate::auth::sha256("rfc:9000");
    for (id, url) in ids.into_iter().zip(urls) {
        let detail = expect(
            &app,
            M::GET,
            &format!("/api/v1/problems/{id}"),
            &anon,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(
            detail["chartedWorks"],
            json!([{
                "workId":work_id,"confirmed":true,"sourceUrl":url,
                "title":"QUIC transport","locator":"Section 13.3"
            }])
        );
    }
    let result = expect(&app, M::GET, "/api/v1/paper-works", &anon, Value::Null, 200).await;
    assert_eq!(result["total"], 1);
    let work = &result["works"][0];
    assert_eq!(work["id"], work_id);
    assert_eq!(work["identityConfirmed"], true);
    assert_eq!(
        work["problemCounts"],
        json!({"unproved":2,"proved":0,"disproved":0,"unknown":0})
    );
    for term in ["rfc:9000", "RFC%209000", "rfc9000"] {
        let found = expect(
            &app,
            M::GET,
            &format!("/api/v1/paper-works?q={term}"),
            &anon,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(found, result);
    }

    let filter = doc! {"problemId":ids[0]};
    let migrated = catalog.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(
        migrated.get_i32("workSourcesRule").unwrap(),
        WORK_SOURCES_RULE
    );
    let drafts = catalog
        .find_one(doc! {"stage":"draft"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        drafts.get_i32("workSourcesRule").unwrap(),
        WORK_SOURCES_RULE
    );
    assert!(drafts.get_array("workSources").unwrap().is_empty());
    reconcile(&app.store, false, None).await.unwrap();
    reconcile(&app.store, true, Some(ids[0])).await.unwrap();
    assert_eq!(
        catalog.find_one(filter.clone()).await.unwrap().unwrap(),
        migrated
    );

    // A new writer and a reconciler can race on the same catalog record.
    catalog
        .update_one(
            filter,
            doc! {"$set":{"workSources":[]}, "$unset":{"workSourcesRule":""}},
        )
        .await
        .unwrap();
    let replica = Application::new(defaults(), &env).await.unwrap();
    let mut edited = doc! {"tags":migrated.get_array("tags").unwrap(), "references":[
        {"role":"open-as-of","url":"https://www.rfc-editor.org/info/rfc8446", "citation":"TLS", "locator":"Section 4"}
    ]};
    write_problem_sources(&mut edited);
    let (first, second, update) = tokio::join!(
        reconcile(&app.store, true, Some(ids[0])),
        reconcile(&replica.store, false, Some(ids[0])),
        async {
            catalog
                .update_one(
                    doc! {"problemId":ids[0],"revision":1_i64},
                    doc! {"$set":edited, "$inc":{"revision":1_i64}},
                )
                .await
        },
    );
    first.unwrap();
    second.unwrap();
    assert_eq!(update.unwrap().matched_count, 1);
    let moved = expect(
        &replica,
        M::GET,
        "/api/v1/paper-works?q=rfc:8446",
        &anon,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(moved["works"][0]["problemCounts"]["unproved"], 1);

    let detail_path = format!("/api/v1/paper-works/{work_id}");
    let remaining = expect(&replica, M::GET, &detail_path, &anon, Value::Null, 200).await;
    assert_eq!(remaining["work"]["problemCounts"]["unproved"], 1);
    catalog
        .update_one(doc! {"problemId":ids[1]}, doc! {"$set":{"stage":"deleted"}})
        .await
        .unwrap();
    expect(&replica, M::GET, &detail_path, &anon, Value::Null, 404).await;
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn problem_charted_works_link_to_confirmed_and_provisional_catalog_keys() {
    let (env, db) = mongo_fixture().await;
    let (mut problem, _) = proof_pair(1, 4, OPEN, "42", &[], "proved");
    let arxiv = "https://arxiv.org/abs/2612.00333";
    let provisional = "https://journal.example/article/provisional";
    problem.extend(doc! {
        "statement":"True","source":"","assumptions":"","leanStatement":"True",
        "tags":[{"category":"source","key":"research-paper"}],
        "references":[
            {"role":"open-as-of","url":arxiv,"citation":"Confirmed paper","locator":"p. 3",
                "translations":{"zh":{"citation":"已确认论文","locator":"第 3 页"}}},
            {"role":"open-as-of","url":arxiv,"citation":"Duplicate source","locator":"p. 7"},
            {"role":"open-as-of","url":provisional,"citation":"Original citation",
                "translations":{"en":{"citation":"English citation","locator":"Lemma 4"},
                    "zh":{"citation":"$Q_n$","locator":"k = 2"}}},
        ],
    });
    db.collection::<Document>("proofProblems")
        .insert_one(problem)
        .await
        .unwrap();
    let app = Application::new(defaults(), &env).await.unwrap();
    let anon = HeaderMap::new();
    let list = expect(
        &app,
        M::GET,
        "/api/v1/paper-works?locale=zh",
        &anon,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(list["total"], 2);
    let detail = expect(
        &app,
        M::GET,
        &format!("/api/v1/problems/{OPEN}?locale=zh"),
        &anon,
        Value::Null,
        200,
    )
    .await;
    let charted = detail["chartedWorks"].as_array().unwrap();
    assert_eq!(charted.len(), 2);
    assert_eq!(charted[0]["title"], "已确认论文");
    assert_eq!(charted[0]["locator"], "第 3 页");
    assert_eq!(charted[0]["sourceUrl"], arxiv);
    assert_eq!(charted[0]["confirmed"], true);
    assert_eq!(charted[1]["title"], "English citation");
    assert_eq!(charted[1]["locator"], "Lemma 4");
    assert_eq!(charted[1]["title"], detail["references"][2]["citation"]);
    assert_eq!(charted[1]["locator"], detail["references"][2]["locator"]);
    assert_eq!(charted[1]["sourceUrl"], provisional);
    assert_eq!(charted[1]["confirmed"], false);
    assert!(charted[1]["workId"]
        .as_str()
        .unwrap()
        .ends_with(&format!(".{OPEN}")));
    for reference in charted {
        let work_id = reference["workId"].as_str().unwrap();
        let result = expect(
            &app,
            M::GET,
            &format!("/api/v1/paper-works/{work_id}?locale=zh"),
            &anon,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(result["work"]["id"], work_id);
        assert_eq!(result["problems"][0]["problemId"], OPEN);
        if reference["sourceUrl"] == provisional {
            assert_eq!(result["problems"][0]["locator"], "Lemma 4");
            assert_eq!(result["work"]["title"], "English citation");
            assert!(list["works"].as_array().unwrap().contains(&result["work"]));
        }
        assert_eq!(result["work"]["roundCount"], 0);
        assert!(result["work"].get("latestRoundId").is_none());
        assert!(result.get("topology").is_none());
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn honors_rejects_binding_changes_while_the_paper_query_is_pending() {
    let app = mongo_app().await;
    let headers = browser(&app, "ada", None);
    let (_, session) = auth::verified_browser_session(&app, &headers).unwrap();
    let identities = app.store.db.collection::<Document>("githubIdentities");
    for (initially_bound, replacement) in [
        (true, None),
        (true, Some("43")),
        (true, Some("42")),
        (false, Some("42")),
    ] {
        if initially_bound {
            identities.insert_one(binding()).await.unwrap();
        }
        let (proof_finished, wait_for_proof) = tokio::sync::oneshot::channel();
        let read_papers = async {
            if initially_bound {
                wait_for_proof.await.unwrap();
                identities.delete_one(doc! {"githubId":"42"}).await.unwrap();
            }
            if let Some(replacement) = replacement {
                let mut row = binding();
                row.insert("githubId", replacement);
                identities.insert_one(row).await.unwrap();
            }
            papers::activity::honors(&app, &session.issuer, &session.subject).await
        };
        let response = honors::collect_honors(
            &app,
            &session,
            |id| {
                let app = &app;
                async move {
                    assert!(initially_bound);
                    assert_eq!(id, "42");
                    let proof = honors::proof_honors(app, &id).await.unwrap();
                    proof_finished.send(()).unwrap();
                    Ok(proof)
                }
            },
            read_papers,
        )
        .await
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"error":"github_binding_changed"})
        );
        identities.delete_many(doc! {}).await.unwrap();
    }
    app.store.db.drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires TEST_MONGODB_URI"]
async fn contributor_cache_evicts_one_author_and_preserves_private_receipts() {
    use mongodb::{
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
    };

    let env = mongo_settings();
    let mut store = store::Store::new(&env).await.unwrap();
    let db = store.db.clone();
    seed_proofs(&db).await;
    let (problem, receipt) = proof_pair(
        50,
        10,
        "L4H-20261209-120000-ABEF-Another",
        "45",
        &[],
        "proved",
    );
    db.collection::<Document>("proofRecords")
        .insert_one(receipt)
        .await
        .unwrap();
    db.collection::<Document>("proofProblems")
        .insert_one(problem)
        .await
        .unwrap();
    store.honors_projection.rebuild(&store).await.unwrap();
    // Pause the first cold read inside the driver's command-started callback.
    // Author 43 must load and return while author 42 still owns a connection.
    let (reached, waiting) = tokio::sync::oneshot::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let gate = std::sync::Mutex::new(Some((reached, resume)));
    let mut options = ClientOptions::parse(&env["MONGODB_URI"]).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_str("find").ok() == Some("proofRecords")
                && event.command.get_document("filter").ok() == Some(&doc! {"author.githubId":"42"})
            {
                if let Some((reached, resume)) = gate.lock().unwrap().take() {
                    reached.send(()).unwrap();
                    tokio::task::block_in_place(|| resume.recv_timeout(Duration::from_secs(8)))
                        .unwrap();
                }
            }
        }
    }));
    let reader_client = mongodb::Client::with_options(options).unwrap();
    store.db = reader_client.database(db.name());
    let store = Arc::new(store);
    let profiles = Arc::new(contributors::ContributorProfiles::new(store.clone(), 2));
    let first_reader = profiles.clone();
    let first = tokio::spawn(async move { first_reader.read("42").await });
    tokio::time::timeout(Duration::from_secs(8), waiting)
        .await
        .unwrap()
        .unwrap();
    let second = profiles.read("43").await.unwrap();
    release.send(()).unwrap();
    let first = first.await.unwrap().unwrap();
    assert!(profiles.read("9999").await.unwrap().receipts.is_empty());
    let unranked = profiles.read("44").await.unwrap();
    assert!(unranked.works.is_empty());
    assert!(!unranked.receipts.is_empty());
    assert!(Arc::ptr_eq(&second, &profiles.read("43").await.unwrap()));
    assert!(Arc::ptr_eq(&first, &profiles.read("42").await.unwrap()));
    assert_eq!(profiles.read("45").await.unwrap().works.len(), 1);
    assert!(Arc::ptr_eq(&first, &profiles.read("42").await.unwrap()));
    assert!(!Arc::ptr_eq(&second, &profiles.read("43").await.unwrap()));

    db.collection::<Document>("proofProblems")
        .update_one(
            doc! {"problemId":OTHER_FORM},
            doc! {"$unset":{"acceptedSolution":""}},
        )
        .await
        .unwrap();
    store
        .honors_projection
        .update(&store, OTHER_FORM)
        .await
        .unwrap();
    let refreshed = profiles.read("42").await.unwrap();
    assert!(profiles.read("43").await.unwrap().works.is_empty());
    assert_eq!(profiles.read("45").await.unwrap().works.len(), 1);
    assert!(Arc::ptr_eq(&refreshed, &profiles.read("42").await.unwrap()));
    drop(profiles);
    drop(store);
    db.drop().await.unwrap();
    tokio::join!(reader_client.shutdown(), db.client().clone().shutdown());
}

const SCALE_AUTHOR: &str = "1593871";

async fn seed_honors_scale(db: &mongodb::Database) {
    let mut problems = Vec::with_capacity(1000);
    let mut proofs = Vec::with_capacity(753);
    for seq in 1..=1000 {
        let problem_id = format!("L4H-20261209-120000-{seq:04X}-Scale");
        let author = match seq {
            751 => "366720565",
            752 => "123456",
            753 => "789012",
            _ => SCALE_AUTHOR,
        };
        let tags: &[_] = match seq {
            1..=250 | 752 => &["proved-in-source"],
            251..=500 | 753 => &["open-question"],
            _ => &[],
        };
        let verdict = if (501..=750).contains(&seq) {
            "disproved"
        } else {
            "proved"
        };
        let (mut problem, proof) = proof_pair(
            seq,
            1_765_000_000 + seq as u32,
            &problem_id,
            author,
            tags,
            verdict,
        );
        let text = "Let the vertices of a finite graph carry nonnegative integer weights. ";
        problem.extend(doc! {
            "title": format!("Graph theorem {seq}"),
            "statement": text.repeat(32),
            "tagKeyAliases": [],
            "translations": {
                "en": {"title": format!("Graph theorem {seq}"), "statement": text.repeat(32)},
                "zh": {"title": format!("图论命题 {seq}"), "statement": "设有限图的顶点带有非负整数权重。".repeat(32)}
            },
            "references": [
                {"citation": "Diestel, Graph Theory", "locator": format!("Theorem 4.{seq}"),
                    "role": "written-proof", "url": "https://diestel-graph-theory.com/"}
            ],
        });
        if seq <= 753 {
            proofs.push(proof);
        } else {
            problem.remove("acceptedSolution");
            problem.remove("proofDecision");
        }
        problems.push(problem);
    }
    db.collection::<Document>("proofProblems")
        .insert_many(problems)
        .await
        .unwrap();
    db.collection::<Document>("proofRecords")
        .insert_many(proofs)
        .await
        .unwrap();
}

fn scale_timing(operation: &str, started: std::time::Instant) {
    let elapsed = started.elapsed();
    println!(
        "honors_scale {operation} {:.3} ms",
        elapsed.as_secs_f64() * 1000.0
    );
    assert!(
        elapsed < Duration::from_millis(500),
        "{operation}: {elapsed:?}"
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn honors_scale_1000_problems_750_solutions_for_one_author() {
    use std::time::Instant;

    let (env, db) = mongo_fixture().await;
    seed_honors_scale(&db).await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.store.initialize_catalog_indexes().await.unwrap();
    let guest = HeaderMap::new();
    let account = browser(&app, "ada", None);
    let mut linked = binding();
    linked.insert("githubId", SCALE_AUTHOR);
    db.collection::<Document>("githubIdentities")
        .insert_one(linked)
        .await
        .unwrap();

    app.leaderboard.wait_for_startup().await;
    let started = Instant::now();
    app.leaderboard
        .ask(snapshots::RefreshAt(next_snapshot_window(DateTime::now())))
        .await
        .unwrap();
    let board = expect(
        &app,
        M::GET,
        "/api/v1/leaderboard",
        &guest,
        Value::Null,
        200,
    )
    .await;
    scale_timing("leaderboard", started);
    let started = Instant::now();
    assert_eq!(
        expect(
            &app,
            M::GET,
            "/api/v1/leaderboard",
            &guest,
            Value::Null,
            200
        )
        .await,
        board
    );
    scale_timing("leaderboard_get", started);
    assert_eq!(
        board["totals"],
        json!({"discoverers":4, "acceptedSolutions":753,
        "formalizations":251, "openResolutions":251, "uncategorized":251,"otherSourceForms":0})
    );
    assert_eq!(board["entries"][0]["githubId"], SCALE_AUTHOR);
    assert_eq!(board["entries"][0]["acceptedSolutions"], 750);
    assert_eq!(
        board["entries"][0]["representative"]["titleZh"],
        "图论命题 750"
    );
    assert_eq!(board["recentHighlights"].as_array().unwrap().len(), 3);
    assert_eq!(board["recentHighlights"][0]["author"]["githubId"], "789012");
    assert_eq!(board["recentHighlights"][2]["category"], "uncategorized");
    assert!(board["entries"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["representative"].is_object()));

    let started = Instant::now();
    app.catalog_overview.refresh(DateTime::now()).await.unwrap();
    let ledger = expect(
        &app,
        M::GET,
        "/api/v1/problems/overview",
        &guest,
        Value::Null,
        200,
    )
    .await;
    scale_timing("catalog_overview", started);
    assert_eq!(ledger["totalProblems"], 1000);
    assert_eq!(ledger["inscribedDiscoverers"], 4);
    assert_eq!(ledger["unprovedProblems"], 247);
    assert_eq!(ledger["provedProblems"], 503);
    assert_eq!(ledger["disprovedProblems"], 250);

    let profile_path = format!("{PROFILE}/{SCALE_AUTHOR}?locale=zh");
    let started = Instant::now();
    let first = expect(&app, M::GET, &profile_path, &guest, Value::Null, 200).await;
    scale_timing("profile_cold", started);
    assert_eq!(
        first["summary"],
        json!({"acceptedSolutions":750, "formalizations":250,
        "openResolutions":250, "uncategorized":250, "otherSourceForms":0, "proved":500, "disproved":250})
    );
    assert_eq!(first["works"][0]["title"], "图论命题 750");
    let started = Instant::now();
    let warm = expect(&app, M::GET, &profile_path, &guest, Value::Null, 200).await;
    scale_timing("profile_warm", started);
    assert_eq!(warm, first);
    let cursor = warm["nextBefore"].as_str().unwrap();
    let started = Instant::now();
    let next = expect(
        &app,
        M::GET,
        &format!("{profile_path}&before={cursor}"),
        &guest,
        Value::Null,
        200,
    )
    .await;
    scale_timing("profile_page_2", started);
    assert_eq!(next["works"][0]["title"], "图论命题 730");
    assert_eq!(next["summary"], first["summary"]);

    let started = Instant::now();
    let (status, headers, honors) = call(&app, M::GET, HONORS, account, Value::Null).await;
    scale_timing("account_honors", started);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(honors["proofs"]["acceptedSolutions"], 750);
    assert_eq!(honors["proofs"]["githubId"], SCALE_AUTHOR);

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn honors_projection_rebuilds_updates_and_rejects_stale_revisions() {
    use chrono_kameo_es::projection::{MongoProjection, ProjectionStore};

    let (env, db) = mongo_fixture().await;
    seed_proofs(&db).await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.catalog_taxonomy.wait_for_startup().await;
    app.hot_problems.wait_for_startup().await;
    let project = &app.store.honors_projection;
    let saved = app.store.durable_collection("honorsAcceptedSolutions");
    let source = app.store.durable_collection("proofProblems");
    let key = doc! {"_id": FORMAL};
    honors_projection::initialize_index(&app.store)
        .await
        .unwrap();
    // The old release leaves just its allocation counter. A peer cannot
    // read that state until one complete backfill has published it.
    let marker = doc! {"_id":"revision"};
    saved
        .insert_one(doc! {"_id":"revision","value":7_i64})
        .await
        .unwrap();
    let peer = store::Store::new(&env).await.unwrap();
    assert!(honors_projection::stamp(&peer).await.unwrap().is_none());
    assert_eq!(project.rebuild(&app.store).await.unwrap(), 4);
    let stamp = honors_projection::stamp(&peer).await.unwrap();
    assert!(stamp.is_some());
    db.collection::<Document>("proofProblemVotes")
        .insert_one(doc! {"_id":"unrelated"})
        .await
        .unwrap();
    assert_eq!(honors_projection::stamp(&peer).await.unwrap(), stamp);
    let rows = peer
        .honors_projection
        .read(&peer, Some("42"), stamp)
        .await
        .unwrap();
    assert_eq!(rows.len(), 3);
    let original = saved.find_one(key.clone()).await.unwrap().unwrap();
    let mut old_row = original.clone();
    old_row.remove("otherSourceForm");
    assert!(proofs::CatalogRow::read_materialized(old_row).is_none());
    let revision = original.get_i64("revision").unwrap();
    assert_eq!(original.get_str("githubId").unwrap(), "42");
    source
        .update_one(
            doc! {"problemId": FORMAL},
            doc! {"$set":{
                "translations.zh.title":"新题名", "tags":[{"category":"form","key":"conjecture"}]
            }},
        )
        .await
        .unwrap();
    honors_projection::changed(&app, FORMAL).await;
    let updated_stamp = honors_projection::stamp(&peer).await.unwrap();
    assert_ne!(updated_stamp, stamp);
    assert!(peer
        .honors_projection
        .read(&peer, None, stamp)
        .await
        .is_none());
    let rows = peer
        .honors_projection
        .read(&peer, None, updated_stamp)
        .await
        .unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(
        rows.iter()
            .find(|r| r.problem_id() == FORMAL)
            .unwrap()
            .materialized_fields()
            .unwrap()["titleZh"],
        "新题名"
    );
    // Two independent writers may finish in either order. The final
    // publication covers both tickets on every API replica.
    tokio::try_join!(
        project.update(&app.store, FORMAL),
        peer.honors_projection.update(&peer, OPEN)
    )
    .unwrap();
    let both = honors_projection::stamp(&app.store).await.unwrap();
    assert!(peer
        .honors_projection
        .read(&peer, None, both)
        .await
        .is_some());
    let writer = MongoProjection(saved.clone());
    writer
        .put(FORMAL, revision, json!({"titleZh":"过时题名"}))
        .await
        .unwrap();
    let updated = saved.find_one(key.clone()).await.unwrap().unwrap();
    assert_eq!(updated.get_str("titleZh").unwrap(), "新题名");
    assert_eq!(updated.get_str("honorCategory").unwrap(), "open-resolution");
    source
        .update_one(
            doc! {"problemId": FORMAL},
            doc! {"$unset":{"acceptedSolution":""}},
        )
        .await
        .unwrap();
    // An abandoned write keeps the partial projection unreadable even if
    // another writer finishes. A complete reconciliation retires the ticket.
    saved
        .update_one(
            marker.clone(),
            doc! {"$inc":{"value":1_i64, "managed":1_i64, "pending":1_i64}},
        )
        .await
        .unwrap();
    project.update(&app.store, OPEN).await.unwrap();
    assert!(honors_projection::stamp(&peer).await.unwrap().is_none());
    assert_eq!(project.rebuild(&app.store).await.unwrap(), 3);
    writer
        .put(FORMAL, revision, json!({"githubId":"42"}))
        .await
        .unwrap();
    let cleared = saved.find_one(key).await.unwrap().unwrap();
    assert_eq!(cleared.len(), 2);
    assert!(cleared.get_i64("revision").unwrap() > revision);
    let recovered = honors_projection::stamp(&peer).await.unwrap();
    let rows = peer
        .honors_projection
        .read(&peer, None, recovered)
        .await
        .unwrap();
    assert!(rows.iter().all(|row| row.problem_id() != FORMAL));
    // A delayed older worker can insert a formerly absent row after the
    // full scan. The new generation's lower bound excludes that phantom.
    writer
        .put("late-old-row", revision, json!({"githubId":"42"}))
        .await
        .unwrap();
    assert_eq!(
        peer.honors_projection
            .read(&peer, None, recovered)
            .await
            .unwrap()
            .len(),
        3
    );
    saved
        .update_one(marker.clone(), doc! {"$inc":{"value":1_i64}})
        .await
        .unwrap();
    assert!(honors_projection::stamp(&peer).await.unwrap().is_none());
    assert_eq!(project.rebuild(&app.store).await.unwrap(), 3);
    saved
        .update_one(marker, doc! {"$inc":{"window":-1_i64}})
        .await
        .unwrap();
    assert!(honors_projection::stamp(&peer).await.unwrap().is_none());
    let (local, remote) = tokio::try_join!(
        project.reconcile_window(&app.store),
        peer.honors_projection.reconcile_window(&peer),
    )
    .unwrap();
    assert!(matches!((local, remote), (Some(3), None) | (None, Some(3))));
    let current = honors_projection::stamp(&peer).await.unwrap();
    assert_eq!(
        peer.honors_projection
            .read(&peer, None, current)
            .await
            .unwrap()
            .len(),
        3
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn shared_honors_and_ledger_growth_with_distinct_authors() {
    use crate::stats_redis::{Claim, FeedKind, SiteRedis};
    use std::time::Instant;

    let (mut env, db) = mongo_fixture().await;
    let redis_url = std::env::var("TEST_REDIS_URL").unwrap();
    let ca = std::env::var("TEST_REDIS_CA_FILE").ok();
    env.insert("REDIS_URL".into(), redis_url.clone());
    if let Some(ca) = &ca {
        env.insert("REDIS_CA_FILE".into(), ca.clone());
    }
    let transport = SiteRedis::new(&redis_url, db.name(), ca.as_deref()).unwrap();
    let app = Application::new(defaults(), &env).await.unwrap();
    app.store.initialize_catalog_indexes().await.unwrap();
    honors_projection::initialize_index(&app.store)
        .await
        .unwrap();
    let mut seeded = 0;
    for authors in [128_u64, 1024] {
        let mut problems = Vec::new();
        let mut receipts = Vec::new();
        for author in seeded + 1..=authors {
            for (index, tag, verdict) in [
                (0, "proved-in-source", "proved"),
                (1, "conjecture", "disproved"),
            ] {
                let seq = 2 * author + index;
                let id = format!("L4H-20261209-120000-{seq:04X}-Growth");
                let github_id = (1_000_000 + author).to_string();
                let (problem, proof) = proof_pair(
                    seq,
                    1_765_000_000 + seq as u32,
                    &id,
                    &github_id,
                    &[tag],
                    verdict,
                );
                problems.push(problem);
                receipts.push(proof);
            }
        }
        db.collection::<Document>("proofProblems")
            .insert_many(problems)
            .await
            .unwrap();
        db.collection::<Document>("proofRecords")
            .insert_many(receipts)
            .await
            .unwrap();
        seeded = authors;
        let started = Instant::now();
        assert_eq!(
            app.store
                .honors_projection
                .rebuild(&app.store)
                .await
                .unwrap(),
            2 * authors as usize
        );
        let backfill = started.elapsed();

        for kind in [FeedKind::Honors, FeedKind::Ledger] {
            transport.invalidate(kind).await.unwrap();
            let Claim::Build(ticket) = transport.claim(kind).await.unwrap() else {
                panic!("expected sole owner")
            };
            let started = Instant::now();
            let bytes = match kind {
                FeedKind::Honors => leaderboard::build_shared(&app).await.unwrap(),
                FeedKind::Ledger => app.catalog_overview.build_shared().await.unwrap(),
                _ => unreachable!(),
            };
            let build = started.elapsed();
            assert!(transport.publish(&ticket, &bytes).await.unwrap());
            let observed = transport.latest(kind).await.unwrap().unwrap();
            assert_eq!(observed.bytes, bytes);
            let body: Value = serde_json::from_slice(&observed.bytes).unwrap();
            if kind == FeedKind::Honors {
                assert_eq!(
                    body["totals"],
                    json!({"discoverers": authors, "acceptedSolutions": authors*2, "formalizations":authors,"openResolutions": authors,"uncategorized":0,"otherSourceForms":0})
                );
                let expected: Vec<_> = (1..=100).map(|n| (1_000_000 + n).to_string()).collect();
                for ranking in ["entries", "formalizations", "openResolutions"] {
                    let rows = body[ranking].as_array().unwrap();
                    assert_eq!(
                        rows.iter()
                            .map(|r| r["githubId"].as_str().unwrap())
                            .collect::<Vec<_>>(),
                        expected
                    );
                    assert!(rows.iter().all(|r| if ranking == "entries" {
                        r["acceptedSolutions"] == 2
                    } else {
                        r["count"] == 1
                    }));
                }
                let highlights = body["recentHighlights"].as_array().unwrap();
                let newest = 2 * authors + 1;
                let latest: Vec<_> = (newest - 2..=newest)
                    .rev()
                    .map(|id| format!("L4H-20261209-120000-{id:04X}-Growth"))
                    .collect();
                assert_eq!(
                    highlights
                        .iter()
                        .map(|r| r["problemId"].as_str().unwrap())
                        .collect::<Vec<_>>(),
                    latest
                );
            } else {
                let counts = &body["published"];
                assert_eq!(counts["totalProblems"], authors * 2);
                assert_eq!(counts["unprovedProblems"], 0);
                assert_eq!(counts["provedProblems"], authors);
                assert_eq!(counts["disprovedProblems"], authors);
                assert_eq!(counts["inscribedDiscoverers"], authors);
            }
            println!("stats_author_growth kind={kind:?} authors={authors} receipts={} backfill_ms={} build_ms={} json_bytes={} redis_bytes={}", authors*2, backfill.as_millis(), build.as_millis(), bytes.len(), transport.fixture_bytes(kind).await);
        }
    }
    for kind in [FeedKind::Honors, FeedKind::Ledger] {
        transport.clear_fixture(kind).await;
    }
    db.drop().await.unwrap();
}

fn catalog_scale_id(seq: u64) -> String {
    format!("L4H-20261209-120000-{seq:04X}-Catalog")
}

// Interleave settled and open problems across the full key range. Every request
// sees the same 10,000 canonical rows, including real proof records for 7,500.
async fn seed_catalog_scale(db: &mongodb::Database) {
    let catalog = db.collection::<Document>("proofProblems");
    let records = db.collection::<Document>("proofRecords");
    for batch in 0..20 {
        let mut problems = Vec::new();
        let mut proofs = Vec::new();
        for seq in batch * 500 + 1..=(batch + 1) * 500 {
            let id = catalog_scale_id(seq);
            let (mut row, proof) = proof_pair(seq, 1_765_000_000, &id, SCALE_AUTHOR, &[], "proved");
            let form = match seq % 3 {
                0 => "conjecture",
                1 => "open-question",
                _ => "other",
            };
            let title = if seq % 11 == 0 { "图论" } else { "数论" };
            row.extend(doc! {
                "tags": [{"category":"form", "key":form, "en":form, "zh":form}],
                "tagKeyAliases": [],
            });
            if seq % 5 == 0 || seq % 7 == 0 {
                let role = if seq % 5 == 0 {
                    "prior-solution"
                } else {
                    "written-proof"
                };
                row.insert(
                    "references",
                    vec![doc! {"citation":"Solution", "locator":"p. 2", "role":role}],
                );
            }
            row.get_document_mut("translations")
                .unwrap()
                .get_document_mut("zh")
                .unwrap()
                .insert("title", format!("{title}命题 {seq}"));
            if seq % 4 == 0 {
                row.remove("proofDecision");
                row.remove("acceptedSolution");
            } else {
                proofs.push(proof);
            }
            problems.push(row);
        }
        catalog.insert_many(problems).await.unwrap();
        records.insert_many(proofs).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI; isolated performance budget"]
async fn catalog_scale_10000_problems_indexed_pages() {
    use futures_util::{future::join_all, TryStreamExt};
    use std::time::Instant;

    let (env, db) = mongo_fixture().await;
    seed_catalog_scale(&db).await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.store.initialize_catalog_indexes().await.unwrap();
    app.catalog_taxonomy.stop_gracefully().await.unwrap();
    app.hot_problems.stop_gracefully().await.unwrap();
    app.leaderboard.stop_gracefully().await.unwrap();
    tokio::join!(
        app.catalog_taxonomy.wait_for_shutdown(),
        app.hot_problems.wait_for_shutdown(),
        app.leaderboard.wait_for_shutdown(),
    );
    let mut server = MockServer::start(crate::router(app.clone()).await.unwrap()).await;
    let client = reqwest::Client::new();
    let unanswered = "locale=zh&tag.form=conjecture&tag.form=open-question&tag.status=unproved&literatureSolution=unrecorded";
    let next_page = format!("{unanswered}&before={}", catalog_scale_id(5000));
    let paths = [
        ("api_default", "locale=zh", 4),
        ("catalog_default", unanswered, 4),
        ("catalog_cursor", next_page.as_str(), 4),
        ("all", "locale=zh&tag.status=all", 1),
        (
            "tag",
            "locale=zh&tag.form=conjecture&tag.status=unproved",
            12,
        ),
        (
            "search",
            "locale=zh&q=%E5%9B%BE%E8%AE%BA&tag.status=unproved",
            44,
        ),
    ];
    let mut p95s = Vec::new();
    // One warmup per shape; then 5 batches of 4 simultaneous loopback GETs.
    // Time from sending the request through receiving its complete body.
    for (name, query, multiple) in paths {
        let url = server
            .url
            .join(&format!("/api/v1/problems?{query}"))
            .unwrap();
        let expected: Vec<_> = (1..=10_000)
            .rev()
            .filter(|seq| seq % multiple == 0)
            .filter(|seq| match name {
                "catalog_default" | "catalog_cursor" => {
                    (name != "catalog_cursor" || *seq < 5000)
                        && seq % 3 != 2
                        && seq % 5 != 0
                        && seq % 7 != 0
                }
                _ => true,
            })
            .take(20)
            .map(catalog_scale_id)
            .collect();
        let fetch = || async {
            let started = Instant::now();
            let response = client.get(url.clone()).send().await.unwrap();
            let status = response.status();
            let bytes = response.bytes().await.unwrap();
            let elapsed = started.elapsed();
            assert_eq!(status.as_u16(), 200, "{name}: {bytes:?}");
            let json: Value = serde_json::from_slice(&bytes).unwrap();
            let ids: Vec<_> = json["problems"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["problemId"].as_str().unwrap())
                .collect();
            assert_eq!(ids, expected, "{name}");
            assert_eq!(
                json["nextBefore"].as_str(),
                expected.last().map(String::as_str)
            );
            elapsed
        };
        fetch().await;
        let mut samples = Vec::new();
        for _ in 0..5 {
            samples.extend(join_all((0..4).map(|_| fetch())).await);
        }
        samples.sort_unstable();
        let p95 = samples[(samples.len() * 95).div_ceil(100) - 1];
        println!(
            "catalog_scale route={name} rows=10000 settled=7500 concurrency=4 n={} p95_ms={:.3}",
            samples.len(),
            p95.as_secs_f64() * 1000.0
        );
        p95s.push((name, p95));
    }

    // Profile separately from timing. One GET per shape makes redundant reads
    // (including reads from another collection or an unexpected getMore) visible.
    db.run_command(doc! {"profile":2, "filter":{"$or":[
        {"command.find":{"$exists":true}}, {"command.aggregate":{"$exists":true}},
        {"command.getMore":{"$exists":true}}
    ]}})
    .await
    .unwrap();
    for (_, query, _) in paths {
        let url = server
            .url
            .join(&format!("/api/v1/problems?{query}"))
            .unwrap();
        client
            .get(url)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .bytes()
            .await
            .unwrap();
    }
    db.run_command(doc! {"profile":0}).await.unwrap();
    let reads: Vec<_> = db
        .collection::<Document>("system.profile")
        .find(doc! {})
        .projection(
            doc! {"_id":0,"command.find":1,"command.aggregate":1,"command.getMore":1,
            "planSummary":1,"docsExamined":1,"keysExamined":1,"hasSortStage":1},
        )
        .sort(doc! {"$natural":1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    for ((name, _, _), read) in paths.iter().zip(&reads) {
        println!("catalog_scale route={name} profile={read}");
    }

    let mut filter = problems::ready();
    filter.insert("repository.id", "5432");
    let explain = db
        .run_command(
            doc! {"explain":{"find":"proofProblems","filter":filter,"limit":2},
            "verbosity":"executionStats"},
        )
        .await
        .unwrap();
    let stats = explain.get_document("executionStats").unwrap();
    let numeric = |key| {
        stats
            .get(key)
            .and_then(|value| value.as_i64().or_else(|| value.as_i32().map(i64::from)))
            .unwrap()
    };
    let examined = numeric("totalDocsExamined");
    let keys = numeric("totalKeysExamined");
    println!(
        "catalog_scale repository_lookup docs={examined} keys={keys} returned={}",
        numeric("nReturned")
    );
    server.task.abort();
    assert!((&mut server.task).await.unwrap_err().is_cancelled());
    db.drop().await.unwrap();

    assert_eq!(reads.len(), paths.len(), "{reads:?}");
    for ((name, _, _), read) in paths.iter().zip(&reads) {
        assert_eq!(
            read.get_document("command").unwrap().get_str("find").ok(),
            Some("proofProblems"),
            "{name}: {read}"
        );
        assert!(
            read.get_str("planSummary").unwrap().contains("IXSCAN"),
            "{name}: {read}"
        );
    }
    assert_eq!(numeric("nReturned"), 1);
    assert!(
        keys > 0 && examined <= 2,
        "repository lookup docs={examined}, keys={keys}"
    );
    for (name, p95) in p95s {
        assert!(p95 < Duration::from_millis(100), "{name}: p95={p95:?}");
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn honors_mixed_readers_keep_warm_indexes_during_unrelated_writes() {
    use crate::test_http::public_stats::Replica;
    use futures_util::future::join_all;
    use std::time::Instant;

    const READERS: u64 = 24;
    const ROUNDS: u64 = 8;
    let (env, db) = mongo_fixture().await;
    seed_proofs(&db).await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.leaderboard.wait_for_startup().await;
    app.store.initialize_catalog_indexes().await.unwrap();
    honors_projection::initialize_index(&app.store)
        .await
        .unwrap();
    // A scheduled reconciliation legitimately expires the previous publication.
    // Start after the boundary if the 30-second cache window would cross it.
    let now = DateTime::now().timestamp_millis();
    let remaining = snapshots::WINDOW_MS - now.rem_euclid(snapshots::WINDOW_MS);
    if remaining < 30_000 {
        tokio::time::sleep(Duration::from_millis(remaining as u64 + 1)).await;
    }
    assert_eq!(
        app.store
            .honors_projection
            .rebuild(&app.store)
            .await
            .unwrap(),
        4
    );
    let replica = Replica::without_subscriber(app.clone()).await;
    let authors = [("42", 3), ("43", 1)];
    let read_profile = |(author, accepted)| {
        let replica = &replica;
        async move {
            let profile = replica
                .request(
                    M::GET,
                    &format!("{PROFILE}/{author}"),
                    &HeaderMap::new(),
                    Value::Null,
                    200,
                )
                .await;
            assert_eq!(profile["githubId"], author);
            assert_eq!(profile["summary"]["acceptedSolutions"], accepted);
        }
    };

    // Limit the profiler to the expensive operations counted below. Per-page
    // metadata reads and cheap revision lookups would fill its capped buffer.
    let mut full_catalog = problems::ready();
    full_catalog.insert("acceptedSolution.proofId", doc! {"$type": "objectId"});
    let catalog_scan = doc! {"command.find":"proofProblems", "command.filter":{"$eq":full_catalog}};
    let board_rows = doc! {"command.find":"honorsAcceptedSolutions", "command.filter.githubId":{"$type":"object"}};
    let receipt_load = doc! {"command.find":"proofRecords", "command.projection.pullRequestNumber":1,
    "command.filter":{"$in":[{"author.githubId":"42"},{"author.githubId":"43"}]}};
    db.run_command(
        doc! {"profile":2, "filter":{"$or":[&receipt_load, &board_rows, &catalog_scan]}},
    )
    .await
    .unwrap();
    let profile = db.collection::<Document>("system.profile");

    // Calibrate the two source-query counters and warm both positive entries.
    proofs::project_catalog(&app.store, true).await.unwrap();
    for author in authors {
        read_profile(author).await;
    }
    assert_eq!(
        profile.count_documents(receipt_load.clone()).await.unwrap(),
        2
    );
    assert_eq!(
        profile.count_documents(catalog_scan.clone()).await.unwrap(),
        1
    );
    let initial_boards = profile.count_documents(board_rows.clone()).await.unwrap();

    let votes = db.collection::<Document>("proofProblemVotes");
    let started = Instant::now();
    for round in 0..ROUNDS {
        votes
            .insert_one(doc! {"problemId": FORMAL, "voter": format!("before-{round}")})
            .await
            .unwrap();
        let profiles = join_all((0..READERS).map(|i| read_profile(authors[i as usize % 2])));
        let ((), saved, _) = tokio::join!(
            async {
                let bytes = leaderboard::build_shared(&app).await.unwrap();
                let board: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(board["totals"]["acceptedSolutions"], 4);
            },
            votes.insert_one(doc! {"problemId": FORMAL, "voter": format!("during-{round}")}),
            profiles,
        );
        saved.unwrap();
    }
    let elapsed = started.elapsed();
    db.run_command(doc! {"profile":0}).await.unwrap();
    let profile_misses = profile.count_documents(receipt_load).await.unwrap() - 2;
    let materialized = profile.count_documents(board_rows).await.unwrap() - initial_boards;
    let source_scans = profile.count_documents(catalog_scan).await.unwrap() - 1;
    let requests = ROUNDS * READERS;
    println!(
        "honors_mixed readers={READERS} profiles={requests} profile_loads={profile_misses} \
         board_refreshes={ROUNDS} board_projection_reads={materialized} board_source_scans={source_scans} \
         vote_writes={} elapsed_ms={:.3}", ROUNDS * 2, elapsed.as_secs_f64() * 1000.0
    );
    replica.stop().await;
    db.drop().await.unwrap();
    assert_eq!(profile_misses, 0, "warmed author indexes were reloaded");
    assert_eq!(
        materialized, ROUNDS,
        "each refresh must read the accepted-solution view"
    );
    assert_eq!(
        source_scans, 0,
        "a refresh fell back to the full source catalog"
    );
}
