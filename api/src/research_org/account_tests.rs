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
    assert_eq!(policy::visibility(false, true, true), (false, false));
    assert_eq!(policy::visibility(true, false, true), (false, true));
    assert_eq!(policy::visibility(true, true, false), (true, false));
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
    let profile = json!({"version":0,"published":true,"listed":true,
        "discoverable":false,"website":"","description":""});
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

#[test]
fn public_profile_text_and_links_are_bounded_and_credential_free() {
    for rejected in [
        "javascript:alert(1)",
        "http://example.org",
        "https:example.org",
        "https:///example.org",
        "https://@example.org",
        "https://a@example.org",
        "https://:p@example.org",
        "https://example.org/path with space",
        "https://exa\nmple.org",
        "https://example.org/path\u{7f}",
        "https://example.org\\fake",
        "https://example.org/path\u{202e}",
    ] {
        assert_eq!(safe_https(rejected), None, "{rejected:?}");
    }
    for valid in [
        "https://example.org",
        "https://example.org/@team?name=a%20b",
        "HTTPS://example.org:8443/",
    ] {
        assert_eq!(safe_https(valid), Some(valid));
    }
    let prefix = "https://example.org/";
    let limit = format!("{prefix}{}", "x".repeat(2048 - prefix.len()));
    assert_eq!(safe_https(&limit), Some(limit.as_str()));
    assert_eq!(safe_https(&(limit + "x")), None);
    assert!(description(&"研".repeat(500)).is_ok());
    assert!(description(&"研".repeat(501)).is_err());
    assert!(description("a\nb").is_err());
    assert!(description("a\u{2028}b").is_err());
    assert!(description("a\u{0}b").is_err());
    assert_eq!(description("  ").unwrap(), "");
    assert_eq!(description(" Research ").unwrap(), "Research");
}

#[test]
fn directory_access_is_never_derived_from_existing_visibility() {
    let original: Profile = mongodb::bson::deserialize_from_document(doc! {
        "_id":"profile", "organizationId":"team", "published":true, "listed":true, "version":8_i64
    })
    .unwrap();
    assert!(original.published && original.listed);
    assert!(!original.discoverable);
    assert_eq!(original.description, "");
    assert_eq!(original.website, "");
    assert!(serde_json::from_value::<ProfileUpdate>(json!({
        "version":8,"published":true,"listed":true,"discoverable":true,"description":"",
        "website":"","avatarUrl":"https://example.org/override"
    }))
    .is_err());
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn organization_settings_race_clear_and_survive_provider_failure() {
    use crate::test_http::call;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    const PROFILE: &str = "/api/v1/account/research-organizations/org";
    let (env, db) = mongo_fixture().await;
    let mut app = Application::new(defaults(), &env).await.unwrap();
    let fail = Arc::new(AtomicBool::new(false));
    let failing = fail.clone();
    let nyxid = Router::new()
        .route("/oauth/userinfo",get(||async { Json(json!({"sub":"receipt-reviewer"})) }))
        .route("/api/v1/orgs",get(||async { Json(json!({"orgs":[
            {"id":"org","display_name":"Research","your_role":"admin","avatar_url":"https://example.org/avatar"},
            {"id":"second","display_name":"Other","your_role":"member","avatar_url":"https://bob@example.org/avatar"}
        ]})) }))
        .route("/api/v1/orgs/org/members/receipt-reviewer/authorization",get(move || {
            let down = failing.load(Ordering::SeqCst);
            async move {
                if down { return Err(StatusCode::SERVICE_UNAVAILABLE); }
                Ok(Json(json!({"membership_id":"member","user_id":"receipt-reviewer",
                    "role":"admin","created_at":"2026-01-01T00:00:00Z","revoked_at":null})))
            }
        }));
    let server = MockServer::start(nyxid).await;
    Arc::get_mut(&mut app).unwrap().org_base = server.url.clone();
    let headers = proof_reviewer(&app).await;
    let profiles = db.collection::<Document>(PROFILES);
    let update = json!({"version":7,"published":true,"listed":false,"discoverable":true,
        "website":"https://example.org","description":" Research team "});
    expect(&app, Method::PUT, PROFILE, &headers, update.clone(), 409).await;
    assert!(profiles.find_one(doc! {}).await.unwrap().is_none());
    let legacy = doc! {"_id":"cafecafecafecafecafecafe","organizationId":"org",
    "issuer":"https://issuer.test","name":"Team","version":7_i64,"published":true,"listed":true};
    profiles.insert_one(legacy.clone()).await.unwrap();
    let read = || expect(&app, Method::GET, PATH, &headers, Value::Null, 200);
    let existing = read().await;
    assert_eq!(existing["organizations"][0]["discoverable"], false);
    assert_eq!(existing["organizations"][0]["listed"], true);
    assert_eq!(existing["organizations"][1]["avatarUrl"], "");
    let mut invalid = update.clone();
    invalid["website"] = json!("https://user:secret@example.org");
    expect(&app, Method::PUT, PROFILE, &headers, invalid, 400).await;
    fail.store(true, Ordering::SeqCst);
    expect(&app, Method::PUT, PROFILE, &headers, update.clone(), 503).await;
    assert_eq!(profiles.find_one(doc! {}).await.unwrap().unwrap(), legacy);
    fail.store(false, Ordering::SeqCst);
    let write = || call(&app, Method::PUT, PROFILE, headers.clone(), update.clone());
    let (a, b) = tokio::join!(write(), write());
    let mut statuses = [a.0.as_u16(), b.0.as_u16()];
    statuses.sort();
    assert_eq!(statuses, [204, 409]);
    let changed = read().await;
    let org = &changed["organizations"][0];
    assert_eq!(org["discoverable"], true);
    assert_eq!(org["listed"], false);
    assert_eq!(org["description"], "Research team");
    assert_eq!(org["website"], "https://example.org");
    assert_eq!(org["version"], 8);
    let saved = profiles.find_one(doc! {}).await.unwrap().unwrap();
    assert_eq!(
        saved.get_str("avatarUrl").unwrap(),
        "https://example.org/avatar"
    );
    assert_eq!(saved.get_str("name").unwrap(), "Research");
    let clear = json!({"version":8,"published":false,"listed":true,"discoverable":true,
        "website":"","description":""});
    expect(&app, Method::PUT, PROFILE, &headers, clear, 204).await;
    let cleared = read().await;
    let org = &cleared["organizations"][0];
    for key in ["published", "listed", "discoverable"] {
        assert_eq!(org[key], false);
    }
    for key in ["description", "website"] {
        assert_eq!(org[key], "");
    }
    db.drop().await.unwrap();
}
