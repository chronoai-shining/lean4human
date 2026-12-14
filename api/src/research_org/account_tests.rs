use super::*;
use crate::{
    auth::tests::{browser, defaults, mongo_fixture, proof_reviewer, settings, MockServer},
    test_http::expect,
    Application,
};
use serde_json::json;

fn term() -> Term {
    Term {
        id: "first".into(),
        public_id: "profile".into(),
        organization_id: "org".into(),
        name: "Team".into(),
        membership_id: "membership".into(),
        joined_at: "2026-01-01T00:00:00Z".into(),
        github_id: Some("42".into()),
        binding_id: Some(ObjectId::new()),
        start: DateTime::from_millis(5),
        confirmed_through: DateTime::from_millis(10),
        end: None,
        shared: true,
    }
}

#[test]
fn membership_requires_the_exact_active_person_and_admin_for_publication() {
    let mut evidence = json!({
        "user_id":"user", "membership_id":"row", "role":"member",
        "created_at":"2026-01-01T00:00:00Z", "revoked_at":null
    });
    assert!(member(&evidence, "user", false).is_ok());
    assert!(member(&evidence, "another", false).is_err());
    assert!(member(&evidence, "user", true).is_err());
    evidence["role"] = json!("admin");
    assert!(member(&evidence, "user", true).is_ok());
    evidence["revoked_at"] = json!("2026-01-01T00:00:10Z");
    assert!(member(&evidence, "user", true).is_err());
    evidence.as_object_mut().unwrap().remove("revoked_at");
    assert!(member(&evidence, "user", false).is_err());
}

#[test]
fn rejoining_or_relinking_cannot_extend_the_same_interval() {
    let first = term();
    let mut binding = github::Binding {
        id: first.binding_id.unwrap(),
        github_id: "42".into(),
    };
    let mut evidence = Membership {
        id: &first.membership_id,
        joined: &first.joined_at,
    };
    assert!(first.matches(&evidence, Some(&binding)));
    evidence.joined = "2026-01-02T00:00:00Z";
    assert!(!first.matches(&evidence, Some(&binding)));
    evidence.joined = &first.joined_at;
    binding.id = ObjectId::new();
    assert!(!first.matches(&evidence, Some(&binding)));
    assert!(!first.matches(&evidence, None));
}

#[test]
fn changing_organization_preserves_history_until_explicit_withdrawal() {
    let mut ledger = Ledger {
        version: 2,
        terms: vec![term()],
    };
    let mut second = term();
    second.id = "next".into();
    second.organization_id = "another".into();
    second.start = DateTime::from_millis(20);
    second.confirmed_through = second.start;
    ledger.change(Some(second), DateTime::from_millis(20), false);
    assert_eq!(ledger.terms[0].end, Some(DateTime::from_millis(20)));
    assert_eq!(ledger.terms[0].confirmed_through, DateTime::from_millis(10));
    assert!(ledger.terms[0].shared);
    assert_eq!(ledger.current().unwrap().id, "next");
    ledger.change(None, DateTime::from_millis(24), true);
    assert!(ledger.current().is_none());
    assert!(!ledger.terms.iter().any(|t| t.shared));
}

#[test]
fn invalid_visibility_and_version_combinations_are_rejected() {
    assert_eq!(policy::next_version(0, 0), Some(1));
    assert_eq!(policy::next_version(2, 1), None);
    assert_eq!(policy::next_version(i64::MAX, i64::MAX), None);
    assert!(policy::valid_profile(false, false));
    assert!(!policy::valid_profile(false, true));
    assert!(!policy::valid_selection(false, true, false));
    assert!(!policy::valid_selection(true, true, true));
    assert!(policy::valid_selection(false, false, true));
}

const PATH: &str = "/api/v1/account/research-affiliation";

