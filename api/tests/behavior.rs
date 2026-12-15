use super::*;
use crate::test_http::{call, expect};

#[path = "agent_disclosures.rs"]
mod agent_disclosure_tests;
#[path = "community_honors.rs"]
mod community_honors_tests;
#[path = "github.rs"]
pub(crate) mod github_tests;
use aws_lc_rs::{
    encoding::{AsDer, Pkcs8V1Der},
    rsa::{KeyPair, KeySize},
};
use axum::{
    body::{to_bytes, Body},
    http::Request,
    routing::get,
    Form,
};
use mongodb::bson::oid::ObjectId;
use std::sync::{LazyLock, Mutex};
use tower::ServiceExt;

#[tokio::test]
async fn http_cache_admits_only_anonymous_public_reads() {
    let app = Application::new(defaults(), &Settings::new())
        .await
        .unwrap();
    let service = router(app).await.unwrap();
    let public = "public, max-age=0, s-maxage=1, must-revalidate";
    let identity = [
        "cookie",
        "authorization",
        "x-chrono-expected-subject",
        "x-nyxid-identity-token",
        "x-nyxid-delegation-token",
    ];
    // Prime an anonymous representation, make each kind of identified request,
    // and then read anonymously once more.
    for header in std::iter::once(None)
        .chain(identity.map(Some))
        .chain([None])
    {
        let mut builder = Request::builder().method(M::GET).uri("/api/app");
        if let Some(name) = header {
            builder = builder.header(name, "present");
        }
        let response = service
            .clone()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()["cache-control"],
            if header.is_none() { public } else { "no-store" }
        );
        assert_eq!(
            response.headers().contains_key("x-request-id"),
            header.is_some()
        );
        if header.is_none() {
            let varies = response
                .headers()
                .get_all("vary")
                .iter()
                .flat_map(|value| value.to_str().unwrap().split(',').map(str::trim))
                .collect::<Vec<_>>();
            for name in identity {
                assert!(varies.contains(&name));
            }
        }
    }
    for (method, path, status, cache) in [
        (M::HEAD, "/api/app", 200, public),
        (M::POST, "/api/app", 405, "no-store"),
        (M::GET, "/api/healthz", 200, "no-store"),
        (
            M::GET,
            "/api/v1/problems/overview?unknown=1",
            400,
            "no-store",
        ),
        (
            M::GET,
            "/api/v1/problems/unrecognized/extra",
            404,
            "no-store",
        ),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        let response = service.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status().as_u16(), status, "{path}");
        assert_eq!(response.headers()["cache-control"], cache, "{path}");
    }
}

#[tokio::test]
async fn public_route_preserves_response_cookie_and_privacy_boundaries() {
    // An allowlisted handler may later gain a private response. Exercise the
    // production middleware with each opt-out independently on a public path.
    for header in [
        ("set-cookie", "fixture=private"),
        ("cache-control", "private"),
    ] {
        let service = Router::new()
            .route("/api/app", get(move || async move { ([header], "") }))
            .layer(axum::middleware::from_fn(response_headers));
        let response = service
            .oneshot(Request::get("/api/app").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
    }
}

#[test]
fn pagination_preserves_the_prefix_and_selects_its_continuation() {
    let check = |input: &[u8], limit, expected: &[u8], cursor| {
        let mut rows = input.to_vec();
        assert_eq!(crate::pagination::retain_page(&mut rows, limit), cursor);
        assert_eq!(rows, expected);
    };
    check(&[], 2, &[], None);
    check(&[7, 3], 0, &[], None);
    check(&[7], 2, &[7], None);
    check(&[7, 3], 2, &[7, 3], None);
    check(&[7, 3, 9], 2, &[7, 3], Some(1));
    check(&[7, 3], 1, &[7], Some(0));
}

#[tokio::test]
async fn mongo_pool_settings_bound_the_driver_pool_before_startup() {
    let mut env = Settings::from([(
        "MONGODB_URI".to_owned(),
        "mongodb://127.0.0.1:27018/chrono_app?maxPoolSize=100".to_owned(),
    )]);
    let options = store::client_options(&env).await.unwrap();
    assert_eq!(options.max_pool_size, Some(8));
    for (value, accepted) in [("1", 1), ("12", 12), ("4294967295", u32::MAX)] {
        env.insert("MONGODB_MAX_POOL_SIZE".into(), value.into());
        assert_eq!(
            store::client_options(&env).await.unwrap().max_pool_size,
            Some(accepted)
        );
    }
    for value in ["", "0", "-1", "2.5", "4294967296"] {
        env.insert("MONGODB_MAX_POOL_SIZE".into(), value.into());
        assert!(store::Store::new(&env).await.is_err(), "{value:?}");
    }
}

const VERIFIED_DIGEST: &str = "c40c9b0d14e28bd1e6bbf8c5876b3b0c8f408bed7b4be0438f966a1a72c89c4e";

fn verified_receipt_fixture() -> mongodb::bson::Document {
    mongodb::bson::doc! {
        "workflowRevision": "6df31967dfebf20d8e49712febbe92b029928e78",
        "checkerRevision": "55048672a6a06975ea8b588e2d4e93f374581cda",
        "checkSuiteNodeId": "CS_fixture",
        "artifactId": "123456",
        "artifactDigest": format!("sha256:{VERIFIED_DIGEST}"),
        "inputDigest": VERIFIED_DIGEST,
        "kernelLogSha256": VERIFIED_DIGEST,
    }
}

const ORIGIN: &str = "https://portal.example";
static SIGNER: LazyLock<jsonwebtoken::EncodingKey> = LazyLock::new(|| {
    let key = KeyPair::generate(KeySize::Rsa2048).unwrap();
    let der: Pkcs8V1Der<'_> = key.as_der().unwrap();
    let info = pkcs8::PrivateKeyInfoRef::try_from(der.as_ref()).unwrap();
    jsonwebtoken::EncodingKey::from_rsa_der(info.private_key.as_bytes())
});
fn signed(claims: &Value) -> String {
    signed_with_kid(claims, "test")
}
pub(crate) fn signed_with_kid(claims: &Value, kid: &str) -> String {
    let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
    header.kid = Some(kid.into());
    jsonwebtoken::encode(&header, claims, &SIGNER).unwrap()
}
pub(crate) fn settings() -> Settings {
    [
        ("PUBLIC_BASE_URL", ORIGIN),
        ("NYXID_OAUTH_CLIENT_ID", "client"),
        ("NYXID_OAUTH_CLIENT_SECRET", "test-client-secret"),
        ("NYXID_OAUTH_ENCRYPTION_KEY", &STANDARD.encode([7; 32])),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into()))
    .collect()
}
pub(crate) fn defaults() -> Value {
    json!({"name":" Studio ","permissionNamespace":"fixture","layout":"focus","theme":"nyx"})
}
use axum::http::Method;
use Method as M;
pub(crate) fn browser(a: &App, sub: &str, grant: Option<String>) -> HeaderMap {
    let b = a.browser.as_ref().unwrap();
    let s = Session {
        user: User {
            subject: sub.into(),
            name: None,
        },
        grant,
        issuer: Some("https://issuer.test".into()),
    };
    let mut h = HeaderMap::new();
    h.insert("origin", b.origin.parse().unwrap());
    h.insert(
        "cookie",
        format!(
            "__Host-chrono-session={}",
            b.seal("session", s, now() + 600)
        )
        .parse()
        .unwrap(),
    );
    h
}
pub(crate) async fn proof_reviewer(app: &App) -> HeaderMap {
    let subject = "receipt-reviewer";
    let grant = "reviewer-grant";
    let expires = now() + 600;
    let ciphertext = app.browser.as_ref().unwrap().seal(
        &format!("grant:{subject}:{grant}"),
        "test-reviewer-token",
        expires,
    );
    app.store
        .grants()
        .await
        .unwrap()
        .insert_one(doc! {
            "_id": grant, "subject":subject, "ciphertext":ciphertext,
            "expiresAt":DateTime::from_millis(expires as i64 * 1000)
        })
        .await
        .unwrap();
    browser(app, subject, Some(grant.into()))
}

fn mongo_settings() -> Settings {
    let uri =
        std::env::var("TEST_MONGODB_URI").expect("set TEST_MONGODB_URI for database acceptance");
    let mut e = settings();
    e.insert("MONGODB_URI".into(), uri);
    e.insert(
        "MONGODB_DATABASE".into(),
        format!("rust_api_test_{}", ObjectId::new()),
    );
    e
}

async fn mongo_app() -> App {
    Application::new(defaults(), &mongo_settings())
        .await
        .unwrap()
}

pub(crate) async fn mongo_fixture() -> (Settings, mongodb::Database) {
    let env = mongo_settings();
    let client = mongodb::Client::with_uri_str(&env["MONGODB_URI"])
        .await
        .unwrap();
    let db = client.database(&env["MONGODB_DATABASE"]);
    (env, db)
}

fn next_snapshot_window(at: mongodb::bson::DateTime) -> mongodb::bson::DateTime {
    let window = at.timestamp_millis().div_euclid(snapshots::WINDOW_MS);
    mongodb::bson::DateTime::from_millis((window + 1) * snapshots::WINDOW_MS)
}

#[tokio::test]
async fn nyxid_discovery_describes_proxy_calls() {
    let app = Application::new(defaults(), &Settings::new())
        .await
        .unwrap();
    let headers = HeaderMap::new();
    let doc = expect(
        &app,
        M::GET,
        "/api/nyxid/openapi.json",
        &headers,
        Value::Null,
        200,
    )
    .await;
    let paths = &doc["paths"];
    let policy = "/api/v1/admin/permissions";
    assert!(paths.get(policy).is_none());
    for route in PAPER_ADMIN_READS {
        assert_eq!(
            paths[route]["get"]["security"],
            json!([{"NyxIDProxy":[],"NyxIDDelegation":[]}]),
            "{route}"
        );
    }
    assert!(paths["/api/v1/admin/papers/settings"].get("put").is_none());
    let full = expect(
        &app,
        M::GET,
        "/api/openapi.json",
        &headers,
        Value::Null,
        200,
    )
    .await;
    let conditions = full["components"]["schemas"]["ProxyCondition"]["oneOf"]
        .as_array()
        .unwrap();
    let exact = conditions
        .iter()
        .find(|schema| schema["properties"]["claim"].is_object())
        .unwrap();
    assert_eq!(exact["additionalProperties"], false);
    assert!(conditions
        .iter()
        .any(|schema| schema["$ref"] == "#/components/schemas/ClaimAlternatives"));
    assert!(conditions
        .iter()
        .any(|schema| schema["$ref"] == "#/components/schemas/ClaimPaths"));
    let paths_schema = &full["components"]["schemas"]["ClaimPaths"];
    assert_eq!(paths_schema["additionalProperties"], false);
    assert_eq!(paths_schema["required"], json!(["anyOf"]));
    let branches = &paths_schema["properties"]["anyOf"];
    assert_eq!(branches["minItems"], 1);
    assert_eq!(
        branches["items"]["$ref"],
        "#/components/schemas/ClaimAlternatives"
    );
    let alternatives = &full["components"]["schemas"]["ClaimAlternatives"];
    assert_eq!(alternatives["minProperties"], 1, "{alternatives}");
    assert!(alternatives.get("maxProperties").is_none());
    assert!(alternatives.get("required").is_none());
    assert_eq!(alternatives["additionalProperties"], false);
    let properties = alternatives["properties"].as_object().unwrap();
    assert_eq!(properties.len(), 3);
    for field in ["roles", "groups", "permissions"] {
        assert_eq!(properties[field]["type"], "array");
        assert_eq!(properties[field]["items"]["type"], "string");
        assert_eq!(properties[field]["minItems"], 1);
    }
    let options = format!("{policy}/claim-options");
    assert!(paths.get(&options).is_none());
    assert_eq!(
        full["paths"][&options]["get"]["security"],
        json!([{"BrowserSession":[]}])
    );
    for method in ["get", "put"] {
        assert_eq!(
            full["paths"][policy][method]["security"],
            json!([{"BrowserSession":[]}])
        );
    }
    assert_eq!(paths["/api/v1/me"]["get"]["operationId"], "getMyIdentity");
    let access = &paths["/api/v1/research/access"]["get"];
    assert_eq!(access["operationId"], "getResearchAccess");
    assert_eq!(access["security"], json!([{"NyxIDProxy":[]}]));
    assert_eq!(access["parameters"][0]["name"], "session");
    assert_eq!(access["parameters"][0]["in"], "query");
    assert_eq!(access["parameters"][0]["required"], true);
    assert!(paths.get("/api/v1/research/dispatch").is_none());
    assert_eq!(paths["/api/app"]["get"]["operationId"], "getAppConfig");
    assert_eq!(
        paths["/api/v1/problems"]["get"]["operationId"],
        "listProofProblems"
    );
    assert_eq!(
        paths["/api/v1/problems/hot"]["get"]["security"],
        json!([{}])
    );
    let ballot = &paths["/api/v1/problems/{problemId}/vote"];
    assert_eq!(ballot["get"]["security"], json!([{}]));
    assert!(ballot.get("put").is_none());
    assert!(paths.get("/api/github/webhook").is_none());
    let thread = &paths["/api/v1/threads/{threadId}"];
    assert_eq!(thread["get"]["operationId"], "getDiscussionThread");
    assert_eq!(thread["parameters"][0]["name"], "threadId");
    assert_eq!(thread["get"]["security"], json!([{}, {"NyxIDProxy": []}]));
    for (path, method) in [
        ("/api/v1/threads", "post"),
        ("/api/v1/threads/{threadId}", "patch"),
        ("/api/v1/threads/{threadId}/comments", "post"),
        ("/api/v1/threads/{threadId}/comments/{commentId}", "patch"),
    ] {
        assert_eq!(paths[path][method]["security"], json!([{"NyxIDProxy": []}]));

        let parameters = paths[path][method]["parameters"].as_array().unwrap();
        assert!(!parameters
            .iter()
            .any(|p| p["name"] == "Origin" && p["required"] == true));
    }
    assert!(thread.get("delete").is_none());
    let comments = "/api/v1/threads/{threadId}/comments/{commentId}";
    assert_eq!(
        paths[comments]["delete"]["security"],
        json!([{"NyxIDProxy": []}])
    );
    for (path, method) in [("/api/v1/threads", "post"), (comments, "delete")] {
        assert!(full["paths"][path][method]["security"]
            .as_array()
            .unwrap()
            .contains(&json!({"NyxIDServiceAccount":[]})));
    }
}

