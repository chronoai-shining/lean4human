use super::*;
use crate::test_http::{call, expect};

#[path = "publisher_auth.rs"]
mod publisher_auth;

const PROBLEMS: &str = "/api/v1/admin/problems";

#[test]
fn formula_syntax_in_plain_display_text() {
    use crate::repository_policy::contains_display_formula;
    let recognizes = |text: &str| contains_display_formula(&text.chars().collect::<Vec<_>>());
    for formula in [
        r"第 II 节的全局酉共轭 $U\rho U^\dagger$。",
        r"\(x\)",
        r"\[x\]",
        "$2$",
        "$数$学",
        r"\sqrt{2}",
        "T_m",
        "x^2",
        "∫",
        "x≤2",
        "x∈S",
        "ρ⊗ρ",
        "ℂ",
        "𝑥",
        "2×4",
        "2÷3",
        "x²",
        "37³",
        "p²q³",
        "x⁻¹",
        "A₃(12n+7)",
        "x  +\ty",
        "3 * 4",
        "n-1",
        "x-y",
        "α-z",
        "α - z-relative",
        "α-z-r",
        "n-1-dimensional",
        "α-z-relative entropy at z = 1",
        "$α-z$-relative",
        "x / y",
        "2 / 3",
        "x₁+y₂",
        "f(x)",
        "φ(n)",
        "a · b",
    ] {
        assert!(recognizes(formula), "accepted formula {formula:?}");
    }
    for prose in [
        "",
        "A164660, C² functions, cm², F₂, PSL₂(7), U₂,₄, Sₙ, θ₃",
        "Prize amounts from $5 to $10",
        "$数.学",
        "C++ and p-adic methods",
        "Quantifying coherence of quantum channels based on the generalized α-z-relative Rényi entropy",
        "The p-q-Laplacian",
        "A/B testing in the source file covering_theorem.lean",
        "URL query punctuation + & = # ? %",
        "Physica Scripta 101 (2026), 315210, DOI 10.1088/1402-4896/ae9148",
        "arXiv:2603.20717v1 (2026-03-21), §§ I–II, pp. 12-15",
        "10.1007/s13226-020-0433-5, DOI 10.1007/978-3-032-13992-4_5",
        "See L4H-20261208-020608-C998-Example and D5/S3/Combinatorics/Graphs.",
        "DOI 10.1016/0022-247X(92)90261-B. Erwin Miña-Díaz",
        "Source at https://example.org/a_b?q=1#page=3 (2026).",
        "作者为约翰·史密斯，详见第 3 页，定义 1。",
        "first and/or second edition",
    ] {
        assert!(!recognizes(prose), "rejected prose {prose:?}");
    }
}

fn form_tag(key: &str) -> Value {
    json!({"category":"form","key":key,"en":key,"zh":"原文表述"})
}

fn fixture(title: &str) -> Value {
    json!({
        "title": title,
        "statement": "$d(t_1+t_2)=d(t_1)+d(t_2)$ at fixed velocity.",
        "source": "Original formulation.\n",
        "assumptions": "Fixed velocity.",
        "translations": {"zh":{"title":"匀速位移","statement":"匀速运动的位移对时间可加。"}},
        "targetRegistration": {
            "kind":"written-result","authors":["Example author"],"locator":"Original statement",
            "priorCredit":"The example applies distributivity of multiplication over addition.",
            "value":{"en":"It gives the displacement over two successive intervals.","zh":"它给出两个连续时间段的总位移。"}
        },
        "leanStatement": "import Mathlib\n\ndef wishpool_target_prop : Prop :=\n  ∀ v t₁ t₂ : Int, v * (t₁ + t₂) = v * t₁ + v * t₂\n",
        "subjects": [" Physics ", "数学", "Physics"],
        "references": [
            {"citation": "arXiv:2401.12345v2", "url": "https://arxiv.org/abs/2401.12345v2", "locator": "Thm. 2"},
            {"citation": "Shannon, 1948", "locator": "§ 3"}
        ],
    })
}

#[path = "paper_execution.rs"]
mod paper_execution;

const IDENTITY_ARGUMENT: &str = "Every natural number has the same value after adding zero on the right; this includes zero itself.";

fn review_evidence(excerpt: &str) -> Value {
    let argument = IDENTITY_ARGUMENT;
    let notes = json!({"motivation":argument,"credit":argument,"contribution":argument});
    json!({

        "proposal":{"review_scope":{"domains":argument,"boundary_cases":argument,"nonvacuity":argument,"dependencies":argument,
            "correspondence":{"source_statement":argument,"definitions":argument,"hypotheses":argument,"conclusion":argument,"correspondence":argument,"scope":argument}},
            "reading":{"en":notes,"zh":{"motivation":"这个表示式可以检验自然数加零的恒等式，包括零这个边界值。","credit":"这是自然数加法的标准恒等式，来自本例给出的原始题面。","contribution":"它给出任意自然数与右侧零相加的确切计算结果。"}},
            "clauses":[{"id":"identity","excerpt":excerpt,"lean_fragment":"∀ n : Nat, n + 0 = n"}]},
        "audit":{"disposition":"supported", "source_completeness_argument":format!("{argument} {argument}"),
            "clauses":[{"clause":"identity","verdict":"matches","quantifiers":argument,"definitions":argument,"hypotheses":argument,
                "conclusion":argument,"boundary_cases":argument,"nonvacuity":argument,"dependencies":argument,"scope_and_credit":argument}]}
    })
}

// Run the router in its own task, as a server would. The publication scenario
// can then wait without adding its full stack frame to the handler's call stack.
async fn admin_request(
    app: &App,
    method: M,
    path: &str,
    headers: &HeaderMap,
    body: Value,
    status: u16,
) -> Value {
    let app = app.clone();
    let path = path.to_owned();
    let headers = headers.clone();
    tokio::spawn(async move { expect(&app, method, &path, &headers, body, status).await })
        .await
        .unwrap()
}

async fn verify_pending_publishers(app: &App) {
    let app = app.clone();
    tokio::spawn(async move {
        app.problem_provisioner
            .verify_pending_publishers(&app)
            .await
    })
    .await
    .unwrap()
    .unwrap();
}

async fn publish_revision(a: &App, h: &HeaderMap, path: &str, revision: i64, status: u16) -> Value {
    admin_request(a, M::POST, path, h, json!({"revision": revision}), status).await
}

fn enable_proxy(env: &mut Settings) {
    env.extend(
        [
            ("NYXID_SERVICE_ID", "service"),
            ("NYXID_JWT_ISSUER", "https://id.example"),
            ("NYXID_JWKS_URL", "https://id.example/keys"),
            ("NYXID_JWT_AUDIENCE", "portal"),
        ]
        .map(|(key, value)| (key.into(), value.into())),
    );
}

fn agent(subject: &str, delegation: Option<&str>) -> HeaderMap {
    agent_with_claims(subject, delegation, json!({}))
}