#[tokio::test]
async fn private_routes_check_session_origin_and_expected_subject_before_storage() {
    let app = Application::new(defaults(), &settings()).await.unwrap();
    expect(&app, Method::GET, PATH, &HeaderMap::new(), Value::Null, 401).await;
    let input = json!({"organizationId":null, "version":0,"share":false,"revokeHistory":true});
    let mut headers = browser(&app, "alice", None);
    headers.insert("x-chrono-expected-subject", "bob".parse().unwrap());
    expect(&app, Method::PUT, PATH, &headers, input.clone(), 409).await;
    headers.remove("x-chrono-expected-subject");
    headers.insert("origin", "https://elsewhere.example".parse().unwrap());
    expect(&app, Method::PUT, PATH, &headers, input, 403).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn affiliation_changes_require_membership_and_allow_offline_withdrawal() {
    let (env, db) = mongo_fixture().await;
    let mut app = Application::new(defaults(), &env).await.unwrap();
    let nyxid = Router::new()
        .route(
            "/oauth/userinfo",
            get(|| async { Json(json!({"sub":"receipt-reviewer"})) }),
        )
        .route(
            "/api/v1/orgs",
            get(|| async {
                Json(json!({"orgs":[
                    {"id":"org","slug":"Team","your_role":"admin"},
                    {"id":"other","slug":"Other","your_role":"admin"}
                ]}))
            }),
        )
        .route(
            "/api/v1/orgs/{org}/members/receipt-reviewer/authorization",
            get(|Path(org): Path<String>| async move {
                Json(json!({"membership_id":org,"user_id":"receipt-reviewer",
                "role":if org=="org" {"admin"} else {"member"},
                "created_at":"2026-01-01T00:00:00Z","revoked_at":null}))
            }),
        );
    let server = MockServer::start(nyxid).await;
    std::sync::Arc::get_mut(&mut app).unwrap().org_base = server.url.clone();
    let headers = proof_reviewer(&app).await;
    let write = |org: &str, version: i64, share: bool| json!({"organizationId":org,"version":version,"share":share,"revokeHistory":false});
    expect(
        &app,
        Method::PUT,
        PATH,
        &headers,
        write("absent", 0, false),
        403,
    )
    .await;
    expect(
        &app,
        Method::PUT,
        PATH,
        &headers,
        write("org", 0, false),
        204,
    )
    .await;
    expect(
        &app,
        Method::PUT,
        PATH,
        &headers,
        write("org", 0, false),
        409,
    )
    .await;
    expect(
        &app,
        Method::PUT,
        PATH,
        &headers,
        write("org", 1, true),
        400,
    )
    .await;
    let profile = json!({"version":0,"published":true,"listed":true});
    expect(
        &app,
        Method::PUT,
        "/api/v1/account/research-organizations/other",
        &headers,
        profile.clone(),
        403,
    )
    .await;
    expect(
        &app,
        Method::PUT,
        "/api/v1/account/research-organizations/org",
        &headers,
        profile,
        204,
    )
    .await;
    let bindings = db.collection::<Document>("githubIdentities");
    let link = doc! {"issuer":"https://issuer.test","subject":"receipt-reviewer","githubId":"42","login":"sample"};
    bindings.insert_one(link.clone()).await.unwrap();
    expect(
        &app,
        Method::PUT,
        PATH,
        &headers,
        write("org", 1, true),
        204,
    )
    .await;
    let viewed = expect(&app, Method::GET, PATH, &headers, Value::Null, 200).await;
    assert_eq!(viewed["share"], true);
    assert_eq!(viewed["organizations"][0]["listed"], true);
    bindings.delete_one(doc! {}).await.unwrap();
    bindings.insert_one(link).await.unwrap();
    let relinked = expect(&app, Method::GET, PATH, &headers, Value::Null, 200).await;
    assert_eq!(relinked["share"], false);
    assert_eq!(relinked["hasShared"], true);
    expect(
        &app,
        Method::PUT,
        PATH,
        &headers,
        write("other", 2, true),
        204,
    )
    .await;
    let offline = browser(&app, "receipt-reviewer", None);
    let before = expect(&app, Method::GET, PATH, &offline, Value::Null, 200).await;
    assert_eq!(before["organizationsUnavailable"], true);
    assert_eq!(before["organizationId"], "other");
    expect(
        &app,
        Method::PUT,
        PATH,
        &offline,
        json!({"version":3,"organizationId":null,"share":false,"revokeHistory":true}),
        204,
    )
    .await;
    let after = expect(&app, Method::GET, PATH, &offline, Value::Null, 200).await;
    assert_eq!(after["hasShared"], false);
    assert_eq!(after["organizationId"], Value::Null);
    db.drop().await.unwrap();
}