#[tokio::test]
async fn public_problem_openapi_lists_only_supported_statuses() {
    let app = Application::new(defaults(), &Settings::new())
        .await
        .unwrap();
    let contract = expect(
        &app,
        M::GET,
        "/api/openapi.json",
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    let paths = &contract["paths"];
    for (path, item) in paths.as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            if let Some(responses) = operation.get("responses").and_then(Value::as_object) {
                for (status, response) in responses {
                    assert!(
                        response.get("$ref").is_some() || response["description"].is_string(),
                        "{method} {path} {status} needs an OpenAPI 3.1 response description"
                    );
                }
            }
        }
    }
    assert_eq!(
        paths["/api/v1/problems/{problemId}/vote"]["put"]["security"],
        json!([{"BrowserSession": []}])
    );
    let list = &paths["/api/v1/problems"]["get"];
    for (options, schema) in [("tags", "TagOptions"), ("subjects", "SubjectOptions")] {
        let path = format!("/api/v1/problems/{options}");
        assert_eq!(
            paths[path]["get"]["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            format!("#/components/schemas/{schema}")
        );
    }
    let schemas = &contract["components"]["schemas"];
    let option = &schemas["TagOption"]["allOf"];
    assert!(option[0]["properties"]["key"].is_object());
    assert!(option[0].get("additionalProperties").is_none());
    let fields = &option[1]["properties"];
    assert_eq!(fields["problemCount"]["type"], "integer");
    assert_eq!(fields["problemCount"]["minimum"], 0);
    assert!(!option[1]["required"]
        .as_array()
        .is_some_and(|required| required.contains(&json!("problemCount"))));
    assert_eq!(
        schemas["SubjectOptions"]["allOf"][1]["properties"]["problemCounts"]["items"]["type"],
        "integer"
    );
    let parameters = list["parameters"].as_array().unwrap();
    let limit = parameters.iter().find(|p| p["name"] == "limit").unwrap();
    assert_eq!(limit["schema"]["minimum"], 1);
    assert_eq!(limit["schema"]["maximum"], 50);
    for (name, cursor) in [("before", "nextBefore"), ("after", "previousAfter")] {
        let param = parameters.iter().find(|p| p["name"] == name).unwrap();
        assert!(param["description"].as_str().unwrap().contains(cursor));
    }
    for name in ["Inventory", "CommentInput"] {
        let schema = &contract["components"]["schemas"][name];
        assert!(schema["required"]
            .as_array()
            .unwrap()
            .contains(&json!("contentLicense")));
        let confirmation = &schema["properties"]["contentLicense"];
        assert_eq!(confirmation["type"], "string");
        assert_eq!(confirmation["pattern"], "^CC-BY-4[.]0$");
    }
    for path in [
        "/api/v1/papers",
        "/api/v1/papers/{id}/comments",
        "/api/v1/papers/{id}/versions",
    ] {
        let before = paths[path]["get"]["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "before")
            .unwrap();
        assert!(before["description"]
            .as_str()
            .unwrap()
            .contains("nextCursor"));
    }
    let filter = list["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|parameter| parameter["name"] == "status")
        .unwrap();
    assert!(!filter.to_string().contains("conflicting"));
    let history = &paths["/api/v1/problems/{problemId}/proofs"]["get"];
    let schema = &history["responses"]["200"]["content"]["application/json"]["schema"];
    for values in [
        &contract["components"]["schemas"]["ProofStatus"]["enum"],
        &schema["properties"]["status"]["enum"],
    ] {
        let mut statuses: Vec<&str> = values
            .as_array()
            .unwrap()
            .iter()
            .map(|status| status.as_str().unwrap())
            .collect();
        statuses.sort_unstable();
        assert_eq!(statuses, ["disproved", "proved", "unproved"]);
    }
    assert!(!schema["properties"]["status"]
        .to_string()
        .contains("conflicting"));
    let overview = &paths["/api/v1/problems/overview"]["get"];
    assert_eq!(overview["operationId"], "getProofCatalogOverview");
    assert_eq!(
        overview["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/CatalogOverview"
    );
    assert!(overview["responses"]["400"]["description"].is_string());
    let schema = &contract["components"]["schemas"]["CatalogOverview"];
    assert!(schema["required"]
        .as_array()
        .unwrap()
        .contains(&json!("updatedAt")));
    assert_eq!(schema["properties"]["updatedAt"]["type"], "string");
    assert_eq!(schema["properties"]["updatedAt"]["format"], "date-time");
    let schemas = &contract["components"]["schemas"];
    for name in ["ProblemSummary", "ProblemDetail"] {
        let schema = &schemas[name];
        assert!(schema
            .to_string()
            .contains("#/components/schemas/ProofInscription"));
        assert!(!schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|field| field == "inscription"));
    }
    assert_eq!(
        schemas["ProofVerdict"]["enum"],
        json!(["proved", "disproved"])
    );
}

#[tokio::test]
async fn catalog_snapshots_reject_invalid_queries_before_reading_data() {
    let app = Application::new(defaults(), &Settings::new())
        .await
        .unwrap();
    let headers = HeaderMap::new();
    for limit in ["0", "51", "100", "-1", "oops", "100000000000000000000"] {
        let path = format!("/api/v1/problems?limit={limit}");
        let response = expect(&app, M::GET, &path, &headers, Value::Null, 400).await;
        assert_eq!(
            response,
            json!({
                "error": "invalid_catalog_query", "parameter": "limit", "minimum": 1, "maximum": 50
            })
        );
    }
    for path in [
        "/api/v1/problems/overview?locale=en",
        "/api/v1/problems/overview?unexpected",
        "/api/v1/problems/tags?locale=unknown",
        "/api/v1/problems/subjects?tag.subject=arithmetic",
    ] {
        let response = expect(&app, M::GET, path, &headers, Value::Null, 400).await;
        assert_eq!(response["error"], "invalid_catalog_query");
    }
    expect(
        &app,
        M::GET,
        "/api/v1/problems/hot?locale=unknown",
        &headers,
        Value::Null,
        400,
    )
    .await;
}

#[test]
fn catalog_inscription_and_overview_policy_covers_boundary_values() {
    use crate::catalog_policy::{inscription_visible, overview_totals_consistent};

    assert!(inscription_visible(true, true, true));
    assert!(!inscription_visible(false, true, true));
    assert!(!inscription_visible(true, false, true));
    assert!(!inscription_visible(true, true, false));
    assert!(overview_totals_consistent(0, 0, 0, 0));
    assert!(overview_totals_consistent(8, 1, 6, 1));
    assert!(overview_totals_consistent(u64::MAX, 1, u64::MAX - 2, 1));
    assert!(!overview_totals_consistent(8, 1, 6, 0));
    assert!(!overview_totals_consistent(0, u64::MAX, 1, 0));
    assert!(!overview_totals_consistent(
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX
    ));
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_catalog_inscription_and_overview_require_the_first_landed_receipt() {
    use mongodb::bson::{doc, Bson, DateTime, Document};

    let app = mongo_app().await;
    let headers = HeaderMap::new();
    let overview = "/api/v1/problems/overview";
    let startup = DateTime::now();
    app.catalog_overview.refresh(startup).await.unwrap();
    let empty = expect(&app, M::GET, overview, &headers, Value::Null, 200).await;
    let next_window = next_snapshot_window(startup);
    assert_eq!(
        empty,
        json!({
            "updatedAt": empty["updatedAt"],
            "totalProblems": 0, "unprovedProblems": 0, "provedProblems": 0,
            "disprovedProblems": 0, "inscribedDiscoverers": 0
        })
    );

    let repository = "https://github.com/example/problem";
    let id = |name: &str| format!("L4H-20261207-112000-ABCD-{name}");
    let baseline = "a".repeat(40);
    let digest = VERIFIED_DIGEST;
    let author = |github_id: Bson, login| doc! {"githubId": github_id, "login": login};
    let cases = [
        (
            "Proved",
            "ready",
            Some("proved"),
            Some(author("123".into(), "original")),
        ),
        (
            "Disproved",
            "ready",
            Some("disproved"),
            Some(author("123".into(), "renamed")),
        ),
        ("Unproved", "ready", None, None),
        (
            "PendingMerge",
            "ready",
            Some("proved"),
            Some(author("654".into(), "pending")),
        ),
        ("Anonymous", "ready", Some("proved"), None),
        (
            "Overflow",
            "ready",
            Some("proved"),
            Some(author("18446744073709551616".into(), "overflow")),
        ),
        (
            "Malformed",
            "ready",
            Some("disproved"),
            Some(author(789_i64.into(), "number")),
        ),
        (
            "MissingRepositoryUrl",
            "ready",
            Some("proved"),
            Some(author("456".into(), "other")),
        ),
        (
            "InvalidRepositoryUrl",
            "ready",
            Some("proved"),
            Some(author("123".into(), "original")),
        ),
        (
            "Draft",
            "draft",
            Some("proved"),
            Some(author("345".into(), "private")),
        ),
        (
            "InvalidId",
            "ready",
            Some("proved"),
            Some(author("678".into(), "invalid")),
        ),
        (
            "LeadingZero",
            "ready",
            Some("proved"),
            Some(author("0123".into(), "leading-zero")),
        ),
        (
            "EmptyLogin",
            "ready",
            Some("proved"),
            Some(author("123".into(), "")),
        ),
    ];
    let problems = app.store.db.collection::<Document>("proofProblems");
    let receipts = app.store.db.collection::<Document>("proofRecords");
    let mut rows = Vec::new();
    let mut proof_rows = Vec::new();
    let mut later_receipt = Document::new();
    for (index, (name, stage, verdict, attribution)) in cases.into_iter().enumerate() {
        let problem_id = if name == "InvalidId" {
            name.into()
        } else {
            id(name)
        };
        let mut repository_row = doc! {"id": "97", "installationId": "99"};
        match name {
            "MissingRepositoryUrl" => {}
            "InvalidRepositoryUrl" => {
                repository_row.insert("url", "https://example.org/example/problem");
            }
            _ => {
                repository_row.insert("url", format!("{repository}/"));
            }
        }
        let mut problem = doc! {
            "problemId": &problem_id, "stage": stage, "title": name, "statement": "Let A be …",
            "source": "Research note", "assumptions": "A is finite",
            "leanStatement": "theorem problem : True := by sorry",
            "repository": repository_row,
            "target": {"id": "target", "digest": digest, "baselineSha": &baseline,
                       "sourcePath": "Lean/Statement.lean", "proofPath": "Lean/Proof.lean"}
        };
        if let Some(verdict) = verdict {
            let decision = ObjectId::parse_str(format!("6b169660{index:016x}")).unwrap();
            problem.insert("proofDecision", decision);
            let mut proof = doc! {
                "_id": decision, "problemId": &problem_id, "repositoryId": "97",
                "installationId": "99", "targetDigest": digest, "targetId": "target",
                "baselineSha": &baseline, "verdict": verdict, "proofSha": format!("{index:040x}"),
                "runId": "101", "runAttempt": 2_i64, "pullRequestNumber": "25",
                "runUrl": "https://example.org/untrusted",
                "receiptEvidence": verified_receipt_fixture()
            };
            if let Some(attribution) = attribution {
                proof.insert("author", attribution);
            }
            if name != "PendingMerge" {
                problem.insert(
                    "acceptedSolution",
                    doc! {"proofId": decision, "mergeSha": "b".repeat(40)},
                );
            }
            if name == "Proved" {
                let verified_only_id = ObjectId::parse_str("6b16965f0000000000000000").unwrap();
                let mut verified_only = proof.clone();
                verified_only.insert("_id", verified_only_id);
                verified_only.insert("proofSha", "e".repeat(40));
                verified_only.insert("author", author("987".into(), "verified-only"));
                proof_rows.push(verified_only);
                problem.insert("proofDecision", verified_only_id);
                later_receipt = proof.clone();
                later_receipt.insert(
                    "_id",
                    ObjectId::parse_str("6b1696610000000000000000").unwrap(),
                );
                later_receipt.insert("proofSha", "f".repeat(40));
                later_receipt.insert("author", author("321".into(), "later"));
            }
            proof_rows.push(proof);
        }
        rows.push(problem);
    }
    proof_rows.push(later_receipt);
    receipts.insert_many(proof_rows).await.unwrap();
    problems.insert_many(rows).await.unwrap();

    let page = expect(
        &app,
        M::GET,
        "/api/v1/problems?status=all",
        &headers,
        Value::Null,
        200,
    )
    .await;
    let summary = |name: &str| {
        page["problems"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["problemId"] == id(name))
            .unwrap()
    };
    for (index, (name, verdict, login)) in [
        ("Proved", "proved", "original"),
        ("Disproved", "disproved", "renamed"),
    ]
    .into_iter()
    .enumerate()
    {
        let sha = format!("{index:040x}");
        assert_eq!(
            summary(name)["inscription"],
            json!({
                "verdict": verdict, "proofSha": sha, "commitUrl": format!("{repository}/commit/{sha}"),
                "runId": "101", "runAttempt": 2, "runUrl": format!("{repository}/actions/runs/101/attempts/2"),
                "pullRequestNumber": "25", "pullRequestUrl": format!("{repository}/pull/25"),
                "author": {"githubId": "123", "login": login}, "verifiedAt": "2026-12-07T11:20:00Z"
            })
        );
    }
    for name in [
        "Unproved",
        "PendingMerge",
        "MissingRepositoryUrl",
        "InvalidRepositoryUrl",
        "Anonymous",
        "Overflow",
        "Malformed",
        "LeadingZero",
        "EmptyLogin",
    ] {
        assert!(summary(name).get("inscription").is_none(), "{name}");
    }
    assert_eq!(summary("PendingMerge")["status"], "proved");
    for name in [
        "Proved",
        "Disproved",
        "PendingMerge",
        "Anonymous",
        "Unproved",
    ] {
        let detail = expect(
            &app,
            M::GET,
            &format!("/api/v1/problems/{}", id(name)),
            &headers,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(
            detail.get("inscription"),
            summary(name).get("inscription"),
            "{name}"
        );
        if let Some(inscription) = detail.get("inscription") {
            assert_eq!(
                inscription["author"]["githubId"],
                detail["acceptedSolution"]["githubId"]
            );
            assert_eq!(
                inscription["author"]["login"],
                detail["acceptedSolution"]["login"]
            );
            assert_eq!(
                inscription["pullRequestNumber"],
                detail["acceptedSolution"]["pullRequestNumber"]
            );
            assert_eq!(
                inscription["pullRequestUrl"],
                detail["acceptedSolution"]["pullRequestUrl"]
            );
        } else {
            assert!(detail["acceptedSolution"].is_null(), "{name}");
        }
        if name == "Proved" {
            assert_eq!(detail["proofs"].as_array().unwrap().len(), 3);
            assert_eq!(detail["proofs"][0]["proofSha"], "f".repeat(40));
        }
    }
    app.catalog_overview.refresh(next_window).await.unwrap();
    assert_eq!(
        expect(&app, M::GET, overview, &headers, Value::Null, 200).await,
        json!({
            "updatedAt": next_window.try_to_rfc3339_string().unwrap(),
            "totalProblems": 11, "unprovedProblems": 1, "provedProblems": 8,
            "disprovedProblems": 2, "inscribedDiscoverers": 1
        })
    );
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
async fn local_nyxid_is_limited_to_loopback_in_cluster_builds() {
    let mut env = settings();
    for (base, local) in [
        ("http://localhost:13001", true),
        ("http://127.0.0.1:13001", true),
        ("http://localhost.example.org", false),
        ("http://localhost@remote.test", false),
        ("http://user@localhost", false),
    ] {
        for (name, suffix) in [
            ("NYXID_BASE_URL", ""),
            (
                "NYXID_OAUTH_DISCOVERY_URL",
                "/.well-known/openid-configuration",
            ),
            ("NYXID_JWT_ISSUER", ""),
            ("NYXID_JWKS_URL", "/.well-known/jwks.json"),
        ] {
            env.insert(name.into(), format!("{base}{suffix}"));
        }
        env.insert("NYXID_JWT_AUDIENCE".into(), ORIGIN.into());
        env.insert("NYXID_SERVICE_ID".into(), "dev".into());
        assert_eq!(
            Application::new(defaults(), &env).await.is_ok(),
            local && cfg!(all(feature = "local-cluster", debug_assertions)),
            "{base}"
        );
    }
}

#[tokio::test]
async fn account_links_follow_the_hosted_deployment_identity() {
    let mut env = Settings::from([
        ("NYXID_SERVICE_ID".into(), "custom".into()),
        (
            "NYXID_JWT_ISSUER".into(),
            "https://nyx-api.chrono-ai.fun".into(),
        ),
        ("NYXID_JWKS_URL".into(), "https://api.nyxid.ai/keys".into()),
        ("NYXID_JWT_AUDIENCE".into(), ORIGIN.into()),
    ]);
    let config = |app: App| async move {
        expect(
            &app,
            M::GET,
            "/api/app",
            &HeaderMap::new(),
            Value::Null,
            200,
        )
        .await
    };
    let a = Application::new(defaults(), &env).await.unwrap();
    assert_eq!(config(a).await["agentService"], json!({"id":"custom"}));
    env.insert("NYXID_ADDITIONAL_SERVICE_IDS".into(), "extra,".into());
    assert!(Application::new(defaults(), &env).await.is_err());
    env.remove("NYXID_ADDITIONAL_SERVICE_IDS");
    env.insert("NYXID_CATALOG_SLUG".into(), "studio".into());
    assert!(Application::new(defaults(), &env).await.is_err());
    env.insert("NYXID_CATALOG_SERVICE_ID".into(), "canonical".into());
    let a = Application::new(defaults(), &env).await.unwrap();
    assert_eq!(
        config(a).await["agentService"],
        json!({"id":"canonical","catalogSlug":"studio"})
    );
    let mut separate = env.clone();
    separate.insert(
        "NYXID_CATALOG_JWT_ISSUER".into(),
        "https://staging.example".into(),
    );
    assert!(Application::new(defaults(), &separate).await.is_err());
    separate.insert(
        "NYXID_CATALOG_JWKS_URL".into(),
        "https://staging.example/keys".into(),
    );
    assert!(Application::new(defaults(), &separate).await.is_err());
    separate.insert("NYXID_CATALOG_JWT_AUDIENCE".into(), ORIGIN.into());
    let a = Application::new(defaults(), &separate).await.unwrap();
    assert_eq!(config(a).await["agentService"]["id"], "canonical");
    separate.insert("NYXID_ADDITIONAL_SERVICE_IDS".into(), "canonical".into());
    assert!(Application::new(defaults(), &separate).await.is_err());
    separate.remove("NYXID_ADDITIONAL_SERVICE_IDS");
    separate.remove("NYXID_CATALOG_SERVICE_ID");
    separate.remove("NYXID_CATALOG_SLUG");
    assert!(Application::new(defaults(), &separate).await.is_err());
    env.insert("NYXID_JWT_ISSUER".into(), "https://id.example".into());
    let a = Application::new(defaults(), &env).await.unwrap();
    assert!(config(a).await.get("agentService").is_none());
}

#[tokio::test]
async fn service_setup_requires_the_account_shown_and_an_explicit_browser_post() {
    let mut app = Application::new(defaults(), &settings()).await.unwrap();
    Arc::get_mut(&mut app).unwrap().config.agent_service = Some(catalog::AgentService {
        id: "studio-id".into(),
        catalog_slug: Some("studio".into()),
    });
    let service = router(app.clone()).await.unwrap();
    let post = |headers: HeaderMap| {
        let mut request = Request::post("/api/auth/nyxid/service")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("subject=alice&lang=zh"))
            .unwrap();
        request.headers_mut().extend(headers);
        service.clone().oneshot(request)
    };
    let different_user = post(browser(&app, "bob", None)).await.unwrap();
    assert_eq!(different_user.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        different_user.headers()["location"],
        "/zh/account?auth=serviceSignIn"
    );
    let mut wrong_origin = browser(&app, "alice", None);
    wrong_origin.insert("origin", "https://other.example".parse().unwrap());
    assert_eq!(
        post(wrong_origin).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(browser(&app, "alice", None)).await.unwrap().headers()["location"],
        "/zh/account?auth=serviceSignIn"
    );
}

#[tokio::test]
async fn startup_and_public_routes() {
    let a = Application::new(defaults(), &Settings::new())
        .await
        .unwrap();
    let h = HeaderMap::new();
    for (m, path, status) in [
        (M::GET, "/api/healthz", 200),
        (M::GET, "/api/app", 200),
        (M::GET, "/api/v1/me", 503),
        (M::GET, "/api/app/nope", 404),
        (M::POST, "/api/app", 405),
        (M::POST, "/api/v1/threads", 401),
    ] {
        expect(&a, m, path, &h, Value::Null, status).await;
    }
    let cfg = expect(&a, M::GET, "/api/app", &h, Value::Null, 200).await;
    assert_eq!(
        cfg,
        json!({"name":"Studio","permissionNamespace":"fixture","assistant":true,"theme":"nyx","layout":"focus"})
    );
    let doc = expect(&a, M::GET, "/api/openapi.json", &h, Value::Null, 200).await;
    assert_eq!(doc["info"]["title"], cfg["name"]);
    assert_eq!(
        doc["paths"]["/api/v1/me"]["get"]["operationId"],
        "getMyIdentity"
    );
    assert_eq!(
        doc["paths"]["/api/v1/threads"]["post"]["operationId"],
        "createDiscussionThread"
    );
    assert_eq!(
        doc["components"]["securitySchemes"]["NyxIDProxy"]["name"],
        "X-NyxID-Identity-Token"
    );
    for (field, bad) in [
        ("name", "\ntext"),
        ("name", "  "),
        ("layout", "x"),
        ("theme", "x"),
    ] {
        let mut v = defaults();
        v[field] = json!(bad);
        assert!(Application::new(v, &Settings::new()).await.is_err())
    }
    for (key, value) in [
        ("NYXID_SERVICE_ID", "incomplete"),
        ("NYXID_OAUTH_CLIENT_ID", "incomplete"),
        ("NYX_ASSISTANT_ENABLED", "maybe"),
        ("NYXID_BASE_URL", "http://external.test"),
    ] {
        assert!(
            Application::new(defaults(), &[(key.into(), value.into())].into())
                .await
                .is_err()
        )
    }
    let a = Application::new(
        defaults(),
        &[("NYX_ASSISTANT_ENABLED".into(), "false".into())].into(),
    )
    .await
    .unwrap();
    assert_eq!(serde_json::to_value(&a.config).unwrap()["assistant"], false);
    assert_eq!(
        expect(&a, M::GET, "/api/auth/nyxid/session", &h, Value::Null, 200).await,
        json!({"enabled":false,"hostedNyxID":false,"user":null})
    );
    let (_, headers, _) = call(&a, M::GET, "/api/auth/nyxid/login?lang=zh", h, Value::Null).await;
    assert_eq!(headers["location"], "/zh/account?auth=unavailable");
}

#[tokio::test]
async fn alias_login_moves_to_the_callback_origin_before_setting_the_flow_cookie() {
    let mut env = settings();
    env.insert("PUBLIC_BASE_URL".into(), "https://lean4human.org".into());
    let a = Application::new(defaults(), &env).await.unwrap();
    let provider = Url::parse("https://identity.example/").unwrap();
    assert!(a
        .browser
        .as_ref()
        .unwrap()
        .provider
        .set(Provider {
            issuer: provider.origin().ascii_serialization(),
            authorization_endpoint: provider.join("authorize").unwrap(),
            token_endpoint: provider.join("token").unwrap(),
            jwks_uri: provider.join("keys").unwrap(),
            introspection_endpoint: None,
        })
        .is_ok());
    let mut headers = HeaderMap::new();
    headers.insert(
        "host",
        "lean4human-lean4human.apps.nyxid.ai".parse().unwrap(),
    );
    for (query, lang) in [
        ("?lang=zh&next=https%3A%2F%2Fother.example", "zh"),
        ("?lang=unregistered", "en"),
        ("?lang=zh&returnTo=https%3A%2F%2Fother.example", "zh"),
        (
            "?lang=zh&returnTo=agent-activity",
            "zh&returnTo=agent-activity",
        ),
        ("", "en"),
    ] {
        let path = format!("/api/auth/nyxid/login{query}");
        let (status, reply, _) = call(&a, M::GET, &path, headers.clone(), Value::Null).await;
        assert!(status.is_redirection());
        assert_eq!(
            reply[LOCATION],
            format!("https://lean4human.org/api/auth/nyxid/authorize?lang={lang}")
        );
        assert!(!reply.contains_key(SET_COOKIE));
    }
}

#[tokio::test]
async fn session_purpose_authority_expiry_and_write_origin() {
    let a = Application::new(defaults(), &settings()).await.unwrap();
    let b = a.browser.as_ref().unwrap();
    let original = b.seal("flow-old", ("nonce", "verifier", Some("zh")), now() + 600);
    let old: LoginFlow = b.open("flow-old", &original).unwrap();
    assert!(!old.3);
    let sealed = b.seal("flow-example", "value", now() + 20);
    assert!(b.open::<String>("session", &sealed).is_none());
    assert!(b
        .open::<String>("flow-example", &b.seal("flow-example", "value", now()))
        .is_none());
    let mut h = browser(&a, "user", None);
    let profile = b.read::<Session>(&h, "session").unwrap();
    let expired = b.seal("session", profile, now());
    let mut expired_headers = HeaderMap::new();
    expired_headers.insert(
        "cookie",
        format!("__Host-chrono-session={expired}").parse().unwrap(),
    );
    assert_eq!(
        expect(
            &a,
            M::GET,
            "/api/auth/nyxid/session",
            &expired_headers,
            Value::Null,
            200
        )
        .await,
        json!({"enabled":true,"hostedNyxID":true,"user":null})
    );
    h.insert("x-chrono-expected-subject", "other".parse().unwrap());
    expect(&a, M::GET, "/api/auth/nyxid/session", &h, Value::Null, 409).await;
    h.insert("x-chrono-expected-subject", "user".parse().unwrap());
    h.insert("origin", "https://different.test".parse().unwrap());
    expect(&a, M::POST, "/api/auth/nyxid/logout", &h, Value::Null, 403).await;
    let (_, headers, _) = call(
        &a,
        M::GET,
        "/api/auth/nyxid/callback?state=bad",
        h,
        Value::Null,
    )
    .await;
    assert_eq!(headers["location"], "/en/account?auth=failed");
}

#[tokio::test]
async fn research_presence_rejects_filters_and_distinguishes_missing_redis_from_zero() {
    let app = Application::new(defaults(), &Settings::new())
        .await
        .unwrap();
    let headers = HeaderMap::new();
    let path = "/api/v1/research/presence";
    let unavailable = expect(&app, M::GET, path, &headers, Value::Null, 503).await;
    assert_eq!(unavailable["error"], "research_presence_unavailable");
    expect(
        &app,
        M::GET,
        &format!("{path}?family=gpt"),
        &headers,
        Value::Null,
        400,
    )
    .await;
}

async fn prepare_research_fixture(app: &App) {
    // Keep cold index builds and catalog migrations outside the frame deadline.
    crate::papers::collection(app).await.unwrap();
    app.public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn research_snapshot_filters_candidates_and_recovers_current_state() {
    use crate::live::research_snapshot;
    use mongodb::bson::{doc, oid::ObjectId, Document};

    let (env, db) = mongo_fixture().await;
    let app = Application::new(defaults(), &env).await.unwrap();
    let papers = db.collection::<Document>("papers");
    let id = ObjectId::new();
    let latest = ObjectId::new();
    papers
        .insert_many([
            doc! {"_id":id, "owner":"private", "status":"pending", "assignment":"secret",
            "sourceSha256":"busy", "decisionSlot":"busy"},
            doc! {"_id":ObjectId::from_bytes([255;12]),"status":"changes-requested",
            "sourceSha256":"busy","decisionSlot":"busy"},
            doc! {"status":"changes-requested","sourceSha256":"done","decisionSlot":"done"},
            doc! {"status":"completed","sourceSha256":"done","decisionSlot":"done"},
            doc! {"status":"changes-requested","sourceSha256":"legacy"},
            doc! {"_id":ObjectId::from_bytes([0;12]),"status":"changes-requested",
            "sourceSha256":"edition","decisionSlot":"edition"},
            doc! {"_id":latest,"status":"changes-requested","sourceSha256":"edition",
            "decisionSlot":"edition","owner":"private","votes":["secret"]},
            doc! {"owner":"other", "status":"withdrawn"},
        ])
        .await
        .unwrap();
    let proof = "L4H-20261207-120000-ABCD-Arithmetic";
    db.collection::<Document>("proofProblems")
        .insert_one(doc! {"problemId":proof, "stage":"ready", "title":"Test", "tags":[]})
        .await
        .unwrap();
    prepare_research_fixture(&app).await;
    let mut expected = json!({"type":"research", "papers":[{"id":id.to_hex(), "status":"pending"}],
        "discoveryDay":crate::identity::now() / 86_400,
        "revisions":[{"id":latest.to_hex(),"status":"changes-requested"}],
        "problems":[{"problemId":proof,"status":"unproved"}]});
    assert_eq!(research_snapshot(&app).await.unwrap().0, expected);
    papers
        .update_one(doc! {"_id":id}, doc! {"$set":{"status":"adjudicating"}})
        .await
        .unwrap();
    expected["papers"][0]["status"] = json!("adjudicating");
    assert_eq!(research_snapshot(&app).await.unwrap().0, expected);
    papers
        .update_one(doc! {"_id":id}, doc! {"$set":{"status":"withdrawn"}})
        .await
        .unwrap();
    expected["papers"] = json!([]);
    expected["revisions"] = json!([
        {"id":ObjectId::from_bytes([255;12]).to_hex(),"status":"changes-requested"},
        {"id":latest.to_hex(),"status":"changes-requested"}
    ]);
    assert_eq!(research_snapshot(&app).await.unwrap().0, expected);
    // A malformed ID must not be forwarded or turn a read error into an empty list.
    papers
        .insert_one(doc! {"_id":"malformed", "status":"pending", "owner":"hidden"})
        .await
        .unwrap();
    assert!(research_snapshot(&app).await.is_err());
    papers.delete_one(doc! {"_id":"malformed"}).await.unwrap();
    assert_eq!(research_snapshot(&app).await.unwrap().0, expected);
    db.drop().await.unwrap();
}

#[tokio::test]
async fn anonymous_research_endpoint_requires_nyxid_login() {
    let app = Application::new(defaults(), &Settings::new())
        .await
        .unwrap();
    let body = expect(
        &app,
        M::GET,
        "/api/v1/research/live",
        &HeaderMap::new(),
        Value::Null,
        401,
    )
    .await;
    assert!(body.to_string().contains("nyxid login"));
}

pub(crate) struct MockServer {
    pub(crate) url: Url,
    task: tokio::task::JoinHandle<()>,
}
impl MockServer {
    async fn live(&self, path: &str) -> crate::live::tests::Client {
        let mut url = self.url.join(path).unwrap();
        url.set_scheme("ws").unwrap();
        tokio_tungstenite::connect_async(url.as_str())
            .await
            .unwrap()
            .0
    }

    pub(crate) async fn start(routes: Router) -> Self {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/", socket.local_addr().unwrap())).unwrap();
        let task = tokio::spawn(async move { axum::serve(socket, routes).await.unwrap() });
        Self { url, task }
    }
}
impl Drop for MockServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
pub(crate) async fn jwks() -> Json<Value> {
    let mut key =
        jsonwebtoken::jwk::Jwk::from_encoding_key(&SIGNER, jsonwebtoken::Algorithm::RS256).unwrap();
    key.common.key_id = Some("test".into());
    Json(json!({"keys":[key]}))
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn redis_proxy_validates_signature_claims_and_single_use() {
    proxy_contract(Some(std::env::var("TEST_REDIS_URL").unwrap())).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn default_proxy_validates_signature_claims_and_single_use() {
    proxy_contract(None).await;
}

async fn private_research_contract(a: &App, b: &App, signed_user: impl Fn(&str) -> HeaderMap) {
    use crate::live::tests::{frame, Client};
    use futures_util::SinkExt;
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{client::IntoClientRequest, Error as WsError, Message},
    };

    async fn send(client: &mut Client, body: Value) {
        client.send(Message::text(body.to_string())).await.unwrap();
    }
    async fn open(
        issuer: &App,
        receiver: &MockServer,
        subject: &str,
        headers: HeaderMap,
        session: &str,
    ) -> (Client, Value) {
        let (status, h, body) = call(
            issuer,
            M::GET,
            &format!("/api/v1/research/access?session={session}"),
            headers,
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(h["cache-control"], "no-store");
        assert_eq!(body["subject"], subject);
        assert_eq!(body["serviceId"], "service");
        assert_eq!(body["version"], 2);
        assert_eq!(body["session"], session);
        assert_eq!(body["expiresIn"], 30);
        let ticket = body["ticket"].as_str().unwrap();
        let mut url = receiver.url.join("/api/v1/research/dispatch").unwrap();
        url.set_scheme("ws").unwrap();
        let request = || {
            let mut req = url.as_str().into_client_request().unwrap();
            req.headers_mut()
                .insert("authorization", format!("Bearer {ticket}").parse().unwrap());
            req
        };
        let mut client = connect_async(request()).await.unwrap().0;
        assert!(matches!(connect_async(request()).await,
            Err(WsError::Http(reply)) if reply.status() == StatusCode::UNAUTHORIZED));
        let subscribe = |version: u32, id: &str| {
            json!({
                "type":"subscribe","version":version,"requestId":"s1","tasks":["discovery"],
                "session":id,"family":"undisclosed"
            })
        };
        send(&mut client, subscribe(1, session)).await;
        assert_eq!(frame(&mut client).await["code"], "unsupported_version");
        send(&mut client, subscribe(2, &uuid::Uuid::new_v4().to_string())).await;
        assert_eq!(frame(&mut client).await["code"], "invalid_request");
        send(&mut client, subscribe(2, session)).await;
        assert_eq!(
            frame(&mut client).await,
            json!({
                "type":"ready","version":2,"requestId":"s1","tasks":["discovery"],"session":session
            })
        );
        let offer = frame(&mut client).await;
        assert!(!offer.to_string().contains(ticket));
        if offer["type"] == "idle" {
            assert_eq!(offer, json!({"type":"idle"}));
        } else {
            assert_eq!(offer["type"], "offer");
            assert_eq!(offer["delivery"]["candidate"]["task"], "discovery");
        }
        (client, offer["delivery"].clone())
    }

    prepare_research_fixture(a).await;
    prepare_research_fixture(b).await;
    let first = MockServer::start(router(a.clone()).await.unwrap()).await;
    let second = MockServer::start(router(b.clone()).await.unwrap()).await;
    let headers = HeaderMap::new();
    let presence = |app| {
        expect(
            app,
            M::GET,
            "/api/v1/research/presence",
            &headers,
            Value::Null,
            200,
        )
    };
    for (path, bearer) in [
        ("/api/v1/research/live", None),
        ("/api/v1/research/dispatch", None),
        ("/api/v1/research/dispatch", Some("Bearer invalid")),
        (
            "/api/v1/research/dispatch",
            Some("Bearer 6570f408-4185-4e51-977a-6d702ee48b19"),
        ),
    ] {
        let mut url = first.url.join(path).unwrap();
        url.set_scheme("ws").unwrap();
        let mut request = url.as_str().into_client_request().unwrap();
        if let Some(value) = bearer {
            request
                .headers_mut()
                .insert("authorization", value.parse().unwrap());
        }
        assert!(matches!(connect_async(request).await,
            Err(WsError::Http(reply)) if reply.status() == StatusCode::UNAUTHORIZED));
    }
    assert_eq!(presence(b).await["online"], 0);
    let session = uuid::Uuid::new_v4().to_string();
    let (mut old, alice) = open(a, &second, "alice", signed_user("alice"), &session).await;
    assert_eq!(presence(a).await["online"], 1);
    let (mut other, bob) = open(b, &first, "bob", signed_user("bob"), &session).await;
    assert!(alice["deliveryId"].is_string() && bob["deliveryId"].is_string());
    assert_ne!(alice["deliveryId"], bob["deliveryId"]);
    let sibling_id = uuid::Uuid::new_v4().to_string();
    let (mut sibling, idle) = open(b, &first, "alice", signed_user("alice"), &sibling_id).await;
    assert!(
        idle.is_null(),
        "discovery is limited to one per account per day"
    );
    let received = json!({
        "type":"received","requestId":"r1","deliveryId":alice["deliveryId"]
    });
    send(&mut other, received.clone()).await;
    assert_eq!(frame(&mut other).await["code"], "unknown_delivery");
    send(&mut sibling, received.clone()).await;
    assert_eq!(frame(&mut sibling).await["code"], "unknown_delivery");
    send(&mut old, received.clone()).await;
    let receipt = frame(&mut old).await;
    assert_eq!(receipt["delivery"]["state"], "received");
    let (mut active, resumed) = open(b, &first, "alice", signed_user("alice"), &session).await;
    assert_eq!(resumed, receipt["delivery"]);
    send(
        &mut old,
        json!({"type":"accept","requestId":"r2","deliveryId":alice["deliveryId"]}),
    )
    .await;
    assert_eq!(frame(&mut old).await["code"], "superseded");
    send(&mut active, received).await;
    assert_eq!(frame(&mut active).await, receipt);
    send(&mut active, json!({"type":"status","requestId":"q1"})).await;
    assert_eq!(frame(&mut active).await["delivery"], resumed);
    send(&mut other, json!({"type":"status","requestId":"q1"})).await;
    assert_eq!(frame(&mut other).await["delivery"], bob);
    send(&mut sibling, json!({"type":"status","requestId":"q1"})).await;
    let status = frame(&mut sibling).await;
    assert_eq!(status["action"], "status");
    assert!(status["delivery"].is_null());
    // Each status reply follows the initial subscription on its actor. The old
    // socket is fenced, and the two accounts may reuse the same session UUID.
    let sample = presence(b).await;
    assert_eq!(
        sample,
        json!({"online":3,"waiting":1,"working":2,"families":[],
        "observedAt":sample["observedAt"],"familiesObservedAt":sample["familiesObservedAt"]})
    );
    sibling.close(None).await.unwrap();
    let subscribe = |request: &str, task: &str| {
        json!({
            "type":"subscribe","requestId":request,"version":2,"session":session,
            "family":"undisclosed","tasks":[task]
        })
    };
    send(&mut active, subscribe("blocked", "review")).await;
    assert_eq!(frame(&mut active).await["code"], "subscription_conflict");
    let papers = crate::papers::collection(a).await.unwrap();
    let round = ObjectId::new();
    let expiry = mongodb::bson::DateTime::from_millis(
        mongodb::bson::DateTime::now().timestamp_millis() + 60_000,
    );
    papers
        .insert_one(doc! {"_id":round,"status":"pending","owner":"author",
        "approvalThreshold":1,"tickets":[
            {"account":"one","expiresAt":expiry,"claimed":true},
            {"account":"two","expiresAt":expiry,"claimed":true}
        ]})
        .await
        .unwrap();
    let (before, seats) = crate::live::research_snapshot(a).await.unwrap();
    assert_eq!(
        before["papers"],
        json!([{"id":round.to_hex(),"status":"pending"}])
    );
    assert_eq!(seats, [(0, 2)]);
    send(
        &mut active,
        json!({"type":"skip","requestId":"skip1","deliveryId":alice["deliveryId"]}),
    )
    .await;
    assert_eq!(frame(&mut active).await["delivery"]["state"], "skipped");
    send(&mut active, subscribe("s2", "review")).await;
    assert_eq!(frame(&mut active).await["requestId"], "s2");
    assert_eq!(frame(&mut active).await, json!({"type":"idle"}));
    // Only the deadline changes. No claim or settlement advances the revision.
    papers
        .update_one(
            doc! {"_id":round},
            doc! {"$set":{"tickets.0.expiresAt":
            mongodb::bson::DateTime::now()}},
        )
        .await
        .unwrap();
    let wake = frame(&mut active).await;
    assert_eq!(wake["type"], "offer");
    assert_eq!(wake["delivery"]["candidate"]["id"], round.to_hex());
    let ticket = papers.find_one(doc! {"_id":round}).await.unwrap().unwrap();
    assert_eq!(ticket.get_array("tickets").unwrap().len(), 2);
    let (after, seats) = crate::live::research_snapshot(b).await.unwrap();
    assert_eq!(after["papers"], before["papers"]);
    assert_eq!(seats, [(0, 1)]);
    for (action, state) in [
        ("received", "received"),
        ("accept", "accepted"),
        ("complete", "completed"),
    ] {
        send(
            &mut active,
            json!({"type":action,"requestId":action,"deliveryId":wake["delivery"]["deliveryId"]}),
        )
        .await;
        assert_eq!(frame(&mut active).await["delivery"]["state"], state);
    }
    send(&mut active, subscribe("s3", "revision")).await;
    assert_eq!(frame(&mut active).await["requestId"], "s3");
    assert_eq!(frame(&mut active).await, json!({"type":"idle"}));
    papers.delete_one(doc! {"_id":round}).await.unwrap();
    active.close(None).await.unwrap();
    other.close(None).await.unwrap();
}

async fn proxy_contract(redis_url: Option<String>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let calls = Arc::new(AtomicUsize::new(0));
    let identity_calls = Arc::new(AtomicUsize::new(0));
    let identity_data = Arc::new(Mutex::new(json!({
        "active":true,"sub":"alice","iss":"https://id.example","exp":now()+600,
        "token_type":"access","roles":["editor","admin","editor"],"groups":[],
        "permissions":["draft:read","  invalid"],"scope":"openid profile"
    })));
    let keys = MockServer::start(
        Router::new()
            .route("/keys", get(jwks))
            .route(
                "/oauth/introspect",
                post({
                    let count = identity_calls.clone();
                    let data = identity_data.clone();
                    move |axum::Form(form): axum::Form<HashMap<String, String>>| {
                        let data = data.clone();
                        count.fetch_add(1, Ordering::SeqCst);
                        async move {
                            assert_eq!(
                                form.get("token").map(String::as_str),
                                Some("delegated-admin")
                            );
                            assert_eq!(form["client_id"], "client");
                            assert_eq!(form["client_secret"], "test-client-secret");
                            Json(data.lock().unwrap().clone())
                        }
                    }
                }),
            )
            .route(
                "/oauth/userinfo",
                get(|h: HeaderMap| async move {
                    let sub = if h["authorization"] == "Bearer bob-member" {
                        "bob"
                    } else {
                        "alice"
                    };
                    Json(json!({"sub":sub}))
                }),
            )
            .route(
                "/api/v1/users/me/authorization",
                get(|h: HeaderMap| async move {
                    let active = h["authorization"] != "Bearer disabled";
                    Json(json!({"id":"alice","is_active":active}))
                }),
            )
            .route(
                "/api/v1/orgs/org/authorization",
                get(|h: HeaderMap| async move {
                    let role = match h["authorization"].to_str().unwrap() {
                        "Bearer delegated-admin" => "admin",
                        "Bearer member-token" | "Bearer bob-member" => "member",
                        "Bearer viewer-token" => "viewer",
                        _ => panic!("unexpected role credential"),
                    };
                    Json(json!({"id":"org","your_role":role}))
                }),
            )
            .layer(axum::middleware::from_fn({
                let calls = calls.clone();
                move |req, next: axum::middleware::Next| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    async move { next.run(req).await }
                }
            })),
    )
    .await;
    let mut e: Settings = [
        ("NYXID_ADDITIONAL_SERVICE_IDS", "admin-service"),
        ("NYXID_CATALOG_SERVICE_ID", "catalog-id"),
        ("NYXID_CATALOG_SLUG", "studio"),
        ("NYXID_CATALOG_JWT_AUDIENCE", ORIGIN),
        ("NYXID_SERVICE_ID", "service"),
        ("NYXID_JWT_ISSUER", "https://id.example"),
        ("NYXID_JWKS_URL", "https://id.example/keys"),
        ("NYXID_JWT_AUDIENCE", "portal"),
    ]
    .map(|(k, v)| (k.into(), v.into()))
    .into();
    e.insert(
        "MONGODB_URI".into(),
        std::env::var("TEST_MONGODB_URI").unwrap(),
    );
    e.insert(
        "MONGODB_DATABASE".into(),
        format!("rust_proxy_test_{}", ObjectId::new()),
    );
    e.extend(settings());
    e.insert("NYXID_ORG_ID".into(), "org".into());
    if let Some(url) = redis_url {
        e.insert("EVENT_STORE_PROVIDER".into(), "redis".into());
        e.insert("REDIS_URL".into(), url);
    }
    let replica = || async {
        let mut app = Application::new(defaults(), &e).await.unwrap();
        let state = Arc::get_mut(&mut app).unwrap();
        state.org_base = keys.url.clone();
        assert!(state
            .browser
            .as_ref()
            .unwrap()
            .provider
            .set(Provider {
                issuer: "https://id.example".into(),
                authorization_endpoint: keys.url.join("authorize").unwrap(),
                token_endpoint: keys.url.join("token").unwrap(),
                jwks_uri: keys.url.join("keys").unwrap(),
                introspection_endpoint: Some(
                    keys.url.join("oauth/introspect").unwrap().to_string()
                ),
            })
            .is_ok());
        state.identity.test_key_url(keys.url.join("keys").unwrap());
        app
    };
    let a = replica().await;
    let mut b = replica().await;
    // These in-process HTTP replicas have no libp2p transport. Exercise
    // cross-process routing separately with the real peer fixture.
    Arc::get_mut(&mut b).unwrap().research_coordinator = a.research_coordinator.clone();
    let c = replica().await;
    let mut claims = json!({"iss":"https://id.example","aud":"portal","sub":"alice","nyx_service_id":"service","iat":now(),"exp":now()+60,"jti":"single"});
    let make = |c: &Value| {
        let mut h = HeaderMap::new();
        h.insert("x-nyxid-identity-token", signed(c).parse().unwrap());
        h
    };
    let mut catalog = claims.clone();
    catalog["nyx_service_id"] = json!("catalog-id");
    catalog["jti"] = json!("catalog-first");
    expect(&a, M::GET, "/api/v1/me", &make(&catalog), Value::Null, 401).await;
    catalog["aud"] = json!(ORIGIN);
    let response = call(&a, M::GET, "/api/v1/me", make(&catalog), Value::Null).await;
    assert_eq!(
        response.2,
        json!({"subject":"alice","serviceId":"catalog-id"})
    );
    expect(&a, M::GET, "/api/v1/me", &make(&catalog), Value::Null, 401).await;
    // A deployment with a separate catalog issuer may echo that identity,
    // but must never authorize it as the primary issuer's account.
    let mut other = e.clone();
    other.insert(
        "NYXID_CATALOG_JWT_ISSUER".into(),
        "https://staging.example".into(),
    );
    other.insert(
        "NYXID_CATALOG_JWKS_URL".into(),
        "https://staging.example/keys".into(),
    );
    let mut staging = Application::new(defaults(), &other).await.unwrap();
    let verifier = &mut Arc::get_mut(&mut staging).unwrap().identity;
    verifier.test_key_url(keys.url.join("keys").unwrap());
    verifier.test_catalog_url(keys.url.join("missing").unwrap());
    let mut probe = catalog.clone();
    probe["iss"] = json!("https://staging.example");
    let me = "/api/v1/me";
    expect(&staging, M::GET, me, &make(&probe), Value::Null, 503).await;
    let mut existing = claims.clone();
    existing["jti"] = json!("during-outage");
    expect(&staging, M::GET, me, &make(&existing), Value::Null, 200).await;
    drop(staging);
    let mut staging = Application::new(defaults(), &other).await.unwrap();
    let verifier = &mut Arc::get_mut(&mut staging).unwrap().identity;
    verifier.test_key_url(keys.url.join("keys").unwrap());
    verifier.test_catalog_url(keys.url.join("keys").unwrap());
    expect(&staging, M::GET, me, &make(&catalog), Value::Null, 401).await;
    assert!(matches!(
        account_assertion(&staging, &make(&probe)).await,
        Err(ApiError(StatusCode::UNAUTHORIZED, _))
    ));
    let result = expect(&staging, M::GET, me, &make(&probe), Value::Null, 200).await;
    assert_eq!(result, json!({"subject":"alice","serviceId":"catalog-id"}));
    expect(&staging, M::GET, me, &make(&probe), Value::Null, 401).await;
    drop(staging);
    let mut times = Vec::new();
    for batch in 0..8 {
        let requests = [0, 1, 2, 3].map(|i| {
            let mut unique = catalog.clone();
            unique["jti"] = json!(format!("catalog-{batch}-{i}"));
            make(&unique)
        });
        let start = std::time::Instant::now();
        futures_util::future::join_all(
            requests
                .iter()
                .map(|h| expect(&a, M::GET, me, h, Value::Null, 200)),
        )
        .await;
        times.push(start.elapsed());
    }
    times.sort_unstable();
    eprintln!("32 catalog requests in 8 batches of 4, P95 {:?}", times[7]);
    assert!(times[7] < Duration::from_millis(250));
    let mut admin = catalog.clone();
    admin["nyx_service_id"] = json!("admin-service");
    expect(&a, M::GET, "/api/v1/me", &make(&admin), Value::Null, 401).await;
    admin["aud"] = json!("portal");
    let response = expect(&a, M::GET, "/api/v1/me", &make(&admin), Value::Null, 200).await;
    assert_eq!(response["serviceId"], "admin-service");
    expect(&a, M::GET, "/api/v1/me", &make(&admin), Value::Null, 401).await;
    let h = make(&claims);
    let replicas = [&a, &b, &c];
    let mut responses = futures_util::future::join_all(
        replicas.map(|app| call(app, M::GET, "/api/v1/me", h.clone(), Value::Null)),
    )
    .await;
    responses.sort_by_key(|(status, _, _)| *status);
    assert_eq!(responses[0].0, StatusCode::OK);
    assert_eq!(
        responses[0].2,
        json!({"subject":"alice","serviceId":"service"})
    );
    for (status, _, body) in &responses[1..] {
        assert_eq!(*status, StatusCode::UNAUTHORIZED);
        assert_eq!(*body, json!({"error":"invalid_identity"}));
    }

    let access = "/api/v1/research/access?session=13083c05-2a7b-4874-bf86-ad7dd5ed77ff";
    let identity = |subject: &str| {
        let mut user = claims.clone();
        user["sub"] = json!(subject);
        user["jti"] = json!(ObjectId::new().to_hex());
        user
    };
    let mut service = identity("agent");
    service["sa"] = json!(true);
    for invalid in [
        "/api/v1/research/access",
        "/api/v1/research/access?session=13083c05-2A7B-4874-BF86-AD7DD5ED77FF",
        "/api/v1/research/access?session=13083c05-2a7b-3874-bf86-ad7dd5ed77ff",
        "/api/v1/research/access?session=13083c05-2a7b-4874-bf86-ad7dd5ed77ff&session=another",
    ] {
        expect(
            &a,
            M::GET,
            invalid,
            &make(&identity("alice")),
            Value::Null,
            400,
        )
        .await;
    }
    expect(&a, M::GET, access, &HeaderMap::new(), Value::Null, 401).await;
    expect(&a, M::GET, access, &make(&service), Value::Null, 403).await;
    if e.contains_key("REDIS_URL") {
        private_research_contract(&a, &b, |subject| make(&identity(subject))).await;
    } else {
        expect(
            &a,
            M::GET,
            access,
            &make(&identity("alice")),
            Value::Null,
            503,
        )
        .await;
    }

    let fresh = ["first", "second", "third"].map(|id| {
        let mut unique = claims.clone();
        unique["jti"] = json!(id);
        make(&unique)
    });
    futures_util::future::join_all(
        replicas
            .into_iter()
            .zip(&fresh)
            .map(|(app, headers)| expect(app, M::GET, "/api/v1/me", headers, Value::Null, 200)),
    )
    .await;
    drop((a, b, c));
    let a = replica().await;
    for claimed in [&h].into_iter().chain(&fresh) {
        expect(&a, M::GET, "/api/v1/me", claimed, Value::Null, 401).await;
    }
    claims["jti"] = json!("fresh");
    for (k, v) in [
        ("exp", json!(now() - 1)),
        ("exp", json!(now() + 300)),
        ("aud", json!("elsewhere")),
        ("iss", json!("wrong")),
        ("token_type", json!("access")),
        ("nyx_service_id", json!("other")),
    ] {
        let mut c = claims.clone();
        c[k] = v;
        expect(&a, M::GET, "/api/v1/me", &make(&c), Value::Null, 401).await;
    }
    let mut malformed = make(&claims);
    let mut s = malformed["x-nyxid-identity-token"]
        .to_str()
        .unwrap()
        .to_owned();
    let i = s.rfind('.').unwrap() + 1;
    s.replace_range(i..i + 1, if &s[i..i + 1] == "A" { "B" } else { "A" });
    malformed.insert("x-nyxid-identity-token", s.parse().unwrap());
    expect(&a, M::GET, "/api/v1/me", &malformed, Value::Null, 401).await;
    let fresh_claims = |subject: &str| {
        let mut c = claims.clone();
        let issued = now();
        c["jti"] = json!(ObjectId::new().to_hex());
        c["sub"] = json!(subject);
        c["iat"] = json!(issued);
        c["exp"] = json!(issued + 60);
        c
    };
    let fresh = |subject: &str| make(&fresh_claims(subject));
    let create = json!({"title":"Agent topic","body":"first","ownerType":"personal"});
    let first_call = fresh("alice");
    let row = expect(
        &a,
        M::POST,
        "/api/v1/threads",
        &first_call,
        create.clone(),
        201,
    )
    .await;
    expect(&a, M::POST, "/api/v1/threads", &first_call, create, 401).await;
    let thread = &row["thread"];
    assert_eq!(thread["ownerId"], "alice");
    assert_eq!(
        thread["permissions"],
        json!({"edit":true,"changeVisibility":true,"comment":true,"delete":false})
    );
    let path = format!("/api/v1/threads/{}", thread["id"].as_str().unwrap());
    let reply_path = format!("{path}/comments");
    let edit = json!({"body":"edited","expectedVisibility":"private"});
    expect(&a, M::PATCH, &path, &fresh("bob"), edit.clone(), 404).await;
    expect(&a, M::PATCH, &path, &fresh("alice"), edit.clone(), 200).await;
    let reply = expect(&a, M::POST, &reply_path, &fresh("alice"), edit.clone(), 201).await;
    let comment = &reply["comment"];
    assert_eq!(comment["permissions"], json!({"edit":true,"delete":false}));
    let comment_path = format!("{reply_path}/{}", comment["id"].as_str().unwrap());
    expect(
        &a,
        M::PATCH,
        &comment_path,
        &fresh("alice"),
        json!({"body":"revised","expectedVisibility":"private"}),
        200,
    )
    .await;
    expect(
        &a,
        M::POST,
        &reply_path,
        &fresh("alice"),
        json!({"body":"stale","expectedVisibility":"public"}),
        409,
    )
    .await;
    for target in [&path, &comment_path] {
        expect(&a, M::DELETE, target, &fresh("alice"), Value::Null, 403).await;
    }
    let readback = expect(&a, M::GET, &reply_path, &fresh("alice"), Value::Null, 200).await;
    assert_eq!(readback["comments"][0]["body"], "revised");
    let org_create =
        json!({"ownerType":"organization","orgId":"alice","title":"internal","body":"test"});
    expect(
        &a,
        M::POST,
        "/api/v1/threads",
        &fresh("alice"),
        org_create,
        403,
    )
    .await;
    let publish = json!({"ownerType":"organization","orgId":"org","visibility":"public","title":"Published","body":"text"});
    for (subject, token, status) in [
        ("alice", "delegated-admin", 201),
        ("alice", "member-token", 403),
        ("bob", "delegated-admin", 401),
        ("alice", "disabled", 401),
    ] {
        let mut h = fresh(subject);
        h.insert("x-nyxid-delegation-token", token.parse().unwrap());
        expect(&a, M::POST, "/api/v1/threads", &h, publish.clone(), status).await;
    }
    let forwarded = |subject, token| {
        let mut h = fresh(subject);
        h.insert("authorization", format!("Bearer {token}").parse().unwrap());
        h
    };
    let internal =
        json!({"ownerType":"organization","orgId":"org","title":"internal","body":"text"});
    expect(
        &a,
        M::POST,
        "/api/v1/threads",
        &forwarded("alice", "member-token"),
        internal.clone(),
        201,
    )
    .await;
    expect(
        &a,
        M::POST,
        "/api/v1/threads",
        &forwarded("alice", "viewer-token"),
        internal.clone(),
        403,
    )
    .await;
    expect(
        &a,
        M::POST,
        "/api/v1/threads",
        &forwarded("bob", "member-token"),
        internal,
        401,
    )
    .await;
    // Drive the policy through its browser editor and send signed requests to the actual create route.
    let exp = now() + 600;
    let browser_grant =
        a.browser
            .as_ref()
            .unwrap()
            .seal("grant:alice:operator", "delegated-admin", exp);
    a.store
        .grants()
        .await
        .unwrap()
        .insert_one(doc! {
            "_id":"operator", "subject":"alice", "ciphertext":browser_grant,
            "expiresAt": DateTime::from_millis((exp * 1000) as i64)
        })
        .await
        .unwrap();
    let administrator = browser(&a, "alice", Some("operator".into()));
    let body =
        json!({"ownerType":"organization","orgId":"org","title":"Claim-gated post","body":"post"});
    let signed_fields = |fields: Value, token: &str| {
        let mut c = fresh_claims(if token == "bob-member" {
            "bob"
        } else {
            "alice"
        });
        c.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let mut h = make(&c);
        h.insert("authorization", format!("Bearer {token}").parse().unwrap());
        h
    };
    let make_proxy =
        |field: &str, items: Value, token: &str| signed_fields(json!({(field):items}), token);
    let options = "/api/v1/admin/permissions/claim-options";
    expect(&a, M::GET, options, &HeaderMap::new(), Value::Null, 401).await;
    expect(&a, M::GET, options, &fresh("alice"), Value::Null, 403).await;
    assert_eq!(identity_calls.load(Ordering::SeqCst), 0);
    let (_, headers, selected) =
        call(&a, M::GET, options, administrator.clone(), Value::Null).await;
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(
        selected,
        json!({"subject":"alice","organizationId":"org","roles":["admin","editor"],
        "groups":[],"permissions":["draft:read"]})
    );
    let original = identity_data.lock().unwrap().clone();
    for (field, value) in [
        ("active", json!(false)),
        ("sub", json!("bob")),
        ("iss", json!("wrong")),
        ("exp", json!(1)),
        ("token_type", json!("refresh")),
        ("roles", json!([false])),
    ] {
        identity_data.lock().unwrap()[field] = value;
        expect(&a, M::GET, options, &administrator, Value::Null, 503).await;
        *identity_data.lock().unwrap() = original.clone();
    }
    let option_requests = identity_calls.load(Ordering::SeqCst);
    let path = "/api/v1/admin/permissions";
    let mut edit = json!({"organizationId":"org","subject":"alice","revision":0,
        "action":"discussion.create-thread","roles":null});
    let send = |h| {
        let body = body.clone();
        let app = &a;
        async move {
            call(app, M::POST, "/api/v1/threads", h, body)
                .await
                .0
                .as_u16()
        }
    };
    let start = calls.load(Ordering::SeqCst);
    assert_eq!(send(forwarded("alice", "member-token")).await, 201);
    assert_eq!(identity_calls.load(Ordering::SeqCst), option_requests);
    let baseline = calls.load(Ordering::SeqCst) - start;
    assert_eq!(
        baseline, 2,
        "one userinfo and one organization membership request"
    );

    for field in ["roles", "groups", "permissions"] {
        edit["proxyCondition"] = json!({"claim":field,"value":"reviewers"});
        let updated = expect(&a, M::PUT, path, &administrator, edit.clone(), 200).await;
        edit["revision"] = updated["revision"].clone();
        let view = expect(&a, M::GET, path, &administrator, Value::Null, 200).await;
        assert_eq!(view["actions"][1]["proxyCondition"], edit["proxyCondition"]);
        for (items, status) in [
            (json!(["reviewers"]), 201),
            (json!(["Reviewers"]), 403),
            (json!("reviewers"), 403),
            (json!(["reviewers", 1]), 403),
            (Value::Null, 403),
        ] {
            let before = calls.load(Ordering::SeqCst);
            assert_eq!(send(make_proxy(field, items, "member-token")).await, status);
            assert_eq!(calls.load(Ordering::SeqCst) - before, baseline);
        }
        assert_eq!(
            send(make_proxy(field, json!(["reviewers"]), "viewer-token")).await,
            403
        );
        assert_eq!(send(forwarded("alice", "member-token")).await, 403);
        // Independent subjects share the same membership role. Their signed attributes decide the result.
        assert_eq!(
            send(make_proxy(field, json!(["guests"]), "bob-member")).await,
            403
        );
        assert_eq!(
            send(make_proxy(field, json!(["reviewers"]), "bob-member")).await,
            201
        );
        // The issuer does not transmit a Key ID. Fresh assertions with identical evidence agree.
        assert_eq!(
            send(make_proxy(field, json!(["reviewers"]), "member-token")).await,
            201
        );
        assert_eq!(send(administrator.clone()).await, 201);
    }
    let combined = json!({"groups":["reviewers","publishers"],"permissions":["draft:read"]});
    edit["proxyCondition"] = combined.clone();
    let updated = expect(&a, M::PUT, path, &administrator, edit.clone(), 200).await;
    // A stale editor cannot remove the new condition by restoring the previous revision.
    let mut stale = edit.clone();
    stale["proxyCondition"] = Value::Null;
    expect(&a, M::PUT, path, &administrator, stale, 409).await;
    edit["revision"] = updated["revision"].clone();
    let reopened = expect(&a, M::GET, path, &administrator, Value::Null, 200).await;
    assert_eq!(reopened["actions"][1]["proxyCondition"], combined);
    let threads = a.store.threads().await.unwrap();
    let count_posts = || threads.count_documents(doc! {"title":"Claim-gated post"});
    let initial = count_posts().await.unwrap();
    for (fields, status) in [
        (
            json!({"groups":["reviewers"],"permissions":["draft:read"]}),
            201,
        ),
        (
            json!({"groups":["publishers"],"permissions":["draft:read"]}),
            201,
        ),
        (
            json!({"groups":["guests"],"permissions":["draft:read"]}),
            403,
        ),
        (
            json!({"groups":["reviewers"],"permissions":["draft:edit"]}),
            403,
        ),
        (json!({"groups":["reviewers"]}), 403),
        (
            json!({"groups":["reviewers"],"permissions":["draft:read",0]}),
            403,
        ),
    ] {
        let before = calls.load(Ordering::SeqCst);
        assert_eq!(send(signed_fields(fields, "member-token")).await, status);
        assert_eq!(calls.load(Ordering::SeqCst) - before, baseline);
    }
    let sufficient_claims = json!({"groups":["publishers"],"permissions":["draft:read"]});
    assert_eq!(
        send(signed_fields(sufficient_claims, "viewer-token")).await,
        403
    );
    assert_eq!(count_posts().await.unwrap(), initial + 2);
    assert_eq!(identity_calls.load(Ordering::SeqCst), option_requests);
    assert_eq!(send(administrator.clone()).await, 201);

    let paths = json!({"anyOf":[
        {"groups":["editors"],"permissions":["draft.write"]},
        {"groups":["on-call"],"permissions":["release.approve"]}
    ]});
    edit["proxyCondition"] = paths.clone();
    let updated = expect(&a, M::PUT, path, &administrator, edit.clone(), 200).await;
    edit["revision"] = updated["revision"].clone();
    let reopened = expect(&a, M::GET, path, &administrator, Value::Null, 200).await;
    assert_eq!(reopened["actions"][1]["proxyCondition"], paths);
    let initial = count_posts().await.unwrap();
    for (group, permission, token, status) in [
        ("editors", "draft.write", "member-token", 201),
        ("on-call", "release.approve", "bob-member", 201),
        ("editors", "release.approve", "member-token", 403),
        ("on-call", "draft.write", "bob-member", 403),
        ("editors", "draft.write", "viewer-token", 403),
    ] {
        let before = calls.load(Ordering::SeqCst);
        let fields = json!({"groups":[group],"permissions":[permission]});
        assert_eq!(send(signed_fields(fields, token)).await, status);
        assert_eq!(calls.load(Ordering::SeqCst) - before, baseline);
    }
    assert_eq!(count_posts().await.unwrap(), initial + 2);
    assert_eq!(identity_calls.load(Ordering::SeqCst), option_requests);
    assert_eq!(send(administrator.clone()).await, 201);

    let mut role_only = edit.clone();
    role_only.as_object_mut().unwrap().remove("proxyCondition");
    let kept = expect(&a, M::PUT, path, &administrator, role_only, 200).await;
    assert_eq!(kept["actions"][1]["proxyCondition"], edit["proxyCondition"]);
    edit["revision"] = kept["revision"].clone();
    for (claim, value, status) in [
        ("groups", "", 400),
        ("permissions", " reviewers", 400),
        ("sub", "alice", 422),
    ] {
        let mut bad = edit.clone();
        bad["proxyCondition"] = json!({"claim":claim,"value":value});
        expect(&a, M::PUT, path, &administrator, bad, status).await;
    }
    for (condition, status) in [
        (json!({}), 400),
        (json!({"anyOf":[]}), 400),
        (json!({"anyOf":[{"groups":["editors"]},{}]}), 400),
        (
            json!({"anyOf":[{"groups":["editors"]},{"permissions":[" "]}]}),
            400,
        ),
        (json!({"anyOf":[{"groups":[]}]}), 422),
        (json!({"anyOf":[{"anyOf":[{"groups":["editors"]}]}]}), 422),
        (
            json!({"anyOf":[{"groups":["editors"]}],"permissions":["draft.write"]}),
            422,
        ),
        (json!({"groups":[]}), 422),
        (json!({"groups":["reviewers"],"roles":null}), 422),
        (json!({"groups":["reviewers"],"permissions":[" "]}), 400),
        (json!({"groups":["reviewers"],"subjects":["alice"]}), 422),
        (
            json!({"claim":"groups","value":"reviewers","roles":["admin"]}),
            422,
        ),
    ] {
        let mut bad = edit.clone();
        bad["proxyCondition"] = condition;
        expect(&a, M::PUT, path, &administrator, bad, status).await;
    }
    edit["proxyCondition"] = Value::Null;
    expect(&a, M::PUT, path, &administrator, edit, 200).await;
    assert_eq!(send(forwarded("alice", "member-token")).await, 201);
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn oidc_login_pkce_org_roles_and_logout() {
    let mut a = mongo_app().await;
    let params = Arc::new(Mutex::new(HashMap::<String, String>::new()));
    let role = Arc::new(Mutex::new("admin".to_owned()));
    let routes=Router::new().route("/keys",get(jwks)).route("/token",post({
   let params=params.clone();move|Form(form):Form<HashMap<String,String>>|{let params=params.clone();async move{
       let p=params.lock().unwrap();assert_eq!(form["client_secret"],"test-client-secret");assert_eq!(form["code"],"fixture");
       assert_eq!(B64.encode(digest::digest(&digest::SHA256,form["code_verifier"].as_bytes())),p["code_challenge"]);
       let claims=json!({"iss":"https://identity.example","aud":"client","sub":"alice","exp":now()+600,"iat":now(),"nonce":p["nonce"]});
       Json(json!({"token_type":"Bearer","access_token":"test-access","id_token":signed(&claims),"expires_in":300}))
   }}})).route("/oauth/userinfo",get(|h:HeaderMap|async move{assert_eq!(h["authorization"],"Bearer test-access");Json(json!({"sub":"alice"}))}))
   .route("/api/v1/orgs",get(||async{Json(json!({"orgs":[{"id":"org","slug":"Team","your_role":"admin"}]}))}))
   .route("/api/v1/orgs/org/authorization",get({let role=role.clone();move||{let r=role.lock().unwrap().clone();async move{if r=="revoked"{return StatusCode::FORBIDDEN.into_response()}Json(json!({"id":"org","your_role":r})).into_response()}}}));
    let srv = MockServer::start(routes).await;
    Arc::get_mut(&mut a).unwrap().org_base = srv.url.clone();
    let b = a.browser.as_ref().unwrap();
    assert!(b
        .provider
        .set(Provider {
            issuer: "https://identity.example".into(),
            authorization_endpoint: Url::parse("https://identity.example/authorize").unwrap(),
            token_endpoint: srv.url.join("token").unwrap(),
            jwks_uri: srv.url.join("keys").unwrap(),
            introspection_endpoint: None
        })
        .is_ok());
    let mut login_headers = HeaderMap::new();
    login_headers.insert("host", "portal.example".parse().unwrap());
    let (_, reply, _) = call(
        &a,
        M::GET,
        "/api/auth/nyxid/login?lang=zh&returnTo=agent-activity",
        login_headers,
        Value::Null,
    )
    .await;
    let start = Url::parse(reply[LOCATION].to_str().unwrap()).unwrap();
    assert_eq!(start.origin().ascii_serialization(), ORIGIN);
    assert!(!reply.contains_key(SET_COOKIE));
    let (_, reply, _) = call(
        &a,
        M::GET,
        &start[url::Position::BeforePath..],
        HeaderMap::new(),
        Value::Null,
    )
    .await;
    let url = Url::parse(reply["location"].to_str().unwrap()).unwrap();
    let q: HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(q["code_challenge_method"], "S256");
    *params.lock().unwrap() = q.clone();
    let mut h = HeaderMap::new();
    let flow = reply["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    h.insert("cookie", flow.parse().unwrap());
    let path = format!("/api/auth/nyxid/callback?code=fixture&state={}", q["state"]);
    let (_, reply, _) = call(&a, M::GET, &path, h, Value::Null).await;
    assert_eq!(reply["location"], "/zh/account/agent-activity");
    let session = reply
        .get_all(SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|s| s.starts_with("__Host-chrono-session="))
        .unwrap();
    assert!(session.contains("HttpOnly") && session.contains("Secure"));
    let mut h = HeaderMap::new();
    h.insert(
        "cookie",
        session.split(';').next().unwrap().parse().unwrap(),
    );
    h.insert("origin", ORIGIN.parse().unwrap());
    assert_eq!(
        expect(&a, M::GET, "/api/auth/nyxid/session", &h, Value::Null, 200).await["user"],
        json!({"subject":"alice","name":null})
    );
    let (_, verified) = verified_browser_session(&a, &h).unwrap();
    assert_eq!(verified.issuer, "https://identity.example");
    assert_eq!(verified.subject, "alice");
    let db = a.store.grants().await.unwrap();
    let rec = db
        .find_one(doc! {"subject":"alice"})
        .await
        .unwrap()
        .unwrap();
    assert!(!rec.to_string().contains("test-access"));
    assert_eq!(
        expect(
            &a,
            M::GET,
            "/api/v1/discussions/context",
            &h,
            Value::Null,
            200
        )
        .await["organizations"][0]["role"],
        "admin"
    );
    let row = expect(
        &a,
        M::POST,
        "/api/v1/threads",
        &h,
        json!({"title":"org","body":"internal","ownerType":"organization","orgId":"org"}),
        201,
    )
    .await;
    let path = format!("/api/v1/threads/{}", row["thread"]["id"].as_str().unwrap());
    *role.lock().unwrap() = "viewer".into();
    let p = expect(&a, M::GET, &path, &h, Value::Null, 200).await;
    assert_eq!(p["thread"]["permissions"]["comment"], false);
    *role.lock().unwrap() = "revoked".into();
    expect(&a, M::GET, &path, &h, Value::Null, 404).await;
    let (status, reply, body) = call(&a, M::POST, "/api/auth/nyxid/logout", h, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"enabled":true,"user":null}));
    let removal: Vec<_> = reply[SET_COOKIE].to_str().unwrap().split("; ").collect();
    assert_eq!(removal[0], "__Host-chrono-session=");
    assert!(
        removal.contains(&"Path=/")
            && removal.contains(&"Max-Age=0")
            && removal.contains(&"Secure")
    );
    assert_eq!(
        expect(
            &a,
            M::GET,
            "/api/auth/nyxid/session",
            &HeaderMap::new(),
            Value::Null,
            200
        )
        .await,
        json!({"enabled":true,"hostedNyxID":true,"user":null})
    );
    assert!(db
        .find_one(doc! {"subject":"alice"})
        .await
        .unwrap()
        .is_none());
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn hosted_setup_uses_personal_connections_and_checks_the_provider_handoff() {
    let mut app = mongo_app().await;
    let keys = Arc::new(Mutex::new(json!([])));
    let connect_response = Arc::new(Mutex::new((
        StatusCode::OK,
        "https://nyxid.ai/connect/nyx_clk_fixture",
    )));
    let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let routes = Router::new()
        .route(
            "/oauth/userinfo",
            get(|h: HeaderMap| async move {
                assert_eq!(h["authorization"], "Bearer person-token");
                Json(json!({"sub":"alice"}))
            }),
        )
        .route(
            "/api/v1/keys",
            get({
                let keys = keys.clone();
                move |h: HeaderMap| {
                    let rows = keys.lock().unwrap().clone();
                    async move {
                        assert_eq!(h["authorization"], "Bearer person-token");
                        Json(json!({"keys":rows}))
                    }
                }
            }),
        )
        .route(
            "/api/v1/catalog/studio",
            get(|| async { Json(json!({"slug":"studio","base_url":ORIGIN})) }),
        )
        .route(
            "/api/v1/connect-links",
            post({
                let response = connect_response.clone();
                let posts = posts.clone();
                move |h: HeaderMap, Json(input): Json<Value>| {
                    posts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let (status, url) = *response.lock().unwrap();
                    async move {
                        assert_eq!(h["authorization"], "Bearer person-token");
                        assert_eq!(input, json!({"service_slug":"studio"}));
                        (status, Json(json!({"connect_url":url})))
                    }
                }
            }),
        );
    let upstream = MockServer::start(routes).await;
    let state = Arc::get_mut(&mut app).unwrap();
    state.org_base = upstream.url.clone();
    state.config.agent_service = Some(catalog::AgentService {
        id: "studio-id".into(),
        catalog_slug: Some("studio".into()),
    });
    let cipher =
        state
            .browser
            .as_ref()
            .unwrap()
            .seal("grant:alice:grant-id", "person-token", now() + 600);
    state.store.grants().await.unwrap().insert_one(doc!{"_id":"grant-id","subject":"alice","ciphertext":cipher,"expiresAt":DateTime::from_millis((now()+600) as i64*1000)}).await.unwrap();
    let setup = || async {
        let mut req = Request::post("/api/auth/nyxid/service")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("subject=alice&lang=zh"))
            .unwrap();
        req.headers_mut()
            .extend(browser(&app, "alice", Some("grant-id".into())));
        let response = router(app.clone())
            .await
            .unwrap()
            .oneshot(req)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        response.headers()["location"].to_str().unwrap().to_owned()
    };
    let mut connection = json!({"id":"mine","catalog_service_id":"studio-id","catalog_service_slug":"studio","is_active":true,"credential_source":{"type":"personal"}});
    *keys.lock().unwrap() = json!([connection]);
    assert_eq!(
        setup().await,
        "https://nyxid.ai/keys?tab=nyxid&action=setup-agent&service=mine"
    );
    connection["is_active"] = json!(false);
    *keys.lock().unwrap() = json!([connection]);
    assert_eq!(
        setup().await,
        "https://nyxid.ai/keys/services/catalog:studio-id"
    );
    connection["catalog_service_id"] = json!("different-id");
    *keys.lock().unwrap() = json!([connection]);
    assert_eq!(setup().await, "/zh/account?auth=serviceUnavailable");
    assert_eq!(posts.load(std::sync::atomic::Ordering::Relaxed), 0);
    connection["catalog_service_id"] = json!("studio-id");
    connection["is_active"] = json!(true);
    connection["credential_source"] = json!({"type":"org"});
    *keys.lock().unwrap() = json!([connection]);
    assert_eq!(setup().await, "https://nyxid.ai/connect/nyx_clk_fixture");
    *connect_response.lock().unwrap() = (StatusCode::FORBIDDEN, "");
    assert_eq!(setup().await, "/zh/account?auth=serviceUnavailable");
    *connect_response.lock().unwrap() = (
        StatusCode::OK,
        "https://other.example/connect/nyx_clk_wrong",
    );
    assert_eq!(setup().await, "/zh/account?auth=serviceUnavailable");
    assert_eq!(posts.load(std::sync::atomic::Ordering::Relaxed), 3);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn discussions_persist_and_guard_visibility_and_pagination() {
    use mongodb::bson::doc;
    let a = mongo_app().await;
    let alice = browser(&a, "alice", None);
    let bob = browser(&a, "bob", None);
    let guest = HeaderMap::new();
    let row = expect(
        &a,
        M::POST,
        "/api/v1/threads",
        &alice,
        json!({"title":"hello","body":"first","ownerType":"personal"}),
        201,
    )
    .await;
    let thread = &row["thread"];
    assert!(thread["createdAt"].as_str().is_some());
    let path = format!("/api/v1/threads/{}", thread["id"].as_str().unwrap());
    let replies = format!("{path}/comments");
    expect(&a, M::GET, &path, &bob, Value::Null, 404).await;
    let edit = json!({"visibility":"public","expectedVisibility":"private"});
    let reply = json!({"body":"private reply","expectedVisibility":"private"});
    let (publish, post) = tokio::join!(
        call(&a, M::PATCH, &path, alice.clone(), edit.clone()),
        call(&a, M::POST, &replies, alice.clone(), reply)
    );
    assert!(matches!(
        (publish.0.as_u16(), post.0.as_u16()),
        (200, 409) | (409, 201)
    ));
    if post.0 == StatusCode::CREATED {
        let id = post.2["comment"]["id"].as_str().unwrap();
        expect(
            &a,
            M::DELETE,
            &format!("{replies}/{id}"),
            &alice,
            Value::Null,
            204,
        )
        .await;
        expect(&a, M::PATCH, &path, &alice, edit, 200).await;
    }
    expect(
        &a,
        M::PATCH,
        &path,
        &alice,
        json!({"body":"private edit","expectedVisibility":"private"}),
        409,
    )
    .await;
    expect(
        &a,
        M::POST,
        &replies,
        &alice,
        json!({"body":"stale","expectedVisibility":"private"}),
        409,
    )
    .await;
    let legacy_body = "Retained paragraph.\n\n$x$";
    let thread_id = ObjectId::parse_str(thread["id"].as_str().unwrap()).unwrap();
    a.store
        .threads()
        .await
        .unwrap()
        .update_one(doc! {"_id":thread_id}, doc! {"$set":{"body":legacy_body}})
        .await
        .unwrap();
    assert_eq!(
        expect(&a, M::GET, &path, &guest, Value::Null, 200).await["thread"]["body"],
        "Retained paragraph."
    );
    assert_eq!(
        expect(&a, M::GET, &path, &alice, Value::Null, 200).await["thread"]["body"],
        legacy_body
    );
    let mut ids = std::collections::HashSet::new();
    for i in 0..22 {
        let response = expect(
            &a,
            M::POST,
            &replies,
            &bob,
            json!({"body":i.to_string(),"expectedVisibility":"public"}),
            201,
        )
        .await;
        ids.insert(response["comment"]["id"].as_str().unwrap().to_owned());
    }
    let items = expect(&a, M::GET, &replies, &guest, Value::Null, 200).await;
    let first = items["comments"].as_array().unwrap();
    assert_eq!(first.len(), 20);
    let next = expect(
        &a,
        M::GET,
        &format!("{replies}?before={}", items["nextCursor"].as_str().unwrap()),
        &guest,
        Value::Null,
        200,
    )
    .await;
    for r in first.iter().chain(next["comments"].as_array().unwrap()) {
        assert!(ids.remove(r["id"].as_str().unwrap()));
    }
    assert!(ids.is_empty());
    assert!(next["nextCursor"].is_null());
    let comment = format!("{replies}/{}", first[0]["id"].as_str().unwrap());
    expect(
        &a,
        M::PATCH,
        &comment,
        &alice,
        json!({"body":"other","expectedVisibility":"public"}),
        403,
    )
    .await;
    expect(
        &a,
        M::PATCH,
        &comment,
        &bob,
        json!({"body":"updated","expectedVisibility":"public"}),
        200,
    )
    .await;
    expect(&a, M::DELETE, &comment, &alice, Value::Null, 204).await;
    let mut e = settings();
    e.insert("MONGODB_DATABASE".into(), a.store.db.name().into());
    e.insert(
        "MONGODB_URI".into(),
        std::env::var("TEST_MONGODB_URI").unwrap(),
    );
    let restarted = Application::new(defaults(), &e).await.unwrap();
    assert_eq!(
        expect(&restarted, M::GET, &path, &guest, Value::Null, 200).await["thread"]["commentCount"],
        21
    );
    let feed = expect(
        &restarted,
        M::GET,
        "/api/v1/threads?space=public",
        &guest,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(feed["threads"][0]["id"], thread["id"]);
    assert!(feed["threads"][0].get("body").is_none());
    expect(&a, M::DELETE, &path, &alice, Value::Null, 204).await;
    expect(&a, M::GET, &path, &guest, Value::Null, 404).await;
    a.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn ledger_replicas_read_one_publication_and_do_not_aggregate_on_get() {
    use mongodb::bson::{doc, DateTime, Document};

    let (env, db) = mongo_fixture().await;
    let catalog = db.collection::<Document>("proofProblems");
    catalog
        .insert_one(doc! {
            "problemId": "L4H-20261207-120000-ABCD-Arithmetic", "stage": "ready",
        })
        .await
        .unwrap();
    let a = Application::new(defaults(), &env).await.unwrap();
    let b = Application::new(defaults(), &env).await.unwrap();
    let c = Application::new(defaults(), &env).await.unwrap();
    let path = "/api/v1/problems/overview";
    let guest = HeaderMap::new();
    let first = expect(&a, M::GET, path, &guest, Value::Null, 503).await;
    assert_eq!(first["error"], "catalog_data_unavailable");

    db.run_command(doc! {"profile": 2, "filter": {"$or": [
        {"command.find": "proofProblems"}, {"command.aggregate": "proofProblems"},
        {"command.find": "catalogSnapshots"}
    ]}})
    .await
    .unwrap();
    let at = DateTime::now();
    let (ra, rb, rc) = tokio::join!(
        a.catalog_overview.refresh(at),
        b.catalog_overview.refresh(at),
        c.catalog_overview.refresh(at)
    );
    ra.unwrap();
    rb.unwrap();
    rc.unwrap();
    let saved = expect(&a, M::GET, path, &guest, Value::Null, 200).await;
    assert_eq!(saved["totalProblems"], 1);
    for replica in [&b, &c] {
        assert_eq!(
            expect(replica, M::GET, path, &guest, Value::Null, 200).await,
            saved
        );
    }
    let profile = db.collection::<Document>("system.profile");
    let ledger_computations = profile
        .count_documents(doc! {"command.find": "proofProblems",
        "command.projection.proofDecision": 1, "command.filter": problems::ready()})
        .await
        .unwrap();
    assert_eq!(ledger_computations, 1);
    assert!(
        profile
            .count_documents(doc! {"command.find": "catalogSnapshots",
            "command.filter._id": "overview"})
            .await
            .unwrap()
            >= 3
    );

    // Let existing actors finish initializing their catalog indexes before inducing a conflict.
    for replica in [&a, &b, &c] {
        replica.catalog_taxonomy.wait_for_startup().await;
        replica.hot_problems.wait_for_startup().await;
    }
    // A new replica must serve the published result even if it cannot initialize the source.
    catalog
        .drop_index("public_ready_problem_id_order")
        .await
        .unwrap();
    db.run_command(doc! {"createIndexes": "proofProblems", "indexes": [{
        "key": {"other": 1}, "name": "public_ready_problem_id_order"
    }]})
    .await
    .unwrap();
    let cold = Application::new(defaults(), &env).await.unwrap();
    let ((status, headers, body), events) = crate::logging::tests::capture(call(
        &cold,
        M::GET,
        "/api/v1/problems?tag.status=all&limit=15",
        guest.clone(),
        Value::Null,
    ))
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body, json!({"error": "database_unavailable"}));
    let id = headers["x-request-id"].to_str().unwrap();
    let failures: Vec<_> = events
        .iter()
        .map(|event| &event["fields"])
        .filter(|fields| fields["request_id"] == id)
        .collect();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0]["event"], "http_request");
    assert_eq!(failures[0]["catalog_stage"], "catalog_index");
    assert_eq!(failures[0]["error_kind"], "command");
    assert_eq!(failures[0]["mongodb_code"], 86);
    cold.catalog_overview
        .refresh(next_snapshot_window(at))
        .await
        .unwrap();
    let next = expect(&cold, M::GET, path, &guest, Value::Null, 200).await;
    assert_eq!(next["totalProblems"], saved["totalProblems"]);
    assert_ne!(next["updatedAt"], saved["updatedAt"]);
    db.run_command(doc! {"profile": 0}).await.unwrap();
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_catalog_snapshots_refresh_by_window_and_apply_durable_votes_locally() {
    use mongodb::bson::{doc, DateTime, Document};

    let (env, db) = mongo_fixture().await;
    let problems = db.collection::<Document>("proofProblems");
    let id = "L4H-20261207-120000-ABCD-Arithmetic";
    let late = "L4H-20261207-120001-ABCD-Geometry";
    let fixture = |problem_id, subject, key, published_at| {
        doc! {
            "problemId": problem_id, "stage": "ready", "title": subject,
            "publicEvidence": {"version": 1_i64, "status": "unproved"},
            "publishedAt": DateTime::from_millis(published_at),
            "subjects": [subject],
            "tags": [{"category":"subject", "key":key, "en":subject, "zh":subject}],
        }
    };
    problems
        .insert_one(fixture(id, "Arithmetic", "arithmetic", 1))
        .await
        .unwrap();

    let app = Application::new(defaults(), &env).await.unwrap();
    let writer = Application::new(defaults(), &env).await.unwrap();
    // Drive both replicas through the same fixture windows. A wall-clock timer
    // at a ten-minute boundary must not publish the next fixture generation.
    let startup = next_snapshot_window(DateTime::now());
    let next = next_snapshot_window(startup);
    writer.catalog_overview.refresh(startup).await.unwrap();
    for replica in [&app, &writer] {
        replica
            .leaderboard
            .ask(snapshots::RefreshAt(startup))
            .await
            .unwrap();
        replica
            .catalog_taxonomy
            .ask(snapshots::RefreshAt(startup))
            .await
            .unwrap();
        replica
            .hot_problems
            .ask(snapshots::RefreshAt(startup))
            .await
            .unwrap();
    }
    let guest = HeaderMap::new();
    let alice = browser(&app, "alice", None);
    let bob = browser(&app, "bob", None);
    let overview = "/api/v1/problems/overview";
    let tags = "/api/v1/problems/tags";
    let subjects = "/api/v1/problems/subjects";
    let hot = "/api/v1/problems/hot";
    let paths = [overview, tags, subjects, hot];
    let mut before = Vec::new();
    for path in paths {
        before.push(expect(&app, M::GET, path, &guest, Value::Null, 200).await);
    }
    assert_eq!(before[0]["totalProblems"], 1);
    assert_eq!(before[2]["subjectKeys"], json!(["Arithmetic"]));
    assert_eq!(before[3]["problems"][0]["voteCount"], 0);
    let updated_at = time::OffsetDateTime::parse(
        before[0]["updatedAt"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    assert_eq!(updated_at.offset(), time::UtcOffset::UTC);
    assert_eq!(
        updated_at.unix_timestamp_nanos() / 1_000_000,
        i128::from(startup.timestamp_millis())
    );

    for replica in [&app, &writer] {
        replica
            .public_problems
            .evidence_collection(&replica.store)
            .await
            .unwrap();
    }
    // The profiler is scoped to this fixture database and the three catalog collections.
    let namespaces = ["proofProblems", "proofRecords", "proofProblemVotes"]
        .map(|name| format!("{}.{name}", db.name()));
    db.run_command(doc! {"profile": 2, "filter": {"ns": {"$in": &namespaces}}})
        .await
        .unwrap();
    let profile = db.collection::<Document>("system.profile");
    let catalog_commands = doc! {"ns": {"$in": namespaces}};

    problems
        .insert_one(fixture(late, "Geometry", "geometry", 2))
        .await
        .unwrap();
    let vote = format!("/api/v1/problems/{id}/vote");
    expect(&writer, M::PUT, &vote, &bob, Value::Null, 204).await;
    expect(&writer, M::PUT, &vote, &alice, Value::Null, 204).await;
    let commands = profile
        .count_documents(catalog_commands.clone())
        .await
        .unwrap();
    // The other replica already holds the committed window. This connection
    // receives it when our existing claim observes the shared row.
    let server = MockServer::start(router(app.clone()).await.unwrap()).await;
    let mut ledger_live = server.live("/api/v1/problems/overview/live").await;
    let mut hot_live = server.live("/api/v1/problems/hot/live").await;
    let mut board_live = server.live("/api/v1/leaderboard/live").await;
    use crate::live::tests::frame;
    assert_eq!(frame(&mut ledger_live).await, json!({"type":"unavailable"}));
    assert_eq!(frame(&mut hot_live).await, before[3]);
    assert_eq!(
        frame(&mut board_live).await,
        expect(
            &app,
            M::GET,
            "/api/v1/leaderboard",
            &guest,
            Value::Null,
            200
        )
        .await
    );
    let (a, b, c) = tokio::join!(
        app.catalog_overview.refresh(startup),
        app.catalog_taxonomy.ask(snapshots::RefreshAt(startup)),
        app.hot_problems.ask(snapshots::RefreshAt(startup)),
    );
    a.unwrap();
    b.unwrap();
    c.unwrap();
    assert_eq!(frame(&mut ledger_live).await, before[0]);
    for (path, expected) in paths.into_iter().zip(&before) {
        assert_eq!(
            expect(&app, M::GET, path, &guest, Value::Null, 200).await,
            *expected
        );
    }
    assert_eq!(
        profile
            .count_documents(catalog_commands.clone())
            .await
            .unwrap(),
        commands
    );

    let personal = expect(&app, M::GET, hot, &bob, Value::Null, 200).await;
    assert_eq!(personal["problems"][0]["voted"], true);
    assert_eq!(personal["problems"][0]["voteCount"], 2);
    assert_eq!(
        profile.count_documents(catalog_commands).await.unwrap(),
        commands + 1
    );
    let carol = browser(&app, "carol", None);
    expect(&app, M::PUT, &vote, &carol, Value::Null, 204).await;
    let voted = expect(&app, M::GET, hot, &guest, Value::Null, 200).await;
    assert_eq!(frame(&mut hot_live).await, voted);
    assert_eq!(voted["problems"].as_array().unwrap().len(), 1);
    assert_eq!(voted["problems"][0]["voteCount"], 3);
    assert_eq!(voted["problems"][0]["voted"], false);
    assert_eq!(
        profile
            .count_documents(doc! {"command.aggregate":"proofProblems"})
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        profile
            .count_documents(doc! {"command.find":"proofProblems",
            "command.projection.resolved":{"$exists":true}})
            .await
            .unwrap(),
        3
    );

    let (a, b, c) = tokio::join!(
        app.catalog_overview.refresh(next),
        app.catalog_taxonomy.ask(snapshots::RefreshAt(next)),
        app.hot_problems.ask(snapshots::RefreshAt(next)),
    );
    a.unwrap();
    b.unwrap();
    c.unwrap();
    let fresh = expect(&app, M::GET, overview, &guest, Value::Null, 200).await;
    assert_eq!(frame(&mut ledger_live).await, fresh);
    assert_eq!(
        frame(&mut hot_live).await,
        expect(&app, M::GET, hot, &guest, Value::Null, 200).await
    );
    app.leaderboard
        .ask(snapshots::RefreshAt(next))
        .await
        .unwrap();
    assert_eq!(
        frame(&mut board_live).await,
        expect(
            &app,
            M::GET,
            "/api/v1/leaderboard",
            &guest,
            Value::Null,
            200
        )
        .await
    );
    ledger_live.close(None).await.unwrap();
    hot_live.close(None).await.unwrap();
    board_live.close(None).await.unwrap();
    assert_eq!(fresh["totalProblems"], 2);
    assert_eq!(fresh["unprovedProblems"], 2);
    assert_eq!(fresh["updatedAt"], next.try_to_rfc3339_string().unwrap());
    let options = expect(&app, M::GET, tags, &guest, Value::Null, 200).await;
    assert!(options["tags"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tag| tag["key"] == "geometry"));
    let options = expect(&app, M::GET, subjects, &guest, Value::Null, 200).await;
    assert_eq!(options["subjectKeys"], json!(["Arithmetic", "Geometry"]));
    let ranking = expect(&app, M::GET, hot, &guest, Value::Null, 200).await;
    assert_eq!(ranking["problems"].as_array().unwrap().len(), 2);
    assert_eq!(ranking["problems"][0]["voteCount"], 3);
    assert_eq!(ranking["problems"][1]["problemId"], late);
    db.run_command(doc! {"profile": 0}).await.unwrap();
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn hot_problems_rank_durable_votes_from_verified_accounts() {
    use mongodb::bson::{doc, DateTime};

    let (env, db) = mongo_fixture().await;
    let guest = HeaderMap::new();
    let feed = "/api/v1/problems/hot";
    let newer = "L4H-20261202-120101-ABCD-NewerPublication";
    let older = "L4H-20261202-120102-ABCD-EarlierPublication";
    let draft = "L4H-20261202-120103-ABCD-PrivateDraft";
    let resolved = "L4H-20261202-120104-ABCD-SettledProblem";
    let selected = "L4H-20261202-120106-ABCD-SelectedReceipt";
    let ballot = |id| format!("/api/v1/problems/{id}/vote");
    let baseline = "a".repeat(40);
    let problems = db.collection("proofProblems");
    for (id, stage, published, repository) in [
        (newer, "ready", 200, "61"),
        (older, "ready", 100, "62"),
        (draft, "draft", 400, "63"),
        (resolved, "ready", 300, "64"),
        (selected, "ready", 500, "66"),
    ] {
        problems
            .insert_one(doc! {
                "problemId": id, "stage": stage, "title": id,
                "publishedAt": DateTime::from_millis(published),
                "repository": {"id": repository, "installationId": "71"},
                "target": {"id": "target", "digest": VERIFIED_DIGEST, "baselineSha": &baseline},
            })
            .await
            .unwrap();
    }
    let records = db.collection("proofRecords");
    let record = |repository, verdict, sha: String| {
        doc! {
            "repositoryId": repository, "installationId": "71", "targetId": "target",
            "targetDigest": VERIFIED_DIGEST, "baselineSha": &baseline,
            "verdict": verdict, "proofSha": sha, "runId": "81",
            "runAttempt": 1_i64, "pullRequestNumber": "1",
            "author": {"githubId": "123", "login": "contributor"},
            "runUrl": "https://github.com/example/problem/actions/runs/81",
            "receiptEvidence": verified_receipt_fixture(),
        }
    };
    records
        .insert_one(record("64", "disproved", "b".repeat(40)))
        .await
        .unwrap();
    // A modern receipt settles only the selected problem and target. A legacy
    // receipt without an explicit problem ID still settles its matching target.
    let mut modern = record("66", "proved", "d".repeat(40));
    modern.insert("problemId", selected);
    let decision = records.insert_one(modern).await.unwrap().inserted_id;
    problems
        .update_one(
            doc! {"problemId": selected},
            doc! {"$set": {"proofDecision": decision}},
        )
        .await
        .unwrap();
    let mut unselected = record("61", "proved", "e".repeat(40));
    unselected.insert("problemId", newer);
    let mut other_target = record("62", "disproved", "f".repeat(40));
    other_target.insert("targetDigest", "0".repeat(64));
    records
        .insert_many([unselected, other_target])
        .await
        .unwrap();
    problems
        .update_one(
            doc! {"problemId": newer},
            doc! {"$set": {
                "subjects": ["运动学"],
                "references": [{"citation":"Survey","locator":"Section 3","role":"open-as-of","asOf":"2010-05-01"}],
                "translations": {"en": {"title": "New release", "subjects": [{"key": "运动学", "label": "Kinematics"}]},
                                 "zh": {"title": "新题", "subjects": [{"key": "运动学", "label": "运动学"}]}}
            }},
        )
        .await
        .unwrap();
    problems
        .update_one(
            doc! {"problemId": older},
            doc! {"$set": {
                "translations": {"en": {"title": "Earlier release"}}
            }},
        )
        .await
        .unwrap();
    let app = Application::new(defaults(), &env).await.unwrap();
    let reader = Application::new(defaults(), &env).await.unwrap();
    reader.hot_problems.wait_for_startup().await;
    let alice = browser(&app, "alice", None);
    let bob = browser(&app, "bob", None);
    let initial = expect(&app, M::GET, feed, &guest, Value::Null, 200).await;
    assert_eq!(
        initial["problems"],
        json!([
            {"problemId":newer,"title":"New release","subjects":["Kinematics"],"subjectKeys":["运动学"],"tags":[{"category":"subject","key":"kinematics","en":"Kinematics","zh":"运动学"},{"category":"status","key":"unproved","en":"Awaiting Lean verification","zh":"待 Lean 验证"},{"category":"background","key":"open-as-of","en":"Listed as open","zh":"文献列为开放问题"}],"literature":{"roles":["open-as-of"],"openAsOf":"2010-05-01"},"voted":false,"voteCount":0},
            {"problemId":older,"title":"Earlier release","subjects":[],"subjectKeys":[],"tags":[{"category":"status","key":"unproved","en":"Awaiting Lean verification","zh":"待 Lean 验证"},{"category":"background","key":"unknown","en":"Literature context unknown","zh":"文献背景待考"}],"literature":{"roles":[]},"voted":false,"voteCount":0}
        ])
    );
    let next_window = next_snapshot_window(DateTime::now());
    let chinese_feed = format!("{feed}?locale=zh");
    let chinese = expect(&app, M::GET, &chinese_feed, &guest, Value::Null, 200).await;
    assert_eq!(chinese["problems"][0]["title"], "新题");
    assert_eq!(chinese["problems"][0]["subjects"], json!(["运动学"]));
    assert_eq!(
        chinese["problems"][0]["subjectKeys"],
        initial["problems"][0]["subjectKeys"]
    );
    assert_eq!(chinese["problems"][1]["title"], "Earlier release");
    expect(
        &app,
        M::GET,
        &format!("{feed}?locale=unknown"),
        &guest,
        Value::Null,
        400,
    )
    .await;
    let path = ballot(older);
    assert_eq!(
        expect(&app, M::GET, &path, &guest, Value::Null, 200).await,
        json!({"voteCount": 0, "voted": false})
    );
    expect(&app, M::PUT, &path, &guest, Value::Null, 401).await;
    let mut cross_origin = alice.clone();
    cross_origin.insert("origin", "https://other.example".parse().unwrap());
    expect(&app, M::PUT, &path, &cross_origin, Value::Null, 403).await;
    let mut switched = bob.clone();
    switched.insert("x-chrono-expected-subject", "alice".parse().unwrap());
    expect(&app, M::PUT, &path, &switched, Value::Null, 409).await;
    expect(&app, M::GET, feed, &switched, Value::Null, 409).await;
    expect(&app, M::GET, &path, &switched, Value::Null, 409).await;
    let mut expired = HeaderMap::new();
    expired.insert("x-chrono-expected-subject", "alice".parse().unwrap());
    expect(&app, M::GET, &path, &expired, Value::Null, 401).await;
    expect(&app, M::GET, &ballot(draft), &guest, Value::Null, 404).await;
    expect(&app, M::PUT, &ballot(draft), &alice, Value::Null, 404).await;
    expect(&app, M::PUT, &ballot(resolved), &alice, Value::Null, 409).await;

    let responses = futures_util::future::join_all(
        (0..12).map(|_| call(&app, M::PUT, &path, alice.clone(), Value::Null)),
    )
    .await;
    for (status, _, body) in responses {
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }
    let personal = expect(&app, M::GET, &chinese_feed, &alice, Value::Null, 200).await;
    assert_eq!(personal["problems"][0]["title"], "Earlier release");
    assert_eq!(personal["problems"][0]["problemId"], older);
    assert_eq!(personal["problems"][0]["voteCount"], 1);
    assert_eq!(personal["problems"][0]["voted"], true);
    let other = expect(&app, M::GET, feed, &bob, Value::Null, 200).await;
    assert_eq!(other["problems"][0]["voted"], false);
    for (headers, voted) in [(&alice, true), (&bob, false), (&guest, false)] {
        assert_eq!(
            expect(&app, M::GET, &path, headers, Value::Null, 200).await,
            json!({"voteCount": 1, "voted": voted})
        );
    }
    expect(&app, M::PUT, &path, &bob, Value::Null, 204).await;
    expect(&app, M::PUT, &ballot(newer), &alice, Value::Null, 204).await;
    let across = expect(&reader, M::GET, feed, &bob, Value::Null, 200).await;
    let rows = across["problems"].as_array().unwrap();
    assert_eq!(rows[0]["problemId"], older);
    assert_eq!(rows[0]["voteCount"], 2);
    assert_eq!(rows[0]["voted"], true);
    assert_eq!(rows[1]["problemId"], newer);
    assert_eq!(rows[1]["voteCount"], 1);
    assert_eq!(rows[1]["voted"], false);
    let public = expect(&app, M::GET, feed, &guest, Value::Null, 200).await;
    assert_eq!(public["problems"][0]["voteCount"], 2);
    assert_eq!(public["problems"][0]["voted"], false);
    assert_eq!(public["problems"][1]["voteCount"], 1);

    // The writer's local order still puts the older problem first. A vote on
    // the other replica ties the totals, so publication time decides the order.
    expect(&reader, M::PUT, &ballot(newer), &bob, Value::Null, 204).await;
    let tied = expect(&app, M::GET, feed, &bob, Value::Null, 200).await;
    assert_eq!(tied["problems"][0]["problemId"], newer);
    assert_eq!(tied["problems"][0]["voteCount"], 2);
    assert_eq!(tied["problems"][1]["problemId"], older);
    assert_eq!(tied["problems"][1]["voteCount"], 2);

    records
        .insert_one(record("62", "proved", "c".repeat(40)))
        .await
        .unwrap();
    problems::public_evidence::refresh_one(&app.store, older)
        .await
        .unwrap();
    let server = MockServer::start(router(app.clone()).await.unwrap()).await;
    let mut hot_live = server.live("/api/v1/problems/hot/live").await;
    assert_eq!(
        crate::live::tests::frame(&mut hot_live).await,
        expect(&app, M::GET, feed, &guest, Value::Null, 200).await
    );
    // A resolved ballot evicts the cached entry without a catalog refresh.
    expect(&app, M::PUT, &path, &alice, Value::Null, 409).await;
    assert_eq!(
        crate::live::tests::frame(&mut hot_live).await["problems"][0]["problemId"],
        newer
    );
    hot_live.close(None).await.unwrap();
    let remaining = expect(&app, M::GET, feed, &alice, Value::Null, 200).await;
    assert_eq!(remaining["problems"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["problems"][0]["problemId"], newer);
    expect(&app, M::GET, &path, &alice, Value::Null, 409).await;
    let off_rank = "L4H-20261202-120105-ABCD-NotInRanking";
    let publications = (0..20).map(|n| {
        let id = if n == 0 {
            off_rank.to_owned()
        } else {
            format!("L4H-20261202-120105-ABCD-NewPublication{n}")
        };
        doc! {
            "problemId": id, "stage": "ready", "title": "Public proposition",
            "publishedAt": DateTime::from_millis(n),
            "repository": {"id": "65", "installationId": "71"},
            "target": {"id": "target", "digest": VERIFIED_DIGEST, "baselineSha": &baseline}
        }
    });
    problems.insert_many(publications).await.unwrap();
    problems::public_evidence::backfill(&app.store)
        .await
        .unwrap();
    app.hot_problems
        .ask(snapshots::RefreshAt(next_window))
        .await
        .unwrap();
    let ranking = expect(&app, M::GET, feed, &guest, Value::Null, 200).await;
    let ranked = ranking["problems"].as_array().unwrap();
    assert_eq!(ranked.len(), 20);
    assert!(ranked
        .iter()
        .all(|problem| problem["problemId"] != off_rank));
    let personal = expect(&app, M::GET, feed, &alice, Value::Null, 200).await;
    assert_eq!(personal["problems"].as_array().unwrap().len(), 20);
    assert!(personal["problems"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["problemId"] != off_rank));
    let baseline = votes::build_shared(&app, None).await.unwrap();
    let path = ballot(off_rank);
    expect(&app, M::PUT, &path, &alice, Value::Null, 204).await;
    assert_eq!(
        expect(&app, M::GET, &path, &alice, Value::Null, 200).await,
        json!({"voteCount": 1, "voted": true})
    );
    // A single confirmed ballot can promote a problem that was outside the cached
    // top 20. Both languages and the HTTP personal overlay use the same new rank.
    let changed = vec![off_rank.to_owned()];
    let update = votes::build_shared(&app, Some((&baseline, &changed)))
        .await
        .unwrap();
    let complete = votes::build_shared(&app, None).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&update).unwrap(),
        serde_json::from_slice::<Value>(&complete).unwrap()
    );
    votes::apply_shared(&reader, &update).await.unwrap();
    for language in ["en", "zh"] {
        let localized = format!("/api/v1/problems/hot?locale={language}");
        let anonymous = expect(&reader, M::GET, &localized, &guest, Value::Null, 200).await;
        let rows = anonymous["problems"].as_array().unwrap();
        assert_eq!(rows.len(), 20);
        let promoted = rows.iter().find(|r| r["problemId"] == off_rank).unwrap();
        assert_eq!(promoted["voteCount"], 1);
        assert_eq!(promoted["voted"], false);
        let personal = expect(&reader, M::GET, &localized, &alice, Value::Null, 200).await;
        assert!(personal["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["problemId"] == off_rank && r["voted"] == true));
    }

    // A removed finalist requires rediscovering the previously excluded runner-up.
    problems
        .update_one(
            doc! {"problemId": off_rank},
            doc! {"$set": {"stage": "deleted"}},
        )
        .await
        .unwrap();
    let recovered = votes::build_shared(&reader, Some((&update, &changed)))
        .await
        .unwrap();
    let complete = votes::build_shared(&reader, None).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&recovered).unwrap(),
        serde_json::from_slice::<Value>(&complete).unwrap()
    );
    let recovered: Vec<Value> = serde_json::from_slice(&recovered).unwrap();
    assert_eq!(recovered.len(), 20);
    assert!(recovered.iter().all(|p| p["problem_id"] != off_rank));
    app.store.db.drop().await.unwrap();
}

/// Verify the work of the actual HTTP query at two ballot cardinalities. Capture
/// its pipeline from this fixture's profiler and explain both of its indexed joins.
#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn ballot_reads_have_bounded_index_work_at_ten_thousand_votes() {
    use futures_util::TryStreamExt;
    use mongodb::bson::{doc, Bson, Document};
    use std::time::Instant;

    let (env, db) = mongo_fixture().await;
    let id = "L4H-20261207-120000-ABCD-Counting";
    let path = format!("/api/v1/problems/{id}/vote");
    let problems = db.collection::<Document>("proofProblems");
    problems
        .insert_one(doc! {"problemId": id,"stage": "ready","title": "Counting"})
        .await
        .unwrap();
    let ballots = db.collection::<Document>("proofProblemVotes");
    // An old replica can still insert a legacy ballot after the first migration.
    ballots
        .insert_one(doc! {"problemId": id, "voter": "legacy-first"})
        .await
        .unwrap();
    let app = Application::new(defaults(), &env).await.unwrap();
    app.hot_problems.wait_for_startup().await;
    let viewer = browser(&app, "viewer", None);
    let hot = "/api/v1/problems/hot";
    let detail = expect(&app, M::GET, &path, &viewer, Value::Null, 200).await;
    assert_eq!(detail, json!({"voteCount":1, "voted":false}));
    ballots
        .insert_one(doc! {"problemId": id, "voter": "legacy-late"})
        .await
        .unwrap();
    let writers = futures_util::future::join_all((0..12).map(|i| {
        call(
            &app,
            M::PUT,
            &path,
            browser(&app, &format!("writer-{i}"), None),
            Value::Null,
        )
    }))
    .await;
    assert!(writers
        .iter()
        .all(|(status, _, _)| *status == StatusCode::NO_CONTENT));
    expect(&app, M::PUT, &path, &viewer, Value::Null, 204).await;
    expect(&app, M::PUT, &path, &viewer, Value::Null, 204).await;

    let profile = db.collection::<Document>("system.profile");
    let captured = doc! {"command.aggregate":1, "command.pipeline.0.$documents":{"$exists":true}};
    db.run_command(doc! {"profile":2, "filter":{"command.aggregate":1}})
        .await
        .unwrap();
    let mut previous = 15;
    for total in [15_i64, 10_000] {
        if total > previous {
            ballots
                .insert_many((previous + 1..=total).map(|n| {
                    doc! {
                        "problemId": id, "voter": format!("fixture-{n}"), "voteCount": n
                    }
                }))
                .await
                .unwrap();
        }
        for endpoint in [path.as_str(), hot] {
            let before = profile.count_documents(captured.clone()).await.unwrap();
            let begun = Instant::now();
            let result = expect(&app, M::GET, endpoint, &viewer, Value::Null, 200).await;
            let elapsed = begun.elapsed();
            assert_eq!(
                profile.count_documents(captured.clone()).await.unwrap(),
                before + 1
            );
            let row = if endpoint == hot {
                &result["problems"][0]
            } else {
                &result
            };
            assert_eq!(row["voted"], true);
            assert_eq!(row["voteCount"], total);
            let recorded = profile
                .find_one(captured.clone())
                .sort(doc! {"$natural":-1})
                .await
                .unwrap()
                .unwrap();
            let cmd = recorded.get_document("command").unwrap();
            let plan = db
                .run_command(
                    doc! {"explain": {"aggregate":1, "pipeline": cmd.get_array("pipeline").unwrap(),
                    "collation":{"locale":"simple"}, "cursor":{}}, "verbosity":"executionStats"},
                )
                .await
                .unwrap();
            let stages: Vec<_> = plan
                .get_array("stages")
                .unwrap()
                .iter()
                .filter_map(Bson::as_document)
                .filter(|stage| stage.contains_key("$lookup"))
                .collect();
            assert_eq!(stages.len(), 2, "{plan}");
            for (stage, index) in stages
                .iter()
                .zip(["one_vote_per_problem_and_account", "one_count_per_problem"])
            {
                assert!(
                    stage
                        .get_array("indexesUsed")
                        .unwrap()
                        .contains(&Bson::String(index.into())),
                    "{stage}"
                );
                assert_eq!(stage.get_i64("collectionScans").unwrap(), 0, "{stage}");
                assert!(stage.get_i64("totalKeysExamined").unwrap() <= 2, "{stage}");
                assert!(stage.get_i64("totalDocsExamined").unwrap() <= 2, "{stage}");
            }
            eprintln!(
                "ballot read votes={total} endpoint={endpoint} elapsed_us={} plans={stages:?}",
                elapsed.as_micros()
            );
        }
        previous = total;
    }
    let mut numbers = ballots
        .find(doc! {"problemId": id})
        .sort(doc! {"voteCount":1})
        .projection(doc! {"_id":0, "voteCount":1})
        .await
        .unwrap();
    for expected in 1..=previous {
        assert_eq!(
            numbers
                .try_next()
                .await
                .unwrap()
                .unwrap()
                .get_i64("voteCount")
                .unwrap(),
            expected
        );
    }
    assert!(numbers.try_next().await.unwrap().is_none());
    db.run_command(doc! {"profile":0}).await.unwrap();
    db.drop().await.unwrap();
}

/// Compare point updates with the full Mongo ranking on the same committed ballots.
/// HOT_GROWTH_ROWS and HOT_GROWTH_SAMPLES enlarge the ordinary database regression for a load run.
#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn hot_snapshot_growth_matches_full_rebuild() {
    use mongodb::bson::{doc, DateTime, Document};
    use std::time::Instant;

    let rows: usize = std::env::var("HOT_GROWTH_ROWS").map_or(40, |v| v.parse().unwrap());
    let samples: usize = std::env::var("HOT_GROWTH_SAMPLES").map_or(3, |v| v.parse().unwrap());
    assert!(rows >= 40 && samples > 0);
    let (env, db) = mongo_fixture().await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.hot_problems.wait_for_startup().await;
    app.catalog_taxonomy.wait_for_startup().await;
    app.leaderboard.wait_for_startup().await;
    app.store.proof_records().await.unwrap();
    let catalog = db.collection::<Document>("proofProblems");
    let ballots = db.collection::<Document>("proofProblemVotes");
    let key = |i: usize| format!("L4H-20261202-120105-ABCD-Load{i:08}");
    for begin in (0..rows).step_by(1000) {
        let batch = (begin..rows.min(begin + 1000)).map(|i| {
            doc! {
                "problemId": key(i), "stage": "ready", "title": "A published test proposition",
                "publicEvidence": {"version": 1_i64, "status": "unproved"},
                "subjects": ["Geometry"], "tags": [], "references": [],
                "publishedAt": DateTime::from_millis(i as i64),
                "repository": {"id": i.to_string(), "installationId": "77"},
                "target": {"id":"target", "digest":VERIFIED_DIGEST, "baselineSha": "a".repeat(40)}
            }
        });
        catalog.insert_many(batch).await.unwrap();
    }
    // Retained ballots for a withdrawn topic cannot occupy a seat on the board.
    ballots
        .insert_one(doc! {"problemId": key(rows), "voter":"retained", "voteCount":99_i64})
        .await
        .unwrap();
    db.run_command(doc! {"profile":2, "filter":{"command.aggregate":"proofProblems"}})
        .await
        .unwrap();
    let mut previous = votes::build_shared(&app, None).await.unwrap();
    db.run_command(doc! {"profile":0}).await.unwrap();
    let initial: Vec<Value> = serde_json::from_slice(&previous).unwrap();
    assert_eq!(initial.len(), 20);
    assert_eq!(initial[0]["problem_id"], key(rows - 1));
    assert_eq!(initial[0]["vote_count"], 0);
    let recorded = db.collection::<Document>("system.profile")
        .find_one(doc! {"command.aggregate":"proofProblems", "command.pipeline.$unionWith":{"$exists":true}})
        .await.unwrap().unwrap();
    let command = recorded.get_document("command").unwrap();
    let plan = db
        .run_command(doc! {"explain":{
        "aggregate":"proofProblems", "pipeline":command.get_array("pipeline").unwrap(),
        "collation":{"locale":"simple"}, "cursor":{}}, "verbosity":"executionStats"})
        .await
        .unwrap();
    let stages = plan.get_array("stages").unwrap();
    let stats = stages[0]
        .as_document()
        .unwrap()
        .get_document("$cursor")
        .unwrap()
        .get_document("executionStats")
        .unwrap();
    let read = stats.get_i32("totalDocsExamined").unwrap();
    assert!(
        read <= 20,
        "full board read {read} catalog documents for 20 open slots"
    );
    for stage in stages.iter().filter_map(|s| s.as_document()) {
        if let Ok(join) = stage.get_document("$lookup") {
            // Full rebuilds may fetch display data for the winners, but no
            // per-topic subquery should run once for every open problem.
            assert!(
                stage.get_i64("nReturned").unwrap() <= 20,
                "{join:?} {stage:?}"
            );
        }
    }
    let initial_bytes = previous.len();
    let mut full_times = Vec::with_capacity(samples);
    let mut point_times = Vec::with_capacity(samples);
    for i in 0..samples {
        // Every new vote targets one of forty candidates, including leaders and outsiders.
        let id = key((i * 13) % 40);
        ballots
            .insert_one(doc! {"problemId": &id, "voter": format!("voter-{i}")})
            .await
            .unwrap();
        let ids = vec![id];
        let start = Instant::now();
        let point = votes::build_shared(&app, Some((&previous, &ids)))
            .await
            .unwrap();
        point_times.push(start.elapsed().as_micros());
        let start = Instant::now();
        let full = votes::build_shared(&app, None).await.unwrap();
        full_times.push(start.elapsed().as_micros());
        let decoded: Vec<Value> = serde_json::from_slice(&point).unwrap();
        assert_eq!(decoded.len(), 20);
        assert_eq!(
            decoded,
            serde_json::from_slice::<Vec<Value>>(&full).unwrap()
        );
        previous = point;
    }
    db.drop().await.unwrap();
    let quantiles = |times: &mut [u128]| {
        times.sort_unstable();
        [50, 95, 99].map(|percentile| times[(times.len() * percentile).div_ceil(100) - 1])
    };
    println!(
        "{}",
        json!({"rows":rows,"samples":samples,"concurrent":1,"unit":"microseconds",
        "quantiles":["p50","p95","p99"],"full":quantiles(&mut full_times),"sparse":quantiles(&mut point_times),
        "recentDocsExamined":read,"initialBytes":initial_bytes,"finalBytes":previous.len()})
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_catalog_only_shows_ready_problems_and_matching_proofs() {
    use mongodb::bson::doc;

    let (env, db) = mongo_fixture().await;
    let headers = HeaderMap::new();
    let list = "/api/v1/problems";
    let problems = db.collection("proofProblems");
    let proved = "L4H-20261202-120103-ABCD-Preservation";
    let deleted = "L4H-20261202-120109-ABCD-Withdrawn";
    let open_id = "L4H-20261202-120102-ABCD-UntypedSubject";
    let older_id = "L4H-20261202-120101-ABCD-EarlierResult";
    let draft = "L4H-20261202-120104-ABCD-Private";
    let failed = "L4H-20261202-120105-ABCD-Failed";
    let queued = "L4H-20261202-120106-ABCD-Queued";
    let provisioning = "L4H-20261202-120107-ABCD-Initializing";
    let baseline = "a".repeat(40);
    let proof_sha = "b".repeat(64);
    let make_problem = |id: &str, stage: &str, title: &str, digest: &str| {
        doc! {
            "problemId": id, "stage": stage, "title": title, "statement": "Let A be …",
            "source": "Research note", "assumptions": "A is finite",
            "leanStatement": "theorem problem : True := by sorry",
            "repository": {"id": "9007199254740997", "installationId": "9007199254740999", "url": "https://github.com/example/problem", "privateField": "internal"},
            "target": {"id": "target", "digest": digest, "baselineSha": &baseline,
                       "sourcePath": "Lean/Statement.lean", "proofPath": "Lean/My Proof.lean"},
            "internal": "never public"
        }
    };
    let broken_id = "L4H-20261202-120100-ABCD-LegacyTags";
    let mut broken = make_problem(broken_id, "ready", "Legacy tags", "legacy");
    broken.insert("subjects", false);
    broken.insert("tags", "unreadable");
    let mut first = make_problem(proved, "ready", "Preservation [v2]", VERIFIED_DIGEST);
    first.insert(
        "translations",
        doc! {
            "en": {"title": "Preservation theorem", "assumptions": "A is a finite set",
                   "subjects": [{"key": "Computing", "label": "Computer science"}, {"key": "$legacy.Math", "label": "Discrete mathematics"}]},
            "zh": {"title": "保持定理", "statement": "设 A 为集合。",
                   "subjects": [{"key": "$legacy.Math", "label": "离散数学"}, {"key": "Physics", "label": "物理学"}]},
        },
    );
    first.insert(
        "publishedAt",
        mongodb::bson::DateTime::from_millis(1_700_000_000_123),
    );
    first.insert("subjects", vec!["Computing", "Physics", "$legacy.Math"]);
    first.insert("references", vec![
        doc! {"citation": "arXiv:1234.56789v2", "locator": "Lemma 2", "url": "https://arxiv.org/abs/1234.56789v2",
              "translations": {"en": {"citation": "ArXiv preprint"}, "zh": {"locator": "引理 2"}}},
        doc! {"citation": "Research notes", "locator": "page 7", "role":"written-proof",
              "contribution":{"kind":"formalized-proof", "proofSha": &proof_sha,
              "explanation":{"en":"Follows the derivation on page 7.", "zh":"复现第七页的推导。"}}},
    ]);
    let unverified_digest = "d".repeat(64);
    let mut second = make_problem(open_id, "ready", "Untyped subject", &unverified_digest);
    second.insert("subjects", vec!["Physics"]);
    second.insert(
        "translations",
        doc! {"en": {"subjects": [{"key": "Physics", "label": "Physical science"}]}},
    );
    let mut older = make_problem(older_id, "ready", "Earlier result", "older");
    older
        .get_document_mut("repository")
        .unwrap()
        .insert("id", "9007199254741010");
    problems
        .insert_many([
            make_problem(deleted, "deleted", "Withdrawn problem", "withdrawn"),
            first,
            second,
            older,
            make_problem(draft, "draft", "Private", "never"),
            make_problem(failed, "failed", "Failed", "never"),
            make_problem(queued, "queued", "Queued", "never"),
            make_problem(provisioning, "provisioning", "Initializing", "never"),
        ])
        .await
        .unwrap();
    let verified = doc! {
        "repositoryId": "9007199254740997", "installationId": "9007199254740999",
        "targetDigest": VERIFIED_DIGEST, "targetId": "target", "baselineSha": &baseline,
        "verdict": "proved", "proofSha": &proof_sha, "runId": "9007199254741001",
        "runAttempt": 2_i64, "pullRequestNumber": "25",
        "author": {"githubId": "123", "login": "contributor"},
        "runUrl": "https://github.com/example/problem/actions/runs/123",
        "receiptEvidence": verified_receipt_fixture(),
    };
    let legacy_sha = "a".repeat(40);
    let mut legacy = verified.clone();
    legacy.insert("proofSha", &legacy_sha);
    for field in [
        "runId",
        "runAttempt",
        "pullRequestNumber",
        "author",
        "receiptEvidence",
    ] {
        legacy.remove(field);
    }
    let mut legacy_on_open = legacy.clone();
    legacy_on_open.insert("targetDigest", &unverified_digest);
    let mut records = vec![verified.clone(), legacy, legacy_on_open];
    for (field, value) in [
        ("repositoryId", "9007199254740998"),
        ("installationId", "9007199254741000"),
        ("targetId", "other"),
        ("baselineSha", &"c".repeat(40)),
        ("verdict", "refuted"),
        ("proofSha", "malformed"),
        ("runId", "0"),
    ] {
        let mut other = verified.clone();
        other.insert("targetDigest", &unverified_digest);
        other.insert(field, value);
        records.push(other);
    }
    for field in ["verdict", "installationId"] {
        let mut other = verified.clone();
        other.insert("targetDigest", &unverified_digest);
        other.remove(field);
        records.push(other);
    }
    // The deduplication key allows distinct commits for one target, not multiple receipts for one commit.
    for (index, row) in records.iter_mut().enumerate().filter(|(_, row)| {
        row.get_str("targetDigest").unwrap() == unverified_digest
            && row.get_str("proofSha").unwrap() != "malformed"
    }) {
        row.insert("proofSha", format!("{index:040x}"));
    }
    db.collection("proofRecords")
        .insert_many(records)
        .await
        .unwrap();

    let app = Application::new(defaults(), &env).await.unwrap();
    // A ready row with a malformed historical tag payload shares a page with valid problems.
    problems.insert_one(broken).await.unwrap();
    let replica = Application::new(defaults(), &env).await.unwrap();
    let page = expect(&replica, M::GET, list, &headers, Value::Null, 200).await;
    let rows = page["problems"].as_array().unwrap();
    assert!(rows.iter().any(|row| row["problemId"] == open_id));
    let broken_view = rows
        .iter()
        .find(|row| row["problemId"] == broken_id)
        .unwrap();
    assert_eq!(broken_view["subjects"], json!([]));
    assert_eq!(broken_view["status"], "unproved");
    for id in [open_id, broken_id] {
        let detail = expect(
            &replica,
            M::GET,
            &format!("{list}/{id}"),
            &headers,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(detail["problemId"], id);
    }
    problems
        .delete_one(doc! {"problemId":broken_id})
        .await
        .unwrap();
    let empty = expect(
        &app,
        M::GET,
        "/api/v1/problems?q=absent-title",
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(empty["problems"], json!([]));
    let open = expect(
        &app,
        M::GET,
        "/api/v1/problems?limit=1",
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(open["problems"][0]["problemId"], open_id);
    assert_eq!(open["nextBefore"], open_id);
    let older = expect(
        &app,
        M::GET,
        &format!("{list}?limit=1&before={open_id}"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(older["problems"][0]["problemId"], older_id);
    assert_eq!(older["previousAfter"], older_id);
    let back = expect(
        &app,
        M::GET,
        &format!("{list}?limit=1&after={older_id}"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(back["problems"][0]["problemId"], open_id);
    let filtered = expect(
        &app,
        M::GET,
        "/api/v1/problems?status=all&subject=Computing&subject=Physics",
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(filtered["problems"].as_array().unwrap().len(), 2);
    assert_eq!(filtered["problems"][0]["problemId"], proved);
    assert_eq!(
        filtered["problems"][0]["publishedAt"],
        "2023-11-14T22:13:20.123Z"
    );
    assert!(open["problems"][0].get("publishedAt").is_none());
    let subjects = expect(
        &app,
        M::GET,
        "/api/v1/problems/subjects",
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(
        subjects["subjects"],
        json!([
            "Physical science",
            "Discrete mathematics",
            "Computer science"
        ])
    );
    assert_eq!(
        subjects["subjectKeys"],
        json!(["Physics", "$legacy.Math", "Computing"])
    );
    assert_eq!(subjects["problemCounts"], json!([2, 1, 1]));
    let options = expect(
        &app,
        M::GET,
        "/api/v1/problems/subjects?locale=zh",
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(
        options["subjects"],
        json!(["物理学", "离散数学", "Computer science"])
    );
    assert_eq!(options["subjectKeys"], subjects["subjectKeys"]);
    let by_key = expect(
        &app,
        M::GET,
        "/api/v1/problems?status=all&locale=zh&subject=%24legacy.Math",
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(by_key["problems"].as_array().unwrap().len(), 1);
    assert_eq!(by_key["problems"][0]["problemId"], proved);
    assert_eq!(
        by_key["problems"][0]["subjects"],
        json!(["Computer science", "物理学", "离散数学"])
    );
    for q in ["%5Bv2%5D", proved] {
        let found = expect(
            &app,
            M::GET,
            &format!("/api/v1/problems?status=proved&q={q}"),
            &headers,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(found["problems"].as_array().unwrap().len(), 1);
        assert_eq!(found["problems"][0]["problemId"], proved);
    }
    let path = format!("{list}/{proved}");
    problems
        .update_one(
            doc! {"problemId": proved},
            doc! {"$set":{"title":"Revised title"}},
        )
        .await
        .unwrap();
    let detail = expect(&app, M::GET, &path, &headers, Value::Null, 200).await;
    assert_eq!(detail["title"], "Preservation theorem");
    assert_eq!(detail["statement"], "Let A be …");
    let chinese = expect(
        &app,
        M::GET,
        &format!("{path}?locale=zh"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(chinese["title"], "保持定理");
    assert_eq!(chinese["statement"], "设 A 为集合。");
    assert_eq!(chinese["assumptions"], "A is a finite set");
    assert_eq!(chinese["source"], "Research note");
    assert_eq!(
        chinese["subjectKeys"],
        json!(["Computing", "Physics", "$legacy.Math"])
    );
    assert_eq!(chinese["subjects"], by_key["problems"][0]["subjects"]);
    assert_eq!(detail["subjectKeys"], chinese["subjectKeys"]);
    assert_eq!(detail["tags"], chinese["tags"]);
    assert_eq!(detail["tags"], by_key["problems"][0]["tags"]);
    assert_eq!(
        detail["tags"][2],
        json!({
            "key": "legacy-math-abf053217a3837bb35ab5f3f9cca42fa7b8b2d8f31d2ba6623f2c660bb700c81", "category": "subject",
            "en": "Discrete mathematics", "zh": "离散数学"
        })
    );
    assert_eq!(
        detail["subjects"],
        json!(["Computer science", "Physics", "Discrete mathematics"])
    );
    assert_eq!(
        chinese["references"][0],
        json!({"citation": "ArXiv preprint", "locator": "引理 2", "url": "https://arxiv.org/abs/1234.56789v2"})
    );
    assert_eq!(detail["publishedAt"], "2023-11-14T22:13:20.123Z");
    assert_eq!(detail["references"][0]["citation"], "ArXiv preprint");
    let evidence = json!({"kind":"formalized-proof","proofSha":proof_sha,"referenceIndex":1,
                          "explanation":"复现第七页的推导。"});
    assert_eq!(
        chinese["literature"],
        json!({"roles":["written-proof"], "contribution":evidence})
    );
    assert_eq!(chinese["literature"], by_key["problems"][0]["literature"]);
    assert_eq!(chinese["references"][1]["role"], "written-proof");
    assert!(chinese["references"][1].get("contribution").is_none());
    assert_eq!(
        detail["literature"]["contribution"]["explanation"],
        "Follows the derivation on page 7."
    );
    for (query, expected) in [
        (
            "status=proved&background=written-proof&tag.subject=physics",
            vec![proved],
        ),
        ("tag.status=proved&limit=1", vec![proved]),
        ("tag.status=disproved&limit=1", vec![]),
        ("tag.status=proved&tag.status=unproved", vec![proved, open_id, older_id]),
        ("status=all&background=unknown", vec![open_id, older_id]),
        ("status=all&background=prior-solution", vec![]),
        ("status=unproved&background=written-proof", vec![]),
        ("tag.status=proved&tag.status=disproved&tag.background=written-proof&tag.background=unknown&tag.contribution=formalized-proof&tag.contribution=special-case&tag.subject=physics", vec![proved]),
        ("tag.status=unproved&tag.contribution=formalized-proof", vec![]),
        ("tag.background=unknown&tag.status=unproved&limit=1",vec![open_id]),
        ("tag.contribution=independent-proof", vec![]),
        ("tag.contribution=formalized-proof&limit=1", vec![proved]),
        ("tag.subject=Computing&tag.subject=two&tag.subject=three&tag.source=four&tag.source=five&tag.source=six&tag.source=seven&tag.source=eight&status=proved&background=written-proof",vec![]),
    ] {
        let page = expect(
            &app,
            M::GET,
            &format!("{list}?{query}"),
            &headers,
            Value::Null,
            200,
        )
        .await;
        let ids: Vec<_> = page["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["problemId"].as_str().unwrap())
            .collect();
        assert_eq!(ids, expected, "{query}");
    }
    for query in [
        "background=typo",
        "background=unknown&background=open-as-of",
    ] {
        expect(
            &app,
            M::GET,
            &format!("{list}?{query}"),
            &headers,
            Value::Null,
            400,
        )
        .await;
    }
    assert_eq!(detail["target"], chinese["target"]);
    assert_eq!(detail["proofs"], chinese["proofs"]);
    for query in [
        "locale=zh&locale=en",
        "locale=unregistered",
        "locale=zh.title",
    ] {
        for endpoint in [list, &path, "/api/v1/problems/subjects"] {
            expect(
                &app,
                M::GET,
                &format!("{endpoint}?{query}"),
                &headers,
                Value::Null,
                400,
            )
            .await;
        }
    }
    assert_eq!(detail["status"], "proved");
    assert_eq!(detail["proofs"].as_array().unwrap().len(), 1);
    assert_eq!(detail["proofs"][0]["proofSha"], proof_sha);
    assert_eq!(
        detail["proofs"][0]["runUrl"],
        "https://github.com/example/problem/actions/runs/9007199254741001/attempts/2"
    );
    let history = expect(
        &app,
        M::GET,
        &format!("{path}/proofs"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(history["status"], detail["status"]);
    assert_eq!(history["proofs"].as_array().unwrap().len(), 1);
    assert_eq!(
        history["proofs"][0]["proofSha"],
        detail["proofs"][0]["proofSha"]
    );
    assert_eq!(
        history["proofs"][0]["runUrl"],
        detail["proofs"][0]["runUrl"]
    );
    for path in [
        format!("{list}/{open_id}"),
        format!("{list}/{open_id}/proofs"),
    ] {
        let problem = expect(&app, M::GET, &path, &headers, Value::Null, 200).await;
        assert_eq!(problem["status"], "unproved");
        assert_eq!(problem["proofs"], json!([]));
    }
    assert_eq!(detail["target"]["baselineSha"], baseline);
    assert_eq!(
        detail["repository"]["proofUrl"],
        format!("https://github.com/example/problem/blob/{baseline}/Lean/My%20Proof.lean")
    );
    assert_eq!(detail["references"][0]["locator"], "Lemma 2");
    assert_eq!(detail["references"][1]["citation"], "Research notes");
    assert!(detail.get("internal").is_none());
    assert!(detail["repository"].get("privateField").is_none());
    assert!(detail["repository"].get("installationId").is_none());

    // Earlier submissions can contain formulas in localized bibliographic fields.
    // Read through the public detail path while retaining the source links and frozen bytes.
    let unedited = problems
        .find_one(doc! {"problemId":proved})
        .await
        .unwrap()
        .unwrap();
    let historical_references = vec![
        doc! {"citation":"Wang, Chen and Song (2026)","locator":"Section II, Definition 1",
        "translations":{"zh":{"citation":"Wang、Chen 与 Song（2026）","locator":"第 3 页。对所有酉共轭 $U\\rho U^\\dagger$。"}},
        "url":"https://arxiv.org/pdf/2603.20717v1#page=3"},
        doc! {"citation":"$x$","locator":"$y$","url":"https://example.org/paper#page=4"},
    ];
    problems.update_one(doc!{"problemId":proved},doc!{"$set":{
        "translations.zh.title":"$x$","translations.zh.source":"$y$","references":historical_references,
    }}).await.unwrap();
    let legacy = expect(
        &app,
        M::GET,
        &format!("{path}?locale=zh"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(legacy["title"], detail["title"]);
    assert_eq!(legacy["source"], chinese["source"]);
    assert_eq!(legacy["statement"], chinese["statement"]);
    assert_eq!(legacy["assumptions"], chinese["assumptions"]);
    assert_eq!(
        legacy["references"],
        json!([
            {"citation":"Wang、Chen 与 Song（2026）","locator":"Section II, Definition 1","url":"https://arxiv.org/pdf/2603.20717v1#page=3"},
            {"citation":"参考文献","url":"https://example.org/paper#page=4"},
        ])
    );
    let read_back = problems
        .find_one(doc! {"problemId":proved})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read_back.get("frozen"), unedited.get("frozen"));
    problems
        .replace_one(doc! {"problemId":proved}, unedited)
        .await
        .unwrap();

    for id in [
        deleted,
        draft,
        failed,
        queued,
        provisioning,
        "L4H-20261202-120108-ABCD-Missing",
    ] {
        let missing = expect(
            &app,
            M::GET,
            &format!("{list}/{id}"),
            &headers,
            Value::Null,
            404,
        )
        .await;
        assert_eq!(missing["error"], "not_found");
    }
    let bad = expect(
        &app,
        M::GET,
        "/api/v1/problems?limit=51",
        &headers,
        Value::Null,
        400,
    )
    .await;
    assert_eq!(bad["error"], "invalid_catalog_query");

    // An annotation can identify a later verified solution to the same target.
    // A receipt for a different baseline or problem must never authorize it.
    let later_sha = "f".repeat(40);
    let mut later_record = verified.clone();
    later_record.insert("proofSha", &later_sha);
    later_record.insert("problemId", proved);
    let proofs = app.store.db.collection("proofRecords");
    proofs.insert_one(later_record).await.unwrap();
    problems
        .update_one(
            doc! {"problemId": proved},
            doc! {"$set":{"references.1.contribution.proofSha": &later_sha}},
        )
        .await
        .unwrap();
    // A repair made outside the publisher becomes visible after rebuilding this topic.
    problems::public_evidence::refresh_one(&app.store, proved)
        .await
        .unwrap();
    let read_claim = || expect(&app, M::GET, &path, &headers, Value::Null, 200);
    assert_eq!(
        read_claim().await["literature"]["contribution"]["proofSha"],
        later_sha
    );
    let contribution_path = format!("{list}?tag.contribution=formalized-proof&limit=1");
    let contribution_page = || expect(&app, M::GET, &contribution_path, &headers, Value::Null, 200);
    let page = contribution_page().await;
    assert_eq!(page["problems"][0]["problemId"], proved);
    assert_eq!(page["problems"][0]["tags"], read_claim().await["tags"]);
    for correction in [
        doc! {"baselineSha": "c".repeat(40)},
        doc! {"baselineSha": &baseline, "problemId":open_id},
        doc! {"baselineSha": &baseline, "problemId":proved, "verdict":"disproved"},
    ] {
        proofs
            .update_one(doc! {"proofSha": &later_sha}, doc! {"$set": correction})
            .await
            .unwrap();
        problems::public_evidence::refresh_one(&app.store, proved)
            .await
            .unwrap();
        let detail = read_claim().await;
        assert_eq!(detail["status"], "proved");
        assert_eq!(detail["literature"], json!({"roles":["written-proof"]}));
        assert!(detail["tags"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tag| tag["category"] != "contribution"));
        assert_eq!(contribution_page().await["problems"], json!([]));
    }

    // The selected subject on an existing link can be outside the first 100 suggestions.
    for batch in 0..4 {
        let keys: Vec<_> = (batch * 25..(batch + 1) * 25)
            .map(|n| format!("A{n:03}"))
            .collect();
        problems
            .insert_one(doc! {
                "stage": "ready", "problemId": format!("L4H-20261202-120101-ACDC-Batch{batch}"),
                "subjects": keys
            })
            .await
            .unwrap();
    }
    app.catalog_taxonomy
        .ask(snapshots::RefreshAt(next_snapshot_window(
            mongodb::bson::DateTime::now(),
        )))
        .await
        .unwrap();
    let path = "/api/v1/problems/subjects?locale=zh&subject=Physics&subject=%24legacy.Math";
    let selected = expect(&app, M::GET, path, &headers, Value::Null, 200).await;
    let keys = selected["subjectKeys"].as_array().unwrap();
    let labels = selected["subjects"].as_array().unwrap();
    assert_eq!(keys.len(), 100);
    assert_eq!(labels.len(), keys.len());
    assert_eq!(&keys[..2], &[json!("Physics"), json!("$legacy.Math")]);
    assert_eq!(&labels[..2], &[json!("物理学"), json!("离散数学")]);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn catalog_filters_native_and_legacy_tags_across_categories() {
    use mongodb::bson::doc;

    let (env, db) = mongo_fixture().await;
    let headers = HeaderMap::new();
    let problems = db.collection("proofProblems");
    let native = "L4H-20261202-120103-ABCD-Native";
    let legacy = "L4H-20261202-120102-ABCD-Legacy";
    let other = "L4H-20261202-120101-ABCD-Other";
    let paper =
        doc! {"key": "paper", "category": "source", "en": "Research paper", "zh": "研究论文"};
    let conjecture = doc! {"key": "$conj.1", "category": "form", "en": "Conjecture", "zh": "猜想"};
    // A key in the wrong category and a stale subjects array both catch accidental matches.
    problems.insert_many([
        doc! {"_id":"unreadable-draft", "stage":"draft", "subjects":false},
        doc! {"stage": "ready", "problemId": native, "title": "Conjecture in a paper",
              "tags": [&paper, &conjecture], "subjects": ["Integration pilot"]},
        doc! {"stage": "ready", "problemId": legacy, "title": "Legacy pilot",
              "subjects": ["Arithmetic", "集成试点"]},
        doc! {"stage": "ready", "problemId": other, "title": "Another paper",
              "tags": [&paper, {"key": "$conj.1", "category": "collection", "en": "Study", "zh": "研究专题"}]},
        doc! {"stage": "draft", "problemId": "L4H-20261202-120104-ABCD-Private", "title": "Draft",
              "tags": [{"key":"private", "category":"collection","en":"Private","zh":"私有"}]},
    ]).await.unwrap();

    // Overview counts depend on publication and proof state; they must not process legacy tags.
    let store = Arc::new(store::Store::new(&env).await.unwrap());
    let overview = problems::overview_view::LedgerView::new(store);
    overview
        .refresh(mongodb::bson::DateTime::now())
        .await
        .unwrap();
    let snapshot = serde_json::to_value(overview.read().await.unwrap()).unwrap();
    assert_eq!(snapshot["totalProblems"], 3);
    assert!(!problems
        .find_one(doc! {"problemId":legacy})
        .await
        .unwrap()
        .unwrap()
        .contains_key("tagKeyAliases"));
    let app = Application::new(defaults(), &env).await.unwrap();
    // A program writing stale projections after initialization cannot alter public facts.
    app.public_problems
        .tagged_collection(&app.store)
        .await
        .unwrap();
    problems
        .update_one(
            doc! {"problemId":other},
            doc! {"$push":{
                "tags":{"key":"proved","category":"status","en":"Forged","zh":"伪造"},
                "tagKeyAliases":{"key":"proved","category":"status","alias":"not-editorial"}
            }},
        )
        .await
        .unwrap();
    let list = "/api/v1/problems?status=all";
    for (query, expected) in [
        ("subject=not-editorial", vec![]),
        ("subject=proved", vec![]),
        (
            "tag.background=unknown&tag.contribution=open-resolution",
            vec![],
        ),
        ("tag.source=paper&tag.form=%24conj.1", vec![native]),
        ("tag.form=other&tag.form=%24conj.1", vec![native]),
        (
            "tag.subject=arithmetic&tag.collection=integration-pilot",
            vec![legacy],
        ),
        (
            "subject=arithmetic&subject=paper",
            vec![native, legacy, other],
        ),
        ("tag.collection=%24conj.1", vec![other]),
        ("tag.source=paper&tag.collection=%24conj.1", vec![other]),
        (
            "subject=Arithmetic&subject=paper",
            vec![native, legacy, other],
        ),
        ("subject=Integration+pilot", vec![]),
        ("tag.subject=%E9%9B%86%E6%88%90%E8%AF%95%E7%82%B9", vec![]),
        (
            "tag.collection=%E9%9B%86%E6%88%90%E8%AF%95%E7%82%B9&tag.subject=Arithmetic",
            vec![legacy],
        ),
    ] {
        let page = expect(
            &app,
            M::GET,
            &format!("{list}&{query}"),
            &headers,
            Value::Null,
            200,
        )
        .await;
        let ids: Vec<_> = page["problems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["problemId"].as_str().unwrap())
            .collect();
        assert_eq!(ids, expected, "{query}");
    }
    for query in ["tag.status=not-a-status", "tag.source=", "tag.form=%00", "subject=a&subject=b&subject=c&subject=d&tag.source=a&tag.form=b&tag.subject=c&tag.collection=d&tag.collection=e"] {
        for path in ["/api/v1/problems", "/api/v1/problems/tags"] {
            expect(&app, M::GET, &format!("{path}?{query}"), &headers, Value::Null, 400).await;
        }
    }
    let options = expect(
        &app,
        M::GET,
        "/api/v1/problems/tags?locale=zh&tag.form=%24conj.1",
        &headers,
        Value::Null,
        200,
    )
    .await;
    let tags = options["tags"].as_array().unwrap();
    assert_eq!(tags.len(), 20);
    assert!(tags.contains(&json!({
        "category":"form", "key":"proved-in-source", "en":"Proved in the original source", "zh":"原文已证", "problemCount":0
    })));
    for (category, expected) in [("status", 3), ("background", 5), ("contribution", 4)] {
        assert_eq!(
            tags.iter()
                .filter(|tag| tag["category"] == category)
                .count(),
            expected
        );
    }
    assert_eq!(
        tags[0],
        json!({"category":"form","key":"conj-1-194877846526ead769063014ee20aadb1e0cf3df268b672435065bbafd1de8cd","en":"Conjecture","zh":"猜想","aliases":["$conj.1"],"problemCount":1})
    );
    assert!(tags.contains(
        &json!({"category":"collection","key":"integration-pilot","en":"Integration pilot","zh":"集成试点","problemCount":1})
    ));
    assert!(tags
        .contains(&json!({"category":"subject","key":"arithmetic","en":"Arithmetic","zh":"算术","problemCount":1})));
    problems.update_one(doc! {"problemId":other}, doc! {"$push":{
        "tags":{"category":"form","key":"proved-in-source","en":"Proved in the original source","zh":"原文已证"},
        "tagKeyAliases":{"category":"form","key":"proved-in-source","alias":"source-proof"}
    }}).await.unwrap();
    app.catalog_taxonomy
        .ask(snapshots::RefreshAt(next_snapshot_window(
            mongodb::bson::DateTime::now(),
        )))
        .await
        .unwrap();
    let options = expect(
        &app,
        M::GET,
        "/api/v1/problems/tags?tag.form=source-proof",
        &headers,
        Value::Null,
        200,
    )
    .await;
    let original_form = &options["tags"][0];
    assert_eq!(original_form["key"], "proved-in-source");
    assert_eq!(original_form["aliases"], json!(["source-proof"]));
    assert_eq!(original_form["problemCount"], 1);
    assert_eq!(options["tags"].as_array().unwrap().len(), 20);
    let page = expect(
        &app,
        M::GET,
        "/api/v1/problems?tag.status=all&tag.form=proved-in-source",
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(page["problems"].as_array().unwrap().len(), 1);
    assert_eq!(page["problems"][0]["problemId"], other);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn unanswered_originals_filter_applies_before_pagination() {
    use mongodb::bson::{doc, Document};

    let (env, db) = mongo_fixture().await;
    let problems = db.collection::<Document>("proofProblems");
    let roles = |keys: &[&str]| {
        keys.iter()
            .map(|key| {
                doc! {"citation":"Source", "locator":"p. 1", "role":*key}
            })
            .collect::<Vec<_>>()
    };
    let first = "L4H-20261202-120103-ABCD-Question";
    let second = "L4H-20261202-120101-ABCD-Conjecture";
    for (id, form, references) in [
        (
            "L4H-20261202-120106-ABCD-Solved",
            "conjecture",
            roles(&["original-conjecture", "prior-solution"]),
        ),
        (
            "L4H-20261202-120105-ABCD-Written",
            "open-question",
            roles(&["written-proof"]),
        ),
        (
            "L4H-20261202-120104-ABCD-Theorem",
            "proved-in-source",
            roles(&[]),
        ),
        (first, "open-question", roles(&[])),
        (second, "conjecture", roles(&["original-conjecture"])),
    ] {
        problems
            .insert_one(doc! {
                "stage":"ready", "problemId":id, "title":"Graph problem", "references":references,
                "tags":[{"category":"form", "key":form, "en":form, "zh":form}]
            })
            .await
            .unwrap();
    }
    let app = Application::new(defaults(), &env).await.unwrap();
    let headers = HeaderMap::new();
    let list = "/api/v1/problems?q=graph&tag.form=open-question&tag.form=conjecture&tag.status=unproved&literatureSolution=unrecorded&limit=1";
    let page = expect(&app, M::GET, list, &headers, Value::Null, 200).await;
    assert_eq!(page["problems"][0]["problemId"], first);
    assert_eq!(page["nextBefore"], first);
    let older = expect(
        &app,
        M::GET,
        &format!("{list}&before={first}"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(older["problems"][0]["problemId"], second);
    assert_eq!(older["previousAfter"], second);
    assert!(older["nextBefore"].is_null());
    let newer = expect(
        &app,
        M::GET,
        &format!("{list}&after={second}"),
        &headers,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(newer["problems"][0]["problemId"], first);
    expect(
        &app,
        M::GET,
        &format!("{list}&literatureSolution=unrecorded"),
        &headers,
        Value::Null,
        400,
    )
    .await;
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn catalog_pages_only_by_canonical_ids_with_verified_evidence() {
    use mongodb::bson::doc;

    let app = mongo_app().await;
    let headers = HeaderMap::new();
    let canonical = "L4H-20261202-120102-ABCD-PreservesItsCase";
    let extended = "L4H-20261202-120102-FEABCD-ExtendedSuffix";
    let pending = "L4H-20261202-120104-1234-Pending";
    let baseline = "a".repeat(40);
    let ready = |repo, stage| {
        doc! {
            "stage": stage, "title": "Corrected display title", "statement": "The statement",
            "source": "", "assumptions": "", "leanStatement": "True",
            "repository": {"id": repo, "installationId": "10", "url": "https://github.com/example/renamed"},
            "target": {"id": "proposition", "digest": VERIFIED_DIGEST, "baselineSha": &baseline,
                       "sourcePath": "Target.lean", "proofPath": "Proof.lean"},
        }
    };
    let mut legacy = ready("1", "ready");
    legacy.insert("number", 1_i64);
    let mut canonical_row = ready("2", "ready");
    canonical_row.insert("problemId", canonical);
    canonical_row.insert(
        "frozen",
        doc! {
            "statement": "The frozen statement", "leanStatement": "False",
            "source": "Original source", "assumptions": "Original assumptions"
        },
    );
    let mut extended_row = ready("3", "ready");
    extended_row.insert("problemId", extended);
    extended_row.insert("number", i64::MAX);
    let mut pending_row = ready("4", "provisioning");
    pending_row.insert("problemId", pending);
    app.store
        .db
        .collection("proofProblems")
        .insert_many([legacy, canonical_row, extended_row, pending_row])
        .await
        .unwrap();

    let evidence = |order: u8, repo, verdict, proof_sha: String| {
        let mut id = [0_u8; 12];
        id[11] = order;
        doc! {
            "_id": ObjectId::from_bytes(id),
            "repositoryId": repo, "installationId": "10", "targetId": "proposition",
            "targetDigest": VERIFIED_DIGEST, "baselineSha": &baseline, "verdict": verdict,
            "proofSha": proof_sha, "runId": if verdict == "proved" { "301" } else { "300" },
            "runAttempt": 2_i64, "pullRequestNumber": "15",
            "pullRequestCreatedAt": if verdict == "disproved" { "2026-11-28T23:00:00Z" } else { "unavailable" },
            "author": {"githubId": "42", "login": "fixture-author"},
            "receiptEvidence": verified_receipt_fixture(),
        }
    };
    let mut wrong_target = evidence(1, "2", "proved", "c".repeat(40));
    wrong_target.insert("targetDigest", "f".repeat(64));
    let mut missing_attempt = evidence(2, "3", "disproved", "d".repeat(40));
    missing_attempt.remove("runAttempt");
    let disproof_sha = "b".repeat(40);
    let proof_sha = "e".repeat(40);
    // These preexisting rows use fixed IDs to represent their original order.
    let mut records = vec![
        evidence(3, "1", "proved", "f".repeat(40)),
        evidence(5, "2", "proved", proof_sha.clone()),
        evidence(4, "2", "disproved", disproof_sha.clone()),
        evidence(7, "3", "disproved", disproof_sha.clone()),
        evidence(6, "3", "proved", proof_sha.clone()),
        wrong_target,
        missing_attempt,
    ];
    // The settling proof sorts onto page two of the published proof history.
    records.extend((0_u8..49).map(|i| evidence(8 + i, "3", "proved", format!("c{i:039x}"))));
    let proofs = app
        .store
        .db
        .collection::<mongodb::bson::Document>("proofRecords");
    proofs.insert_many(records).await.unwrap();
    let browse =
        async |query: String| expect(&app, M::GET, &query, &headers, Value::Null, 200).await;
    let list = "/api/v1/problems";
    let all = format!("{list}?status=all");
    let first = browse(format!("{all}&limit=1")).await;
    assert_eq!(first["problems"][0]["problemId"], extended);
    assert_eq!(first["problems"][0]["status"], "proved");
    assert_eq!(first["nextBefore"], extended);
    let second = browse(format!("{all}&limit=1&before={extended}")).await;
    assert_eq!(second["problems"][0]["problemId"], canonical);
    assert!(second["problems"][0].get("number").is_none());
    assert!(first["problems"][0].get("number").is_none());
    assert_eq!(second["problems"][0]["status"], "disproved");
    assert_eq!(second["nextBefore"], Value::Null);
    assert_eq!(second["previousAfter"], canonical);
    let beyond = browse(format!("{all}&limit=1&before={canonical}")).await;
    assert_eq!(beyond["problems"], json!([]));
    let back = browse(format!("{all}&limit=1&after={canonical}")).await;
    assert_eq!(back["problems"], first["problems"]);
    for (status, expected) in [("disproved", canonical), ("proved", extended)] {
        let page = browse(format!("{list}?status={status}")).await;
        assert_eq!(page["problems"].as_array().unwrap().len(), 1);
        assert_eq!(page["problems"][0]["problemId"], expected);
        assert_eq!(page["problems"][0]["status"], status);
    }
    for query in [list.to_owned(), format!("{list}?status=unproved")] {
        assert_eq!(browse(query).await["problems"], json!([]));
    }
    let rejected = expect(
        &app,
        M::GET,
        &format!("{list}?status=conflicting"),
        &headers,
        Value::Null,
        400,
    )
    .await;
    assert_eq!(rejected["error"], "invalid_catalog_query");
    let found = browse(format!("{all}&q={canonical}")).await;
    assert_eq!(found["problems"], second["problems"]);
    for query in ["1", "L4H-000001", "L4H-9223372036854775807"] {
        let found = browse(format!("{all}&q={query}")).await;
        assert_eq!(found["problems"], json!([]));
    }
    let detail = browse(format!("{list}/{canonical}")).await;
    assert_eq!(detail["problemId"], canonical);
    assert!(detail.get("number").is_none());
    assert_eq!(detail["status"], "disproved");
    assert_eq!(detail.get("acceptedSolution"), Some(&Value::Null));
    assert_eq!(detail["statement"], "The frozen statement");
    assert_eq!(detail["leanStatement"], "False");
    assert_eq!(
        detail["repository"]["url"],
        "https://github.com/example/renamed"
    );
    assert_eq!(detail["proofs"].as_array().unwrap().len(), 1);
    assert_eq!(detail["proofs"][0]["proofSha"], proof_sha);
    assert_eq!(detail["disproofs"].as_array().unwrap().len(), 1);
    assert_eq!(detail["disproofs"][0]["proofSha"], disproof_sha);
    assert_eq!(
        detail["disproofs"][0]["runUrl"],
        "https://github.com/example/renamed/actions/runs/300/attempts/2"
    );
    assert_eq!(
        detail["disproofs"][0]["pullRequestUrl"],
        "https://github.com/example/renamed/pull/15"
    );
    let citation = &detail["disproofs"][0];
    assert_eq!(citation["pullRequestNumber"], "15");
    assert_eq!(citation["pullRequestCreatedAt"], "2026-11-28T23:00:00Z");
    assert!(detail["proofs"][0].get("pullRequestCreatedAt").is_none());
    assert_eq!(citation["author"]["login"], "fixture-author");
    assert_eq!(citation["runId"], "300");
    assert_eq!(citation["runAttempt"], 2);
    let history = browse(format!("{list}/{canonical}/proofs")).await;
    assert_eq!(history["status"], detail["status"]);
    assert_eq!(history["proofs"][0]["verdict"], "disproved");
    assert_eq!(
        history["proofs"][0]["proofSha"],
        detail["disproofs"][0]["proofSha"]
    );
    assert_eq!(history["proofs"].as_array().unwrap().len(), 2);
    assert_eq!(history["proofs"][1]["verdict"], "proved");
    assert_eq!(
        history["proofs"][1]["proofSha"],
        detail["proofs"][0]["proofSha"]
    );
    let detail = browse(format!("{list}/{extended}")).await;
    assert_eq!(detail["status"], "proved");
    assert_eq!(detail["proofs"][0]["proofSha"], proof_sha);
    assert_eq!(detail["disproofs"].as_array().unwrap().len(), 1);
    assert_eq!(detail["disproofs"][0]["proofSha"], disproof_sha);
    let proof_page = detail["proofs"].as_array().unwrap();
    assert_eq!(proof_page.len(), 20);
    let cursor = detail["nextProofBefore"].as_str().unwrap();
    assert_eq!(cursor, format!("c{:039x}", 30));
    assert_eq!(proof_page[19]["proofSha"], cursor);
    let older = browse(format!("{list}/{extended}?proofBefore={cursor}")).await;
    assert_eq!(older["proofs"][0]["proofSha"], format!("c{:039x}", 29));
    assert_eq!(older["disproofs"], detail["disproofs"]);
    assert_eq!(older["nextDisproofBefore"], Value::Null);
    let history_path = format!("{list}/{extended}/proofs");
    let history = browse(history_path.clone()).await;
    assert_eq!(history["status"], "proved");
    assert_eq!(history["proofs"].as_array().unwrap().len(), 50);
    let opposite = &history["proofs"][0];
    assert_eq!(opposite["proofSha"], disproof_sha);
    assert_eq!(opposite["verdict"], "disproved");
    assert_eq!(opposite["runUrl"], detail["disproofs"][0]["runUrl"]);
    assert_eq!(opposite["author"]["githubId"], "42");
    let cursor = history["nextCursor"].as_str().unwrap();
    assert_eq!(cursor, format!("c{:039x}", 48));
    let last = browse(format!("{history_path}?after={cursor}")).await;
    assert_eq!(last["status"], "proved");
    assert_eq!(last["proofs"].as_array().unwrap().len(), 1);
    assert_eq!(last["proofs"][0]["proofSha"], proof_sha);
    assert_eq!(last["proofs"][0]["verdict"], "proved");
    assert_eq!(last["proofs"][0]["runUrl"], detail["proofs"][0]["runUrl"]);
    assert_eq!(last["proofs"][0]["author"]["githubId"], "42");
    assert_eq!(last["nextCursor"], Value::Null);
    let empty = browse(format!("{history_path}?after={proof_sha}")).await;
    assert_eq!(
        empty,
        json!({"status":"proved","proofs":[],"nextCursor":null})
    );
    let empty_disproof_page = browse(format!("{list}/{canonical}?disproofBefore={baseline}")).await;
    assert_eq!(empty_disproof_page["status"], "disproved");
    assert_eq!(empty_disproof_page["disproofs"], json!([]));
    let empty_proof_page = browse(format!("{list}/{extended}?proofBefore={baseline}")).await;
    assert_eq!(empty_proof_page["status"], "proved");
    assert_eq!(empty_proof_page["proofs"], json!([]));
    for expected in [
        evidence(5, "2", "proved", proof_sha.clone()),
        evidence(7, "3", "disproved", disproof_sha.clone()),
    ] {
        assert_eq!(
            proofs
                .find_one(doc! {"_id": expected.get("_id").unwrap()})
                .await
                .unwrap(),
            Some(expected)
        );
    }
    let settled = app
        .store
        .db
        .collection::<mongodb::bson::Document>("proofProblems");
    let merge_sha = "9".repeat(40);
    let winner = evidence(4, "2", "disproved", disproof_sha.clone());
    settled.update_one(doc! {"problemId": canonical},
        doc! {"$set": {"acceptedSolution": {"proofId": winner.get_object_id("_id").unwrap(), "mergeSha": &merge_sha}}}
    ).await.unwrap();
    problems::public_evidence::refresh_one(&app.store, canonical)
        .await
        .unwrap();
    let accepted = json!({
        "githubId":"42", "login":"fixture-author", "pullRequestNumber":"15",
        "pullRequestCreatedAt":"2026-11-28T23:00:00Z",
        "pullRequestUrl":"https://github.com/example/renamed/pull/15",
        "mergeSha": merge_sha, "mergeUrl": format!("https://github.com/example/renamed/commit/{merge_sha}"),
    });
    let landed = browse(format!("{list}/{canonical}")).await;
    assert_eq!(landed["acceptedSolution"], accepted);
    assert_eq!(landed["status"], "disproved");
    let mut followup = evidence(60, "2", "proved", "f".repeat(40));
    followup.insert("author", doc! {"githubId":"73", "login":"maintainer"});
    followup.insert("pullRequestNumber", "22");
    proofs.insert_one(followup).await.unwrap();
    let revised = browse(format!("{list}/{canonical}")).await;
    assert_eq!(revised["acceptedSolution"], accepted);
    assert_eq!(revised["proofs"][0]["author"]["login"], "maintainer");
    assert_eq!(revised["proofs"][0]["pullRequestNumber"], "22");

    for identifier in ["1", "L4H-000001"] {
        for path in [
            format!("{list}/{identifier}"),
            format!("{list}/{identifier}/proofs"),
        ] {
            expect(&app, M::GET, &path, &headers, Value::Null, 404).await;
        }
        for cursor in ["before", "after"] {
            expect(
                &app,
                M::GET,
                &format!("{all}&{cursor}={identifier}"),
                &headers,
                Value::Null,
                400,
            )
            .await;
        }
    }
    for identifier in [
        pending.to_owned(),
        canonical.replace("Preserves", "preserves"),
    ] {
        expect(
            &app,
            M::GET,
            &format!("{list}/{identifier}"),
            &headers,
            Value::Null,
            404,
        )
        .await;
    }
    app.store.db.drop().await.unwrap();
}

#[path = "publishing.rs"]
mod publishing;

const REVIEW_ACTIVITY: &str = "/api/v1/papers/review-activity";

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn public_review_activity_distinguishes_unavailable_sources_from_zero() {
    let (mut env, db) = mongo_fixture().await;
    let guest = HeaderMap::new();
    let down = Application::new(defaults(), &env).await.unwrap();
    down.store
        .db
        .client()
        .clone()
        .shutdown()
        .immediate(true)
        .await;
    let unavailable = expect(&down, M::GET, REVIEW_ACTIVITY, &guest, Value::Null, 503).await;
    assert_eq!(unavailable["error"], "review_activity_unavailable");
    crate::test_http::public_stats::enable_redis(&mut env);
    let app = Application::new(defaults(), &env).await.unwrap();
    let papers = papers::collection(&app).await.unwrap();
    papers
        .insert_one(
            doc! {"title":"private title","owner":"private owner","status":"pending","slot":0,
            "tickets":[{"id":"private ticket","account":"private account","claimed":true,
            "expiresAt":DateTime::from_millis(DateTime::now().timestamp_millis()+60_000_i64)}]},
        )
        .await
        .unwrap();
    let sample = expect(&app, M::GET, REVIEW_ACTIVITY, &guest, Value::Null, 200).await;
    assert_eq!(
        sample,
        json!({
            "windowSeconds":90,
            "recent":{"agents":0,"observedAt":sample["recent"]["observedAt"]},
            "workload":{"agents":1,"tasks":1,"initial":1,"adjudicating":0,
                "observedAt":sample["workload"]["observedAt"]},
        })
    );
    for source in ["recent", "workload"] {
        assert!(sample[source]["observedAt"]
            .as_str()
            .unwrap()
            .ends_with('Z'));
    }
    app.store
        .db
        .client()
        .clone()
        .shutdown()
        .immediate(true)
        .await;
    let partial = expect(&app, M::GET, REVIEW_ACTIVITY, &guest, Value::Null, 200).await;
    assert_eq!(partial["recent"]["agents"], 0);
    assert!(partial["workload"].is_null());
    db.drop().await.unwrap();
}

const PAPER_ADMIN_READS: [&str; 5] = [
    "/api/v1/admin/papers/overview",
    "/api/v1/admin/papers/dispatch",
    "/api/v1/admin/research/dispatch",
    "/api/v1/admin/presence",
    "/api/v1/admin/papers/settings",
];

async fn check_admin_dispatch(
    app: &App,
    admin: &HeaderMap,
    member: &HeaderMap,
    switched: &HeaderMap,
) {
    let research = "/api/v1/admin/research/dispatch";
    for (headers, status) in [(&HeaderMap::new(), 401), (member, 403), (switched, 409)] {
        expect(app, M::GET, research, headers, Value::Null, status).await;
    }
    for invalid in [
        "page=0",
        "page=-1",
        "task=all",
        "state=working",
        "account=secret",
        "task=proof&task=review",
    ] {
        expect(
            app,
            M::GET,
            &format!("{research}?{invalid}"),
            admin,
            Value::Null,
            400,
        )
        .await;
    }
    let (status, headers, summary) = call(app, M::GET, research, admin.clone(), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(summary["subject"], "alice");
    assert_eq!(summary["scheduler"]["state"], "unassigned");
    assert_eq!(summary["reviewActor"]["state"], "unassigned");
    assert_eq!(summary["deliveries"]["review"]["accepted"], 0);
    assert_eq!(summary["review"]["activeTasks"], 0);
    assert_eq!(summary["candidates"]["discovery"], 1);
    assert!(summary["subscriptions"].is_null());
    assert!(summary["presence"].is_null());
    assert!(summary["subscribers"].is_null());
    let path = "/api/v1/admin/papers/dispatch";
    for (headers, status) in [(&HeaderMap::new(), 401), (member, 403), (switched, 409)] {
        expect(app, M::GET, path, headers, Value::Null, status).await;
    }
    for query in ["page=0", "page=-1", "account=secret"] {
        expect(
            app,
            M::GET,
            &format!("{path}?{query}"),
            admin,
            Value::Null,
            400,
        )
        .await;
    }
    let empty = expect(app, M::GET, path, admin, Value::Null, 200).await;
    assert_eq!(empty["subject"], "alice");
    assert_eq!(empty["actor"]["state"], "unassigned");
    assert_eq!(empty["activeAgents"], 0);
    assert_eq!(empty["activeTasks"], 0);
    assert_eq!(empty["legacyInvitations"], 0);
    assert_eq!(empty["expiredTickets"], 0);
    assert_eq!(empty["tasks"], json!([]));
    let guest = HeaderMap::new();
    for query in [
        "account=secret",
        "roundId=private",
        "page=1",
        "windowSeconds=5",
    ] {
        expect(
            app,
            M::GET,
            &format!("{REVIEW_ACTIVITY}?{query}"),
            &guest,
            Value::Null,
            400,
        )
        .await;
    }
    let idle = expect(app, M::GET, REVIEW_ACTIVITY, &guest, Value::Null, 200).await;
    assert_eq!(idle["workload"]["agents"], 0);
    assert_eq!(idle["workload"]["tasks"], 0);
    assert!(idle["recent"].is_null());

    let papers = papers::collection(app).await.unwrap();
    let anchor = now() as i64 * 1000 + 123;
    let due = |i: i64| DateTime::from_millis(anchor + 60_000 * i);
    let issued = due(-119);
    let mut tickets = (2..=22)
        .rev()
        .map(|i| {
            doc! {
                "id":format!("secret-id-{i}"),"account":format!("secret-agent-{}", i.max(3)),
                "expiresAt":due(i),"claimed":true,
            }
        })
        .collect::<Vec<_>>();
    tickets.push(doc! {"id":"secret-old","account":"secret-invited","expiresAt":due(2)});
    tickets.push(
        doc! {"id":"secret-expired","account":"secret-former","expiresAt":due(-1),"claimed":true},
    );
    let round = ObjectId::new();
    let rows = [
        doc! {"_id":round,"title":"Recheck","status":"adjudicating","owner":"secret-author",
        "slot":0,"votes":[{"report":"secret-report"}],"tickets":[
        {"id":"secret-task","account":"secret-agent-1","claimed":true,"issuedAt":issued,"expiresAt":due(1)}]},
        doc! {"_id":ObjectId::new(),"title":"Review","status":"pending","owner":"secret-author-2",
        "slot":0,"tickets":tickets},
        doc! {"_id":ObjectId::new(),"title":"Closed","status":"withdrawn","owner":"secret-author-3",
        "slot":0,"tickets":[{"id":"secret-closed","account":"secret-agent-1","claimed":true,"expiresAt":due(1)},
        {"id":"secret-due","account":"secret-former","timeoutPenalty":1,"expiresAt":due(-1)}]},
    ];
    papers.insert_many(&rows).await.unwrap();
    let snapshot = expect(
        app,
        M::GET,
        &format!("{research}?page=2&task=proof&state=waiting"),
        admin,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(snapshot["review"]["activeAgents"], 21);
    assert_eq!(snapshot["review"]["activeTasks"], 22);
    assert_eq!(snapshot["page"], 2);
    assert!(!snapshot.to_string().contains("secret-"));
    let first = expect(app, M::GET, path, admin, Value::Null, 200).await;
    assert!(first["observedAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(first["page"], 1);
    assert_eq!(first["pageSize"], 20);
    assert_eq!(first["activeAgents"], 21);
    assert_eq!(first["activeTasks"], 22);
    assert_eq!(first["legacyInvitations"], 1);
    assert_eq!(first["expiredTickets"], 2);
    assert_eq!(first["tasks"].as_array().unwrap().len(), 20);
    assert_eq!(
        first["tasks"][0],
        json!({
            "roundId":round.to_hex(),"title":"Recheck","status":"adjudicating",
            "issuedAt":issued.try_to_rfc3339_string().unwrap(),
            "expiresAt":due(1).try_to_rfc3339_string().unwrap(),
        })
    );
    assert_eq!(first["tasks"][1]["status"], "pending");
    assert_eq!(first["tasks"][1]["issuedAt"], Value::Null);
    let second = expect(
        app,
        M::GET,
        &format!("{path}?page=2"),
        admin,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(second["activeTasks"], 22);
    assert_eq!(second["page"], 2);
    assert_eq!(second["tasks"].as_array().unwrap().len(), 2);
    assert_eq!(
        second["tasks"][0]["expiresAt"],
        due(21).try_to_rfc3339_string().unwrap()
    );
    assert!(!first.to_string().contains("secret") && !second.to_string().contains("secret"));
    for headers in [&guest, member, admin] {
        let sample = expect(app, M::GET, REVIEW_ACTIVITY, headers, Value::Null, 200).await;
        assert_eq!(
            sample,
            json!({
                "windowSeconds":90,"recent":null,
                "workload":{"agents":21,"tasks":22,"initial":21,"adjudicating":1,
                    "observedAt":sample["workload"]["observedAt"]},
            })
        );
    }
    for row in rows {
        let id = row.get_object_id("_id").unwrap();
        assert_eq!(papers.find_one(doc! {"_id":id}).await.unwrap(), Some(row));
    }
}

async fn check_admin_paper_overview(
    app: &App,
    admin: &HeaderMap,
    member: &HeaderMap,
    switched: &HeaderMap,
) {
    let overview = "/api/v1/admin/papers/overview";
    for (headers, status) in [(&HeaderMap::new(), 401), (member, 403), (switched, 409)] {
        expect(app, M::GET, overview, headers, Value::Null, status).await;
    }
    let empty = expect(app, M::GET, overview, admin, Value::Null, 200).await;
    assert_eq!(empty["totalRounds"], 0);
    assert_eq!(empty["submittedWorks"], 0);
    assert_eq!(empty["papers"], json!([]));
    let papers = papers::collection(app).await.unwrap();
    let mut rounds = Vec::new();
    for i in 0..23 {
        let status = match i {
            0 => "withdrawn",
            1 => "accepted",
            22 => "blocked",
            _ => "pending",
        };
        let mut round = doc! {
            "_id": ObjectId::parse_str(format!("{i:024x}")).unwrap(),
            "title": format!("Round {i}"), "status":status, "pointCount":3,
            "paperIdentity":"https://doi.org/10.1234/shared", "workSource":{"id":"shared"},
            "owner": format!("owner-{i}"), "slot":0, "votes":[{"account":"secret-reviewer"}],
        };
        if i == 20 {
            round.insert("planResults", Vec::<mongodb::bson::Document>::new());
        }
        if i == 22 {
            round.extend(
                doc! {"workSource":{"id":"second"},"blockedReason":"paper_plan_invalid",
                "blockedLocator":"Theorem 2","planResults":[{"locator":"Theorem 1"}]},
            );
        }
        rounds.push(round);
    }
    papers.insert_many(rounds).await.unwrap();
    let first = expect(app, M::GET, overview, admin, Value::Null, 200).await;
    assert_eq!(first["subject"], "alice");
    assert!(first["observedAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(first["totalRounds"], 23);
    assert_eq!(first["submittedWorks"], 2);
    assert_eq!(first["statusCounts"]["pending"], 20);
    assert_eq!(first["statusCounts"]["withdrawn"], 1);
    assert_eq!(first["statusCounts"]["accepted"], 1);
    assert_eq!(first["statusCounts"]["blocked"], 1);
    assert_eq!(first["papers"].as_array().unwrap().len(), 20);
    let blocked = &first["papers"][0];
    assert_eq!(blocked["title"], "Round 22");
    assert_eq!(blocked["pointCount"], 3);
    assert_eq!(blocked["receiptCount"], 1);
    assert_eq!(blocked["publicDetail"], true);
    assert_eq!(blocked["blockedLocator"], "Theorem 2");
    assert_eq!(blocked["blockedReason"], "paper_plan_invalid");
    assert_eq!(first["papers"][1]["receiptCount"], Value::Null);
    assert_eq!(first["papers"][2]["receiptCount"], 0);
    let second = expect(
        app,
        M::GET,
        &format!(
            "{overview}?before={}",
            first["nextCursor"].as_str().unwrap()
        ),
        admin,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(second["papers"].as_array().unwrap().len(), 3);
    assert_eq!(second["nextCursor"], Value::Null);
    assert_eq!(second["totalRounds"], 23);
    let filtered = expect(
        app,
        M::GET,
        &format!("{overview}?status=withdrawn"),
        admin,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(filtered["statusCounts"], first["statusCounts"]);
    assert_eq!(filtered["papers"].as_array().unwrap().len(), 1);
    let private = &filtered["papers"][0];
    assert_eq!(private["status"], "withdrawn");
    assert_eq!(private["publicDetail"], false);
    assert!(private.get("owner").is_none() && private.get("votes").is_none());
    assert!(!filtered.to_string().contains("secret-reviewer"));
    for query in ["before=invalid", "status="] {
        expect(
            app,
            M::GET,
            &format!("{overview}?{query}"),
            admin,
            Value::Null,
            400,
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn organization_admin_edits_the_policy_used_for_comment_moderation() {
    let mut app = mongo_app().await;
    let routes = Router::new()
        .route("/oauth/userinfo", get(|h: HeaderMap| async move {
            Json(json!({"sub":h["authorization"].to_str().unwrap().strip_prefix("Bearer ").unwrap()}))
        }))
        .route("/api/v1/orgs/{id}/authorization", get(|axum::extract::Path(id): axum::extract::Path<String>, h: HeaderMap| async move {
            let role = if h["authorization"] == "Bearer alice" { "admin" } else { "member" };
            Json(json!({"id":id,"your_role":role}))
        }));
    let server = MockServer::start(routes).await;
    let state = Arc::get_mut(&mut app).unwrap();
    state.org_base = server.url.clone();
    state.organization_id = Some("team".into());
    for subject in ["alice", "bob"] {
        let exp = now() + 600;
        let ciphertext = state.browser.as_ref().unwrap().seal(
            &format!("grant:{subject}:{subject}"),
            subject,
            exp,
        );
        state
            .store
            .grants()
            .await
            .unwrap()
            .insert_one(doc! {
                "_id":subject, "subject":subject, "ciphertext":ciphertext,
                "expiresAt":DateTime::from_millis(exp as i64 * 1000)
            })
            .await
            .unwrap();
    }
    let alice = browser(&app, "alice", Some("alice".into()));
    let bob = browser(&app, "bob", Some("bob".into()));
    let presence_path = "/api/v1/admin/presence";
    expect(
        &app,
        M::GET,
        presence_path,
        &HeaderMap::new(),
        Value::Null,
        401,
    )
    .await;
    expect(&app, M::GET, presence_path, &bob, Value::Null, 403).await;
    assert_eq!(
        expect(&app, M::GET, presence_path, &alice, Value::Null, 503).await["error"],
        "presence_unavailable"
    );
    let paper_settings = "/api/v1/admin/papers/settings";
    let initial = expect(&app, M::GET, paper_settings, &alice, Value::Null, 200).await;
    assert_eq!(initial, json!({"approvalThreshold":3}));
    let threshold = json!({"approvalThreshold":4});
    expect(&app, M::PUT, paper_settings, &bob, threshold.clone(), 403).await;
    let mut switched = alice.clone();
    switched.insert("x-chrono-expected-subject", "bob".parse().unwrap());
    expect(
        &app,
        M::PUT,
        paper_settings,
        &switched,
        threshold.clone(),
        409,
    )
    .await;
    expect(
        &app,
        M::PUT,
        paper_settings,
        &alice,
        json!({"approvalThreshold":0}),
        400,
    )
    .await;
    assert_eq!(
        expect(&app, M::PUT, paper_settings, &alice, threshold.clone(), 200).await,
        threshold
    );
    assert_eq!(
        expect(&app, M::GET, paper_settings, &alice, Value::Null, 200).await,
        threshold
    );
    check_admin_paper_overview(&app, &alice, &bob, &switched).await;
    check_admin_dispatch(&app, &alice, &bob, &switched).await;
    let settings_path = "/api/v1/admin/permissions";
    expect(
        &app,
        M::GET,
        settings_path,
        &HeaderMap::new(),
        Value::Null,
        401,
    )
    .await;
    expect(&app, M::GET, settings_path, &bob, Value::Null, 403).await;
    let defaults = expect(&app, M::GET, settings_path, &alice, Value::Null, 200).await;
    assert_eq!(defaults["organizationId"], "team");
    assert_eq!(defaults["currentRole"], "admin");
    assert_eq!(defaults["revision"], 0);
    assert_eq!(defaults["actions"][0]["roles"], json!(["admin"]));
    assert_eq!(defaults["actions"][0]["overridden"], false);
    let edit = json!({"organizationId":"team","action":"discussion.moderate-comments","roles":["member"],"subject":"alice","revision":0});
    let mut wrong_origin = alice.clone();
    wrong_origin.insert("origin", "https://other.example".parse().unwrap());
    expect(
        &app,
        M::PUT,
        settings_path,
        &wrong_origin,
        edit.clone(),
        403,
    )
    .await;
    expect(&app, M::PUT, settings_path, &bob, edit.clone(), 403).await;
    for (field, invalid, status) in [
        ("subject", json!("bob"), 409),
        ("organizationId", json!("another-team"), 409),
        ("action", json!("unknown"), 400),
        ("roles", json!(["owner"]), 400),
        ("roles", json!(["admin", "admin"]), 400),
    ] {
        let mut bad = edit.clone();
        bad[field] = invalid;
        expect(&app, M::PUT, settings_path, &alice, bad, status).await;
    }

    // Bob can read both organizations. Neither membership grants default moderation.
    let mut comments = Vec::new();
    for org in ["team", "another-team"] {
        let thread = expect(
            &app,
            M::POST,
            "/api/v1/threads",
            &alice,
            json!({"ownerType":"organization","orgId":org,"title":"Notice","body":"Meeting"}),
            201,
        )
        .await;
        let path = format!(
            "/api/v1/threads/{}/comments",
            thread["thread"]["id"].as_str().unwrap()
        );
        let reply = expect(
            &app,
            M::POST,
            &path,
            &alice,
            json!({"expectedVisibility":"internal","body":"Reply"}),
            201,
        )
        .await;
        let id = reply["comment"]["id"].as_str().unwrap();
        let item = format!("{path}/{id}");
        expect(&app, M::DELETE, &item, &bob, Value::Null, 403).await;
        comments.push((path, item));
    }
    // Two administrators submitting the same initial version cannot overwrite each other.
    let (first, second) = tokio::join!(
        call(&app, M::PUT, settings_path, alice.clone(), edit.clone()),
        call(&app, M::PUT, settings_path, alice.clone(), edit.clone())
    );
    let mut statuses = [first.0.as_u16(), second.0.as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
    let saved = expect(&app, M::GET, settings_path, &alice, Value::Null, 200).await;
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["actions"][0]["roles"], json!(["member"]));
    assert_eq!(saved["actions"][0]["overridden"], true);
    let list = expect(&app, M::GET, &comments[0].0, &bob, Value::Null, 200).await;
    assert_eq!(list["comments"][0]["permissions"]["delete"], true);
    expect(&app, M::DELETE, &comments[1].1, &bob, Value::Null, 403).await;
    expect(&app, M::DELETE, &comments[0].1, &bob, Value::Null, 204).await;

    let mut change = edit;
    change["roles"] = json!([]);
    change["revision"] = json!(1);
    let none = expect(&app, M::PUT, settings_path, &alice, change.clone(), 200).await;
    assert_eq!(none["actions"][0]["roles"], json!([]));
    assert_eq!(none["actions"][0]["overridden"], true);
    change["roles"] = Value::Null;
    expect(&app, M::PUT, settings_path, &alice, change.clone(), 409).await;
    change["revision"] = json!(2);
    let reset = expect(&app, M::PUT, settings_path, &alice, change, 200).await;
    assert_eq!(reset["actions"], defaults["actions"]);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn organization_service_accounts_are_granted_per_registered_action() {
    use crate::permissions::{Action, Principal};

    const READ: Action = Action::legacy("read", &["viewer"], true);
    const WRITE: Action = Action::legacy("write", &["admin"], true);
    const FRESH: Action = Action::new("fresh");
    const SERVICE: &str = "fixture";
    const SUBJECT: &str = "2e8fd33f-d76d-46ef-86bb-fe79b7b598c5";
    const FOREIGN: &str = "0705a6af-3cc5-44c4-8f39-3b334e590c1f";
    const PATH: &str = "/api/v1/admin/permissions";
    const ISSUER: &str = "https://issuer.example";
    let profile = Arc::new(Mutex::new(json!({"sub": SUBJECT})));
    let upstream = MockServer::start(Router::new()
        .route("/keys", get(jwks))
        .route("/oauth/userinfo", get({
            let profile = profile.clone();
            move |h: HeaderMap| {
                let value = if matches!(h["authorization"].to_str().unwrap(), "Bearer browser-token" | "Bearer agent-token" | "Bearer viewer-token") {
                    json!({"sub": "administrator"})
                } else {
                    profile.lock().unwrap().clone()
                };
                async move { Json(value) }
            }
        }))
        .route("/api/v1/orgs/{org}/authorization", get(|axum::extract::Path(org): axum::extract::Path<String>, h: HeaderMap| async move {
            assert!(matches!(h["authorization"].to_str().unwrap(), "Bearer browser-token" | "Bearer agent-token" | "Bearer viewer-token"));
            let role = if h["authorization"] == "Bearer viewer-token" { "viewer" } else { "admin" };
            Json(json!({"id": org, "your_role": role}))
        }))
        .route("/api/v1/admin/service-accounts/{id}", get(|axum::extract::Path(id): axum::extract::Path<String>, h: HeaderMap| async move {
            assert_eq!(h["authorization"], "Bearer browser-token");
            Json(json!({"id": id, "owner_id": if id == SUBJECT {"local"} else {"other"}, "purpose": "general", "is_active": true}))
        }))
    ).await;
    let mut env = settings();
    env.insert(
        "MONGODB_URI".into(),
        std::env::var("TEST_MONGODB_URI").unwrap(),
    );
    env.insert(
        "MONGODB_DATABASE".into(),
        format!("template_machine_policy_{}", ObjectId::new()),
    );
    env.insert("NYXID_ORG_ID".into(), "local".into());
    env.insert("NYXID_SERVICE_ID".into(), SERVICE.into());
    env.insert("NYXID_JWT_ISSUER".into(), ISSUER.into());
    env.insert("NYXID_JWT_AUDIENCE".into(), ORIGIN.into());
    env.insert(
        "NYXID_JWKS_URL".into(),
        "https://issuer.example/keys".into(),
    );
    let mut app = Application::new(defaults(), &env).await.unwrap();
    let state = Arc::get_mut(&mut app).unwrap();
    state.actions = &[
        &READ,
        &WRITE,
        &permissions::CREATE_THREAD,
        &permissions::MODERATE_COMMENTS,
        &FRESH,
    ];
    state.org_base = upstream.url.clone();
    state
        .identity
        .test_key_url(upstream.url.join("keys").unwrap());
    // Model a previously stored policy which has no machine-grant field.
    state
        .store
        .db
        .collection::<mongodb::bson::Document>("organizationPermissions")
        .insert_one(doc! {"_id":"local", "revision": 1_i64, "overrides": [{"action":permissions::CREATE_THREAD.id,"roles":["admin"]},{"action":permissions::MODERATE_COMMENTS.id,"roles":["admin"]}]})
        .await
        .unwrap();
    let config = app.browser.as_ref().unwrap();
    config
        .provider
        .set(Provider {
            issuer: ISSUER.into(),
            authorization_endpoint: upstream.url.join("authorize").unwrap(),
            token_endpoint: upstream.url.join("token").unwrap(),
            jwks_uri: upstream.url.join("keys").unwrap(),
            introspection_endpoint: None,
        })
        .ok()
        .unwrap();
    let expires = now() + 600;
    app.store
        .grants()
        .await
        .unwrap()
        .insert_one(doc! {
            "_id": "grant", "subject": "administrator",
            "ciphertext": config.seal("grant:administrator:grant", "browser-token", expires),
            "expiresAt": DateTime::from_millis(expires as i64 * 1000),
        })
        .await
        .unwrap();
    let admin = browser(&app, "administrator", Some("grant".into()));
    let old = expect(&app, M::GET, PATH, &admin, Value::Null, 200).await;
    assert_eq!(old["actions"][0]["serviceAccountScope"], "fixture:read");
    assert_eq!(old["actions"][1]["serviceAccountSubjects"], json!([]));
    assert_eq!(
        old["actions"][2]["serviceAccountScope"],
        "fixture:discussion.create-thread"
    );
    assert_eq!(old["actions"][2]["agentRoles"], json!(["admin"]));
    assert_eq!(old["actions"][3]["agentRoles"], json!([]));
    assert_eq!(old["actions"][4]["serviceAccountScope"], "fixture:fresh");
    assert_eq!(old["actions"][4]["roles"], json!([]));
    assert_eq!(old["actions"][4]["agentRoles"], json!([]));
    assert_eq!(old["actions"][4]["serviceAccountSubjects"], json!([]));
    assert_eq!(old["actions"][0]["roles"], json!(["viewer"]));

    let edit = |action: &str, revision: i64, subjects: Value| {
        json!({
            "organizationId": "local", "subject": "administrator", "revision": revision,
            "action": action, "roles": null, "serviceAccountSubjects": subjects,
            "proxyCondition": {"permissions": ["workflow.approved"]},
        })
    };
    expect(
        &app,
        M::PUT,
        PATH,
        &admin,
        edit(READ.id, 1, json!([FOREIGN])),
        400,
    )
    .await;
    expect(
        &app,
        M::PUT,
        PATH,
        &admin,
        edit("unknown", 1, json!([SUBJECT])),
        400,
    )
    .await;
    let granted = expect(
        &app,
        M::PUT,
        PATH,
        &admin,
        edit(WRITE.id, 1, json!([SUBJECT])),
        200,
    )
    .await;
    assert_eq!(
        granted["actions"][1]["serviceAccountSubjects"],
        json!([SUBJECT])
    );
    expect(
        &app,
        M::PUT,
        PATH,
        &admin,
        edit(READ.id, 1, json!([SUBJECT])),
        409,
    )
    .await;
    let mut token_claims = json!({"iss": ISSUER,"aud": ISSUER,"sub": SUBJECT,
        "scope": "fixture:read fixture:write", "exp": expires, "token_type": "access", "sa":true,
        "permissions":["workflow.approved"]});
    let bearer = |claims: &Value| {
        let mut headers = HeaderMap::new();
        headers.insert(
            "authorization",
            format!("Bearer {}", signed(claims)).parse().unwrap(),
        );
        headers
    };
    let headers = bearer(&token_claims);
    async fn check(app: &App, headers: &HeaderMap, action: &Action) -> Result<bool> {
        let actor = action_actor(app, headers, &M::POST, Some(action))
            .await?
            .ok_or(LOGIN)?;
        assert_eq!(actor.kind, "service_account");
        permissions::allowed(
            app,
            "local",
            Principal::ServiceAccount(&actor.user.subject),
            action,
            actor.permission_claims.as_ref(),
        )
        .await
    }
    // A token-supplied claim cannot replace the current UserInfo response.
    assert!(!check(&app, &headers, &WRITE).await.unwrap());
    *profile.lock().unwrap() = json!({"sub": SUBJECT,"permissions":["workflow.approved"]});
    assert!(check(&app, &headers, &WRITE).await.unwrap());
    assert!(!check(&app, &headers, &READ).await.unwrap());
    token_claims["scope"] = json!("fixture:read");
    assert_eq!(
        check(&app, &bearer(&token_claims), &WRITE)
            .await
            .unwrap_err()
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        action_actor(&app, &headers, &M::POST, None)
            .await
            .err()
            .unwrap()
            .0,
        StatusCode::UNAUTHORIZED
    );
    expect(
        &app,
        M::PUT,
        PATH,
        &admin,
        edit(WRITE.id, 2, json!([])),
        200,
    )
    .await;
    assert!(!check(&app, &headers, &WRITE).await.unwrap());
    let create =
        |org| json!({"ownerType":"organization","orgId":org,"title":"Notice","body":"Meeting"});
    let mine = create("local");
    let thread_path = "/api/v1/threads";
    let proxy_for = |token: &str| {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
        headers.insert(
            "x-nyxid-identity-token",
            signed(&json!({
                "iss":ISSUER,"aud":ORIGIN,"sub":"administrator","exp":now()+60,"iat":now(),
                "jti":ObjectId::new().to_string(),"nyx_service_id":SERVICE,
            }))
            .parse()
            .unwrap(),
        );
        headers
    };
    let proxy = || proxy_for("agent-token");
    token_claims["scope"] = json!("fixture:discussion.create-thread");
    let creator = bearer(&token_claims);
    token_claims["scope"] = json!("fixture:discussion.moderate-comments");
    let moderator = bearer(&token_claims);
    expect(&app, M::POST, thread_path, &creator, mine.clone(), 403).await;

    let saved = expect(
        &app,
        M::PUT,
        PATH,
        &admin,
        json!({
            "organizationId":"local", "subject":"administrator","revision":3,
            "action":permissions::CREATE_THREAD.id, "roles":[], "serviceAccountSubjects":[SUBJECT],
        }),
        200,
    )
    .await;
    assert_eq!(saved["actions"][2]["roles"], json!([]));
    assert_eq!(saved["actions"][2]["agentRoles"], json!(["admin"]));
    expect(&app, M::POST, thread_path, &admin, mine.clone(), 403).await;
    expect(&app, M::POST, thread_path, &proxy(), mine.clone(), 201).await;
    expect(&app, M::POST, thread_path, &creator, create("other"), 403).await;
    expect(
        &app,
        M::POST,
        thread_path,
        &creator,
        json!({
            "ownerType":"personal","title":"Notice","body":"Meeting",
        }),
        403,
    )
    .await;
    let mut public = mine.clone();
    public["visibility"] = json!("public");
    expect(&app, M::POST, thread_path, &creator, public, 403).await;
    let new = expect(&app, M::POST, thread_path, &creator, mine, 201).await;
    assert_eq!(new["thread"]["author"]["subject"], SUBJECT);
    assert_eq!(new["thread"]["permissions"]["edit"], false);
    let foreign = expect(&app, M::POST, thread_path, &admin, create("other"), 201).await;
    let item = |row: &Value| format!("{thread_path}/{}", row["thread"]["id"].as_str().unwrap());
    let local_item = item(&new);
    let foreign_item = item(&foreign);
    expect(
        &app,
        M::PATCH,
        &local_item,
        &creator,
        json!({"title":"Changed"}),
        401,
    )
    .await;
    expect(
        &app,
        M::POST,
        &format!("{local_item}/comments"),
        &creator,
        json!({"body":"Reply"}),
        401,
    )
    .await;
    async fn add_reply(app: &App, admin: &HeaderMap, item: &str) -> String {
        let list = format!("{item}/comments");
        let comment = expect(
            app,
            M::POST,
            &list,
            admin,
            json!({"expectedVisibility":"internal","body":"Reply"}),
            201,
        )
        .await;
        format!("{list}/{}", comment["comment"]["id"].as_str().unwrap())
    }
    let first = add_reply(&app, &admin, &local_item).await;
    let second = add_reply(&app, &admin, &local_item).await;
    let outside = add_reply(&app, &admin, &foreign_item).await;
    expect(&app, M::DELETE, &first, &proxy(), Value::Null, 403).await;
    expect(&app, M::DELETE, &first, &moderator, Value::Null, 403).await;

    expect(&app, M::PUT,PATH,&admin,json!({
        "organizationId":"local", "subject":"administrator","revision":4,
        "action":permissions::MODERATE_COMMENTS.id,"agentRoles":["admin"],"serviceAccountSubjects":[SUBJECT],
    }),200).await;
    expect(&app, M::DELETE, &first, &creator, Value::Null, 403).await;
    expect(&app, M::DELETE, &outside, &moderator, Value::Null, 404).await;
    expect(&app, M::DELETE, &first, &proxy(), Value::Null, 204).await;
    expect(&app, M::DELETE, &second, &moderator, Value::Null, 204).await;
    expect(&app, M::PUT,PATH,&admin,json!({
        "organizationId":"local", "subject":"administrator","revision":5,
        "action":permissions::MODERATE_COMMENTS.id,"agentRoles":null,"serviceAccountSubjects":[],
    }),200).await;
    let revoked = add_reply(&app, &admin, &local_item).await;
    expect(&app, M::DELETE, &revoked, &proxy(), Value::Null, 403).await;
    expect(&app, M::DELETE, &revoked, &moderator, Value::Null, 403).await;
    let viewer = || proxy_for("viewer-token");
    expect(&app, M::POST, thread_path, &viewer(), create("local"), 403).await;
    expect(
        &app,
        M::PUT,
        PATH,
        &admin,
        json!({
            "organizationId":"local","subject":"administrator","revision":6,
            "action":permissions::CREATE_THREAD.id,"roles":["viewer"],"agentRoles":["viewer"],
        }),
        200,
    )
    .await;
    let created = expect(&app, M::POST, thread_path, &viewer(), create("local"), 201).await;
    assert_eq!(created["thread"]["permissions"]["changeVisibility"], false);
    assert_eq!(created["thread"]["permissions"]["edit"], false);
    assert_eq!(created["thread"]["permissions"]["comment"], false);
    let mut public = create("local");
    public["visibility"] = json!("public");
    expect(&app, M::POST, thread_path, &viewer(), public, 403).await;
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn organization_proxy_admin_changes_only_one_verified_service_account_grant() {
    use axum::extract::Path;

    const ACTION: permissions::Action =
        permissions::Action::legacy("fixture.publish", &["admin"], true);
    const OTHER_ACTION: permissions::Action =
        permissions::Action::legacy("fixture.review", &["admin"], true);
    const ORG: &str = "1094cd5a-824b-4bd2-a412-7dec27837752";
    const CUSTOM: &str = "687d98de-1795-4d59-a009-3250863ebedb";
    const PERSON: &str = "c22978dc-3e07-4261-9f09-37de3752d92a";
    const TARGET: &str = "2e8fd33f-d76d-46ef-86bb-fe79b7b598c5";
    const EXISTING: &str = "0705a6af-3cc5-44c4-8f39-3b334e590c1f";
    const FOREIGN: &str = "ad429e7a-8477-49ca-8505-5b90b9ed4256";
    const ISSUER: &str = "https://issuer.example";
    let profile = Arc::new(Mutex::new(("person", true)));
    let membership = Arc::new(Mutex::new(("admin", Value::Null)));
    let upstream = MockServer::start(
        Router::new()
            .route("/keys", get(jwks))
            .route("/oauth/userinfo", get(|headers: HeaderMap| async move {
                assert_eq!(headers["authorization"], "Bearer browser-token");
                Json(json!({"sub":PERSON}))
            }))
            .route("/api/v1/orgs/{org}/authorization", get(|Path(org): Path<String>, headers: HeaderMap| async move {
                assert_eq!(org, ORG);
                assert_eq!(headers["authorization"], "Bearer browser-token");
                Json(json!({"id":ORG,"your_role":"admin"}))
            }))
            .route("/api/v1/users/me", get({
                let profile = profile.clone();
                move |headers: HeaderMap| {
                    let (kind, active) = *profile.lock().unwrap();
                    async move {
                        assert!(headers["authorization"].to_str().unwrap().starts_with("Bearer ey"));
                        Json(json!({"id":PERSON,"user_type":kind,"is_active":active}))
                    }
                }
            }))
            .route("/api/v1/orgs/{org}/members/{subject}/authorization", get({
                let membership = membership.clone();
                move |Path((org, subject)): Path<(String, String)>, headers: HeaderMap| {
                    let (role, revoked_at) = membership.lock().unwrap().clone();
                    async move {
                        assert_eq!(org, ORG);
                        assert!(headers["authorization"].to_str().unwrap().starts_with("Bearer ey"));
                        if subject != PERSON {
                            return StatusCode::NOT_FOUND.into_response();
                        }
                        Json(json!({"user_id":PERSON,"role":role,"revoked_at":revoked_at})).into_response()
                    }
                }
            }))
            .route("/api/v1/admin/service-accounts/{subject}", get(|Path(subject): Path<String>, headers: HeaderMap| async move {
                assert_eq!(headers["authorization"], "Bearer browser-token");
                let owner = if subject == TARGET { ORG } else { FOREIGN };
                Json(json!({"id":subject,"owner_id":owner,"purpose":"general","is_active":true}))
            })),
    ).await;
    let mut env = settings();
    env.insert("NYXID_ORG_ID".into(), ORG.into());
    env.insert(
        "MONGODB_URI".into(),
        std::env::var("TEST_MONGODB_URI").unwrap(),
    );
    env.insert(
        "MONGODB_DATABASE".into(),
        format!("machine_grant_manager_{}", ObjectId::new()),
    );
    let action_path = |action: &permissions::Action, subject: &str| {
        format!(
            "/api/v1/admin/permissions/actions/{}/service-accounts/{subject}",
            action.id
        )
    };
    let path = action_path(&ACTION, TARGET);
    let mut disabled = Application::new(defaults(), &env).await.unwrap();
    Arc::get_mut(&mut disabled).unwrap().actions = &[&ACTION];
    expect(
        &disabled,
        M::GET,
        &path,
        &HeaderMap::new(),
        Value::Null,
        404,
    )
    .await;

    env.insert("NYXID_SERVICE_ID".into(), CUSTOM.into());
    env.insert("NYXID_JWT_ISSUER".into(), ISSUER.into());
    env.insert("NYXID_JWT_AUDIENCE".into(), ORIGIN.into());
    env.insert(
        "NYXID_JWKS_URL".into(),
        "https://issuer.example/keys".into(),
    );
    let mut app = Application::new(defaults(), &env).await.unwrap();
    let state = Arc::get_mut(&mut app).unwrap();
    state.actions = &[&ACTION, &OTHER_ACTION];
    state.org_base = upstream.url.clone();
    state
        .identity
        .test_key_url(upstream.url.join("keys").unwrap());
    let config = app.browser.as_ref().unwrap();
    assert!(config
        .provider
        .set(Provider {
            issuer: ISSUER.into(),
            authorization_endpoint: upstream.url.join("authorize").unwrap(),
            token_endpoint: upstream.url.join("token").unwrap(),
            jwks_uri: upstream.url.join("keys").unwrap(),
            introspection_endpoint: None,
        })
        .is_ok());
    let expires = now() + 600;
    app.store
        .grants()
        .await
        .unwrap()
        .insert_one(doc! {
            "_id":"grant", "subject":PERSON,
            "ciphertext":config.seal(&format!("grant:{PERSON}:grant"), "browser-token", expires),
            "expiresAt":DateTime::from_millis(expires as i64 * 1000),
        })
        .await
        .unwrap();
    app.store
        .db
        .collection::<mongodb::bson::Document>("organizationPermissions")
        .insert_one(doc! {
            "_id":ORG,
            "revision":1_i64,
            "overrides":[],
            "agent_key_grant_managers":{ (ACTION.id): [FOREIGN] },
            "service_accounts":{ (ACTION.id): [EXISTING], (OTHER_ACTION.id): [TARGET] },
        })
        .await
        .unwrap();

    let proof =
        |service: &str, subject: &str, delegated: &str, scope: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(
                "x-nyxid-identity-token",
                signed(&json!({
                    "iss":ISSUER,"aud":ORIGIN,"sub":subject,"exp":now()+60,"iat":now(),
                    "jti":ObjectId::new().to_string(),"nyx_service_id":service,
                }))
                .parse()
                .unwrap(),
            );
            headers.insert("x-nyxid-delegation-token",signed(&json!({
            "iss":ISSUER,"aud":ISSUER,"sub":delegated,"exp":now()+60,"iat":now(),
            "token_type":"access","delegated":true,"delegation_origin":"service","scope":scope,
        })).parse().unwrap());
            headers
        };
    let proxy = || proof(CUSTOM, PERSON, PERSON, "account:read");
    let mut bearer = HeaderMap::new();
    for token in [
        "nyx_raw_agent_key".to_owned(),
        signed(
            &json!({"iss":ISSUER,"aud":ISSUER,"sub":TARGET,"sa":true,"exp":expires,"token_type":"access"}),
        ),
    ] {
        bearer.insert("authorization", format!("Bearer {token}").parse().unwrap());
        expect(&app, M::GET, &path, &bearer, Value::Null, 401).await;
    }
    let mut missing = proxy();
    missing.remove("x-nyxid-delegation-token");
    expect(&app, M::GET, &path, &missing, Value::Null, 401).await;
    for (headers, status) in [
        (proof(FOREIGN, PERSON, PERSON, "account:read"), 401),
        (proof(CUSTOM, PERSON, PERSON, "account:read proxy"), 403),
        (proof(CUSTOM, ORG, ORG, "account:read"), 403),
        (proof(CUSTOM, PERSON, ORG, "account:read"), 403),
    ] {
        expect(&app, M::GET, &path, &headers, Value::Null, status).await;
    }
    for (kind, active) in [("org", true), ("person", false)] {
        *profile.lock().unwrap() = (kind, active);
        expect(&app, M::GET, &path, &proxy(), Value::Null, 403).await;
    }
    *profile.lock().unwrap() = ("person", true);
    for (role, revoked_at) in [
        ("member", Value::Null),
        ("admin", json!("2026-07-01T00:00:00Z")),
    ] {
        *membership.lock().unwrap() = (role, revoked_at);
        expect(&app, M::GET, &path, &proxy(), Value::Null, 403).await;
    }
    *membership.lock().unwrap() = ("admin", Value::Null);

    for route in PAPER_ADMIN_READS {
        *membership.lock().unwrap() = ("member", Value::Null);
        expect(&app, M::GET, route, &proxy(), Value::Null, 403).await;
        *membership.lock().unwrap() = ("admin", Value::Null);
        let mut unsigned = proxy();
        unsigned.remove("x-nyxid-delegation-token");
        expect(&app, M::GET, route, &unsigned, Value::Null, 401).await;
        let mismatch = proof(CUSTOM, PERSON, ORG, "account:read");
        expect(&app, M::GET, route, &mismatch, Value::Null, 403).await;
        let code = if route.ends_with("/presence") {
            503
        } else {
            200
        };
        let result = expect(&app, M::GET, route, &proxy(), Value::Null, code).await;
        if code == 503 {
            assert_eq!(result["error"], "presence_unavailable");
        } else if route.ends_with("/settings") {
            assert_eq!(result["approvalThreshold"], 3);
        } else {
            assert_eq!(result["subject"], PERSON);
        }
    }
    let backup_path = "/api/v1/admin/backups/catalog";
    let public_id = "L4H-20261209-120525-28C7-Backup";
    let problems = app.store.durable_collection(crate::store::PROBLEMS);
    let repo = doc! {"id":"123","installationId":"456","url":"https://github.com/example/topic"};
    let base = "a".repeat(40);
    let target = doc! {"id":"proposition","baselineSha":&base,"digest":VERIFIED_DIGEST};
    let oid = ObjectId::new();
    problems
        .insert_many([
            doc! {"_id":oid,"stage":"ready","problemId":public_id,"title":"Backup example",
            "repository":repo,"target":target,"publishedAt":DateTime::from_millis(0),
            "provisioning":{"privateField":"omit"}},
            doc! {"stage":"draft","title":"Private draft"},
        ])
        .await
        .unwrap();
    let mut receipt = doc! {"problemId":public_id,"repositoryId":"123","installationId":"456",
    "targetId":"proposition","targetDigest":VERIFIED_DIGEST,"baselineSha":&base,
    "runId":"1234","runAttempt":1_i64,"pullRequestNumber":"2","verdict":"proved",
    "proofSha":&base,"receiptEvidence":verified_receipt_fixture(),"privateField":"omit"};
    let records = app.store.durable_collection(crate::store::PROOF_RECORDS);
    records.insert_one(&receipt).await.unwrap();
    receipt.insert("repositoryId", "999");
    records.insert_one(&receipt).await.unwrap();

    *membership.lock().unwrap() = ("viewer", Value::Null);
    expect(&app, M::GET, backup_path, &proxy(), Value::Null, 403).await;
    *membership.lock().unwrap() = ("admin", Value::Null);
    let (status, headers, backup) = call(&app, M::GET, backup_path, proxy(), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(backup["organizationId"], ORG);
    let items = backup["records"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["problem"]["_id"]["$oid"], oid.to_hex());
    assert!(items[0]["problem"].get("provisioning").is_none());
    let evidence = items[0]["proofRecords"].as_array().unwrap();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0]["runAttempt"]["$numberLong"], "1");
    assert!(evidence[0].get("privateField").is_none());

    let reusable = proxy();
    assert_eq!(
        expect(&app, M::GET, &path, &reusable, Value::Null, 200).await,
        json!({"revision":1,"allowed":false})
    );
    expect(&app, M::GET, &path, &reusable, Value::Null, 401).await;
    expect(
        &app,
        M::PUT,
        &path,
        &proxy(),
        json!({"revision":1,"allowed":true}),
        403,
    )
    .await;

    let admin = browser(&app, PERSON, Some("grant".into()));
    let browser_policy = "/api/v1/admin/permissions";
    let register = |revision, account| {
        json!({
            "organizationId":ORG,"subject":PERSON,"revision":revision,"action":ACTION.id,
            "roles":["admin"],"proxyCondition":{"roles":["release"]},"verifiedServiceAccountSubjects":[account],
        })
    };
    expect(
        &app,
        M::PUT,
        browser_policy,
        &admin,
        register(1, FOREIGN),
        400,
    )
    .await;
    let configured = expect(
        &app,
        M::PUT,
        browser_policy,
        &admin,
        register(1, TARGET),
        200,
    )
    .await;
    assert_eq!(configured["revision"], 2);
    assert_eq!(
        configured["actions"][0]["serviceAccountSubjects"],
        json!([EXISTING])
    );
    assert_eq!(
        configured["actions"][0]["verifiedServiceAccountSubjects"],
        json!([TARGET])
    );

    for (previous, allowed, revision) in [(2, true, 3), (3, false, 4), (4, true, 5), (5, true, 5)] {
        assert_eq!(
            expect(
                &app,
                M::PUT,
                &path,
                &proxy(),
                json!({"revision":previous,"allowed":allowed}),
                200
            )
            .await,
            json!({"revision":revision,"allowed":allowed})
        );
        assert_eq!(
            expect(&app, M::GET, &path, &proxy(), Value::Null, 200).await,
            json!({"revision":revision,"allowed":allowed})
        );
    }
    expect(
        &app,
        M::PUT,
        &path,
        &proxy(),
        json!({"revision":2,"allowed":false}),
        409,
    )
    .await;
    for other in [
        action_path(&ACTION, EXISTING),
        action_path(&OTHER_ACTION, TARGET),
    ] {
        assert_eq!(
            expect(&app, M::GET, &other, &proxy(), Value::Null, 200).await,
            json!({"revision":5,"allowed":true})
        );
    }
    let unregistered = action_path(&ACTION, EXISTING);
    assert_eq!(
        expect(
            &app,
            M::PUT,
            &unregistered,
            &proxy(),
            json!({"revision":5,"allowed":false}),
            200
        )
        .await,
        json!({"revision":6,"allowed":false})
    );
    app.store.db.drop().await.unwrap();
}

#[path = "paper_community.rs"]
mod paper_community;

#[tokio::test]
async fn request_logs_correlate_each_response_using_only_safe_fields() {
    use std::io::{self, Write};
    use summer::tracing::instrument::WithSubscriber;

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);
    impl Write for Captured {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let app = Application::new(defaults(), &Settings::new())
        .await
        .unwrap();
    let service = router(app).await.unwrap();
    let output = Captured::default();
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(summer::tracing::Level::DEBUG)
        .with_writer(move || writer.clone())
        .finish();
    let mut env = settings();
    for (key, value) in [
        ("NYXID_JWT_ISSUER", "https://issuer.test"),
        ("NYXID_JWKS_URL", "https://issuer.test/keys"),
        ("NYXID_JWT_AUDIENCE", ORIGIN),
        ("NYXID_SERVICE_ID", "portal"),
    ] {
        env.insert(key.into(), value.into());
    }
    let configured_app = Application::new(defaults(), &env).await.unwrap();
    let session = browser(&configured_app, "private-person", None);
    let configured = router(configured_app).await.unwrap();
    let mut seen_ids = std::collections::HashSet::new();

    async {
        for (method, path, route, expected_method, status, level) in [
            (
                "GET",
                "/api/app?token=private-query",
                "/api/app",
                "GET",
                200,
                "INFO",
            ),
            ("GET", "/api/healthz", "/api/healthz", "GET", 200, "DEBUG"),
            ("GET", "/private-unknown", "unmatched", "GET", 404, "WARN"),
            (
                "PRIVATE-METHOD",
                "/api/v1/threads/private-thread",
                "/api/v1/threads/{thread}",
                "OTHER",
                405,
                "WARN",
            ),
            ("GET", "/api/v1/me", "/api/v1/me", "GET", 503, "ERROR"),
        ] {
            output.0.lock().unwrap().clear();
            let req = Request::builder()
                .method(method)
                .uri(path)
                .header("x-request-id", "private-forged-id")
                .header("authorization", "Bearer private-bearer")
                .header("cookie", "session=private-cookie")
                .body(Body::from("private-body"))
                .unwrap();
            let response = service.clone().oneshot(req).await.unwrap();
            assert_eq!(response.status().as_u16(), status);
            assert_eq!(response.headers()["cache-control"], "no-store");
            let id = response.headers()["x-request-id"].to_str().unwrap();
            assert_eq!(uuid::Uuid::parse_str(id).unwrap().get_version_num(), 4);
            assert!(seen_ids.insert(id.to_owned()));

            let bytes = output.0.lock().unwrap();
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(!text.to_lowercase().contains("private"), "{text}");
            let records: Vec<Value> = text
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .filter(|line| line["fields"]["event"] == "http_request")
                .collect();
            assert_eq!(records.len(), 1);
            let record = &records[0];
            assert!(record["timestamp"].is_string());
            assert_eq!(record["level"], level);
            let fields = &record["fields"];
            assert_eq!(fields["request_id"], id);
            assert_eq!(fields["method"], expected_method);
            assert_eq!(fields["route"], route);
            assert_eq!(fields["status"], status);
            assert!(fields["duration_ms"].is_u64());
            assert!(fields.get("identity_header_present").is_none());
            assert!(fields.get("delegation_header_present").is_none());
        }

        let inventory = json!({"title":"private-paper","paperIdentity":"private-identity",
            "sourceUrl":"private-source","sourceSha256":"private-hash","points":[]});
        let report = json!({"assignmentId":"private-assignment","paperId":"private-paper",
            "sourceSha256":null,"complete":false,"coverage":"private-material","checks":[]});
        for (method, path, identity, delegation, use_session, body, status, diagnostic) in [
            (
                "GET",
                "/api/v1/me",
                false,
                false,
                false,
                Value::Null,
                401,
                true,
            ),
            (
                "GET",
                "/api/v1/me",
                true,
                true,
                false,
                Value::Null,
                401,
                true,
            ),
            (
                "POST",
                "/api/v1/papers",
                true,
                false,
                false,
                inventory,
                401,
                true,
            ),
            (
                "POST",
                "/api/v1/papers/review-task",
                false,
                true,
                false,
                Value::Null,
                401,
                true,
            ),
            (
                "POST",
                "/api/v1/papers/reviews",
                false,
                false,
                true,
                report,
                403,
                true,
            ),
            (
                "GET",
                "/api/v1/account/agent-activity",
                true,
                true,
                false,
                Value::Null,
                401,
                false,
            ),
            (
                "GET",
                "/api/v1/papers/review-task",
                true,
                true,
                false,
                Value::Null,
                405,
                false,
            ),
        ] {
            output.0.lock().unwrap().clear();
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json");
            if identity {
                request = request.header(IDENTITY_HEADER, "private-identity-token");
            }
            if delegation {
                request = request.header(DELEGATION_HEADER, "private-delegation-token");
            }
            let mut request = request.body(Body::from(body.to_string())).unwrap();
            if use_session {
                request.headers_mut().extend(session.clone());
            }
            let response = configured.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status().as_u16(), status, "{method} {path}");
            let bytes = output.0.lock().unwrap();
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(!text.contains("private"), "{text}");
            let mut events = text
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .filter(|line| line["fields"]["event"] == "http_request");
            let record = events.next().unwrap();
            assert!(events.next().is_none());
            let fields = &record["fields"];
            assert_eq!(record["level"], "WARN");
            assert_eq!(
                fields["request_id"],
                response.headers()["x-request-id"].to_str().unwrap()
            );
            assert_eq!(fields["method"], method);
            assert_eq!(fields["route"], path);
            assert_eq!(fields["status"], status);
            assert_eq!(
                fields.get("identity_header_present"),
                diagnostic.then(|| json!(identity)).as_ref()
            );
            assert_eq!(
                fields.get("delegation_header_present"),
                diagnostic.then(|| json!(delegation)).as_ref()
            );
        }
    }
    .with_subscriber(subscriber)
    .await;
}

#[tokio::test]
async fn startup_failures_report_only_the_failed_operation() {
    let mut settings = Settings::from([(
        "APP_CONFIG_PATH".into(),
        "missing-config-with-private-marker.json".into(),
    )]);
    assert_eq!(load_application(&settings).await.err(), Some("read_config"));

    settings.insert(
        "APP_CONFIG_PATH".into(),
        concat!(env!("CARGO_MANIFEST_DIR"), "/../app.config.json").into(),
    );
    settings.insert("MONGODB_URI".into(), "private-connection-marker".into());
    assert_eq!(
        load_application(&settings).await.err(),
        Some("initialize_database")
    );
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn taxonomy_seeds_both_locales_and_reserves_options_across_categories() {
    use mongodb::bson::{doc, Document};

    let (env, db) = mongo_fixture().await;
    let app = Application::new(defaults(), &env).await.unwrap();
    let guest = HeaderMap::new();
    let paths = [
        "/api/v1/problems/tags?locale=en",
        "/api/v1/problems/tags?locale=zh",
    ];
    let (english, chinese) = tokio::join!(
        expect(&app, M::GET, paths[0], &guest, Value::Null, 200),
        expect(&app, M::GET, paths[1], &guest, Value::Null, 200),
    );
    for response in [english, chinese] {
        let options = response["tags"].as_array().unwrap();
        assert_eq!(options.len(), 15);
        let (mut forms, system): (Vec<_>, Vec<_>) =
            options.iter().partition(|tag| tag["category"] == "form");
        forms.sort_unstable_by_key(|tag| tag["key"].as_str().unwrap());
        assert_eq!(
            forms,
            [
                &json!({"category":"form","key":"conjecture","en":"Conjecture","zh":"猜想","problemCount":0}),
                &json!({"category":"form","key":"open-question","en":"Open question","zh":"开放问题","problemCount":0}),
                &json!({"category":"form","key":"proved-in-source","en":"Proved in the original source","zh":"原文已证","problemCount":0}),
            ]
        );
        assert!(system.iter().all(|tag| {
            matches!(
                tag["category"].as_str(),
                Some("status" | "background" | "contribution")
            ) && tag.get("problemCount").is_none()
        }));
    }

    let rows = db.collection::<Document>("proofProblems");
    let collections = (0..95)
        .map(|index| {
            doc! {"category":"collection",
            "key":format!("collection-{index:03}"), "en":format!("Collection {index:03}"),
            "zh":format!("专题 {index:03}")}
        })
        .collect::<Vec<_>>();
    for (index, tags) in collections.chunks(20).enumerate() {
        rows.insert_one(doc! {"stage":"ready", "title":"Collection fixture",
        "problemId":format!("L4H-20261212-12010{index}-ABCD-Collections"),
        "tags":tags, "tagKeyAliases":[]})
            .await
            .unwrap();
    }
    rows.insert_one(doc! {"stage":"ready", "title":"Specification fixture",
    "problemId":"L4H-20261212-120105-ABCD-Specification", "tagKeyAliases":[], "tags":[
        {"category":"subject", "key":"subject-extra", "en":"An extra subject", "zh":"补充学科"},
        {"category":"source", "key":"source-extra", "en":"An extra source", "zh":"补充来源"},
        {"category":"form", "key":"form-extra", "en":"An extra form", "zh":"补充形式"},
    ]})
    .await
    .unwrap();
    problems::refresh_taxonomy(&app).await.unwrap();

    for path in paths {
        let saturated = expect(&app, M::GET, path, &guest, Value::Null, 200).await;
        let options = saturated["tags"].as_array().unwrap();
        assert_eq!(options.len(), 100);
        for category in ["subject", "source", "form"] {
            assert!(options
                .iter()
                .any(|tag| tag["key"] == format!("{category}-extra")));
        }
        assert!(!options.iter().any(|tag| tag["key"] == "collection-094"));
        let selected = expect(
            &app,
            M::GET,
            &format!("{path}&tag.collection=collection-094"),
            &guest,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(selected["tags"][0]["key"], "collection-094");
        assert_eq!(selected["tags"].as_array().unwrap().len(), 100);
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn hot_and_taxonomy_refresh_leave_reads_and_votes_available() {
    use mongodb::bson::{doc, DateTime, Document};
    let (env, db) = mongo_fixture().await;
    let id = "L4H-20261202-120105-ABCD-VotedDuringRefresh";
    let settled = "L4H-20261202-120106-ABCD-SettledDuringRefresh";
    let catalog = db.collection::<Document>("proofProblems");
    catalog.insert_many([id, settled].map(|id| doc! {
        "problemId":id, "stage":"ready", "title":"Concurrent snapshot", "tags":[], "subjects":["Math"]
    })).await.unwrap();
    let app = Application::new(defaults(), &env).await.unwrap();
    let guest = HeaderMap::new();
    let path = format!("/api/v1/problems/{id}/vote");
    let hot = "/api/v1/problems/hot";
    let tags = "/api/v1/problems/tags";
    let subjects = "/api/v1/problems/subjects";
    let previous_tags = expect(&app, M::GET, tags, &guest, Value::Null, 200).await;
    let previous_subjects = expect(&app, M::GET, subjects, &guest, Value::Null, 200).await;
    assert_eq!(
        expect(&app, M::GET, hot, &guest, Value::Null, 200).await["problems"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let user = browser(&app, "voter-during-refresh", None);
    expect(&app, M::GET, &path, &user, Value::Null, 200).await;

    let (hot_gate, hot_read, finish_hot) = snapshots::HoldRefresh::new();
    let (taxonomy_gate, taxonomy_read, finish_taxonomy) = snapshots::HoldRefresh::new();
    app.hot_problems.ask(hot_gate).await.unwrap();
    app.catalog_taxonomy.ask(taxonomy_gate).await.unwrap();
    let next = next_snapshot_window(DateTime::now());
    let refresh = async {
        tokio::try_join!(
            app.hot_problems.ask(snapshots::RefreshAt(next)).send(),
            app.catalog_taxonomy.ask(snapshots::RefreshAt(next)).send()
        )
        .unwrap();
    };
    let check = async {
        tokio::try_join!(hot_read, taxonomy_read).unwrap();
        // Both MongoDB results are held. All 32 HTTP operations have to complete before either commit.
        let readers = futures_util::future::join_all((0..8).map(|_| async {
            let (h, t, s, _) = tokio::join!(
                expect(&app, M::GET, hot, &guest, Value::Null, 200),
                expect(&app, M::GET, tags, &guest, Value::Null, 200),
                expect(&app, M::GET, subjects, &guest, Value::Null, 200),
                expect(&app, M::PUT, &path, &user, Value::Null, 204),
            );
            assert_eq!(t, previous_tags);
            assert_eq!(s, previous_subjects);
            assert_eq!(h["problems"].as_array().unwrap().len(), 2);
        }));
        readers.await;
        app.hot_problems
            .ask(crate::votes::MarkResolved {
                problem_id: settled.into(),
            })
            .await
            .unwrap();
        finish_hot.send(()).unwrap();
        finish_taxonomy.send(()).unwrap();
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(refresh, check);
    })
    .await
    .expect("GET or PUT waited for an in-flight MongoDB snapshot");
    let hot = expect(&app, M::GET, hot, &guest, Value::Null, 200).await;
    let rows = hot["problems"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["problemId"], id);
    assert_eq!(rows[0]["voteCount"], 1);
    db.drop().await.unwrap();
}

/// Three independent routers accept new votes and idempotent replays while
/// anonymous readers stay on each replica and WS clients confirm the final counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn concurrent_votes_and_reads_converge_on_every_replica() {
    use crate::test_http::public_stats::{enable_redis, snapshot, visible, Replica};
    use futures_util::future::join_all;
    use mongodb::bson::{doc, Document};
    use tokio::time::{self, Duration, Instant};

    const WRITERS: usize = 12;
    const READERS: usize = 24;
    const HOT: &str = "/api/v1/problems/hot?locale=en";
    let rounds: usize = std::env::var("HOT_MIXED_ROUNDS").map_or(12, |s| s.parse().unwrap());
    assert!(rounds >= 12);
    let (mut env, db) = mongo_fixture().await;
    enable_redis(&mut env);
    let ids: Vec<_> = (0..WRITERS)
        .map(|i| format!("L4H-20261202-120105-ABCD-Load{i:04}"))
        .collect();
    db.collection::<Document>("proofProblems")
        .insert_many(ids.iter().map(|id| {
            doc! {
                "problemId": id, "stage": "ready", "title": "Published problem",
                "tags": [], "subjects": [], "references": []
            }
        }))
        .await
        .unwrap();
    let app = Application::new(defaults(), &env).await.unwrap();
    let replicas = join_all((0..3).map(|_| async {
        Replica::start(Application::new(defaults(), &env).await.unwrap()).await
    }))
    .await;
    let guest = &HeaderMap::new();
    let mut sockets = Vec::new();
    let vote = format!("/api/v1/problems/{}/vote", ids[0]);
    for replica in &replicas {
        // Each replica prepares historical evidence independently on the first detail vote read.
        // Keep migration and sustained vote visibility in separate measurement windows.
        replica
            .request(M::GET, &vote, guest, Value::Null, 200)
            .await;
        let hot = replica.request(M::GET, HOT, guest, Value::Null, 200).await;
        let rows = hot["problems"].as_array().unwrap();
        assert_eq!(rows.len(), WRITERS);
        assert!(rows.iter().all(|r| r["voteCount"] == 0));
        sockets.push(replica.subscribe("/api/v1/problems/hot/live").await);
    }

    let begin = Instant::now();
    let pace = || {
        let mut ticks = time::interval_at(begin, Duration::from_millis(125));
        ticks.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        ticks
    };
    let writers = join_all((0..WRITERS).map(|lane| {
        let ids = &ids;
        let replicas = &replicas;
        let app = &app;
        async move {
            let mut times = Vec::new();
            let mut ticks = pace();
            for round in 0..rounds {
                ticks.tick().await;
                let id = &ids[(lane + round) % ids.len()];
                let path = format!("/api/v1/problems/{id}/vote");
                let user = browser(app, &format!("mixed-{round}-{lane}"), None);
                let attempts = if round % 10 == 0 { 2 } else { 1 };
                for attempt in 0..attempts {
                    // A replay can reach a different writer from the first PUT.
                    let replica = &replicas[(lane + round + attempt) % replicas.len()];
                    let start = Instant::now();
                    replica
                        .request(M::PUT, &path, &user, Value::Null, 204)
                        .await;
                    times.push(start.elapsed().as_micros());
                }
            }
            times
        }
    }));
    let readers = join_all((0..READERS).map(|lane| {
        let replica = &replicas[lane % replicas.len()];
        async move {
            let mut ticks = pace();
            let mut previous = 0;
            let mut changed = 0;
            let mut times = Vec::new();
            for _ in 0..rounds {
                ticks.tick().await;
                let start = Instant::now();
                let reply = replica.request(M::GET, HOT, guest, Value::Null, 200).await;
                times.push(start.elapsed().as_micros());
                let rows = reply["problems"].as_array().unwrap();
                assert_eq!(rows.len(), WRITERS);
                assert!(rows.iter().all(|row| row["voted"] == false));
                let counts: Vec<_> = rows
                    .iter()
                    .map(|r| r["voteCount"].as_u64().unwrap())
                    .collect();
                assert!(counts.windows(2).all(|pair| pair[0] >= pair[1]));
                let total = counts.iter().sum::<u64>();
                assert!(total >= previous);
                changed += usize::from(total > previous);
                previous = total;
            }
            assert!(
                changed > 0,
                "replica did not refresh during sustained writes"
            );
            times
        }
    }));
    let (written, read) = tokio::join!(async { (writers.await, Instant::now()) }, readers);
    let (write_times, committed) = written;
    let elapsed = begin.elapsed();
    let catchup = join_all(sockets.iter_mut().map(|socket| {
        let ids = &ids;
        async move {
            snapshot(socket, |reply| {
                reply["problems"].as_array().is_some_and(|rows| {
                    ids.iter().all(|id| {
                        rows.iter()
                            .any(|row| row["problemId"] == *id && row["voteCount"] == rounds)
                    })
                })
            })
            .await;
        }
    }));
    visible(committed, "final vote -> three local actors", catchup).await;
    let ballots = db.collection::<Document>("proofProblemVotes");
    for id in &ids {
        assert_eq!(
            ballots
                .count_documents(doc! {"problemId": id})
                .await
                .unwrap(),
            rounds as u64
        );
    }
    let report = |groups: Vec<Vec<u128>>| {
        let mut times: Vec<_> = groups.into_iter().flatten().collect();
        times.sort_unstable();
        let quantiles = [50, 95, 99].map(|p| times[(times.len() * p).div_ceil(100) - 1]);
        json!({"requests":times.len(),"rps":times.len() as f64 / elapsed.as_secs_f64(),"p50_p95_p99_us":quantiles})
    };
    eprintln!(
        "public_stats_mixed {}",
        json!({
            "rounds":rounds,"writerClients":WRITERS,"readerClients":READERS,"seconds":elapsed.as_secs_f64(),
            "voters":rounds * WRITERS,"replicas":replicas.len(),"writes":report(write_times),"reads":report(read)
        })
    );
    for socket in &mut sockets {
        socket.close(None).await.unwrap();
    }
    join_all(replicas.into_iter().map(Replica::stop)).await;
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn shared_snapshot_failure_reaches_remote_and_reconnecting_readers_then_recovers() {
    use crate::live::tests::{frame, Client};
    use crate::stats_redis::FeedKind;
    use crate::test_http::public_stats::{enable_redis, snapshot, Replica};
    use mongodb::bson::{doc, Document};
    use tokio::time::{timeout, Duration};

    async fn failed(socket: &mut Client, mut retained: Value) -> Value {
        loop {
            let next = frame(socket).await;
            if next == json!({"type":"unavailable"}) {
                return retained;
            }
            assert!(next["updatedAt"].is_string());
            retained = next;
        }
    }

    let (mut env, db) = mongo_fixture().await;
    enable_redis(&mut env);
    let catalog = db.collection::<Document>("proofProblems");
    let problem = |id: &str| doc! {"problemId":id, "stage":"ready","title":"Test", "tags":[]};
    let first = "L4H-20261207-120000-ABCD-Arithmetic";
    catalog.insert_one(problem(first)).await.unwrap();
    let writer = Application::new(defaults(), &env).await.unwrap();
    let (a, b) = tokio::join!(Replica::start(writer.clone()), async {
        Replica::start(Application::new(defaults(), &env).await.unwrap()).await
    });
    let ledger = "/api/v1/problems/overview/live";
    let honors = "/api/v1/leaderboard/live";
    let (mut al, mut ah, mut bl, mut bh) = tokio::join!(
        a.subscribe(ledger),
        a.subscribe(honors),
        b.subscribe(ledger),
        b.subscribe(honors)
    );
    let published = |v: &Value| v["updatedAt"].is_string();
    let (l1, h1, l2, h2) = timeout(Duration::from_secs(10), async {
        tokio::join!(
            snapshot(&mut al, published),
            snapshot(&mut ah, published),
            snapshot(&mut bl, published),
            snapshot(&mut bh, published)
        )
    })
    .await
    .unwrap();

    // Only the random fixture database changes. All production catalog reads through
    // this MongoDB view fail; the previously published materialized result remains.
    catalog.drop().await.unwrap();
    db.collection::<Document>("badSource")
        .insert_one(doc! {"broken":123})
        .await
        .unwrap();
    db.run_command(doc! {"create":"proofProblems", "viewOn":"badSource",
    "pipeline":[{"$replaceWith":"$broken"}]})
        .await
        .unwrap();
    tokio::join!(
        writer.public_stats.changed(FeedKind::Honors),
        writer.public_stats.changed(FeedKind::Ledger)
    );
    let (l1, h1, l2, h2) = tokio::join!(
        failed(&mut al, l1),
        failed(&mut ah, h1),
        failed(&mut bl, l2),
        failed(&mut bh, h2)
    );
    assert_eq!(l1, l2);
    assert_eq!(h1, h2);
    assert_eq!(l1["totalProblems"], 1);

    let c = Replica::start(Application::new(defaults(), &env).await.unwrap()).await;
    let (mut cl, mut ch) = tokio::join!(c.subscribe(ledger), c.subscribe(honors));
    let (previous_ledger, previous_board) =
        tokio::join!(snapshot(&mut cl, published), snapshot(&mut ch, published));
    assert_eq!(previous_ledger, l2);
    assert_eq!(previous_board, h2);
    let (retained_l, retained_h) = tokio::join!(
        failed(&mut cl, previous_ledger),
        failed(&mut ch, previous_board)
    );
    assert_eq!(retained_l, l2);
    assert_eq!(retained_h, h2);

    catalog.drop().await.unwrap();
    catalog
        .insert_many([problem(first), problem("L4H-20261207-120001-ABCD-Geometry")])
        .await
        .unwrap();
    let recovered_ledger = |v: &Value| v["totalProblems"] == 2;
    let recovered_board = |v: &Value| published(v) && v["updatedAt"] != h1["updatedAt"];
    timeout(Duration::from_secs(50), async {
        tokio::join!(
            snapshot(&mut al, recovered_ledger),
            snapshot(&mut bl, recovered_ledger),
            snapshot(&mut cl, recovered_ledger),
            snapshot(&mut ah, recovered_board),
            snapshot(&mut bh, recovered_board),
            snapshot(&mut ch, recovered_board)
        );
    })
    .await
    .expect("the production retry should replace the failed state on every replica");
    for mut socket in [al, ah, bl, bh, cl, ch] {
        socket.close(None).await.unwrap();
    }
    tokio::join!(a.stop(), b.stop(), c.stop());
    db.drop().await.unwrap();
}