fn agent_with_claims(subject: &str, delegation: Option<&str>, extra: Value) -> HeaderMap {
    let mut claims = json!({
        "iss":"https://id.example","aud":"portal","sub":subject,"nyx_service_id":"service",
        "iat":now(),"exp":now()+60,"jti":ObjectId::new().to_hex()
    });
    claims
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let mut h = HeaderMap::new();
    h.insert("x-nyxid-identity-token", signed(&claims).parse().unwrap());
    if let Some(token) = delegation {
        h.insert("x-nyxid-delegation-token", token.parse().unwrap());
    }
    h
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn existing_tag_keys_are_persisted_once_with_their_aliases_and_frozen_inputs() {
    use crate::publishing::migrate_tag_keys;
    let (env, db) = mongo_fixture().await;
    let records = db.collection::<mongodb::bson::Document>("proofProblems");
    let frozen = doc! {"statement":"原式", "leanStatement":"def p : Prop := True"};
    let raw = doc! {"_id":"raw", "revision":4_i64, "stage":"draft", "subjects":["算法","物理学","陌生主题"],
    "translations":{"zh":{"title":"科学"}}, "frozen": &frozen};
    let native = doc! {"_id":"native","stage":"draft","tags":[
    {"key":"integration-pilot","category":"form","en":"Other","zh":"另一项"},
    {"key":"集成试点","category":"collection","en":"Integration pilot","zh":"集成试点"},
    {"key":"其他","category":"subject","en":"Example","zh":"其他"},
    {"key":"别的","category":"subject","en":"Example","zh":"别的"},
    {"key":"proved","category":"status","en":"Forged","zh":"伪造"}]};
    let alternative_translation = doc! {"_id":"translated", "subjects":["陌生主题"],
    "translations":{"en":{"subjects":[{"key":"陌生主题","label":"Another English name"}]}}};
    let malformed = doc! {"_id":"malformed", "stage":"draft", "subjects":false};
    records
        .insert_many([
            malformed.clone(),
            raw,
            native,
            alternative_translation,
            doc! {"_id":"empty","stage":"draft"},
        ])
        .await
        .unwrap();
    let app = Application::new(defaults(), &env).await.unwrap();
    // Two application replicas can initialize the same collection together.
    let (a, b) = tokio::join!(
        app.public_problems.tagged_collection(&app.store),
        migrate_tag_keys(&records)
    );
    a.unwrap();
    b.unwrap();
    let raw = records.find_one(doc! {"_id":"raw"}).await.unwrap().unwrap();
    let native = records
        .find_one(doc! {"_id":"native"})
        .await
        .unwrap()
        .unwrap();
    let tags = |row: &mongodb::bson::Document| -> Vec<crate::tags::Tag> {
        mongodb::bson::deserialize_from_bson(row["tags"].clone()).unwrap()
    };
    let raw_tags = tags(&raw);
    assert_eq!(raw_tags[0].key, "algorithms");
    assert_eq!(raw_tags[0].en, "Algorithms");
    assert_eq!(raw_tags[1].key, "physics");
    let translated = records
        .find_one(doc! {"_id":"translated"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw_tags[2].key, tags(&translated)[0].key);
    assert!(raw_tags[2].key.starts_with("legacy-"));
    assert_eq!(raw_tags[2].zh, "陌生主题");
    assert_eq!(raw.get_document("frozen").unwrap(), &frozen);
    assert_eq!(raw.get_i64("revision").unwrap(), 4);
    assert_eq!(raw.get_array("tagKeyAliases").unwrap().len(), 3);
    let native_tags = tags(&native);
    assert!(native_tags.iter().all(|tag| tag.category.is_editorial()));
    assert_ne!(native_tags[0].key, native_tags[1].key);
    assert_ne!(native_tags[2].key, native_tags[3].key);
    assert_eq!(native.get_array("tagKeyAliases").unwrap().len(), 3);
    assert!(records
        .find_one(doc! {"_id":"empty","tags":[]})
        .await
        .unwrap()
        .is_some());
    let rerun = migrate_tag_keys(&records).await.unwrap();
    assert_eq!(rerun, 0);
    // The original publisher's issue counter can outlive its last code reference.
    app.store
        .db
        .create_collection("proofCounters")
        .await
        .unwrap();
    let receipt = app
        .store
        .tag_migration_receipt(&records, rerun)
        .await
        .unwrap();
    assert_eq!(receipt["updatedProblems"], 0);
    assert_eq!(receipt["pendingProblems"], 1);
    let mut recorded = records
        .find_one(doc! {"_id":"malformed"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        recorded.remove("tagMigrationError"),
        Some("invalid_problem_data".into())
    );
    assert_eq!(recorded, malformed);
    records
        .update_one(
            doc! {"_id":"malformed"},
            doc! {"$set":{"subjects":["算法"]}},
        )
        .await
        .unwrap();
    let next_replica = problems::PublicProblems::default();
    next_replica.tagged_collection(&app.store).await.unwrap();
    let repaired = records
        .find_one(doc! {"_id":"malformed"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tags(&repaired)[0].key, "algorithms");
    assert!(!repaired.contains_key("tagMigrationError"));
    assert_eq!(migrate_tag_keys(&records).await.unwrap(), 0);
    records
        .insert_many((0..65).map(|i| {
            doc! {
                "_id":format!("pending-{i}"), "subjects":["算法"], "frozen":&frozen
            }
        }))
        .await
        .unwrap();
    let (first, second) = tokio::join!(migrate_tag_keys(&records), migrate_tag_keys(&records));
    assert_eq!(first.unwrap() + second.unwrap(), 65);
    assert_eq!(migrate_tag_keys(&records).await.unwrap(), 0);
    assert_eq!(
        records
            .count_documents(doc! {
                "_id":{"$regex":"^pending-"}, "frozen":&frozen, "tags.key":"algorithms"
            })
            .await
            .unwrap(),
        65
    );
    assert_eq!(
        app.store.tag_migration_receipt(&records, 0).await.unwrap()["pendingProblems"],
        0
    );
    assert!(receipt["collections"]
        .as_array()
        .unwrap()
        .contains(&json!("proofCounters")));
    assert_eq!(
        records.find_one(doc! {"_id":"raw"}).await.unwrap().unwrap(),
        raw
    );
    assert_eq!(
        records
            .find_one(doc! {"_id":"native"})
            .await
            .unwrap()
            .unwrap(),
        native
    );
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn publishing_checks_live_role_and_persists_one_frozen_publication_per_draft() {
    let role = Arc::new(Mutex::new(Some("admin")));
    let routes = Router::new()
        .route(
            "/oauth/userinfo",
            get(|headers: HeaderMap| async move {
                let subject = match headers["authorization"].to_str().unwrap() {
                    "Bearer test-publisher" => "publisher-user",
                    "Bearer test-other-admin" => "other-user",
                    _ => panic!("unexpected organization test credential"),
                };
                Json(json!({"sub": subject}))
            }),
        )
        .route(
            "/api/v1/orgs/other/authorization",
            get(|| async { Json(json!({"id": "other", "your_role": "admin"})) }),
        )
        .route(
            "/api/v1/orgs/publisher/authorization",
            get({
                let role = role.clone();
                move |headers: HeaderMap| {
                    let role = *role.lock().unwrap();
                    async move {
                        if headers["authorization"] == "Bearer test-other-admin" || role.is_none() {
                            return StatusCode::FORBIDDEN.into_response();
                        }
                        Json(json!({"id": "publisher", "your_role": role})).into_response()
                    }
                }
            }),
        );
    let srv = MockServer::start(routes).await;

    let mut env = settings();
    env.insert(
        "MONGODB_URI".into(),
        std::env::var("TEST_MONGODB_URI").unwrap(),
    );
    env.insert(
        "MONGODB_DATABASE".into(),
        format!("rust_publishing_test_{}", ObjectId::new()),
    );
    env.insert(
        "NYXID_OAUTH_DISCOVERY_URL".into(),
        "https://identity.example/.well-known/openid-configuration".into(),
    );
    env.insert("L4H_PUBLISHER_ORG_ID".into(), "publisher".into());
    let connect = || async {
        let mut app = Application::new(defaults(), &env).await.unwrap();
        Arc::get_mut(&mut app).unwrap().org_base = srv.url.clone();
        app
    };
    let app = connect().await;
    let b = app.browser.as_ref().unwrap();
    let expires = now() + 600;
    for (subject, id, token) in [
        ("publisher-user", "grant1", "test-publisher"),
        ("other-user", "grant2", "test-other-admin"),
    ] {
        app.store
            .grants()
            .await
            .unwrap()
            .insert_one(doc! {
                "_id": id, "subject": subject,
                "ciphertext": b.seal(&format!("grant:{subject}:{id}"), token, expires),
                "expiresAt": DateTime::from_millis(expires as i64 * 1000)
            })
            .await
            .unwrap();
    }
    let mut headers = browser(&app, "publisher-user", Some("grant1".into()));
    headers.insert(
        "x-chrono-expected-subject",
        "publisher-user".parse().unwrap(),
    );
    // Fixed IDs keep the order independent of when the drafts were inserted.
    let draft_id = |n: u8| ObjectId::from_bytes([n; 12]);
    let drafts = (1..=21).map(|n| doc! {"_id": draft_id(n), "stage": "draft", "title": "Draft"});
    app.store
        .problems()
        .await
        .unwrap()
        .insert_many(drafts)
        .await
        .unwrap();
    let first = expect(&app, M::GET, PROBLEMS, &headers, Value::Null, 200).await;
    let rows = first["problems"].as_array().unwrap();
    assert_eq!(rows.len(), 20);
    assert_eq!(rows[0]["id"], draft_id(21).to_hex());
    let cursor = first["nextCursor"].as_str().unwrap();
    assert_eq!(cursor, draft_id(2).to_hex());
    assert_eq!(rows[19]["id"], cursor);
    let second = expect(
        &app,
        M::GET,
        &format!("{PROBLEMS}?before={cursor}"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(second["problems"].as_array().unwrap().len(), 1);
    assert_eq!(second["problems"][0]["id"], draft_id(1).to_hex());
    assert_eq!(second["nextCursor"], Value::Null);

    let other = browser(&app, "other-user", Some("grant2".into()));
    expect(
        &app,
        M::POST,
        PROBLEMS,
        &other,
        fixture("Unauthorized"),
        403,
    )
    .await;
    *role.lock().unwrap() = Some("member");
    expect(
        &app,
        M::POST,
        PROBLEMS,
        &headers,
        fixture("Unauthorized"),
        403,
    )
    .await;
    let mut wrong_origin = headers.clone();
    wrong_origin.insert("origin", "https://other.example".parse().unwrap());
    *role.lock().unwrap() = Some("admin");
    expect(
        &app,
        M::POST,
        PROBLEMS,
        &wrong_origin,
        fixture("Unauthorized"),
        403,
    )
    .await;
    let mut wrong_subject = headers.clone();
    wrong_subject.insert("x-chrono-expected-subject", "other-user".parse().unwrap());
    expect(
        &app,
        M::POST,
        PROBLEMS,
        &wrong_subject,
        fixture("Wrong account"),
        409,
    )
    .await;
    let mut proxy = headers.clone();
    proxy.insert(
        "x-nyxid-identity-token",
        "not-a-browser-session".parse().unwrap(),
    );
    assert_eq!(
        expect(&app, M::POST, PROBLEMS, &proxy, fixture("Proxy"), 503).await,
        json!({"error": "identity_not_configured"})
    );

    for (category, key) in [
        ("status", "proved"),
        ("background", "open-as-of"),
        ("contribution", "open-resolution"),
    ] {
        let mut forged = fixture("Metadata cannot establish a result");
        forged["tags"] = json!([{"key":key,"category":category,"en":"Forged","zh":"伪造"}]);
        let err = expect(&app, M::POST, PROBLEMS, &headers, forged, 400).await;
        assert_eq!(err["error"], "computed_tag_is_read_only");
    }
    let mut forged = fixture("Override");
    forged["problemId"] = json!("L4H-20261201-235959-CDEF-Override");
    expect(&app, M::POST, PROBLEMS, &headers, forged, 400).await;
    let mut unsafe_reference = fixture("Reference");
    unsafe_reference["references"][0]["url"] = json!("javascript:alert(1)");
    expect(&app, M::POST, PROBLEMS, &headers, unsafe_reference, 400).await;
    for translations in [
        json!({}),
        json!({"en":{"subjects":[{"key":"范畴论","label":"Category theory"}]}}),
        json!({"zh":{"subjects":[{"key":"范畴论","label":"范畴论"}]}}),
    ] {
        let rejected = expect(
            &app,
            M::POST,
            PROBLEMS,
            &headers,
            json!({"subjects":["范畴论"],"translations":translations}),
            400,
        )
        .await;
        assert_eq!(rejected["error"], "bilingual_subject_names_required");
    }
    for (subjects, en, zh, error) in [
        (
            json!(["一", "二"]),
            json!([{"key":"一","label":"Field"}, {"key":"二","label":"Field"}]),
            json!([{"key":"一","label":"甲"},{"key":"二","label":"乙"}]),
            "duplicate_tag_key",
        ),
        (
            json!(["专题一"]),
            json!([{"key":"专题一","label":"A/B"}]),
            json!([{"key":"专题一","label":"专题一"}]),
            "explicit_tag_key_required",
        ),
    ] {
        let result = expect(
            &app,
            M::POST,
            PROBLEMS,
            &headers,
            json!({"subjects":subjects,
            "translations":{"en":{"subjects":en},"zh":{"subjects":zh}}}),
            400,
        )
        .await;
        assert_eq!(result["error"], error);
    }
    let bilingual = expect(
        &app,
        M::POST,
        PROBLEMS,
        &headers,
        json!({
            "subjects":["范畴论"],
            "translations":{"en":{"subjects":[{"key":"范畴论","label":"Category theory"}]},
                            "zh":{"subjects":[{"key":"范畴论","label":"范畴论"}]}}
        }),
        201,
    )
    .await;
    let category_theory = json!([{"key":"category-theory","category":"subject","en":"Category theory","zh":"范畴论"}]);
    assert_eq!(bilingual["content"]["tags"], category_theory);
    let legacy_path = format!("{PROBLEMS}/{}", bilingual["id"].as_str().unwrap());
    let saved = expect(
        &app,
        M::PUT,
        &legacy_path,
        &headers,
        json!({
            "revision":1,"content":{"subjects":["范畴论"]}
        }),
        200,
    )
    .await;
    assert_eq!(saved["content"]["tags"], category_theory);
    let collection = app.store.problems().await.unwrap();
    collection.update_one(doc!{"_id":ObjectId::parse_str(bilingual["id"].as_str().unwrap()).unwrap()},
        doc!{"$unset":{"tags":"","tagKeyAliases":"","translations":""}, "$set":{"subjects":["一个已保存的旧主题"]}}
    ).await.unwrap();
    let preserved = expect(
        &app,
        M::PUT,
        &legacy_path,
        &headers,
        json!({
            "revision":2,"content":{"subjects":["一个已保存的旧主题"]}
        }),
        200,
    )
    .await;
    assert_eq!(preserved["content"]["tags"][0]["zh"], "一个已保存的旧主题");
    assert!(preserved["content"]["tags"][0]["key"]
        .as_str()
        .unwrap()
        .starts_with("legacy-"));
    let paper =
        json!({"key": "paper", "category": "source", "en": "Research paper", "zh": "研究论文"});
    for tags in [
        Value::Null,
        json!([{"key":"算法","category":"subject","en":"Algorithms","zh":"算法"}]),
        json!([{"key":"Paper Title","category":"source","en":"Paper","zh":"论文"}]),
        json!([{"key":"paper","category":"source","en":"Research paper"}]),
        json!([{"key":"paper","category":"source","en":" ","zh":"研究论文"}]),
        json!([{"key":"paper","category":"publication","en":"Paper","zh":"论文"}]),
        json!([{"key":"x".repeat(193),"category":"source","en":"Paper","zh":"论文"}]),
        json!([paper, {"key":" paper ","category":"form","en":"Paper","zh":"论文"}]),
        json!((0..33)
            .map(|index| json!({"key":index.to_string(),"category":"subject","en":"A","zh":"甲"}))
            .collect::<Vec<_>>()),
    ] {
        expect(&app, M::POST, PROBLEMS, &headers, json!({"tags":tags}), 400).await;
    }
    let algebra = json!({"key":"algebra","category":"subject","en":"Algebra","zh":"代数"});
    let created = expect(
        &app,
        M::POST,
        PROBLEMS,
        &headers,
        json!({"tags":[paper, algebra]}),
        201,
    )
    .await;
    assert_eq!(created["content"]["tags"], json!([paper, algebra]));
    assert_eq!(
        created["preview"]["tags"],
        json!(["Research paper", "Algebra"])
    );
    let draft_path = format!("{PROBLEMS}/{}", created["id"].as_str().unwrap());
    let legacy_save = expect(
        &app,
        M::PUT,
        &draft_path,
        &headers,
        json!({
            "revision":1, "content":{"title":"Legacy edit","subjects":["集成试点", "paper", "algebra"]}
        }),
        200,
    )
    .await;
    assert_eq!(
        legacy_save["content"]["tags"],
        json!([
            {"key":"integration-pilot","category":"collection","en":"Integration pilot","zh":"集成试点"}, paper, algebra
        ])
    );
    let zh = expect(
        &app,
        M::GET,
        &format!("{draft_path}?locale=zh"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(
        zh["preview"]["tags"],
        json!(["集成试点", "研究论文", "代数"])
    );

    let incomplete = expect(
        &app,
        M::POST,
        PROBLEMS,
        &headers,
        json!({"title": "Incomplete draft"}),
        201,
    )
    .await;
    let incomplete_path = format!("{PROBLEMS}/{}/publish", incomplete["id"].as_str().unwrap());
    let rejection = publish_revision(&app, &headers, &incomplete_path, 1, 400).await;
    assert_eq!(rejection["error"], "incomplete_target_registration");
    for field in [
        "statement",
        "leanStatement",
        "source",
        "assumptions",
        "targetRegistration.authors",
        "translations.zh.statement",
    ] {
        assert!(
            rejection["fields"]
                .as_array()
                .unwrap()
                .contains(&json!(field)),
            "{field}"
        );
    }
    let still_draft = expect(
        &app,
        M::GET,
        incomplete_path.strip_suffix("/publish").unwrap(),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(still_draft["stage"], "draft");
    assert!(still_draft["problemId"].is_null());

    let editable = expect(
        &app,
        M::POST,
        PROBLEMS,
        &headers,
        fixture("Missing form"),
        201,
    )
    .await;
    let editable_path = format!("{PROBLEMS}/{}", editable["id"].as_str().unwrap());
    let missing_form =
        publish_revision(&app, &headers, &format!("{editable_path}/publish"), 1, 400).await;
    assert_eq!(missing_form["error"], "source_form_required");
    let saved = expect(&app, M::GET, &editable_path, &headers, Value::Null, 200).await;
    assert!(saved["problemId"].is_null());
    assert_eq!(saved["revision"], 1);

    for slug in [
        "Ends--WithDash".to_owned(),
        "Ends-With-Dash".to_owned(),
        "lowercase".to_owned(),
        "X".repeat(64),
    ] {
        let mut content = fixture("Invalid phrase");
        content["statementSlug"] = json!(slug);
        let bad = expect(&app, M::POST, PROBLEMS, &headers, content, 400).await;
        assert_eq!(bad["error"], "invalid_statement_slug");
    }
    let mut localized = fixture("局部命题");
    let missing = expect(&app, M::POST, PROBLEMS, &headers, localized.clone(), 201).await;
    assert!(missing["problemIdPreview"].is_null());
    let missing_path = format!("{PROBLEMS}/{}", missing["id"].as_str().unwrap());
    let error = publish_revision(&app, &headers, &format!("{missing_path}/publish"), 1, 400).await;
    assert_eq!(error["error"], "statement_slug_required");
    localized["statementSlug"] = json!("LocalizedProposition");
    localized["subjects"] = json!(["$数.学", "Physics", "Topology"]);
    localized["translations"] = json!({
        "en": {"title": "Local proposition", "source": "English source", "subjects": [{"key": "$数.学", "label": "Mathematical foundations"}, {"key":"Topology","label":"Topology"}]},
        "zh": {"title": "局部命题中译名", "statement": "局部命题的陈述", "subjects": [{"key": "Physics", "label": "物理学"}, {"key":"Topology","label":"拓扑学"}, {"key":"$数.学","label":"数学基础"}]}
    });
    localized["references"][0]["translations"] = json!({
        "en": {"citation": "An example paper"},
        "zh": {"locator": "定理二"}
    });
    localized["references"][1]
        .as_object_mut()
        .unwrap()
        .remove("locator");
    localized["references"][1]["translations"] = json!({"zh": {"locator": "第 3 节"}});
    for bad in [
        json!({"unregistered": {"title": "Invalid locale"}}),
        json!({"zh": {"leanStatement": "True"}}),
        json!({"en": {"title": "x".repeat(321)}}),
        json!({"en": {"subjects": [{"key": "Missing", "label": "Math"}]}}),
        json!({"en": {"subjects": [{"key": "Physics", "label": "A"}, {"key": " Physics ", "label": "B"}]}}),
        json!({"en": {"subjects": [{"key": "Physics", "label": " "}]}}),
    ] {
        let mut invalid_content = localized.clone();
        invalid_content["translations"] = bad;
        expect(
            &app,
            M::PUT,
            &missing_path,
            &headers,
            json!({"revision": 1, "content": invalid_content}),
            400,
        )
        .await;
    }
    for bad in [
        json!({"xx": {"locator": "p. 1"}}),
        json!({"en": {"url": "https://example.org"}}),
        json!({"zh": {"locator": "例".repeat(171)}}),
    ] {
        let mut invalid_content = localized.clone();
        invalid_content["references"][0]["translations"] = bad;
        expect(
            &app,
            M::PUT,
            &missing_path,
            &headers,
            json!({"revision": 1, "content": invalid_content}),
            400,
        )
        .await;
    }
    let with_phrase = expect(
        &app,
        M::PUT,
        &missing_path,
        &headers,
        json!({"revision": 1, "content": localized}),
        200,
    )
    .await;
    assert_eq!(
        with_phrase["content"]["translations"],
        localized["translations"]
    );
    assert!(with_phrase["problemIdPreview"]
        .as_str()
        .unwrap()
        .ends_with("-LocalizedProposition"));
    for (suffix, expected_statement, physics, locator, shannon) in [
        (
            "",
            &localized["statement"],
            "Physics",
            "Thm. 2",
            json!({"citation": "Shannon, 1948"}),
        ),
        (
            "?locale=zh",
            &localized["translations"]["zh"]["statement"],
            "物理学",
            "定理二",
            json!({"citation": "Shannon, 1948", "locator": "第 3 节"}),
        ),
    ] {
        let reopened = expect(
            &app,
            M::GET,
            &format!("{missing_path}{suffix}"),
            &headers,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(reopened["content"], with_phrase["content"]);
        assert_eq!(reopened["title"], reopened["preview"]["title"]);
        assert_eq!(reopened["content"]["title"], "局部命题");
        let summaries = expect(
            &app,
            M::GET,
            &format!("{PROBLEMS}{suffix}"),
            &headers,
            Value::Null,
            200,
        )
        .await;
        let summary = summaries["problems"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == reopened["id"])
            .unwrap();
        assert_eq!(summary["title"], reopened["title"]);
        assert_eq!(
            reopened["preview"],
            json!({
                "title": if suffix.is_empty() { "Local proposition" } else { "局部命题中译名" }, "statement": expected_statement,
                "source": "English source", "assumptions": localized["assumptions"],
                "tags": [if suffix.is_empty() { "Mathematical foundations" } else { "数学基础" }, physics, if suffix.is_empty() { "Topology" } else { "拓扑学" }],
                "subjects": [if suffix.is_empty() { "Mathematical foundations" } else { "数学基础" }, physics, if suffix.is_empty() { "Topology" } else { "拓扑学" }],
                "references": [
                    {"citation": "An example paper", "url": "https://arxiv.org/abs/2401.12345v2", "locator": locator},
                    shannon
                ]
            })
        );
    }
    expect(
        &app,
        M::GET,
        &format!("{missing_path}?locale=unregistered"),
        &headers,
        Value::Null,
        400,
    )
    .await;
    // Imported documents can contain an empty localized field instead of omitting it.
    app.store
        .problems()
        .await
        .unwrap()
        .update_one(
            doc! {"_id": ObjectId::parse_str(missing["id"].as_str().unwrap()).unwrap()},
            doc! {"$set": {"translations.zh.title": ""}},
        )
        .await
        .unwrap();
    for suffix in ["", "?locale=en", "?locale=zh"] {
        let summaries = expect(
            &app,
            M::GET,
            &format!("{PROBLEMS}{suffix}"),
            &headers,
            Value::Null,
            200,
        )
        .await;
        let title = summaries["problems"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == missing["id"])
            .unwrap()
            .get("title")
            .unwrap();
        assert_eq!(title, "Local proposition");
        let detail = expect(
            &app,
            M::GET,
            &format!("{missing_path}{suffix}"),
            &headers,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(detail["preview"]["title"], *title);
        assert_eq!(detail["content"]["title"], "局部命题");
    }
    let reset = expect(
        &app,
        M::PUT,
        &missing_path,
        &headers,
        json!({"revision": 2, "content": fixture("Reset phrase")}),
        200,
    )
    .await;
    assert_eq!(reset["content"]["statementSlug"], "ResetPhrase");
    assert_eq!(
        reset["content"]["translations"],
        json!({"en":{"subjects":[{"key":"数学","label":"Mathematics"}]}, "zh":{"title":"匀速位移","statement":"匀速运动的位移对时间可加。","subjects":[{"key":"Physics","label":"物理学"},{"key":"数学","label":"数学"}]}})
    );
    assert_eq!(
        reset["preview"]["subjects"],
        json!(["Physics", "Mathematics"])
    );
    assert_eq!(
        reset["preview"]["references"],
        reset["content"]["references"]
    );

    // These two drafts share a UTC second and their last four hex characters.
    let first_id = ObjectId::parse_str("6b0f5f7f0123456789a1cdef").unwrap();
    let second_id = ObjectId::parse_str("6b0f5f7f0123456789b2cdef").unwrap();
    let midnight_id = ObjectId::parse_str("6b0f5f800123456789a1cdef").unwrap();
    let collection = app.store.problems().await.unwrap();
    for (id, title, slug, english_title) in [
        (first_id, "Displacement", None, None),
        (
            second_id,
            "排序保持长度",
            None,
            Some("Sorting preserves length"),
        ),
        (midnight_id, "Displacement", Some("displacement"), None),
    ] {
        let mut draft = mongodb::bson::serialize_to_document(&fixture(title)).unwrap();
        draft.extend(doc! {"_id": id, "revision": 1_i64, "stage": "draft",
        "tags":[{"key":"physics","category":"subject","en":"Physics","zh":"物理学"},
                {"key":"mathematics","category":"subject","en":"Mathematics","zh":"数学"},
                {"key":"other","category":"form","en":"Other","zh":"其他"}],
        "tagKeyAliases":[{"category":"subject","key":"physics","alias":"Physics"},
                         {"category":"subject","key":"mathematics","alias":"数学"}]});
        if let Some(slug) = slug {
            draft.insert("statementSlug", slug);
        }
        if let Some(title) = english_title {
            draft
                .get_document_mut("translations")
                .unwrap()
                .insert("en", doc! {"title": title});
        }
        collection.insert_one(draft).await.unwrap();
    }
    let first_path = format!("{PROBLEMS}/{first_id}");
    for title in [
        r"$\int_0^1 T_m$",
        r"\(x\)",
        r"\[x\]",
        r"\alpha",
        "T_m",
        "x^2",
        "∫",
        "x=y",
        "for 0 < p < 1",
        "2×4",
        "x²",
        "A₃(12n+7)",
        "x⁻¹",
        "p²q³",
        "37³",
    ] {
        let error = expect(&app, M::POST, PROBLEMS, &headers, fixture(title), 400).await;
        assert_eq!(error["error"], "formula_in_problem_title");
        assert_eq!(error["path"], "/title");
    }
    let mut translation =
        fixture("A164660, C² functions, cm², F₂, PSL₂(7), U₂,₄, Sₙ, θ₃ – prizes from $5 to $10");
    translation["translations"]["zh"]["title"] = json!("取值为 $2$ 的情形");
    let error = expect(
        &app,
        M::PUT,
        &first_path,
        &headers,
        json!({"revision":1,"content":translation}),
        400,
    )
    .await;
    assert_eq!(error["path"], "/content/translations/zh/title");

    let mut metadata = fixture("Absolute separability of two qutrits");
    metadata["references"][0] = json!({
        "citation":"Wang, Chen and Song (2026)", "locator":"Section II, Definition 1",
        "url":"https://example.org/paper?version=1#page=3",
        "origin":{"proposers":["Source author"],"year":2026},
        "role":"written-proof","contribution":{"kind":"formalized-proof","proofSha":"a".repeat(40),
        "explanation":{"en":"The paper proves the bound.","zh":"原论文证明了这个界。"}},
        "translations":{"zh":{"citation":"原论文","locator":"第 3 页，定义 1"}}
    });
    metadata["translations"]["zh"]["source"] = json!("第 3 页，定义 1。");
    metadata["tags"] = json!([{"key":"physics","category":"subject","en":"Physics","zh":"物理"}]);
    metadata["translations"]["zh"]["subjects"] = json!([{"key":"Physics","label":"物理"}]);
    for path in [
        "/source",
        "/translations/zh/source",
        "/subjects/0",
        "/tags/0/en",
        "/tags/0/zh",
        "/translations/zh/subjects/0/label",
        "/references/0/citation",
        "/references/0/locator",
        "/references/0/translations/zh/citation",
        "/references/0/translations/zh/locator",
        "/references/0/origin/proposers/0",
        "/references/0/contribution/explanation/en",
        "/references/0/contribution/explanation/zh",
        "/targetRegistration/authors/0",
        "/targetRegistration/locator",
        "/targetRegistration/priorCredit",
        "/targetRegistration/value/zh",
    ] {
        let mut request = metadata.clone();
        *request.pointer_mut(path).expect(path) =
            json!(r"第 II 节第 3 页，定义 1。对所有酉共轭 $U\rho U^\dagger$。");
        let rejected = expect(&app, M::POST, PROBLEMS, &headers, request, 400).await;
        assert_eq!(rejected["error"], "formula_in_plain_text", "{path}");
        assert_eq!(rejected["path"], path);
    }

    let first_publish = format!("{first_path}/publish");
    let recover_path = format!("{first_path}/recover");
    let unpublished = expect(&app, M::POST, &recover_path, &headers, Value::Null, 409).await;
    assert_eq!(unpublished["error"], "problem_not_published");
    let second_publish = format!("{PROBLEMS}/{second_id}/publish");
    let translated = expect(
        &app,
        M::GET,
        &format!("{PROBLEMS}/{second_id}?locale=zh"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(translated["content"]["title"], "排序保持长度");
    assert_eq!(
        translated["content"]["statementSlug"],
        "SortingPreservesLength"
    );
    let midnight_path = format!("{PROBLEMS}/{midnight_id}");
    let midnight_publish = format!("{midnight_path}/publish");
    let old_draft = expect(&app, M::GET, &midnight_path, &headers, Value::Null, 200).await;
    assert_eq!(old_draft["content"]["statementSlug"], "displacement");
    assert!(old_draft["problemIdPreview"].is_null());
    let rejected = publish_revision(&app, &headers, &midnight_publish, 1, 400).await;
    assert_eq!(rejected["error"], "invalid_statement_slug");
    let mut corrected = old_draft["content"].clone();
    let rejected = expect(
        &app,
        M::PUT,
        &midnight_path,
        &headers,
        json!({"revision":1,"content":corrected}),
        400,
    )
    .await;
    assert_eq!(rejected["error"], "invalid_statement_slug");
    corrected["statementSlug"] = json!("Displacement");
    let revised_midnight = expect(
        &app,
        M::PUT,
        &midnight_path,
        &headers,
        json!({"revision":1,"content":corrected}),
        200,
    )
    .await;
    assert_eq!(
        revised_midnight["problemIdPreview"],
        "L4H-20261202-000000-CDEF-Displacement"
    );
    let first = expect(&app, M::GET, &first_path, &headers, Value::Null, 200).await;
    assert_eq!(first["stage"], "draft");
    assert!(first.get("number").is_none());
    assert!(first["problemId"].is_null());
    assert_eq!(
        first["problemIdPreview"],
        "L4H-20261201-235959-CDEF-Displacement"
    );
    assert_eq!(first["content"]["subjects"], fixture("")["subjects"]);
    assert_eq!(
        first["content"]["leanStatement"],
        fixture("")["leanStatement"]
    );
    let mut content = fixture("Displacement, revised");
    content["references"][0]["origin"] = json!({"proposers":["First Author"],"year":1910});
    content["assumptions"] = json!("Constant velocity and one dimension.");
    content["statementSlug"] = json!("DisplacementAtConstantVelocity");
    let revised = expect(
        &app,
        M::PUT,
        &first_path,
        &headers,
        json!({"revision": 1, "content": content}),
        200,
    )
    .await;
    assert_eq!(revised["revision"], 2);
    assert_eq!(revised["content"]["subjects"], json!(["Physics", "数学"]));
    assert_eq!(
        revised["problemIdPreview"],
        "L4H-20261201-235959-CDEF-DisplacementAtConstantVelocity"
    );

    publish_revision(&app, &headers, &first_publish, 1, 409).await;
    expect(
        &app,
        M::POST,
        &first_publish,
        &headers,
        json!({"revision": 2, "number": 1}),
        400,
    )
    .await;
    *role.lock().unwrap() = Some("member");
    publish_revision(&app, &headers, &first_publish, 2, 403).await;
    *role.lock().unwrap() = None;
    publish_revision(&app, &headers, &first_publish, 2, 403).await;
    *role.lock().unwrap() = Some("admin");
    let replica = connect().await;
    let (published, duplicate, different, midnight) = tokio::join!(
        publish_revision(&app, &headers, &first_publish, 2, 200),
        publish_revision(&replica, &headers, &first_publish, 2, 200),
        publish_revision(&replica, &headers, &second_publish, 1, 200),
        publish_revision(&replica, &headers, &midnight_publish, 2, 200),
    );
    assert_eq!(published["problemId"], duplicate["problemId"]);
    let first_name = published["problemId"].as_str().unwrap();
    let second_name = different["problemId"].as_str().unwrap();
    assert_eq!(
        different["content"]["translations"]["en"]["subjects"],
        json!([{"key":"数学","label":"Mathematics"}])
    );
    assert!(
        (first_name == "L4H-20261201-235959-CDEF-DisplacementAtConstantVelocity"
            && second_name == "L4H-20261201-235959-B2CDEF-SortingPreservesLength")
            || (first_name == "L4H-20261201-235959-A1CDEF-DisplacementAtConstantVelocity"
                && second_name == "L4H-20261201-235959-CDEF-SortingPreservesLength")
    );
    assert_eq!(
        midnight["problemId"],
        "L4H-20261202-000000-CDEF-Displacement"
    );
    for row in [&published, &different, &midnight] {
        assert!(row["problemIdPreview"].is_null());
    }
    let published = expect(&app, M::GET, &first_path, &headers, Value::Null, 200).await;
    assert_eq!(published["stage"], "failed");
    assert_eq!(
        published["provisioning"]["errorCode"],
        "github_app_not_configured"
    );
    assert_eq!(
        collection
            .count_documents(doc! {"stage": "failed"})
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        collection
            .distinct("problemIdPrefix", doc! {"stage": "failed"})
            .await
            .unwrap()
            .len(),
        3
    );

    let stored = collection
        .find_one(doc! {"_id": first_id})
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.contains_key("number"));
    assert_eq!(stored.get_str("problemId").unwrap(), first_name);
    assert!(!app
        .store
        .db
        .list_collection_names()
        .await
        .unwrap()
        .iter()
        .any(|name| name == "proofCounters"));
    assert_eq!(stored.get_i64("publishedRevision").unwrap(), 2);
    assert_eq!(stored.get_str("publishedBy").unwrap(), "publisher-user");
    let frozen = stored.get_document("frozen").unwrap().clone();
    for key in [
        "title",
        "statement",
        "source",
        "assumptions",
        "leanStatement",
    ] {
        assert_eq!(frozen.get_str(key).unwrap(), revised["content"][key]);
    }
    assert!(!stored.contains_key("repository"));
    assert!(!stored.contains_key("target"));
    let published_refs = stored.get_array("references").unwrap();
    assert_eq!(published_refs.len(), 2);
    assert_eq!(
        published_refs[0]
            .as_document()
            .unwrap()
            .get_document("origin")
            .unwrap()
            .get_i32("year")
            .unwrap(),
        1910
    );

    let anonymous = HeaderMap::new();
    let repository = doc! {
        "id": "9007199254740999", "url": format!("https://github.com/lean4human/{first_name}"),
    };
    let target = doc! {"id": "proof", "digest": "digest", "baselineSha": "a".repeat(40), "sourcePath": "Target.lean", "proofPath": "Proof.lean"};
    collection
        .update_one(
            doc! {"_id": first_id},
            doc! {"$set": {"repository": &repository, "target": &target, "stage": "ready"}},
        )
        .await
        .unwrap();
    let meta_path = format!("{first_path}/metadata");
    // A client can omit an existing annotation. Validate the restored value before persistence.
    let reference = published_refs[0].as_document().unwrap();
    collection
        .update_one(
            doc! {"_id":first_id},
            doc! {"$set":{"references.0.origin.proposers":["$x$"]}},
        )
        .await
        .unwrap();
    let inherited = expect(&app, M::PATCH, &meta_path, &headers, json!({
        "revision":2, "title":"Historical attribution", "tags":[form_tag("other")],
        "references":[{"citation":reference.get_str("citation").unwrap(),
            "locator":reference.get_str("locator").unwrap(), "url":reference.get_str("url").unwrap()}]
    }), 400).await;
    assert_eq!(
        inherited["path"], "/references/0/origin/proposers/0",
        "{inherited}"
    );
    let preserved = collection
        .find_one(doc! {"_id":first_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(preserved.get_i64("revision").unwrap(), 2);
    collection
        .update_one(
            doc! {"_id":first_id},
            doc! {"$set":{"references":published_refs.clone()}},
        )
        .await
        .unwrap();

    let receipt = format!("quote_1: bytes 3636..4189 sha256 {}", "a".repeat(64));
    let metadata_error = expect(
        &app,
        M::PATCH,
        &meta_path,
        &headers,
        json!({
            "revision":2, "title":"A164660 (2016)", "tags":[],
            "references":[{"citation":"A164660", "translations":{"zh":{"locator":receipt}}}]
        }),
        400,
    )
    .await;
    assert_eq!(
        metadata_error["path"],
        "/references/0/translations/zh/locator"
    );

    expect(
        &app,
        M::PUT,
        &first_path,
        &headers,
        json!({"revision": 2, "content": fixture("Overwrite")}),
        409,
    )
    .await;
    expect(&app, M::PATCH, &meta_path, &headers, json!({
        "revision": 2, "title": "Overwrite", "subjects": [], "references": [], "leanStatement": "Changed"
    }), 400).await;
    let long_subject = format!("{} + & = # ? %", "A".repeat(180));
    let mut subject_names = vec![long_subject, "Mathematical Physics".to_owned()];
    subject_names.extend(
        "甲乙丙丁戊己庚辛"
            .chars()
            .map(|suffix| format!("{}{suffix}", "学".repeat(63))),
    );
    let field_names = [
        ("Mechanics", "力学"),
        ("Mathematical physics", "数学物理"),
        ("Dynamics", "动力学"),
        ("Statics", "静力学"),
        ("Optics", "光学"),
        ("Acoustics", "声学"),
        ("Electromagnetism", "电磁学"),
        ("Thermodynamics", "热力学"),
        ("Relativity", "相对论"),
        ("Fluid mechanics", "流体力学"),
    ];
    let legacy_labels = |english: bool| {
        subject_names
            .iter()
            .zip(field_names)
            .map(|(key, (en, zh))| json!({"key":key, "label": if english { en } else { zh }}))
            .collect::<Vec<_>>()
    };
    let edited = expect(
        &app,
        M::PATCH,
        &meta_path,
        &headers,
        json!({
            "revision": 2, "title": "Displacement (corrected)", "subjects": subject_names,
            "translations": {
                "en": {"assumptions": "Constant velocity", "subjects":legacy_labels(true)},
                "zh": {"title": "位移", "statement": "位移可相加。", "source": "  ",
                    "subjects": legacy_labels(false)}
            },
            "references": [{"citation": "arXiv:2401.12345v3", "locator": "Thm. 4", "role":"open-as-of", "asOf":"2024-02-29",
                "origin":{"proposers":["Original Author"],"sourceYear":1909},
                "translations": {"zh": {"locator": "定理四"}}}]
        }),
        200,
    )
    .await;
    assert_eq!(edited["problemId"], published["problemId"]);
    assert_eq!(edited["revision"], 3);
    assert_eq!(edited["content"]["source"], revised["content"]["source"]);
    assert_eq!(
        edited["content"]["statementSlug"],
        revised["content"]["statementSlug"]
    );
    assert_eq!(
        edited["content"]["references"][0]["citation"],
        "arXiv:2401.12345v3"
    );
    assert_eq!(edited["content"]["subjects"], json!(subject_names));
    let stored = collection
        .find_one(doc! {"_id": first_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.get_document("frozen").unwrap(), &frozen);
    assert_eq!(stored.get_document("repository").unwrap(), &repository);
    assert_eq!(stored.get_document("target").unwrap(), &target);
    assert_eq!(
        app.store
            .db
            .collection::<mongodb::bson::Document>("proofRecords")
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    drop(app);
    drop(replica);

    let restarted = connect().await;
    assert_eq!(
        publish_revision(&restarted, &headers, &first_publish, 2, 200).await,
        edited
    );
    assert_eq!(
        publish_revision(&restarted, &headers, &second_publish, 1, 200).await,
        different
    );
    publish_revision(&restarted, &headers, &first_publish, 3, 409).await;
    let recovered = expect(
        &restarted,
        M::POST,
        &recover_path,
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(recovered, edited);
    let no_origin = {
        let mut headers = headers.clone();
        headers.remove("origin");
        headers
    };
    expect(
        &restarted,
        M::POST,
        &recover_path,
        &no_origin,
        Value::Null,
        403,
    )
    .await;
    *role.lock().unwrap() = Some("member");
    expect(
        &restarted,
        M::POST,
        &recover_path,
        &headers,
        Value::Null,
        403,
    )
    .await;
    *role.lock().unwrap() = Some("admin");
    let visible = expect(&restarted, M::GET, PROBLEMS, &headers, Value::Null, 200).await;
    let visible = visible["problems"].as_array().unwrap();
    let summary = visible
        .iter()
        .find(|row| row["problemId"] == first_name)
        .unwrap();
    assert!(summary.get("number").is_none());
    let public = expect(
        &restarted,
        M::GET,
        &format!("/api/v1/problems/{first_name}"),
        &anonymous,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(public["problemId"], first_name);
    assert_eq!(public["source"], revised["content"]["source"]);
    assert_eq!(public["references"], edited["preview"]["references"]);
    let attribution =
        json!({"proposers":["Original Author"], "sourceYear":1909, "referenceIndex":0});
    assert_eq!(public["literature"]["origin"], attribution);
    assert_eq!(public["assumptions"], "Constant velocity");
    let detail_url = format!("/api/v1/problems/{first_name}");
    let translated = expect(
        &restarted,
        M::GET,
        &format!("{detail_url}?locale=zh"),
        &anonymous,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(translated["title"], "位移");
    assert_eq!(translated["statement"], "位移可相加。");
    assert_eq!(translated["subjects"][1], "数学物理");
    assert_eq!(
        translated["references"],
        json!([{"citation": "arXiv:2401.12345v3", "locator": "定理四", "role":"open-as-of", "asOf":"2024-02-29"}])
    );
    for field in [
        "problemId",
        "source",
        "assumptions",
        "leanStatement",
        "target",
        "proofs",
    ] {
        assert_eq!(translated[field], public[field]);
    }
    let english = expect(
        &restarted,
        M::GET,
        &format!("{detail_url}?locale=en"),
        &anonymous,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(english, public);
    let found = expect(
        &restarted,
        M::GET,
        "/api/v1/problems?locale=zh&q=%E4%BD%8D%E7%A7%BB",
        &anonymous,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(found["problems"].as_array().unwrap().len(), 1);
    assert_eq!(found["problems"][0]["problemId"], first_name);
    assert_eq!(found["problems"][0]["title"], "位移");
    assert_eq!(found["problems"][0]["literature"]["origin"], attribution);
    let hot = expect(
        &restarted,
        M::GET,
        "/api/v1/problems/hot?locale=zh",
        &anonymous,
        Value::Null,
        200,
    )
    .await;
    let featured = hot["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["problemId"] == first_name)
        .unwrap();
    assert_eq!(featured["literature"]["origin"], attribution);
    let mut metadata = json!({
        "revision": 3, "title": edited["title"],
        "subjects": edited["content"]["subjects"], "references": edited["content"]["references"]
    });
    // Existing clients round-trip just the citation, localized locator and URL.
    let legacy_reference = metadata["references"][0].as_object_mut().unwrap();
    legacy_reference.remove("role");
    legacy_reference.remove("asOf");
    legacy_reference.remove("origin");
    let preserved = expect(
        &restarted,
        M::PATCH,
        &meta_path,
        &headers,
        metadata.clone(),
        200,
    )
    .await;
    assert_eq!(preserved["content"]["references"][0]["asOf"], "2024-02-29");
    assert_eq!(
        preserved["content"]["references"][0]["origin"],
        edited["content"]["references"][0]["origin"]
    );
    assert_eq!(
        preserved["content"]["translations"],
        edited["content"]["translations"]
    );
    metadata["revision"] = preserved["revision"].clone();
    metadata["subjects"] = json!([]);
    let reclassified = expect(
        &restarted,
        M::PATCH,
        &meta_path,
        &headers,
        metadata.clone(),
        200,
    )
    .await;
    assert_eq!(
        reclassified["content"]["translations"]["zh"]["title"],
        "位移"
    );
    assert!(reclassified["content"]["translations"]["zh"]
        .get("subjects")
        .is_none());
    metadata["translations"] = json!({});
    metadata["references"][0]
        .as_object_mut()
        .unwrap()
        .remove("translations");
    expect(
        &restarted,
        M::PATCH,
        &meta_path,
        &headers,
        metadata.clone(),
        409,
    )
    .await;
    metadata["revision"] = reclassified["revision"].clone();
    metadata["references"][0]["role"] = Value::Null;
    metadata["references"][0]["origin"] = Value::Null;
    let cleared = expect(&restarted, M::PATCH, &meta_path, &headers, metadata, 200).await;
    assert_eq!(cleared["content"]["translations"], json!({}));
    let original = expect(
        &restarted,
        M::GET,
        &format!("{detail_url}?locale=zh"),
        &anonymous,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(original["title"], edited["title"]);
    assert_eq!(original["statement"], revised["content"]["statement"]);
    assert_eq!(original["references"][0]["locator"], "Thm. 4");
    assert!(original["references"][0].get("role").is_none());
    assert_eq!(original["literature"]["roles"], json!([]));
    assert!(original["literature"].get("origin").is_none());
    assert_eq!(original["assumptions"], revised["content"]["assumptions"]);
    let invalid_tags = json!({"revision":cleared["revision"],"title":cleared["title"],"references":[],
                              "tags":[form_tag("conjecture"),form_tag("open-question")]});
    let err = expect(
        &restarted,
        M::PATCH,
        &meta_path,
        &headers,
        invalid_tags,
        400,
    )
    .await;
    assert_eq!(err["error"], "source_form_conflict");
    let native = expect(&restarted, M::PATCH, &meta_path, &headers, json!({
        "revision":cleared["revision"], "title":cleared["title"], "references":[],
        "tags":[paper, form_tag("other"), {"key":"number-theory","category":"subject","en":" Number theory ","zh":"数论"}]
    }), 200).await;
    assert_eq!(
        native["preview"]["tags"],
        json!(["Research paper", "other", "Number theory"])
    );
    assert_eq!(native["content"]["subjects"], json!(["number-theory"]));
    let legacy = expect(
        &restarted,
        M::PATCH,
        &meta_path,
        &headers,
        json!({
            "revision":native["revision"], "title":native["title"], "subjects":[], "references":[]
        }),
        200,
    )
    .await;
    assert_eq!(legacy["content"]["tags"], json!([paper, form_tag("other")]));
    let stored = restarted
        .store
        .problems()
        .await
        .unwrap()
        .find_one(doc! {"_id":first_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.get_document("frozen").unwrap(), &frozen);
    assert_eq!(stored.get_document("target").unwrap(), &target);

    let midnight_path = format!("{PROBLEMS}/{midnight_id}");
    restarted
        .store
        .problems()
        .await
        .unwrap()
        .update_one(
            doc! {"_id": midnight_id},
            doc! {"$unset": {"problemId": ""}},
        )
        .await
        .unwrap();
    expect(
        &restarted,
        M::POST,
        &format!("{midnight_path}/recover"),
        &headers,
        Value::Null,
        404,
    )
    .await;
    let visible = expect(&restarted, M::GET, PROBLEMS, &headers, Value::Null, 200).await;
    assert!(visible["problems"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["id"] != midnight_id.to_hex()));
    restarted.store.problems().await.unwrap().update_one(doc! {"_id": second_id}, doc! {"$set": {
        "stage": "failed",
        "provisioning": {"step": "preparing", "error": {"code": "template_not_enabled", "httpStatus": 422}},
    }}).await.unwrap();
    let failed = expect(
        &restarted,
        M::GET,
        &format!("{PROBLEMS}/{second_id}"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(failed["stage"], "failed");
    assert_eq!(failed["problemId"], different["problemId"]);
    assert_eq!(
        failed["provisioning"],
        json!({"step": "preparing", "errorCode": "template_not_enabled", "httpStatus": 422, "requestId": null})
    );
    restarted.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn admin_routes_recover_one_repository_after_an_interrupted_publish() {
    admin_publication(PublicationPath::InterruptedCreation).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn problem_input_completion_is_scoped_and_survives_restarts() {
    use crate::provisioning::tests as provider;
    let (mut env, db) = mongo_fixture().await;
    env.extend(provider::settings());
    env.insert("GITHUB_WEBHOOK_SECRET".into(), "app-signature".into());
    let secret = &env["GITHUB_REPOSITORY_WEBHOOK_SECRET"];
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let provider = MockServer::start(Router::new().fallback({
        let reads = reads.clone();
        move || async move {
            reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            axum::http::StatusCode::BAD_GATEWAY
        }
    }))
    .await;
    let connect = || async {
        let mut app = Application::new(defaults(), &env).await.unwrap();
        Arc::get_mut(&mut app)
            .unwrap()
            .problem_provisioner
            .set_test_origin(provider.url.clone());
        app
    };
    let app = connect().await;
    let records = db.collection::<mongodb::bson::Document>("proofProblems");
    let id = ObjectId::new();
    let marker = doc! {"base":"a".repeat(40), "blob":"b".repeat(40), "correction":false};
    records
        .insert_one(doc! {
            "_id": id, "problemId":"L4H-20260202-020202-ABCD-Topic", "stage":"provisioning",
            "repository":{"id":provider::REPOSITORY.to_string(),"installationId":"20"},
            "problemInput":marker
        })
        .await
        .unwrap();
    let mut event = publisher_completed(provider::REPOSITORY);
    event["workflow_run"]["event"] = json!("push");
    event["workflow_run"]["path"] = json!(".github/workflows/layer-lean4human-problem-input.yml");
    event["installation"] = json!({"id":20});
    assert_eq!(deliver(&app, &event, "wrong-signature").await, 401);
    assert_eq!(deliver(&app, &event, "app-signature").await, 204);
    for (field, value) in [
        ("event", json!("workflow_dispatch")),
        ("head_branch", json!("topic")),
        ("head_repository", json!({"id": 42})),
        ("head_sha", json!("HEAD")),
        ("conclusion", json!("failure")),
        ("status", json!("in_progress")),
    ] {
        let mut rejected = event.clone();
        rejected["workflow_run"][field] = value;
        assert_eq!(deliver(&app, &rejected, secret).await, 204, "{field}");
    }
    let mut wrong = event.clone();
    wrong["installation"]["id"] = json!(21);
    assert_eq!(deliver(&app, &wrong, secret).await, 204);
    let start = std::time::Instant::now();
    let results =
        futures_util::future::join_all((0..32).map(|_| deliver(&app, &event, secret))).await;
    let duration = start.elapsed();
    eprintln!("32 concurrent problem-input deliveries: {duration:?}");
    assert!(duration < std::time::Duration::from_secs(30));
    assert_eq!(results, vec![202; 32]);
    let pending = records.find_one(doc! {"_id":id}).await.unwrap().unwrap();
    let inbox = pending.get_array("pendingPublisherRuns").unwrap();
    assert_eq!(inbox.len(), 1);
    let saved = inbox[0].as_document().unwrap();
    assert_eq!(
        saved.get_str("head").unwrap(),
        event["workflow_run"]["head_sha"]
    );
    assert_eq!(saved.get_str("runId").unwrap(), "502");
    assert_eq!(saved.get_i64("runAttempt").unwrap(), 1);
    assert_eq!(saved.get_str("workflowId").unwrap(), "18");
    assert!(!saved.get_bool("correction").unwrap());

    // A later request supersedes this signed event. Its worker may only discard the stale event.
    records
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{
                "problemInput.blob":"c".repeat(40),"problemInput.correction":true,
                "repository.publicationCommitSha":"d".repeat(40)
            }},
        )
        .await
        .unwrap();
    let restarted = connect().await;
    verify_pending_publishers(&restarted).await;
    let row = records.find_one(doc! {"_id":id}).await.unwrap().unwrap();
    assert!(row.get_array("pendingPublisherRuns").unwrap().is_empty());
    event["workflow_run"]["run_attempt"] = json!(2);
    event.as_object_mut().unwrap().remove("installation");
    assert_eq!(deliver(&restarted, &event, secret).await, 202);
    let row = records.find_one(doc! {"_id":id}).await.unwrap().unwrap();
    let saved = row.get_array("pendingPublisherRuns").unwrap()[0]
        .as_document()
        .unwrap();
    assert!(saved.get_bool("correction").unwrap());
    assert_eq!(saved.get_i64("runAttempt").unwrap(), 2);
    assert_eq!(saved.get_str("installationId").unwrap(), "20");
    records
        .update_one(doc! {"_id":id}, doc! {"$unset":{"problemInput":""}})
        .await
        .unwrap();
    assert_eq!(deliver(&restarted, &event, secret).await, 204);
    assert_eq!(reads.load(std::sync::atomic::Ordering::Relaxed), 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn publisher_callback_marks_a_named_agent_publication_ready() {
    admin_publication(PublicationPath::PublisherCallback).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn source_review_requires_an_independent_request_and_preserves_the_original_target() {
    admin_publication(PublicationPath::SourceReview).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn same_publication_key_recovers_an_unconfirmed_pinned_read_and_admits_the_target() {
    admin_publication(PublicationPath::PinnedReadRecovery).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn source_correction_recovers_both_commits_and_invalidates_old_review() {
    admin_publication(PublicationPath::CorrectionRecovery).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn target_correction_recovers_and_requires_new_review_and_admission() {
    admin_publication(PublicationPath::TargetCorrectionRecovery).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn source_correction_freezes_chinese_assumptions_already_edited_for_display() {
    admin_publication(PublicationPath::ChineseAssumptionsCorrection).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn source_correction_recovers_titles_already_edited_for_display() {
    admin_publication(PublicationPath::TitleCorrection).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn failed_source_review_correction_recovers_on_both_hosted_failure_states() {
    for row in [0, 1] {
        admin_publication(PublicationPath::FailedReviewCorrection(
            row,
            FailedCorrectionPath::RecoverWrite,
        ))
        .await;
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn changed_source_review_cancels_pending_correction_before_any_manuscript_write() {
    admin_publication(PublicationPath::FailedReviewCorrection(
        0,
        FailedCorrectionPath::LegacyRestart,
    ))
    .await;
    admin_publication(PublicationPath::FailedReviewCorrection(
        1,
        FailedCorrectionPath::InFlight,
    ))
    .await;
}

#[derive(PartialEq)]
enum FailedCorrectionPath {
    RecoverWrite,
    LegacyRestart,
    InFlight,
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn shared_stats_follow_publication_vote_metadata_and_withdrawal() {
    admin_publication(PublicationPath::Realtime).await;
}

#[derive(PartialEq)]
enum PublicationPath {
    Archive,
    Realtime,
    InterruptedCreation,
    PublisherCallback,
    SourceReview,
    PinnedReadRecovery,
    FailedReviewCorrection(usize, FailedCorrectionPath),
    CorrectionRecovery,
    TargetCorrectionRecovery,
    ChineseAssumptionsCorrection,
    TitleCorrection,
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn administrator_archives_only_uncontested_problems() {
    admin_publication(PublicationPath::Archive).await;
}

async fn admin_publication(scenario: PublicationPath) {
    use self::admin_request as expect;
    use crate::provisioning::tests as github;
    use github::target_tests::{BOUND, STATEMENT};
    use tokio::sync::Mutex as AsyncMutex;

    let interrupt_creation = scenario == PublicationPath::InterruptedCreation;
    let replace_target = scenario == PublicationPath::TargetCorrectionRecovery;
    let replay_pinned_read = scenario == PublicationPath::PinnedReadRecovery;
    let failed_review = matches!(scenario, PublicationPath::FailedReviewCorrection(..));
    let correction_recovery = replace_target || scenario == PublicationPath::CorrectionRecovery;
    let site_review = matches!(
        scenario,
        PublicationPath::SourceReview
            | PublicationPath::PinnedReadRecovery
            | PublicationPath::FailedReviewCorrection(..)
            | PublicationPath::CorrectionRecovery
            | PublicationPath::TargetCorrectionRecovery
            | PublicationPath::ChineseAssumptionsCorrection
            | PublicationPath::TitleCorrection
    );
    let gate = Arc::new(github::Gate::default());
    let github_state = Arc::new(AsyncMutex::new(if interrupt_creation {
        github::Mock::interrupted_creation(gate.clone())
    } else {
        github::Mock::default()
    }));
    if replay_pinned_read {
        let mut mock = github_state.lock().await;
        mock.accept_allocated_name = true;
        mock.target.unconfirmed_preparation_read = true;
    }
    let reviewer_role = Arc::new(Mutex::new("admin"));
    let upstream = MockServer::start(
        Router::new()
            .route("/keys", get(jwks))
            .route(
                "/api/v1/users/me/authorization",
                get(|h: HeaderMap| async move {
                    assert_eq!(h["authorization"], "Bearer agent-admin");
                    Json(json!({"id": "agent-publisher", "is_active": true}))
                }),
            )
            .route(
                "/oauth/userinfo",
                get(|h: HeaderMap| async move {
                    let subject = match h["authorization"].to_str().unwrap() {
                        "Bearer test-admin" => "publisher-user",
                        "Bearer test-reviewer" => "reviewer-user",
                        other => panic!("unexpected userinfo authorization: {other}"),
                    };
                    Json(json!({"sub": subject}))
                }),
            )
            .route(
                "/api/v1/orgs/publisher/authorization",
                get({
                    let role = reviewer_role.clone();
                    move || {
                        let role = *role.lock().unwrap();
                        async move { Json(json!({"id": "publisher", "your_role": role})) }
                    }
                }),
            )
            .fallback_service(
                Router::new()
                    .fallback(github::mock_github)
                    .with_state(github_state.clone()),
            ),
    )
    .await;
    let mut env = settings();
    if scenario == PublicationPath::Realtime {
        crate::test_http::public_stats::enable_redis(&mut env);
    }
    enable_proxy(&mut env);
    env.extend(github::settings());
    env.insert(
        "GITHUB_WEBHOOK_SECRET".into(),
        "test-app-webhook-key".into(),
    );
    env.insert(
        "MONGODB_URI".into(),
        std::env::var("TEST_MONGODB_URI").unwrap(),
    );
    env.insert(
        "MONGODB_DATABASE".into(),
        format!("rust_publish_http_{}", ObjectId::new()),
    );
    env.insert("L4H_PUBLISHER_ORG_ID".into(), "publisher".into());
    let connect = || async {
        let mut app = Application::new(defaults(), &env).await.unwrap();
        let state = Arc::get_mut(&mut app).unwrap();
        state.org_base = upstream.url.clone();
        state
            .identity
            .test_key_url(upstream.url.join("keys").unwrap());
        state
            .problem_provisioner
            .set_test_origin(upstream.url.clone());
        app
    };
    let app = connect().await;
    let b = app.browser.as_ref().unwrap();
    let expires = now() + 600;
    app.store
        .grants()
        .await
        .unwrap()
        .insert_one(doc! {
            "_id": "publish-grant", "subject": "publisher-user",
            "ciphertext": b.seal("grant:publisher-user:publish-grant", "test-admin", expires),
            "expiresAt": DateTime::from_millis(expires as i64 * 1000)
        })
        .await
        .unwrap();
    let mut h = browser(&app, "publisher-user", Some("publish-grant".into()));
    h.insert(
        "x-chrono-expected-subject",
        "publisher-user".parse().unwrap(),
    );
    let mut review_headers = if replace_target || failed_review {
        app.store
            .grants()
            .await
            .unwrap()
            .insert_one(doc! {
                "_id": "review-grant", "subject": "reviewer-user",
                "ciphertext": b.seal("grant:reviewer-user:review-grant", "test-reviewer", expires),
                "expiresAt": DateTime::from_millis(expires as i64 * 1000)
            })
            .await
            .unwrap();
        let mut headers = browser(&app, "reviewer-user", Some("review-grant".into()));
        headers.insert(
            "x-chrono-expected-subject",
            "reviewer-user".parse().unwrap(),
        );
        headers
    } else {
        h.clone()
    };
    let mut content = fixture("Adding zero");
    content["tags"] = json!([form_tag("other")]);
    content["statement"] = json!(STATEMENT);
    content["translations"]["zh"] =
        json!({"title":"自然数加零","statement":"任意自然数加零后数值不变。"});
    content["targetRegistration"]["priorCredit"] =
        json!("The source uses the standard right identity for addition.");
    content["targetRegistration"]["value"] = json!({"en":"Computes the sum with a zero second summand.","zh":"给出第二个加数为零时的和。"});
    if scenario == PublicationPath::CorrectionRecovery {
        content["targetRegistration"]["kind"] = json!("open-question");
    }
    content["source"] = json!("Original formulation.\n");
    content["assumptions"] = json!("n is a natural number.");
    content["statementSlug"] = json!("AddingZeroPreservesN");
    content["leanInputKind"] = json!("proposition");
    content["leanStatement"] = json!("∀ n : Nat, n + 0 = n");
    if scenario == PublicationPath::Archive {
        let draft = expect(&app, M::POST, PROBLEMS, &h, content, 201).await;
        let id = ObjectId::parse_str(draft["id"].as_str().unwrap()).unwrap();
        let endpoint = format!("{PROBLEMS}/{id}/archive");
        let request = json!({"revision":draft["revision"],"repositoryId":"77","archived":true});
        *reviewer_role.lock().unwrap() = "member";
        expect(&app, M::POST, &endpoint, &h, request.clone(), 403).await;
        *reviewer_role.lock().unwrap() = "admin";
        expect(&app, M::POST, &endpoint, &h, request.clone(), 409).await;
        let problems = app.store.problems().await.unwrap();
        let key = doc! {"_id":id};
        let name = github::NAME;
        let full = format!("lean4human/{name}");
        let frozen = doc! {"title":"Add zero","statement":STATEMENT,"source":"Original formulation.",
        "assumptions":"n is a natural number.","leanStatement":github::target_tests::LEAN};
        let tree = "d".repeat(40);
        let marker = "Lean4Human publication legacy";
        let legacy = json!({"id":77, "owner":{"id":42,"login":"lean4human"},
            "full_name":full, "private":false,"visibility":"public","archived":false,
            "description":marker,"default_branch":"main"});
        let digest = mathesis_verifier::digest(github::target_tests::LEAN);
        problems.update_one(key.clone(),doc!{"$set":{
            "problemId":name,"stage":"ready","publishedRevision":1_i64,"frozen":&frozen,
            "repository":{"id":"77","url":format!("https://github.com/{full}"),"defaultBranch":"main",
                "installationId":"20","initialCommitSha":"b".repeat(40),"initialTreeSha":&tree,"publicationCommitSha":BOUND},
            "target":{"digest":digest,"admissionPullRequest":1_i64},
            "provisioning":{"revision":8_i64,"step":"ready","workflowHookId":"81",
                "intent":{"ownerId":"42","description":marker,
                    "template":{"id":"1479728351","commitSha":"a".repeat(40),"treeSha":&tree}}},
            "proofDecision":ObjectId::new(),
        }}).await.unwrap();
        let archive = |status| expect(&app, M::POST, &endpoint, &h, request.clone(), status);
        archive(409).await;
        problems
            .update_one(key.clone(), doc! {"$unset":{"proofDecision":""}})
            .await
            .unwrap();
        for other in [
            json!({"revision":1,"repositoryId":"78","archived":true}),
            json!({"revision":2,"repositoryId":"77","archived":true}),
        ] {
            expect(&app, M::POST, &endpoint, &h, other, 409).await;
        }
        let attempts = app.store.proof_attempts().await.unwrap();
        // Ordinary successful workflows also reach store_attempt, without
        // entering proof processing. Keep one such row through archival.
        let notification = doc! {"repositoryId":"77","workflowId":"18","runId":"21","runAttempt":1};
        attempts.insert_one(notification.clone()).await.unwrap();
        for (field, value) in [
            ("receiptStatus", bson::Bson::from("unverified")),
            ("receiptDueAt", bson::Bson::from(DateTime::now())),
            ("workflowSource", bson::Bson::from(doc! {})),
            ("verifiedReceipt", bson::Bson::from(doc! {})),
        ] {
            let mut proof = notification.clone();
            proof.insert(field, value);
            let receipt = attempts.insert_one(proof).await.unwrap();
            assert_eq!(archive(409).await["error"], "repository_has_submissions");
            attempts
                .delete_one(doc! {"_id":receipt.inserted_id})
                .await
                .unwrap();
        }
        {
            let mut mock = github_state.lock().await;
            mock.legacy = Some(legacy.clone());
            mock.submitted = true;
        }
        assert_eq!(archive(409).await["error"], "repository_has_submissions");
        {
            let mut mock = github_state.lock().await;
            assert_eq!(mock.archive_calls, 0);
            mock.submitted = false;
            mock.concurrent_pull = true;
            mock.lose_restore_response = true;
        }
        archive(503).await;
        assert_eq!(archive(409).await["error"], "repository_has_submissions");
        {
            let mut mock = github_state.lock().await;
            assert_eq!(mock.legacy, Some(legacy.clone()));
            mock.concurrent_pull = false;
            mock.lose_archive_response = true;
        }
        archive(503).await;
        let archived = archive(200).await;
        assert_eq!(archived["problemId"], name);
        assert_eq!(archived["stage"], "archived");
        assert_eq!(archived["repository"]["id"], "77");
        assert_eq!(archive(200).await, archived);
        assert_eq!(github_state.lock().await.archive_calls, 2);
        let saved = problems.find_one(key.clone()).await.unwrap().unwrap();
        assert_eq!(saved.get_document("frozen").unwrap(), &frozen);
        assert!(saved.contains_key("target"));
        let reopen = |status| {
            expect(
                &app,
                M::POST,
                &endpoint,
                &h,
                json!({
            "revision":archived["revision"],"repositoryId":"77","archived":false}),
                status,
            )
        };
        github_state.lock().await.lose_restore_response = true;
        reopen(503).await;
        archive(409).await;
        let open = reopen(200).await;
        assert_eq!(open["stage"], "ready");
        assert_eq!(open["repository"], archived["repository"]);
        assert_eq!(reopen(200).await, open);
        archive(409).await;
        assert_eq!(github_state.lock().await.legacy, Some(legacy.clone()));

        let failure = json!({"pullRequest":3,"headSha":"e".repeat(40),"runId":"75","runAttempt":1});
        let blocked = json!({"revision":open["revision"],"repositoryId":"77",
            "archived":true,"templateFailure":failure});
        let retire = |status| expect(&app, M::POST, &endpoint, &h, blocked.clone(), status);
        github_state.lock().await.failed_pull = true;
        let mut wrong = blocked.clone();
        wrong["templateFailure"]["headSha"] = json!("c".repeat(40));
        expect(&app, M::POST, &endpoint, &h, wrong, 409).await;
        github_state.lock().await.newer_attempt = true;
        retire(409).await;
        github_state.lock().await.newer_attempt = false;
        github_state.lock().await.later_success = true;
        retire(409).await;
        github_state.lock().await.later_success = false;
        for field in ["acceptedSolution", "proofDecision", "proofMerge"] {
            problems
                .update_one(key.clone(), doc! {"$set":{field: ObjectId::new()}})
                .await
                .unwrap();
            retire(409).await;
            problems
                .update_one(key.clone(), doc! {"$unset":{field:""}})
                .await
                .unwrap();
        }
        let pending = attempts
            .insert_one(doc! {"repositoryId":"77","receiptStatus":"unverified",
            "receiptDueAt":DateTime::now()})
            .await
            .unwrap()
            .inserted_id;
        retire(409).await;
        attempts
            .update_one(doc! {"_id":&pending}, doc! {"$unset":{"receiptDueAt":""}})
            .await
            .unwrap();
        assert_eq!(github_state.lock().await.archive_calls, 2);
        github_state.lock().await.concurrent_pull = true;
        retire(409).await;
        assert_eq!(github_state.lock().await.legacy, Some(legacy.clone()));
        github_state.lock().await.concurrent_pull = false;
        github_state.lock().await.lose_archive_response = true;
        retire(503).await;
        let recovered = retire(200).await;
        assert_eq!(recovered["stage"], "archived");
        assert_eq!(retire(200).await, recovered);
        let restored = expect(
            &app,
            M::POST,
            &endpoint,
            &h,
            json!({
            "revision":recovered["revision"],"repositoryId":"77","archived":false}),
            200,
        )
        .await;
        assert_eq!(restored["stage"], "ready");
        assert_eq!(restored["repository"], open["repository"]);
        assert!(attempts
            .find_one(doc! {"_id":&pending})
            .await
            .unwrap()
            .is_some());
        attempts.delete_one(doc! {"_id":pending}).await.unwrap();
        let cases: Value =
            serde_json::from_str(include_str!("fixtures/failed-source-reviews.json")).unwrap();
        let sample = &cases[0];
        let audit: Value = serde_json::from_str(sample["audit"].as_str().unwrap()).unwrap();
        let review = doc! {"reviewerSubject":"reviewer","reviewer":"reviewer","submissionDigest":"digest",
        "sourceRevision":BOUND,"targetDigest":"a".repeat(64),"proposal":{},"audit":bson::serialize_to_document(&audit).unwrap()};
        problems.update_one(key.clone(), doc!{"$set":{"revision":1_i64,"stage":"failed","sourceReview":&review,
            "provisioning.step":"awaiting_target","provisioning.error":{"code":"target_admission_conflict"}},
            "$unset":{"target":""}}).await.unwrap();
        let mut admission_failure = blocked.clone();
        admission_failure["revision"] = json!(1);
        github_state.lock().await.no_admission = true;
        expect(&app, M::POST, &endpoint, &h, admission_failure.clone(), 409).await;
        github_state.lock().await.failed_review_branch =
            Some(sample["pull"]["head"]["ref"].as_str().unwrap().into());
        let hidden = expect(&app, M::POST, &endpoint, &h, admission_failure, 200).await;
        let original = expect(
            &app,
            M::POST,
            &endpoint,
            &h,
            json!({
            "revision":hidden["revision"],"repositoryId":"77","archived":false}),
            200,
        )
        .await;
        assert_eq!(original["stage"], "failed");
        assert_eq!(
            problems
                .find_one(key.clone())
                .await
                .unwrap()
                .unwrap()
                .get_document("sourceReview")
                .unwrap(),
            &review
        );
        problems
            .update_one(
                key.clone(),
                doc! {"$unset":{"sourceReview":"","provisioning.error":""}},
            )
            .await
            .unwrap();
        github_state.lock().await.no_admission = false;
        github_state.lock().await.failed_pull = false;

        // Unpublished repositories have no admission, so even a single PR must block.
        problems.update_one(key.clone(),doc!{"$set":{"stage":"provisioning","revision":1_i64,"problemInput":{"correction":false},
            "provisioning.step":"awaiting_target"},"$unset":{"target":"","repository.publicationCommitSha":"","archivedBy":"","archivedAt":""}}).await.unwrap();
        github_state.lock().await.legacy = Some(legacy);
        archive(409).await;
        github_state.lock().await.no_admission = true;
        let start = std::time::Instant::now();
        let batch = futures_util::future::join_all((0..8).map(|_| {
            let (app, h, request, endpoint) =
                (app.clone(), h.clone(), request.clone(), endpoint.clone());
            tokio::spawn(async move { call(&app, M::POST, &endpoint, h, request).await.0.as_u16() })
        }));
        let results = tokio::time::timeout(std::time::Duration::from_secs(30), batch)
            .await
            .unwrap();
        let statuses: Vec<_> = results.into_iter().map(|task| task.unwrap()).collect();
        eprintln!("archive batch {:?} {:?}", start.elapsed(), statuses);
        assert!(statuses.contains(&200));
        assert!(statuses.iter().all(|status| matches!(status, 200 | 409)));
        let mock = github_state.lock().await;
        assert_eq!(mock.archive_calls, 6);
        assert_eq!(mock.generate_calls, 0);
        assert_eq!(mock.legacy.as_ref().unwrap()["full_name"], full);
        assert_eq!(mock.legacy.as_ref().unwrap()["archived"], true);
        drop(mock);
        app.store.db.drop().await.unwrap();
        return;
    }
    if interrupt_creation {
        content["references"] = json!([]);
    }
    let lean_file = if replace_target {
        // File-mode publication must preserve the supplied line endings and final byte.
        let file = github::target_tests::LEAN;
        content["leanInputKind"] = json!("file");
        content["leanStatement"] = json!(file);
        file
    } else {
        "import Mathlib\n\ndef wishpool_target_prop : Prop := (\n∀ n : Nat, n + 0 = n\n)\n"
    };
    let publish_agent = || agent("agent-publisher", Some("agent-admin"));
    let draft_headers = if interrupt_creation {
        h.clone()
    } else {
        publish_agent()
    };
    let mut initial_content = content.clone();
    if !interrupt_creation {
        initial_content["leanStatement"] = if replace_target {
            json!("import Mathlib\n\ndef wishpool_target_prop : Prop := by sorry\n")
        } else {
            json!("by sorry")
        };
    }
    let direct_path = "/api/v1/problems/publications";
    let direct_headers = || {
        let mut headers = publish_agent();
        headers.insert(
            "idempotency-key",
            "e922f18e-07f7-4132-8ab5-9cafd7009f15".parse().unwrap(),
        );
        headers
    };
    let initial_draft = if replay_pinned_read {
        let failed = expect(
            &app,
            M::POST,
            direct_path,
            &direct_headers(),
            content.clone(),
            200,
        )
        .await;
        assert_eq!(failed["stage"], "failed");
        assert_eq!(failed["provisioning"]["step"], "awaiting_target");
        assert_eq!(
            failed["provisioning"]["errorCode"],
            "target_read_unavailable"
        );
        assert_eq!(failed["repository"]["id"], github::REPOSITORY.to_string());
        let github = github_state.lock().await;
        assert_eq!(github.generate_calls, 1);
        assert_eq!(github.target.mutations, 1);
        assert_eq!(github.target.publication().1, lean_file.as_bytes());
        failed
    } else {
        expect(
            &app,
            M::POST,
            PROBLEMS,
            &draft_headers,
            initial_content,
            201,
        )
        .await
    };
    let id = initial_draft["id"].as_str().unwrap();
    let path = format!("{PROBLEMS}/{id}");
    let publish = format!("{path}/publish");
    let recover = format!("{path}/recover");
    let name = initial_draft[if replay_pinned_read {
        "problemId"
    } else {
        "problemIdPreview"
    }]
    .as_str()
    .unwrap();
    assert!(name.ends_with("-AddingZeroPreservesN"));
    if !replay_pinned_read {
        github_state
            .lock()
            .await
            .expect_repository(name, github::REPOSITORY);
    }
    let draft = if interrupt_creation || replay_pinned_read {
        initial_draft.clone()
    } else {
        assert_eq!(
            publish_revision(&app, &publish_agent(), &publish, 1, 400).await,
            json!({"error": "invalid_lean_target", "path": "/leanStatement", "diagnostic": "forbidden construct: sorry"})
        );
        let saved = expect(
            &app,
            M::PUT,
            &path,
            &publish_agent(),
            json!({"revision": initial_draft["revision"], "content": content}),
            200,
        )
        .await;
        assert_eq!(
            expect(&app, M::GET, &path, &publish_agent(), Value::Null, 200).await,
            saved
        );
        assert_eq!(
            expect(&app, M::GET, PROBLEMS, &publish_agent(), Value::Null, 200).await["problems"][0]
                ["id"],
            id
        );
        saved
    };
    let revision = draft["revision"].as_i64().unwrap();
    let event = publisher_completed(github::REPOSITORY);
    let secret = &env["GITHUB_REPOSITORY_WEBHOOK_SECRET"];
    let mut wrong_origin = h.clone();
    wrong_origin.insert("origin", "https://other.example".parse().unwrap());
    if !replay_pinned_read {
        expect(&app, M::POST, &recover, &h, Value::Null, 409).await;
        expect(&app, M::POST, &recover, &wrong_origin, Value::Null, 403).await;
        assert_eq!(deliver(&app, &event, secret).await, 204);
        assert_eq!(
            expect(&app, M::GET, &path, &h, Value::Null, 200).await,
            draft
        );
        assert_eq!(github_state.lock().await.generate_calls, 0);
    }

    let published = if replay_pinned_read {
        draft.clone()
    } else if interrupt_creation {
        let replica = connect().await;
        let first = publish_revision(&app, &h, &publish, 1, 200);
        let concurrent = async {
            tokio::time::timeout(Duration::from_secs(5), gate.submitted.notified())
                .await
                .unwrap();
            let duplicate = publish_revision(&replica, &h, &publish, 1, 200).await;
            assert_eq!(duplicate["id"], id);
            assert_eq!(duplicate["problemId"], name);
            assert_eq!(duplicate["provisioning"]["step"], "creating_repository");
            let too_early = expect(&replica, M::POST, &recover, &h, Value::Null, 200).await;
            assert_eq!(
                too_early["provisioning"]["errorCode"],
                "creation_unconfirmed"
            );
            assert_eq!(github_state.lock().await.generate_calls, 1);
            gate.release.notify_one();
        };
        let (failed, ()) = tokio::join!(first, concurrent);
        assert_eq!(failed["stage"], "failed");
        assert_eq!(failed["provisioning"]["errorCode"], "creation_unconfirmed");
        assert_eq!(
            failed["provisioning"]["generationFailure"]["errorCode"],
            "creation_unconfirmed"
        );
        assert_eq!(failed["repository"], Value::Null);
        let confirmed = format!("{recover}?confirmedNoCreation=AB:42:05");
        expect(&replica, M::POST, &confirmed, &h, Value::Null, 409).await;
        *reviewer_role.lock().unwrap() = "member";
        expect(
            &replica,
            M::POST,
            &confirmed,
            &publish_agent(),
            Value::Null,
            403,
        )
        .await;
        *reviewer_role.lock().unwrap() = "admin";
        assert_eq!(github_state.lock().await.generate_calls, 1);
        failed
    } else {
        publish_revision(&app, &publish_agent(), &publish, revision, 200).await
    };
    assert_eq!(published["id"], draft["id"]);
    assert_eq!(published["problemId"], name);
    drop(app);

    let restarted = connect().await;
    let recovery_headers = if interrupt_creation {
        h.clone()
    } else {
        publish_agent()
    };
    if replay_pinned_read {
        let replayed = expect(
            &restarted,
            M::POST,
            direct_path,
            &direct_headers(),
            content.clone(),
            200,
        )
        .await;
        assert_eq!(replayed, published);
        expect(
            &restarted,
            M::GET,
            &format!("/api/v1/problems/{name}"),
            &HeaderMap::new(),
            Value::Null,
            404,
        )
        .await;
    }
    let recovered = expect(
        &restarted,
        M::POST,
        &recover,
        &recovery_headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(recovered["stage"], "provisioning");
    assert_eq!(recovered["provisioning"]["step"], "awaiting_target");
    assert!(recovered["provisioning"]["errorCode"].is_null());
    assert_eq!(recovered["id"], published["id"]);
    assert_eq!(recovered["problemId"], name);
    assert_eq!(recovered["publishedRevision"], revision);
    assert_eq!(
        recovered["repository"]["id"],
        github::REPOSITORY.to_string()
    );
    assert_eq!(
        recovered["repository"]["url"],
        format!("https://github.com/lean4human/{}", name)
    );
    assert_eq!(
        recovered["repository"]["publicationUrl"],
        format!(
            "https://github.com/lean4human/{}/tree/{}/lean/preparation/portal-publication",
            name,
            github::target_tests::BOUND
        )
    );
    if replay_pinned_read {
        let github = github_state.lock().await;
        assert_eq!(github.target.mutations, 2);
        assert_eq!(github.target.publication().1, lean_file.as_bytes());
    }
    if site_review {
        let endpoint = format!("{path}/review");
        let context = expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
        assert_eq!(context["state"], "awaiting_review");
        assert_eq!(context["sourceRevision"], BOUND);
        let published_blob = format!("https://github.com/lean4human/{name}/blob/{BOUND}");
        assert_eq!(
            context["manuscriptUrl"],
            format!("{published_blob}/README.md")
        );
        assert_eq!(
            context["targetUrl"],
            format!("{published_blob}/lean/targets/proposition/Target.lean")
        );
        assert_eq!(
            context["targetDigest"],
            mathesis_verifier::digest(lean_file)
        );
        assert!(context["reviewerOperation"]
            .as_str()
            .unwrap()
            .starts_with("site-review-"));
        let correction_path = format!("{path}/source-correction");
        let error = expect(&restarted, M::POST, &correction_path, &publish_agent(), json!({
            "revision":context["revision"],"sourceRevision":context["sourceRevision"],"targetDigest":context["targetDigest"],
            "changes":{"zh":{"source":format!("Target SHA-256: {}", "f".repeat(64))}}
        }), 400).await;
        assert_eq!(error["path"], "/changes/zh/source");

        let error = expect(&restarted, M::POST, &correction_path, &publish_agent(), json!({
            "revision":context["revision"],"sourceRevision":context["sourceRevision"],"targetDigest":context["targetDigest"],
            "changes":{"attribution":{"authors":["Source Author"], "locator":"Section I","priorCredit":"An argument for $x$."}}
        }), 400).await;
        assert_eq!(error["path"], "/changes/attribution/priorCredit");

        if scenario == PublicationPath::TitleCorrection {
            let en = "The original conjecture";
            let zh = "原猜想";
            let mut translations = recovered["content"]["translations"].clone();
            translations["en"]["title"] = json!(en);
            translations["zh"]["title"] = json!(zh);
            let displayed = expect(
                &restarted,
                M::PATCH,
                &format!("{path}/metadata"),
                &h,
                json!({
                    "revision": context["revision"], "title": en,
                    "tags": recovered["content"]["tags"], "references": recovered["content"]["references"],
                    "translations": translations
                }),
                200,
            )
            .await;
            let heading = format!("# {en}\n");
            assert_eq!(displayed["title"], en);
            assert_eq!(displayed["content"]["translations"]["en"]["title"], en);
            assert_eq!(displayed["content"]["translations"]["zh"]["title"], zh);
            assert!(!github_state
                .lock()
                .await
                .target
                .manuscript()
                .starts_with(&heading));

            let mut request = json!({
                "revision": displayed["revision"], "sourceRevision": context["sourceRevision"],
                "targetDigest": context["targetDigest"],
                "changes": {"en": {"title": en}, "zh": {"title": zh}}
            });
            let mut formula = request.clone();
            formula["changes"]["zh"]["title"] = json!("题名 $$x$$");
            let error = expect(&restarted, M::POST, &correction_path, &h, formula, 400).await;
            assert_eq!(error["error"], "formula_in_problem_title");
            assert_eq!(error["path"], "/changes/zh/title");
            for (field, stale) in [
                ("revision", context["revision"].clone()),
                ("sourceRevision", json!("a".repeat(40))),
                ("targetDigest", json!("a".repeat(64))),
            ] {
                let mut invalid = request.clone();
                invalid[field] = stale;
                let error = expect(&restarted, M::POST, &correction_path, &h, invalid, 409).await;
                assert_eq!(error["error"], "source_correction_conflict");
            }

            github_state.lock().await.target.lose_correction_response = true;
            let lost = expect(
                &restarted,
                M::POST,
                &correction_path,
                &h,
                request.clone(),
                503,
            )
            .await;
            assert_eq!(lost["error"], "source_correction_unavailable");
            let result = expect(&restarted, M::POST, &recover, &h, Value::Null, 200).await;
            for field in ["id", "problemId", "title"] {
                assert_eq!(result[field], displayed[field]);
            }
            assert_eq!(result["repository"]["id"], displayed["repository"]["id"]);
            assert_eq!(result["content"]["translations"], translations);
            assert_eq!(
                expect(
                    &restarted,
                    M::POST,
                    &correction_path,
                    &h,
                    request.clone(),
                    200
                )
                .await,
                result
            );
            let corrected = expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
            assert_eq!(corrected["state"], "awaiting_review");
            assert_eq!(corrected["sourceRevision"], github::target_tests::CORRECTED);
            assert_eq!(corrected["targetDigest"], context["targetDigest"]);
            request["revision"] = corrected["revision"].clone();
            request["sourceRevision"] = corrected["sourceRevision"].clone();
            let no_change = expect(&restarted, M::POST, &correction_path, &h, request, 400).await;
            assert_eq!(no_change["error"], "invalid_source_correction");
            {
                let mock = github_state.lock().await;
                let section = format!("## 中文题名\n\n{zh}\n");
                mock.target.assert_corrected(lean_file, lean_file, &section);
                mock.target.assert_registered_titles(en, zh);
                assert!(mock.target.manuscript().starts_with(&heading));
                assert!(mock.target.publication().0.contains(&section));
                assert!(mock
                    .target
                    .publication()
                    .0
                    .contains(&format!("## Title\n\n    {en}\n")));
            }
            restarted.store.db.drop().await.unwrap();
            return;
        }

        if scenario == PublicationPath::ChineseAssumptionsCorrection {
            let assumptions = r"$n \in \mathbb{N}$。";
            let mut translations = recovered["content"]["translations"].clone();
            translations["zh"]["assumptions"] = json!(assumptions);
            let displayed = expect(
                &restarted,
                M::PATCH,
                &format!("{path}/metadata"),
                &h,
                json!({
                    "revision":context["revision"], "title":recovered["title"],
                    "tags":recovered["content"]["tags"], "references":recovered["content"]["references"],
                    "translations":translations
                }),
                200,
            )
            .await;
            assert_eq!(
                displayed["content"]["translations"]["zh"]["assumptions"],
                assumptions
            );
            let registration = &recovered["content"]["targetRegistration"];
            let legacy_json = format!(
                concat!(
                    r#"{{"revision":{},"sourceRevision":{},"targetDigest":{},"changes":{{"#,
                    r#""zh":{{"statement":{},"assumptions":{}}},"#,
                    r#""attribution":{{"authors":{},"locator":{},"priorCredit":{}}}}}}}"#,
                ),
                displayed["revision"],
                context["sourceRevision"],
                context["targetDigest"],
                translations["zh"]["statement"],
                json!(assumptions),
                registration["authors"],
                registration["locator"],
                registration["priorCredit"],
            );
            let mut request: Value = serde_json::from_str(&legacy_json).unwrap();
            github_state.lock().await.target.lose_correction_response = true;
            let lost = expect(
                &restarted,
                M::POST,
                &correction_path,
                &h,
                request.clone(),
                503,
            )
            .await;
            assert_eq!(lost["error"], "source_correction_unavailable");
            let pending = restarted
                .store
                .problems()
                .await
                .unwrap()
                .find_one(doc! {"_id":ObjectId::parse_str(id).unwrap()})
                .await
                .unwrap()
                .unwrap();
            let saved = pending.get_document("sourceCorrection").unwrap();
            assert_eq!(saved.get_str("digest").unwrap(), auth::sha256(&legacy_json));
            assert!(!saved
                .get_document("changes")
                .unwrap()
                .get_document("attribution")
                .unwrap()
                .contains_key("kind"));
            let result = expect(&restarted, M::POST, &recover, &h, Value::Null, 200).await;
            assert_eq!(result["content"]["targetRegistration"], *registration);
            assert_eq!(
                result["content"]["translations"]["zh"]["assumptions"],
                assumptions
            );
            assert_eq!(
                expect(
                    &restarted,
                    M::POST,
                    &correction_path,
                    &h,
                    request.clone(),
                    200
                )
                .await,
                result
            );
            let corrected = expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
            assert_eq!(corrected["state"], "awaiting_review");
            assert_eq!(corrected["sourceRevision"], github::target_tests::CORRECTED);
            assert_eq!(corrected["targetDigest"], context["targetDigest"]);
            request["revision"] = corrected["revision"].clone();
            request["sourceRevision"] = corrected["sourceRevision"].clone();
            assert_eq!(
                expect(&restarted, M::POST, &correction_path, &h, request, 400).await["error"],
                "invalid_source_correction"
            );
            {
                let mock = github_state.lock().await;
                let section = format!("## 中文假设\n\n{assumptions}\n");
                mock.target.assert_corrected(lean_file, lean_file, &section);
                assert!(mock.target.publication().0.contains(&section));
                assert!(!mock.target.manuscript().contains("Registration kind:"));
            }
            restarted.store.db.drop().await.unwrap();
            return;
        }
        let mut submission = review_evidence(STATEMENT);
        submission["revision"] = context["revision"].clone();
        submission["sourceRevision"] = context["sourceRevision"].clone();
        submission["targetDigest"] = context["targetDigest"].clone();
        let attestation = "verified-independent-content-review";
        if scenario == PublicationPath::SourceReview {
            let mut unwarranted = submission.clone();
            unwarranted["replacementAttestation"] = json!(attestation);
            assert_eq!(
                expect(&restarted, M::POST, &endpoint, &h, unwarranted, 409).await["error"],
                "target_replacement_review_conflict"
            );
        }
        let mut stale = submission.clone();
        stale["targetDigest"] = json!("a".repeat(64));
        expect(&restarted, M::POST, &endpoint, &h, stale, 409).await;
        let (gets, batches) = {
            let mock = github_state.lock().await;
            (
                mock.target.registration_file_gets,
                mock.target.registration_file_batches,
            )
        };
        for (pointer, key, rejected) in [
            (
                "/proposal/reading/en",
                "statement",
                "/proposal/reading/en/statement",
            ),
            (
                "/proposal/clauses/0",
                "extra/key~",
                "/proposal/clauses/0/extra~1key~0",
            ),
        ] {
            let mut extra = submission.clone();
            extra.pointer_mut(pointer).unwrap()[key] = json!("server-owned field");
            let error = expect(&restarted, M::POST, &endpoint, &h, extra, 400).await;
            assert_eq!(error["path"], rejected);
        }
        let mut unanchored = submission.clone();
        unanchored["proposal"]["clauses"][0]["excerpt"] = json!("a different statement");
        expect(&restarted, M::POST, &endpoint, &h, unanchored, 400).await;
        if scenario == PublicationPath::SourceReview {
            let mock = github_state.lock().await;
            assert_eq!(mock.target.registration_file_gets - gets, 0);
            assert_eq!(mock.target.registration_file_batches - batches, 1);
        }
        assert_eq!(
            expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await,
            context
        );
        let corrected_statement = r"For every $n \in \mathbb{N}$, $n + 0 = n$.";
        let correction_request = |context: &Value| {
            json!({
                "revision": context["revision"],
                "sourceRevision": context["sourceRevision"],
                "targetDigest": context["targetDigest"],
                "changes": {
                    "en":{"statement":corrected_statement,"assumptions":"n ranges over the natural numbers."},
                    "zh":{"statement":r"对每个 $n \in \mathbb{N}$，都有 $n + 0 = n$。","assumptions":"n 是自然数。"},
                    "attribution":{"authors":["Source Author"],"locator":"Proposition 1","priorCredit":"Source Author stated the original proposition."}
                }
            })
        };
        let mut context = context;
        let replacement =
            "import Mathlib.Data.Nat.Basic\r\n\r\ndef wishpool_target_prop : Prop := ∀ n : Nat, (n + 0 = n)";
        if correction_recovery {
            let mut invalid = correction_request(&context);
            invalid["changes"]["en"]["statement"] = json!("TODO");
            assert_eq!(
                expect(&restarted, M::POST, &correction_path, &h, invalid, 400).await["error"],
                "invalid_source_correction"
            );
            let original_registration = &recovered["content"]["targetRegistration"];
            let mut request = json!({
                "revision":context["revision"], "sourceRevision":context["sourceRevision"],
                "targetDigest":context["targetDigest"],
                "changes":{"attribution":{
                    "kind":"written-result", "authors":original_registration["authors"],
                    "locator":original_registration["locator"], "priorCredit":original_registration["priorCredit"]
                }}
            });
            if replace_target {
                request["changes"] = json!({"leanStatement":replacement});
                let mut invalid = request.clone();
                invalid["changes"]["leanStatement"] =
                    json!("import Mathlib\n\ndef wishpool_target_prop : Prop := by sorry\n");
                let result = expect(&restarted, M::POST, &correction_path, &h, invalid, 400).await;
                assert_eq!(result["error"], "invalid_lean_target");
                assert_eq!(result["path"], "/changes/leanStatement");
                assert!(!result["diagnostic"].as_str().unwrap().is_empty());
                for input in [" \r\n\t".to_owned(), "é".repeat(32_769)] {
                    let mut invalid = request.clone();
                    invalid["changes"]["leanStatement"] = json!(input);
                    assert_eq!(
                        expect(&restarted, M::POST, &correction_path, &h, invalid, 400).await
                            ["error"],
                        "invalid_source_correction"
                    );
                }
            } else {
                assert_eq!(original_registration["kind"], "open-question");
                for kind in [json!("other"), Value::Null] {
                    let mut invalid = request.clone();
                    invalid["changes"]["attribution"]["kind"] = kind;
                    invalid["changes"]["attribution"]["priorCredit"] =
                        json!("Corrected prior credit.");
                    assert_eq!(
                        expect(&restarted, M::POST, &correction_path, &h, invalid, 400).await
                            ["error"],
                        "invalid_source_correction"
                    );
                }
            }
            let mut unchanged = request.clone();
            if replace_target {
                unchanged["changes"]["leanStatement"] =
                    recovered["content"]["leanStatement"].clone();
            } else {
                unchanged["changes"]["attribution"]["kind"] = json!("open-question");
            }
            assert_eq!(
                expect(&restarted, M::POST, &correction_path, &h, unchanged, 400).await["error"],
                "invalid_source_correction"
            );
            if replace_target {
                let mut stale = request.clone();
                stale["targetDigest"] = json!("a".repeat(64));
                assert_eq!(
                    expect(&restarted, M::POST, &correction_path, &h, stale, 409).await["error"],
                    "source_correction_conflict"
                );
            }
            expect(
                &restarted,
                M::POST,
                &correction_path,
                &wrong_origin,
                request.clone(),
                403,
            )
            .await;
            assert_eq!(
                expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await,
                context
            );
            assert_eq!(github_state.lock().await.target.mutations, 2);

            let gate = Arc::new(github::Gate::default());
            {
                let mut mock = github_state.lock().await;
                mock.correction_gate = Some(gate.clone());
                mock.target.lose_correction_response = true;
                mock.target.lose_registration_response = true;
            }
            let write = expect(
                &restarted,
                M::POST,
                &correction_path,
                &h,
                request.clone(),
                503,
            );
            let compete = async {
                tokio::time::timeout(Duration::from_secs(5), gate.submitted.notified())
                    .await
                    .unwrap();
                let pending = expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
                assert_eq!(pending["state"], "correction_pending");
                assert_eq!(pending["sourceRevision"], BOUND);
                assert_eq!(
                    expect(&restarted, M::POST, &endpoint, &h, submission.clone(), 409).await
                        ["error"],
                    "source_correction_conflict"
                );
                let mut different = request.clone();
                if replace_target {
                    different["changes"]["leanStatement"] = json!("True");
                } else {
                    different["changes"]["attribution"]["kind"] = json!("open-question");
                }
                expect(&restarted, M::POST, &correction_path, &h, different, 409).await;
                gate.release.notify_one();
            };
            let (lost_source, ()) = tokio::join!(write, compete);
            assert_eq!(lost_source["error"], "source_correction_unavailable");
            assert_eq!(lost_source["provider"]["httpStatus"], 502);
            assert_eq!(github_state.lock().await.target.mutations, 3);

            let lost_registry = expect(
                &restarted,
                M::POST,
                &correction_path,
                &h,
                request.clone(),
                503,
            )
            .await;
            assert_eq!(lost_registry["provider"]["httpStatus"], 502);
            assert_eq!(github_state.lock().await.target.mutations, 4);
            let corrected = expect(
                &restarted,
                M::POST,
                &recover,
                &review_headers,
                Value::Null,
                200,
            )
            .await;
            let repeated = expect(&restarted, M::POST, &correction_path, &h, request, 200).await;
            assert_eq!(repeated, corrected);
            assert_eq!(corrected["id"], recovered["id"]);
            assert_eq!(corrected["problemId"], recovered["problemId"]);
            assert_eq!(corrected["repository"]["id"], recovered["repository"]["id"]);
            assert_eq!(
                corrected["repository"]["url"],
                recovered["repository"]["url"]
            );
            assert_eq!(
                corrected["publishedRevision"],
                recovered["publishedRevision"]
            );
            let mut expected_content = recovered["content"].clone();
            let expected_lean = if replace_target {
                expected_content["leanStatement"] = json!(replacement);
                replacement
            } else {
                expected_content["targetRegistration"]["kind"] = json!("written-result");
                lean_file
            };
            assert_eq!(corrected["content"], expected_content);
            {
                let mock = github_state.lock().await;
                let section = if replace_target {
                    "Previous manuscript commit:"
                } else {
                    "Registration kind: `written-result`"
                };
                mock.target
                    .assert_corrected(lean_file, expected_lean, section);
                assert!(mock.target.publication().0.contains(section));
            }
            let new_context = expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
            assert_eq!(new_context["state"], "awaiting_review");
            assert_eq!(
                new_context["sourceRevision"],
                github::target_tests::CORRECTED
            );
            assert_eq!(
                new_context["targetDigest"],
                mathesis_verifier::digest(expected_lean)
            );
            assert_ne!(
                new_context["reviewerOperation"],
                context["reviewerOperation"]
            );
            let mut old = submission.clone();
            old["revision"] = new_context["revision"].clone();
            assert_eq!(
                expect(&restarted, M::POST, &endpoint, &review_headers, old, 409).await["error"],
                "stale_source_review"
            );
            context = new_context;
            submission["revision"] = context["revision"].clone();
            submission["sourceRevision"] = context["sourceRevision"].clone();
            if replace_target {
                assert_eq!(
                    expect(
                        &restarted,
                        M::POST,
                        &endpoint,
                        &review_headers,
                        submission.clone(),
                        409
                    )
                    .await["error"],
                    "stale_source_review"
                );
                submission["targetDigest"] = context["targetDigest"].clone();
                submission["proposal"]["clauses"][0]["lean_fragment"] =
                    json!("∀ n : Nat, (n + 0 = n)");
                let tokens_before_review = github_state.lock().await.target.tokens;
                assert_eq!(
                    expect(&restarted, M::POST, &endpoint, &h, submission.clone(), 409).await
                        ["error"],
                    "target_replacement_review_conflict"
                );
                assert_eq!(
                    expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await,
                    context
                );
                {
                    let mock = github_state.lock().await;
                    assert_eq!(mock.target.mutations, 4);
                    assert_eq!(mock.target.tokens, tokens_before_review);
                }
                let independent = expect(
                    &restarted,
                    M::GET,
                    &endpoint,
                    &review_headers,
                    Value::Null,
                    200,
                )
                .await;
                assert_eq!(independent["revision"], context["revision"]);
                assert_eq!(independent["sourceRevision"], context["sourceRevision"]);
                assert_eq!(independent["targetDigest"], context["targetDigest"]);
                assert_ne!(
                    independent["reviewerOperation"],
                    context["reviewerOperation"]
                );
            }
        }
        if replace_target {
            submission["replacementAttestation"] = json!(attestation);
            assert_eq!(
                expect(
                    &restarted,
                    M::POST,
                    &endpoint,
                    &review_headers,
                    submission.clone(),
                    409
                )
                .await["error"],
                "target_replacement_review_conflict"
            );
            let mut wrong_target = submission.clone();
            wrong_target["targetDigest"] = json!("a".repeat(64));
            assert_eq!(
                expect(&restarted, M::POST, &endpoint, &h, wrong_target, 409).await["error"],
                "stale_source_review"
            );
            let mut unanchored = submission.clone();
            unanchored["proposal"]["clauses"][0]["excerpt"] = json!("not in this manuscript");
            expect(&restarted, M::POST, &endpoint, &h, unanchored, 400).await;

            // Exercise role and action permission separately, including a member allowed to review.
            let policy_path = "/api/v1/admin/permissions";
            let mut policy = json!({
                "organizationId":"publisher", "subject":"publisher-user", "revision":0,
                "action":"problem.review", "roles":["member"]
            });
            let changed = expect(&restarted, M::PUT, policy_path, &h, policy.clone(), 200).await;
            expect(&restarted, M::POST, &endpoint, &h, submission.clone(), 403).await;
            *reviewer_role.lock().unwrap() = "member";
            assert_eq!(
                expect(&restarted, M::POST, &endpoint, &h, submission.clone(), 409).await["error"],
                "target_replacement_review_conflict"
            );
            *reviewer_role.lock().unwrap() = "admin";
            policy["revision"] = changed["revision"].clone();
            policy["roles"] = Value::Null;
            expect(&restarted, M::PUT, policy_path, &h, policy, 200).await;
            review_headers = h.clone();
        }
        if scenario == PublicationPath::SourceReview {
            github_state.lock().await.target.stale_bound_pull = true;
        }
        let accepted = expect(
            &restarted,
            M::POST,
            &endpoint,
            &review_headers,
            submission.clone(),
            200,
        )
        .await;
        assert!(
            accepted["provisioning"]["errorCode"].is_null(),
            "{accepted}"
        );
        assert_eq!(accepted["stage"], "provisioning");
        if scenario == PublicationPath::SourceReview {
            use crate::provisioning::{PublisherWorker, VerifyPublisherInbox};

            let (branch, head) = {
                let mut mock = github_state.lock().await;
                assert!(mock.target.review_base_map_readbacks.is_empty());
                assert_eq!(mock.target.review_packet_queries, 0);
                let (branch, head, draft) = mock.target.review_pr();
                assert!(draft);
                let identity = (branch.to_owned(), head.to_owned());
                mock.target.stale_bound_pull = false;
                mock.target.review_check_skipped = true;
                identity
            };
            let skipped = json!({
                "action":"completed", "repository":{"id":github::REPOSITORY},
                "workflow_run":{
                    "id":504, "run_attempt":1, "workflow_id":72, "status":"completed",
                    "conclusion":"skipped", "path":".github/workflows/paper-proof.yml",
                    "event":"pull_request_target", "head_branch":branch, "head_sha":head,
                    "repository":{"id":github::REPOSITORY},
                    "head_repository":{"id":github::REPOSITORY},
                }
            });
            assert_eq!(deliver(&restarted, &skipped, "wrong-signature").await, 401);
            let mut app_delivery = skipped.clone();
            app_delivery["installation"] = json!({"id":20});
            assert_eq!(
                deliver(&restarted, &app_delivery, "test-app-webhook-key").await,
                204
            );
            let mut requested = skipped.clone();
            requested["action"] = json!("requested");
            assert_eq!(deliver(&restarted, &requested, secret).await, 204);
            for (field, value) in [
                ("path", json!(".github/workflows/paper-proof.yml.bak")),
                ("event", json!("pull_request")),
                ("head_branch", json!("feat/ordinary-proof")),
                (
                    "head_branch",
                    json!(format!("feat/source-review-{}", "0".repeat(64))),
                ),
                ("head_sha", json!("invalid-head")),
                ("head_repository", json!({"id":42})),
                ("status", json!("in_progress")),
                ("conclusion", json!("cancelled")),
            ] {
                let mut unrelated = skipped.clone();
                unrelated["workflow_run"][field] = value;
                assert_eq!(
                    deliver(&restarted, &unrelated, secret).await,
                    204,
                    "{field}"
                );
            }
            // Other passing PR checks provide no source-admission evidence.
            for (path, trigger) in [
                (".github/workflows/file-checks.yml", "pull_request"),
                (".github/workflows/paper-proof.yml", "pull_request"),
                (
                    ".github/workflows/pr-conventions.yml",
                    "pull_request_target",
                ),
            ] {
                let mut unrelated = skipped.clone();
                unrelated["workflow_run"]["path"] = json!(path);
                unrelated["workflow_run"]["event"] = json!(trigger);
                unrelated["workflow_run"]["conclusion"] = json!("success");
                assert_eq!(deliver(&restarted, &unrelated, secret).await, 204);
            }
            let records = restarted.store.problems().await.unwrap();
            let pending = || async {
                let row = records
                    .find_one(doc! {"_id": ObjectId::parse_str(id).unwrap()})
                    .await
                    .unwrap()
                    .unwrap();
                row.get_array("pendingPublisherRuns").unwrap().clone()
            };

            // Deliver a signed completion for the earlier packet commit on the same branch.
            let mut old_head = skipped.clone();
            old_head["workflow_run"]["id"] = json!(505);
            old_head["workflow_run"]["head_sha"] = json!(github::target_tests::REVIEW_PACKET);
            assert_eq!(deliver(&restarted, &old_head, secret).await, 202);
            let saved = pending().await[0].as_document().unwrap().clone();
            // Entries persisted by the earlier webhook carry a trigger but no workflow path.
            let mut ordinary = saved.clone();
            ordinary.insert("event", "pull_request");
            ordinary.remove("skippedReview");
            records
                .update_one(
                    doc! {"_id": ObjectId::parse_str(id).unwrap()},
                    doc! {"$set":{"pendingPublisherRuns":[ordinary]}},
                )
                .await
                .unwrap();
            let actor = PublisherWorker::spawn(restarted.clone());
            let tokens = github_state.lock().await.target.tokens;
            assert_eq!(actor.ask(VerifyPublisherInbox).await.unwrap(), None);
            assert!(pending().await.is_empty());
            assert_eq!(github_state.lock().await.target.tokens, tokens);
            assert_eq!(deliver(&restarted, &old_head, secret).await, 202);
            assert_eq!(actor.ask(VerifyPublisherInbox).await.unwrap(), None);
            assert!(pending().await.is_empty());
            {
                let mut mock = github_state.lock().await;
                assert_eq!(
                    mock.target.review_pr(),
                    (branch.as_str(), head.as_str(), true)
                );
                mock.target.stale_bound_pull = true;
            }

            assert_eq!(deliver(&restarted, &skipped, secret).await, 202);
            let inbox = pending().await;
            assert_eq!(inbox.len(), 1);
            assert_eq!(
                inbox[0].as_document().unwrap().get_str("head").unwrap(),
                head
            );
            assert_eq!(actor.ask(VerifyPublisherInbox).await.unwrap(), None);
            assert_eq!(pending().await, inbox);
            {
                let mut mock = github_state.lock().await;
                assert_eq!(
                    mock.target.review_pr(),
                    (branch.as_str(), head.as_str(), true)
                );
                mock.target.stale_bound_pull = false;
            }
            // Consume the same persisted run once GitHub's PR read catches up.
            assert_eq!(actor.ask(VerifyPublisherInbox).await.unwrap(), None);
            assert!(pending().await.is_empty());
            {
                let mock = github_state.lock().await;
                assert_eq!(
                    mock.target.review_pr(),
                    (branch.as_str(), head.as_str(), false)
                );
            }

            let object = ObjectId::parse_str(id).unwrap();
            let same_topic = doc! {"_id":object};
            let saved = records.find_one(same_topic.clone()).await.unwrap().unwrap();
            let wait = saved
                .get_document("provisioning")
                .unwrap()
                .get_document("reviewWait")
                .unwrap();
            assert_eq!(wait.get_str("head").unwrap(), head);
            assert_eq!(wait.get_i64("pull").unwrap(), 3);
            let requests = github_state.lock().await.provider_requests;
            let replica = connect().await;
            tokio::spawn(async move { replica.problem_provisioner.resume_paper(object).await })
                .await
                .unwrap()
                .unwrap();
            assert_eq!(github_state.lock().await.provider_requests, requests);
            // An acknowledged redelivery and a delayed event for a superseded head need no GitHub read.
            for duplicate in [&skipped, &old_head] {
                assert_eq!(deliver(&restarted, duplicate, secret).await, 202);
                assert_eq!(actor.ask(VerifyPublisherInbox).await.unwrap(), None);
            }
            assert_eq!(github_state.lock().await.provider_requests, requests);
            // Legacy overdue waits remain idle until a signed delivery or explicit recovery.
            records.update_one(same_topic, doc! {"$set":{"provisioning.reviewWait.dueAt":mongodb::bson::DateTime::from_millis(0)}}).await.unwrap();
            assert_eq!(actor.ask(VerifyPublisherInbox).await.unwrap(), None);
            assert_eq!(github_state.lock().await.provider_requests, requests);
            let restored = expect(
                &restarted,
                M::POST,
                &format!("{path}/recover"),
                &h,
                Value::Null,
                200,
            )
            .await;
            assert_eq!(restored["provisioning"]["step"], "awaiting_target");
            assert!(restored["provisioning"]["errorCode"].is_null());
            assert!(github_state.lock().await.provider_requests > requests);
            // The scoped GitHub read still reports the maintenance run as skipped.
            let mut reported_success = skipped;
            reported_success["workflow_run"]["conclusion"] = json!("success");
            assert_eq!(deliver(&restarted, &reported_success, secret).await, 202);
            assert_eq!(actor.ask(VerifyPublisherInbox).await.unwrap(), None);
            actor.stop_gracefully().await.unwrap();
            actor.wait_for_shutdown().await;
            {
                let mut mock = github_state.lock().await;
                assert_eq!(
                    mock.target.review_pr(),
                    (branch.as_str(), head.as_str(), false)
                );
                mock.target.review_check_skipped = false;
            }
        }
        let resumed = expect(
            &restarted,
            M::POST,
            &endpoint,
            &review_headers,
            submission.clone(),
            200,
        )
        .await;
        assert_eq!(accepted["revision"], resumed["revision"]);
        if replace_target {
            let mut missing_attestation = submission.clone();
            missing_attestation
                .as_object_mut()
                .unwrap()
                .remove("replacementAttestation");
            assert_eq!(
                expect(&restarted, M::POST, &endpoint, &h, missing_attestation, 409).await["error"],
                "source_review_conflict"
            );
        }
        assert_eq!(
            expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await["state"],
            "submitted"
        );
        if let PublicationPath::FailedReviewCorrection(index, correction_case) = scenario {
            let examples: Vec<Value> =
                serde_json::from_str(include_str!("fixtures/failed-source-reviews.json")).unwrap();
            let example = &examples[index];
            let records = restarted.store.problems().await.unwrap();
            let id = ObjectId::parse_str(id).unwrap();
            let stored_id = doc! {"_id":id};
            let original = records.find_one(stored_id.clone()).await.unwrap().unwrap();
            let old_review = original.get_document("sourceReview").unwrap();
            let audit: Value = mongodb::bson::deserialize_from_document(
                old_review.get_document("audit").unwrap().clone(),
            )
            .unwrap();
            let branch = format!(
                "feat/source-review-{}",
                mathesis_verifier::digest(
                    &mathesis_proof_harness::preparation::packed(&audit).unwrap()
                )
            );
            let mut completed = event.clone();
            completed["workflow_run"]["event"] = json!("pull_request_target");
            completed["workflow_run"]["path"] = json!(".github/workflows/paper-proof.yml");
            completed["workflow_run"]["head_branch"] = json!(branch);
            completed["workflow_run"]["id"] = example["run"]["id"].clone();
            completed["workflow_run"]["run_attempt"] = example["run"]["run_attempt"].clone();
            completed["workflow_run"]["workflow_id"] = json!(72);
            completed["workflow_run"]["conclusion"] = example["run"]["conclusion"].clone();
            let requests = {
                let mut mock = github_state.lock().await;
                completed["workflow_run"]["head_sha"] = json!(mock.target.review_pr().1);
                mock.target.review_check_complete = true;
                mock.target.review_check_failed = true;
                mock.target.failed_run = example["run"]["id"].as_u64().unwrap();
                mock.target.failed_steps = json!([
                    {"name":"Prepare the pinned offline environment","conclusion":"failure"}
                ]);
                mock.provider_requests
            };
            let mut stale = completed.clone();
            stale["workflow_run"]["head_sha"] = json!(github::target_tests::REVIEW_PACKET);
            assert_eq!(deliver(&restarted, &stale, secret).await, 202);
            verify_pending_publishers(&restarted).await;
            assert_eq!(github_state.lock().await.provider_requests, requests);
            assert_eq!(deliver(&restarted, &completed, secret).await, 202);
            verify_pending_publishers(&restarted).await;
            let state = &example["state"];
            records
                .update_one(
                    stored_id.clone(),
                    doc! {"$set":{"revision":state["revision"].as_i64().unwrap()}},
                )
                .await
                .unwrap();
            let failed = expect(&restarted, M::GET, &path, &h, Value::Null, 200).await;
            assert_eq!(failed["stage"], state["stage"]);
            assert_eq!(failed["provisioning"], state["step"]);
            let mut failed_context =
                expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
            assert_eq!(failed_context["state"], state["reviewState"]);

            let replacement = "∀ n : Nat, (n + 0 = n)";
            let request_for = |context: &Value| {
                json!({
                    "revision":context["revision"],"sourceRevision":context["sourceRevision"],
                    "targetDigest":context["targetDigest"],"changes":{"leanStatement":replacement},
                })
            };
            {
                let mut mock = github_state.lock().await;
                if index == 0 {
                    mock.target.merge_after_evidence = true;
                } else {
                    mock.target.change_head_after_evidence = true;
                }
                mock.target.reset_failed_evidence_read();
            }
            expect(
                &restarted,
                M::POST,
                &correction_path,
                &h,
                request_for(&failed_context),
                409,
            )
            .await;
            {
                let snapshot = records.find_one(stored_id.clone()).await.unwrap().unwrap();
                assert_eq!(snapshot.get_document("sourceReview").unwrap(), old_review);
                assert!(!snapshot.contains_key("sourceCorrection"));
                let mut mock = github_state.lock().await;
                assert_eq!(mock.target.close_calls, 0);
                mock.target.merge_after_evidence = false;
                mock.target.change_head_after_evidence = false;
                mock.target.lose_correction_response = true;
            }
            failed_context = expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
            let request = request_for(&failed_context);
            if correction_case != FailedCorrectionPath::RecoverWrite {
                let replica = connect().await;
                if correction_case == FailedCorrectionPath::LegacyRestart {
                    {
                        let mut mock = github_state.lock().await;
                        mock.target.review_closed = true;
                        mock.target.reject_correction_before_write = true;
                    }
                    expect(&restarted, M::POST, &correction_path, &h, request, 503).await;
                    records
                        .update_one(
                            stored_id.clone(),
                            doc! {
                                "$set": {"sourceCorrection.reviewClosed": true},
                                "$unset": {"sourceCorrection.writing": ""},
                            },
                        )
                        .await
                        .unwrap();
                    {
                        let mut mock = github_state.lock().await;
                        // The legacy operation observed closure before the PR moved.
                        mock.target.change_head_after_evidence = true;
                        mock.target.lose_fence_response = true;
                    }
                    expect(&replica, M::POST, &recover, &h, Value::Null, 409).await;
                } else {
                    let gate = Arc::new(github::Gate::default());
                    github_state.lock().await.correction_gate = Some(gate.clone());
                    let first = expect(&restarted, M::POST, &correction_path, &h, request, 409);
                    let competing = async {
                        // The first writer is already at GitHub, after its PR GET.
                        gate.submitted.notified().await;
                        github_state.lock().await.target.change_head_after_evidence = true;
                        expect(&replica, M::POST, &recover, &h, Value::Null, 409).await;
                        gate.release.notify_one();
                    };
                    tokio::join!(first, competing);
                }
                let snapshot = records.find_one(stored_id).await.unwrap().unwrap();
                assert_eq!(snapshot.get_document("sourceReview").unwrap(), old_review);
                assert!(!snapshot.contains_key("sourceCorrection"));
                assert_eq!(
                    expect(&replica, M::GET, &endpoint, &h, Value::Null, 200).await["state"],
                    "submitted"
                );
                {
                    let mock = github_state.lock().await;
                    assert!(mock.target.correction_fenced);
                    assert!(!mock.target.correction_written());
                    assert_eq!(mock.target.close_calls, 0);
                    if correction_case == FailedCorrectionPath::InFlight {
                        assert!(mock.target.original_review_is_open());
                    } else {
                        assert_eq!(
                            snapshot
                                .get_array("cancelledSourceCorrections")
                                .unwrap()
                                .len(),
                            1
                        );
                    }
                }
                restarted.store.db.drop().await.unwrap();
                return;
            }
            let submit = expect(
                &restarted,
                M::POST,
                &correction_path,
                &h,
                request.clone(),
                503,
            );
            let lost = if index == 0 {
                let merge = Arc::new(github::Gate::default());
                {
                    let mut mock = github_state.lock().await;
                    mock.review_merge_gate = Some(merge.clone());
                    mock.target.failed_run = 0;
                    mock.target.review_check_failed = false;
                }
                let stale_app = restarted.clone();
                let stale =
                    tokio::spawn(async move { stale_app.problem_provisioner.resume(id).await });
                let correct = async {
                    // An already-running admission has fetched successful job evidence.
                    // A newer failed attempt is now the current evidence for correction.
                    merge.submitted.notified().await;
                    {
                        let mut mock = github_state.lock().await;
                        mock.target.failed_run = example["run"]["id"].as_u64().unwrap();
                        mock.target.review_check_failed = true;
                    }
                    let response = submit.await;
                    merge.release.notify_one();
                    response
                };
                let (old_admission, response) = tokio::join!(stale, correct);
                assert!(matches!(
                    old_admission.unwrap(),
                    Err(crate::provisioning::ResumeError::Changed)
                ));
                assert!(github_state.lock().await.target.original_review_is_open());
                response
            } else {
                submit.await
            };
            assert_eq!(lost["provider"]["httpStatus"], 502);
            {
                let mut mock = github_state.lock().await;
                assert_eq!(mock.target.close_calls, 0);
                assert!(mock.target.original_review_is_open());
                mock.target.change_head_after_evidence = true;
                mock.target.correction_history_unavailable = true;
            }
            let restarted = connect().await;
            let unknown = expect(&restarted, M::POST, &recover, &h, Value::Null, 503).await;
            assert_eq!(unknown["provider"]["httpStatus"], 504);
            assert_eq!(
                expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await["state"],
                "correction_pending"
            );
            github_state
                .lock()
                .await
                .target
                .correction_history_unavailable = false;
            assert_eq!(deliver(&restarted, &completed, secret).await, 204);

            let corrected = expect(&restarted, M::POST, &recover, &h, Value::Null, 200).await;
            assert_eq!(corrected["id"], failed["id"]);
            assert_eq!(corrected["problemId"], failed["problemId"]);
            assert_eq!(
                expect(&restarted, M::POST, &correction_path, &h, request, 200).await,
                corrected
            );
            let new = expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
            assert_eq!(new["state"], "awaiting_review");
            assert_ne!(new["sourceRevision"], failed_context["sourceRevision"]);
            assert_ne!(new["targetDigest"], failed_context["targetDigest"]);
            let row = records.find_one(stored_id.clone()).await.unwrap().unwrap();
            assert!(!row.contains_key("sourceReview"));
            let archive = row.get_array("supersededSourceReviews").unwrap();
            assert_eq!(archive.len(), 1);
            let archive = archive[0].as_document().unwrap();
            assert_eq!(archive.get_document("review").unwrap(), old_review);
            assert_eq!(
                archive
                    .get_document("failure")
                    .unwrap()
                    .get_i64("runId")
                    .unwrap(),
                example["run"]["id"].as_i64().unwrap()
            );
            assert_eq!(
                archive.get_str("replacementSourceRevision").unwrap(),
                new["sourceRevision"].as_str().unwrap()
            );
            assert_eq!(github_state.lock().await.target.close_calls, 0);

            submission["revision"] = new["revision"].clone();
            expect(
                &restarted,
                M::POST,
                &endpoint,
                &review_headers,
                submission.clone(),
                409,
            )
            .await;
            submission["sourceRevision"] = new["sourceRevision"].clone();
            expect(
                &restarted,
                M::POST,
                &endpoint,
                &review_headers,
                submission.clone(),
                409,
            )
            .await;
            submission["targetDigest"] = new["targetDigest"].clone();
            assert_eq!(
                expect(&restarted, M::POST, &endpoint, &h, submission.clone(), 409).await["error"],
                "target_replacement_review_conflict"
            );
            submission["proposal"]["clauses"][0]["lean_fragment"] = json!(replacement);
            github_state.lock().await.target.allow_another_review();
            let fresh = expect(
                &restarted,
                M::POST,
                &endpoint,
                &review_headers,
                submission,
                200,
            )
            .await;
            assert_eq!(fresh["stage"], "provisioning");
            let row = records.find_one(stored_id).await.unwrap().unwrap();
            let review = row.get_document("sourceReview").unwrap();
            assert_eq!(review.get_str("reviewerSubject").unwrap(), "reviewer-user");
            assert_eq!(
                review.get_str("targetDigest").unwrap(),
                new["targetDigest"].as_str().unwrap()
            );
            restarted.store.db.drop().await.unwrap();
            return;
        }
        let submitted = expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
        let mut competing = correction_request(&submitted);
        competing["changes"]["en"]["assumptions"] =
            json!("Another correction to a submitted source.");
        competing["changes"]["leanStatement"] = json!("True");
        expect(&restarted, M::POST, &correction_path, &h, competing, 409).await;
        submission["audit"]["source_completeness_argument"] = json!(format!(
            "Another audit: {IDENTITY_ARGUMENT} {IDENTITY_ARGUMENT}"
        ));
        expect(
            &restarted,
            M::POST,
            &endpoint,
            &review_headers,
            submission,
            409,
        )
        .await;
        let stored = restarted
            .store
            .problems()
            .await
            .unwrap()
            .find_one(doc! {"_id":ObjectId::parse_str(draft["id"].as_str().unwrap()).unwrap()})
            .await
            .unwrap()
            .unwrap();
        if replace_target {
            let replacement = stored
                .get_document("frozen")
                .unwrap()
                .get_document("targetReplacement")
                .unwrap();
            assert_eq!(replacement.get_str("subject").unwrap(), "publisher-user");
            assert_eq!(
                replacement.get_str("sourceRevision").unwrap(),
                context["sourceRevision"].as_str().unwrap()
            );
            assert_eq!(
                replacement.get_str("targetDigest").unwrap(),
                context["targetDigest"].as_str().unwrap()
            );
            let review = stored.get_document("sourceReview").unwrap();
            assert_eq!(review.get_str("reviewerSubject").unwrap(), "publisher-user");
            assert_eq!(
                review.get_str("replacementAttestation").unwrap(),
                attestation
            );
            assert_eq!(
                review.get_str("sourceRevision").unwrap(),
                replacement.get_str("sourceRevision").unwrap()
            );
            assert_eq!(
                review.get_str("targetDigest").unwrap(),
                replacement.get_str("targetDigest").unwrap()
            );
        }
        if scenario == PublicationPath::CorrectionRecovery {
            let review = stored.get_document("sourceReview").unwrap();
            let proposal = review.get_document("proposal").unwrap();
            assert_eq!(proposal.get_str("kind").unwrap(), "written-result");
            let source = proposal.get_document("source").unwrap();
            assert_eq!(
                source.get_str("revision").unwrap(),
                context["sourceRevision"].as_str().unwrap()
            );
        }
        let audit: Value = mongodb::bson::deserialize_from_document(
            stored
                .get_document("sourceReview")
                .unwrap()
                .get_document("audit")
                .unwrap()
                .clone(),
        )
        .unwrap();
        let branch = format!(
            "feat/source-review-{}",
            mathesis_verifier::digest(
                &mathesis_proof_harness::preparation::packed(&audit).unwrap()
            )
        );
        let mut completed = event.clone();
        completed["workflow_run"]["event"] = json!("pull_request_target");
        completed["workflow_run"]["path"] = json!(".github/workflows/paper-proof.yml");
        completed["workflow_run"]["head_branch"] = json!(branch);
        {
            let mut mock = github_state.lock().await;
            let (_, head, draft) = mock.target.review_pr();
            assert!(!draft);
            completed["workflow_run"]["id"] = json!(503);
            completed["workflow_run"]["workflow_id"] = json!(72);
            completed["workflow_run"]["head_sha"] = json!(head);
            mock.target.review_check_complete = true;
            mock.target.reject_review_merge = scenario == PublicationPath::SourceReview;
        }
        assert_eq!(deliver(&restarted, &completed, secret).await, 202);
        verify_pending_publishers(&restarted).await;
        if scenario == PublicationPath::SourceReview {
            let rejected = expect(&restarted, M::GET, &path, &h, Value::Null, 200).await;
            assert_eq!(rejected["stage"], "failed");
            assert_eq!(rejected["provisioning"]["httpStatus"], 405);
            let reads_before_retry = {
                let mut mock = github_state.lock().await;
                assert!(mock.target.original_review_is_open());
                mock.target.reject_review_merge = false;
                mock.target.concurrent_review_merge = true;
                mock.target.source_commit_reads
            };
            assert_eq!(deliver(&restarted, &completed, secret).await, 202);
            verify_pending_publishers(&restarted).await;
            let landed = expect(&restarted, M::GET, &path, &h, Value::Null, 200).await;
            assert_eq!(landed["stage"], "provisioning");
            assert_eq!(landed["provisioning"]["step"], "awaiting_target");
            assert!(landed["provisioning"]["errorCode"].is_null());
            let mock = github_state.lock().await;
            assert!(!mock.target.original_review_is_open());
            assert_eq!(mock.target.source_commit_reads - reads_before_retry, 1);
        }
        github_state.lock().await.target.publish_elaboration();
        assert_eq!(deliver(&restarted, &event, secret).await, 202);
        verify_pending_publishers(&restarted).await;
        let ready = expect(&restarted, M::GET, &path, &h, Value::Null, 200).await;
        assert_eq!(ready["stage"], "ready", "{ready}");
        if scenario == PublicationPath::SourceReview {
            let mut ordinary = completed;
            ordinary["workflow_run"]["head_branch"] = json!("feat/ordinary-proof");
            ordinary["workflow_run"]["conclusion"] = json!("skipped");
            assert_eq!(deliver(&restarted, &ordinary, secret).await, 204);
        }
        if replay_pinned_read {
            let public = expect(
                &restarted,
                M::GET,
                &format!("/api/v1/problems/{name}"),
                &HeaderMap::new(),
                Value::Null,
                200,
            )
            .await;
            assert_eq!(public["target"]["digest"], context["targetDigest"]);
            assert_eq!(
                public["target"]["baselineSha"],
                github::target_tests::ADMITTED
            );
            assert_eq!(public["repository"]["id"], published["repository"]["id"]);
            assert_eq!(ready["id"], published["id"]);
            assert_eq!(ready["problemId"], name);
            assert_eq!(github_state.lock().await.generate_calls, 1);
            let replayed = expect(
                &restarted,
                M::POST,
                direct_path,
                &direct_headers(),
                content.clone(),
                200,
            )
            .await;
            assert_eq!(replayed, ready);
            assert!(replayed.get("paperOrigin").is_none());
            let publications = restarted.store.problems().await.unwrap();
            let record = publications
                .find_one(doc! {"problemId":name})
                .await
                .unwrap()
                .unwrap();
            assert!(!record.contains_key("paperOrigin"));
            assert!(!record.contains_key("paperPreReview"));
            assert!(record.contains_key("sourceReview"));
            assert_eq!(
                restarted
                    .store
                    .db
                    .collection::<mongodb::bson::Document>("papers")
                    .count_documents(doc! {})
                    .await
                    .unwrap(),
                0
            );
        }
        let ready_context = expect(&restarted, M::GET, &endpoint, &h, Value::Null, 200).await;
        let rejected = expect(
            &restarted,
            M::POST,
            &correction_path,
            &h,
            json!({
                "revision": ready_context["revision"],
                "sourceRevision": ready_context["sourceRevision"],
                "targetDigest": ready_context["targetDigest"],
                "changes": {"leanStatement": "True"}
            }),
            409,
        )
        .await;
        assert_eq!(rejected["error"], "source_correction_conflict");
        let final_state = restarted
            .store
            .problems()
            .await
            .unwrap()
            .find_one(doc! {"_id":stored.get_object_id("_id").unwrap()})
            .await
            .unwrap()
            .unwrap();
        let final_target = final_state.get_document("target").unwrap();
        assert_eq!(final_target.get_i64("admissionPullRequest").unwrap(), 3);
        assert_eq!(
            final_target.get_str("digest").unwrap(),
            context["targetDigest"].as_str().unwrap()
        );
        assert_eq!(
            ready["content"]["leanStatement"],
            if replace_target {
                json!(replacement)
            } else {
                draft["content"]["leanStatement"].clone()
            }
        );
        let ready = if scenario == PublicationPath::SourceReview {
            let sign = format!("{path}/title-erratum");
            let request = json!({
                "revision": ready_context["revision"], "sourceRevision": ready_context["sourceRevision"],
                "targetDigest": ready_context["targetDigest"], "pullRequest": 5,
                "baseSha": "b".repeat(40), "headSha": "c".repeat(40),
                "manuscriptDigest": "e".repeat(64), "attestation": "verified-independent-content-review",
            });
            let sign_request =
                |body| expect(&restarted, M::POST, &sign, &review_headers, body, 200);
            let (first, concurrent) =
                tokio::join!(sign_request(request.clone()), sign_request(request.clone()));
            assert_eq!(first, concurrent);
            assert_eq!(first["review"]["signedByOriginalReviewer"], true);
            let signed = expect(&restarted, M::GET, &path, &h, Value::Null, 200).await;
            assert_eq!(
                signed["revision"].as_i64(),
                ready["revision"].as_i64().map(|n| n + 1)
            );
            let rows = restarted.store.problems().await.unwrap();
            let filter = doc! {"_id":stored.get_object_id("_id").unwrap()};
            rows.update_one(
                filter.clone(),
                doc! {"$set":{"proofMerge":{"head":"c".repeat(40)}}},
            )
            .await
            .unwrap();
            let mut replacement = request.clone();
            replacement["revision"] = signed["revision"].clone();
            replacement["headSha"] = json!("d".repeat(40));
            expect(
                &restarted,
                M::POST,
                &sign,
                &review_headers,
                replacement,
                409,
            )
            .await;
            assert_eq!(sign_request(request).await, first);
            let current = rows.find_one(filter.clone()).await.unwrap().unwrap();
            assert_eq!(
                current
                    .get_document("signedTitleErratum")
                    .unwrap()
                    .get_str("headSha")
                    .unwrap(),
                "c".repeat(40)
            );
            assert!(!current.contains_key("titleErratum"));
            rows.update_one(filter, doc! {"$unset":{"proofMerge":""}})
                .await
                .unwrap();
            signed
        } else {
            ready
        };
        let delete = json!({"revision":ready["revision"]});
        expect(&restarted, M::DELETE, &path, &h, json!({"revision":0}), 409).await;
        let removed = expect(&restarted, M::DELETE, &path, &h, delete.clone(), 200).await;
        assert_eq!(removed["stage"], "deleted");
        assert_eq!(
            removed["revision"].as_i64().unwrap(),
            ready["revision"].as_i64().unwrap() + 1
        );
        assert_eq!(removed["repository"], ready["repository"]);
        assert_eq!(removed["content"], ready["content"]);
        assert_eq!(
            expect(&restarted, M::DELETE, &path, &h, delete, 200).await,
            removed
        );
        assert_eq!(
            expect(&restarted, M::GET, &path, &h, Value::Null, 200).await,
            removed
        );
        assert_eq!(
            expect(&restarted, M::POST, &recover, &h, Value::Null, 409).await["error"],
            "problem_deleted"
        );
        expect(&restarted, M::GET, &endpoint, &h, Value::Null, 409).await;
        expect(
            &restarted,
            M::POST,
            &publish,
            &h,
            json!({"revision":revision}),
            409,
        )
        .await;
        restarted.store.db.drop().await.unwrap();
        return;
    }
    {
        let github = github_state.lock().await;
        github.target.assert_registered(lean_file);
        let (readme, target) = github.target.publication();
        assert_eq!(target, lean_file.as_bytes());
        assert!(readme.contains("**Status: preparing**"));
        let manuscript = github.target.manuscript();
        assert!(manuscript.starts_with(&format!(
            "# {}\n",
            draft["content"]["title"].as_str().unwrap()
        )));
        for (heading, field) in [
            ("Title", "title"),
            ("Original statement", "statement"),
            ("Source or original work", "source"),
            ("Definitions and assumptions", "assumptions"),
        ] {
            let value = draft["content"][field].as_str().unwrap().trim_end();
            assert!(readme.contains(&format!("## {heading}\n\n    {value}\n")));
            if field != "title" {
                assert!(manuscript.contains(&format!("## {heading}\n\n{value}")));
            }
        }
    }
    assert_eq!(recovered["content"], draft["content"]);
    assert_eq!(
        expect(&restarted, M::POST, &recover, &h, Value::Null, 200).await,
        recovered
    );
    assert_eq!(
        publish_revision(&restarted, &h, &publish, revision, 200).await,
        recovered
    );
    assert_eq!(github_state.lock().await.generate_calls, 1);
    let saved = restarted
        .store
        .problems()
        .await
        .unwrap()
        .find_one(doc! {"_id": ObjectId::parse_str(id).unwrap()})
        .await
        .unwrap()
        .unwrap();
    assert!(!saved.contains_key("number"));
    assert_eq!(saved.get_str("problemId").unwrap(), name);
    assert_eq!(
        saved.get_str("publishedBy").unwrap(),
        if interrupt_creation {
            "publisher-user"
        } else {
            "agent-publisher"
        }
    );
    assert_eq!(
        saved
            .get_document("frozen")
            .unwrap()
            .get_str("leanStatement")
            .unwrap(),
        draft["content"]["leanStatement"]
    );
    assert!(!saved.contains_key("target"));
    // An unreadable provider checkpoint must still return the stable admin record.
    restarted
        .store
        .problems()
        .await
        .unwrap()
        .update_one(
            doc! {"_id": ObjectId::parse_str(id).unwrap()},
            doc! {"$set": {"provisioning.step": "invalid_fixture_checkpoint"}},
        )
        .await
        .unwrap();
    let partial = expect(&restarted, M::POST, &recover, &h, Value::Null, 503).await;
    assert_eq!(partial["error"], "provisioning_unavailable");
    assert_eq!(partial["id"], recovered["id"]);
    assert_eq!(partial["problemId"], name);
    assert_eq!(partial["repository"], recovered["repository"]);
    restarted
        .store
        .problems()
        .await
        .unwrap()
        .update_one(
            doc! {"_id": ObjectId::parse_str(id).unwrap()},
            doc! {"$set": {"provisioning.step": "awaiting_target"}},
        )
        .await
        .unwrap();
    github_state.lock().await.target.admit(lean_file, STATEMENT);
    let ready =
        if interrupt_creation {
            github_state.lock().await.target.publish_elaboration();
            expect(&restarted, M::POST, &recover, &h, Value::Null, 200).await
        } else {
            let tokens_before_ignored = github_state.lock().await.target_read_tokens;
            let mut bad_installation = event.clone();
            bad_installation["installation"] = json!({"id":21});
            let mut fork = event.clone();
            fork["workflow_run"]["head_repository"]["id"] = json!(111);
            let mut unrelated = event.clone();
            unrelated["workflow_run"]["path"] = json!(".github/workflows/other.yml");
            let mut source_run = event.clone();
            source_run["workflow_run"]["path"] = json!(".github/workflows/paper-proof.yml");
            source_run["workflow_run"]["event"] = json!("push");
            let mut app_event = event.clone();
            app_event["installation"] = json!({"id":20});
            assert_eq!(
                deliver(&restarted, &app_event, "test-app-webhook-key").await,
                204
            );
            assert_eq!(deliver(&restarted, &event, "wrong-key").await, 401);
            for ignored in [bad_installation, fork, unrelated, source_run] {
                assert_eq!(deliver(&restarted, &ignored, secret).await, 204);
            }
            assert_eq!(
                github_state.lock().await.target_read_tokens,
                tokens_before_ignored
            );

            let rejected = |input: Value| {
                let restarted = restarted.clone();
                let path = path.clone();
                let h = h.clone();
                let recovered = recovered.clone();
                async move {
                    assert_eq!(deliver(&restarted, &input, secret).await, 202);
                    verify_pending_publishers(&restarted).await;
                    assert_eq!(
                        expect(&restarted, M::GET, &path, &h, Value::Null, 200).await,
                        recovered
                    );
                }
            };
            rejected(event.clone()).await;
            {
                let mut provider = github_state.lock().await;
                provider.target.publish_elaboration();
            }
            let mut false_workflow = event.clone();
            false_workflow["workflow_run"]["workflow_id"] = json!(19);
            rejected(false_workflow).await;
            github_state.lock().await.target.skipped_publisher_receipt = true;
            let mut old_head = event.clone();
            old_head["workflow_run"]["head_sha"] = json!(BOUND);
            rejected(old_head.clone()).await;
            let attempts = github_state.lock().await.publisher_attempt_reads;
            rejected(event.clone()).await;
            assert_eq!(github_state.lock().await.publisher_attempt_reads, attempts);
            {
                let mut provider = github_state.lock().await;
                provider.target.skipped_publisher_receipt = false;
                provider.target.invalid_asset = true;
            }
            rejected(event.clone()).await;
            {
                let mut provider = github_state.lock().await;
                provider.target.invalid_asset = false;
                provider.target.unprotected = true;
            }
            rejected(event.clone()).await;
            let read_gate = Arc::new(github::Gate::default());
            {
                let mut provider = github_state.lock().await;
                provider.target.unprotected = false;
                provider.publisher_gate = Some(read_gate.clone());
            }
            let tokens = github_state.lock().await.target_read_tokens;
            let (first, second) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(
                    deliver(&restarted, &event, secret),
                    deliver(&restarted, &event, secret),
                )
            })
            .await
            .unwrap();
            assert_eq!([first, second], [202, 202]);
            let pending = || async {
                restarted
                    .store
                    .problems()
                    .await
                    .unwrap()
                    .find_one(doc! {"_id": ObjectId::parse_str(id).unwrap()})
                    .await
                    .unwrap()
                    .unwrap()
            };
            let acknowledged = pending().await;
            let inbox = acknowledged.get_array("pendingPublisherRuns").unwrap();
            assert_eq!(inbox.len(), 1);
            let snapshot = inbox[0].as_document().unwrap();
            assert_eq!(snapshot.get_str("name").unwrap(), name);
            assert_eq!(
                snapshot.get_str("repositoryId").unwrap(),
                github::REPOSITORY.to_string()
            );
            assert_eq!(github_state.lock().await.target_read_tokens, tokens);
            assert_eq!(acknowledged.get_str("stage").unwrap(), "provisioning");

            // Interrupt the consumer after acknowledgement, while its provider read is in flight.
            let interrupted = restarted.clone();
            let consumer = tokio::spawn(async move {
                crate::provisioning::ProblemProvisioner::run_pending_publishers(&interrupted).await;
            });
            tokio::time::timeout(Duration::from_secs(5), read_gate.submitted.notified())
                .await
                .unwrap();
            consumer.abort();
            assert!(consumer.await.unwrap_err().is_cancelled());
            read_gate.release.notify_one();
            assert_eq!(
                pending()
                    .await
                    .get_array("pendingPublisherRuns")
                    .unwrap()
                    .len(),
                1
            );
            assert_eq!(pending().await.get_str("stage").unwrap(), "provisioning");

            let reset = (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                + Duration::from_secs(12))
            .as_secs();
            let workers = restarted
                .store
                .db
                .collection::<mongodb::bson::Document>("problemPublicationWorkers");
            let lease = doc! {"_id": "publication-completion"};
            let expired = mongodb::bson::DateTime::from_millis(0);
            workers
                .update_one(lease.clone(), doc! {"$set": {"leaseUntil": expired}})
                .await
                .unwrap();
            github_state.lock().await.elaboration_run_rate_limit = Some(reset);
            use crate::provisioning::{ProblemProvisioner, PublisherWorker, VerifyPublisherInbox};
            restarted.store.db.run_command(doc! {
            "collMod":"problemPublicationWorkers",
            "validator":{"$jsonSchema":{"properties":{"deferredUntil":{"bsonType":"null"}}}},
        }).await.unwrap();
            let actor = PublisherWorker::spawn(restarted.clone());
            assert!(actor.ask(VerifyPublisherInbox).await.unwrap().is_some());
            assert_eq!(
                workers
                    .find_one(lease.clone())
                    .await
                    .unwrap()
                    .unwrap()
                    .get("deferredUntil"),
                Some(&mongodb::bson::Bson::Null)
            );
            let tokens_after_failure = github_state.lock().await.target_read_tokens;
            restarted
                .store
                .db
                .run_command(doc! {
                    "collMod":"problemPublicationWorkers", "validator":{},
                })
                .await
                .unwrap();
            assert!(actor.ask(VerifyPublisherInbox).await.unwrap().is_some());
            assert_eq!(
                github_state.lock().await.target_read_tokens,
                tokens_after_failure
            );
            actor.stop_gracefully().await.unwrap();
            actor.wait_for_shutdown().await;
            let worker = workers.find_one(lease.clone()).await.unwrap().unwrap();
            let reset_at =
                mongodb::bson::DateTime::from_millis(i64::try_from(reset).unwrap() * 1000);
            assert_eq!(worker.get_datetime("deferredUntil").unwrap(), &reset_at);
            let deferred = pending().await;
            assert_eq!(deferred.get_array("pendingPublisherRuns").unwrap(), inbox);
            assert_eq!(deferred.get_str("stage").unwrap(), "provisioning");
            let tokens = github_state.lock().await.target_read_tokens;
            workers
                .update_one(lease.clone(), doc! {"$set": {"leaseUntil": expired}})
                .await
                .unwrap();
            let replica = connect().await;
            assert!(ProblemProvisioner::publisher_actor_cycle(&replica)
                .await
                .is_some());
            assert_eq!(github_state.lock().await.target_read_tokens, tokens);
            // Both the inbox lease and the installation journal use the provider's real deadline.
            let remaining =
                reset_at.timestamp_millis() - mongodb::bson::DateTime::now().timestamp_millis();
            tokio::time::sleep(Duration::from_millis(remaining.max(0) as u64)).await;
            github_state.lock().await.elaboration_run_rate_limit = None;

            // A restarted server recovers the signed event with no redelivery or admin action.
            // The two provider reads alone take over eight seconds.
            github_state.lock().await.publisher_read_delay = Duration::from_millis(4250);
            let start = tokio::time::Instant::now();
            assert_eq!(
                ProblemProvisioner::publisher_actor_cycle(&replica).await,
                None
            );
            assert!(start.elapsed() >= Duration::from_secs(8));
            github_state.lock().await.publisher_read_delay = Duration::ZERO;
            assert!(!pending().await.contains_key("pendingPublisherRuns"));
            assert_eq!(pending().await.get_str("stage").unwrap(), "ready");
            let tokens = github_state.lock().await.target_read_tokens;
            assert_eq!(deliver(&restarted, &event, secret).await, 204);
            assert_eq!(deliver(&restarted, &old_head, secret).await, 204);
            verify_pending_publishers(&restarted).await;
            assert_eq!(github_state.lock().await.target_read_tokens, tokens);
            expect(&restarted, M::GET, &path, &h, Value::Null, 200).await
        };
    assert_eq!(ready["stage"], "ready");
    assert_eq!(ready["id"], id);
    assert_eq!(ready["problemId"], name);
    assert_eq!(
        ready["content"]["leanStatement"],
        draft["content"]["leanStatement"]
    );
    assert_eq!(ready["content"]["source"], content["source"]);
    assert_eq!(ready["content"]["references"], content["references"]);
    assert_eq!(
        expect(&restarted, M::POST, &recover, &h, Value::Null, 200).await,
        ready
    );
    assert_eq!(
        restarted
            .store
            .proof_attempts()
            .await
            .unwrap()
            .count_documents(doc! {})
            .await
            .unwrap(),
        0,
    );
    let provider = github_state.lock().await;
    assert_eq!(provider.generate_calls, 1);
    assert_eq!(provider.target.mutations, 2);
    assert_eq!(provider.target.tokens, 2);
    drop(provider);

    const SECOND_REPOSITORY: u64 = i64::MAX as u64 + 1;

    let (second_title, second_slug, second_statement, original_lean) = if interrupt_creation {
        (
            "Merge sort preserves length",
            "MergeSortPreservesLength",
            "Merge sorting a natural number list preserves its length.",
            include_str!("fixtures/mathesis/sorting-target.lean"),
        )
    } else {
        (
            "Two-leg distance equals net displacement magnitude",
            "TwoLegDistanceEqualsNetDisplacementMagnitude",
            "The total distance of two straight segments equals the magnitude of net displacement.",
            include_str!("fixtures/mathesis/kinematics-target.lean"),
        )
    };
    let mut second_content = json!({
        "title": second_title,
        "statementSlug": second_slug,
        "statement": second_statement,
        "source": "Lecture notes, page 7.",
        "assumptions": "Use the definitions on page 7.",
        "translations": {"zh":{"title":if interrupt_creation {"排序与长度"} else {"两段路程与位移"}, "statement":if interrupt_creation {"排序保持列表长度。"} else {"两段路程之和等于总位移的大小。"}}},
        "targetRegistration": {"kind":"open-question","authors":["Test lecturer"],"locator":"Page 7","priorCredit":"Lecture notes exercise.","value":{"en":"Checks the exercise on page 7.","zh":"核对第七页的练习。"}},
        "leanInputKind": "file",
        "leanStatement": original_lean,
        "tags": [form_tag("other"), {"category":"subject","key":"mathematics","en":"Mathematics","zh":"数学"}],
        "references": [],
    });
    if !interrupt_creation {
        second_content["references"] = json!([
            {"citation": "arXiv:2401.12345v2", "url": "https://arxiv.org/abs/2401.12345v2", "locator": "Thm. 3"}
        ]);
    }
    // Publish a second draft with the first draft's time and short suffix.
    let mut bytes = ObjectId::parse_str(id).unwrap().bytes();
    bytes[9] ^= 0xff;
    let second_id = ObjectId::from_bytes(bytes);
    let second_path = format!("{PROBLEMS}/{second_id}");
    let collection = restarted.store.problems().await.unwrap();
    collection
        .insert_one(doc! {"_id": second_id, "revision": 1_i64, "stage": "draft"})
        .await
        .unwrap();
    let second = expect(
        &restarted,
        M::PUT,
        &second_path,
        &h,
        json!({"revision": 1, "content": second_content}),
        200,
    )
    .await;
    assert_eq!(second["content"]["leanStatement"], original_lean);
    let saved_draft = collection
        .find_one(doc! {"_id": second_id})
        .await
        .unwrap()
        .unwrap();
    let preview = second["problemIdPreview"].as_str().unwrap();
    let (prefix, _) = preview.rsplit_once('-').unwrap();
    let (stamp, short_hex) = prefix.rsplit_once('-').unwrap();
    assert_eq!(prefix, name.rsplit_once('-').unwrap().0);
    let second_name = format!("{stamp}-{:02X}{short_hex}-{second_slug}", bytes[9]);
    let mut second_provider = github::Mock::default();
    second_provider.expect_repository(&second_name, SECOND_REPOSITORY);
    *github_state.lock().await = second_provider;
    let second_publish = format!("{second_path}/publish");
    assert_eq!(
        publish_revision(&restarted, &h, &second_publish, 2, 400).await,
        json!({
            "error": "invalid_lean_target",
            "path": "/leanStatement",
            "diagnostic": "import must resolve to Mathlib, Target or a submitted module"
        })
    );
    assert_eq!(
        collection
            .find_one(doc! {"_id": second_id})
            .await
            .unwrap()
            .unwrap(),
        saved_draft
    );
    assert_eq!(github_state.lock().await.generate_calls, 0);
    let second_lean = original_lean.replacen("import Std", "import Mathlib", 1);
    second_content["leanStatement"] = json!(second_lean);
    expect(
        &restarted,
        M::PUT,
        &second_path,
        &h,
        json!({"revision": 2, "content": second_content}),
        200,
    )
    .await;
    let second_published = publish_revision(&restarted, &h, &second_publish, 3, 200).await;
    assert_eq!(second_published["problemId"], second_name);
    assert_ne!(second_published["problemId"], name);
    assert_eq!(second_published["provisioning"]["step"], "awaiting_target");
    assert_eq!(
        second_published["repository"]["url"],
        format!("https://github.com/lean4human/{second_name}")
    );
    assert_eq!(
        second_published["repository"]["id"],
        SECOND_REPOSITORY.to_string()
    );
    {
        let mut provider = github_state.lock().await;
        assert_eq!(provider.target.publication().1, second_lean.as_bytes());
        provider.target.assert_registered(&second_lean);
        provider.target.admit(&second_lean, second_statement);
        provider.target.publish_elaboration();
    }
    let second_event = publisher_completed(SECOND_REPOSITORY);
    assert_eq!(deliver(&restarted, &second_event, secret).await, 202);
    if scenario == PublicationPath::Realtime {
        exercise_public_stats(
            &restarted,
            connect().await,
            connect().await,
            &h,
            &second_path,
            &second_name,
        )
        .await;
        restarted.store.db.drop().await.unwrap();
        return;
    }
    verify_pending_publishers(&restarted).await;
    let second_ready = expect(&restarted, M::GET, &second_path, &h, Value::Null, 200).await;
    assert_eq!(second_ready["stage"], "ready");
    assert_eq!(second_ready["problemId"], second_name);
    assert_eq!(second_ready["repository"], second_published["repository"]);
    assert_eq!(second_ready["content"]["statement"], second_statement);
    assert_eq!(second_ready["content"]["source"], second_content["source"]);
    assert_eq!(
        second_ready["content"]["references"],
        second_content["references"]
    );
    let second_public = expect(
        &restarted,
        M::GET,
        &format!("/api/v1/problems/{second_name}"),
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(second_public["problemId"], second_name);
    assert_eq!(
        second_public["repository"]["id"],
        SECOND_REPOSITORY.to_string()
    );
    // Simulate a publication frozen before the preflight check was introduced.
    collection
        .update_one(
            doc! {"_id": second_id},
            doc! {"$set": {"leanStatement": original_lean, "frozen.leanStatement": original_lean}},
        )
        .await
        .unwrap();
    let legacy = expect(&restarted, M::GET, &second_path, &h, Value::Null, 200).await;
    assert_eq!(legacy["content"]["leanStatement"], original_lean);
    assert_eq!(
        publish_revision(&restarted, &h, &second_publish, 3, 200).await,
        legacy
    );
    assert_eq!(
        expect(
            &restarted,
            M::POST,
            &format!("{second_path}/recover"),
            &h,
            Value::Null,
            200
        )
        .await,
        legacy
    );
    assert_eq!(
        expect(&restarted, M::GET, &path, &h, Value::Null, 200).await,
        ready
    );
    assert_eq!(github_state.lock().await.generate_calls, 1);
    if !interrupt_creation {
        let corrected = expect(
            &restarted, M::PATCH, &format!("{path}/metadata"), &publish_agent(),
            json!({"revision": ready["revision"], "title": "Adding zero on the right",
                "subjects": ready["content"]["subjects"], "references": ready["content"]["references"]}),
            200,
        ).await;
        assert_eq!(corrected["title"], "Adding zero on the right");
        assert_eq!(corrected["problemId"], name);
        assert_eq!(corrected["repository"], ready["repository"]);
    }
    restarted.store.db.drop().await.unwrap();
}

async fn exercise_public_stats(
    app: &App,
    subscriber: App,
    alternate: App,
    h: &HeaderMap,
    admin_path: &str,
    id: &str,
) {
    use crate::test_http::public_stats::{hot_read, snapshot, visible, Replica};
    use tokio::time::Instant;
    // Model a replica whose subscription is paused while it holds an older ranking.
    crate::votes::apply_shared(&alternate, b"[]").await.unwrap();
    let (a, b, c) = tokio::join!(
        Replica::start(app.clone()),
        Replica::start(subscriber),
        Replica::without_subscriber(alternate)
    );
    let mut ledger = b.subscribe("/api/v1/problems/overview/live").await;
    let mut hot_zh = b.subscribe("/api/v1/problems/hot/live?locale=zh").await;
    let mut hot_en = b.subscribe("/api/v1/problems/hot/live?locale=en").await;
    let lookup = |rows: &[Value]| rows.iter().find(|p| p["problemId"] == id).cloned();
    visible(Instant::now(), "initial publication views", async {
        tokio::join!(
            snapshot(&mut ledger, |v| v["totalProblems"] == 1),
            hot_read(&mut hot_zh, |rows| rows.len() == 1
                && lookup(rows).is_none())
        );
    })
    .await;

    // C still serves its older actor value to an ordinary, unnotified read.
    let cached = c
        .request(
            M::GET,
            "/api/v1/problems/hot?locale=zh",
            &HeaderMap::new(),
            Value::Null,
            200,
        )
        .await;
    assert_eq!(cached["problems"], json!([]));
    verify_pending_publishers(app).await;
    let committed = Instant::now();
    tokio::join!(
        visible(
            committed,
            "publish -> ledger B",
            snapshot(&mut ledger, |v| v["totalProblems"] == 2
                && v["unprovedProblems"] == 2)
        ),
        visible(
            committed,
            "publish -> Chinese hot B",
            hot_read(&mut hot_zh, |rows| lookup(rows).is_some_and(|p| p["title"]
                == "两段路程与位移"
                && p["voteCount"] == 0))
        )
    );
    let vote_path = format!("/api/v1/problems/{id}/vote");
    a.request(M::PUT, &vote_path, h, Value::Null, 204).await;
    let committed = Instant::now();
    visible(committed, "vote -> anonymous + personal B", async {
        hot_read(&mut hot_zh, |rows| {
            lookup(rows).is_some_and(|p| p["voteCount"] == 1 && p["voted"] == false)
        })
        .await;
        let response = b
            .request(
                M::GET,
                "/api/v1/problems/hot?locale=en",
                h,
                Value::Null,
                200,
            )
            .await;
        let voted = lookup(response["problems"].as_array().unwrap()).unwrap();
        assert_eq!(voted["voteCount"], 1);
        assert_eq!(voted["voted"], true);
    })
    .await;

    let current = a.request(M::GET, admin_path, h, Value::Null, 200).await;
    let mut tags = current["content"]["tags"].as_array().unwrap().clone();
    tags.push(json!({"category": "subject", "key": "dynamics", "en": "Dynamics", "zh": "动力学"}));
    let updated = a
        .request(
            M::PATCH,
            &format!("{admin_path}/metadata"),
            h,
            json!({
                "revision": current["revision"],
                "title": "New public title",
                "tags": tags,
                "references": current["content"]["references"]
            }),
            200,
        )
        .await;
    let committed = Instant::now();
    visible(
        committed,
        "metadata -> English hot B",
        hot_read(&mut hot_en, |rows| {
            lookup(rows).is_some_and(|p| p["title"] == "New public title" && p["voteCount"] == 1)
        }),
    )
    .await;
    let removed = a
        .request(
            M::DELETE,
            admin_path,
            h,
            json!({"revision":updated["revision"]}),
            200,
        )
        .await;
    assert_eq!(removed["stage"], "deleted");
    let committed = Instant::now();
    tokio::join!(
        visible(
            committed,
            "withdrawal -> ledger B",
            snapshot(&mut ledger, |v| v["totalProblems"] == 1)
        ),
        visible(
            committed,
            "withdrawal -> hot B",
            hot_read(&mut hot_en, |rows| lookup(rows).is_none())
        )
    );
    ledger.close(None).await.unwrap();
    hot_zh.close(None).await.unwrap();
    hot_en.close(None).await.unwrap();
    tokio::join!(a.stop(), b.stop(), c.stop());
}

fn publisher_completed(repository: u64) -> Value {
    use crate::provisioning::tests::target_tests::{ADMITTED, PUBLISHER};

    json!({
        "action":"completed", "repository":{"id":repository},
        "workflow_run":{
            "id":502, "run_attempt":1, "workflow_id":18, "path":PUBLISHER, "event":"workflow_run",
            "head_branch":"main", "head_sha":ADMITTED, "head_repository":{"id":repository},
            "repository":{"id":repository}, "status":"completed", "conclusion":"success",
        },
    })
}

async fn deliver(app: &App, event: &Value, secret: &str) -> u16 {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    let signature = ring::hmac::sign(&key, event.to_string().as_bytes());
    let digest: String = signature
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-hub-signature-256",
        format!("sha256={digest}").parse().unwrap(),
    );
    headers.insert("x-github-event", "workflow_run".parse().unwrap());
    let app = app.clone();
    let event = event.clone();
    tokio::spawn(async move {
        call(&app, M::POST, "/api/github/webhook", headers, event)
            .await
            .0
            .as_u16()
    })
    .await
    .unwrap()
}
