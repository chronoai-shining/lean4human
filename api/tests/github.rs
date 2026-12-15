use super::*;
use crate::github::GrantFailure;
use crate::test_http::{call, expect};
use mongodb::bson::{doc, DateTime, Document};

const IDENTITY: &str = "/api/auth/github/identity";
const STOP: &str = "/api/auth/github/delegation";
const START: &str = "/api/auth/github/start?lang=zh&delegate=true&renew=true";
const CALLBACK: &str = "/api/auth/github/callback";
const CONTRIBUTIONS: &str = "/api/v1/account/contributions";
const LEADERBOARD: &str = "/api/v1/leaderboard";

#[tokio::test]
async fn contributions_require_the_verified_browser_principal() {
    let app = Application::new(defaults(), &settings()).await.unwrap();
    let empty = HeaderMap::new();
    expect(&app, M::GET, CONTRIBUTIONS, &empty, Value::Null, 401).await;
    let mut session = browser(&app, "ada", None);
    for query in [
        "cursor=0:42",
        "cursor=1:18446744073709551616",
        "githubId=42",
        "cursor=1:2&cursor=1:3",
    ] {
        assert_eq!(
            expect(
                &app,
                M::GET,
                &format!("{CONTRIBUTIONS}?{query}"),
                &session,
                Value::Null,
                400
            )
            .await["error"],
            "invalid_contribution_cursor"
        );
    }
    assert_eq!(
        expect(
            &app,
            M::GET,
            &format!("{CONTRIBUTIONS}?locale=unknown"),
            &session,
            Value::Null,
            400
        )
        .await["error"],
        "invalid_problem_locale"
    );
    session.insert("x-chrono-expected-subject", "other".parse().unwrap());
    expect(&app, M::GET, CONTRIBUTIONS, &session, Value::Null, 409).await;
    session.insert("x-nyxid-identity-token", "proxy-token".parse().unwrap());
    expect(&app, M::GET, CONTRIBUTIONS, &session, Value::Null, 401).await;

    let spec = expect(&app, M::GET, "/api/openapi.json", &empty, Value::Null, 200).await;
    assert_eq!(
        spec["paths"][CONTRIBUTIONS]["get"]["security"],
        json!([{"BrowserSession": []}])
    );
    let discovery = expect(
        &app,
        M::GET,
        "/api/nyxid/openapi.json",
        &empty,
        Value::Null,
        200,
    )
    .await;
    assert!(discovery["paths"].get(CONTRIBUTIONS).is_none());
    assert!(
        discovery["paths"][LEADERBOARD]["get"]["responses"]["200"]["content"]["application/json"]
            ["schema"]
            .is_object()
    );
}

#[tokio::test]
async fn github_browser_authorization_boundaries() {
    let app = Application::new(defaults(), &settings()).await.unwrap();
    let mut session = browser(&app, "ada", None);
    let empty = HeaderMap::new();
    expect(&app, M::GET, IDENTITY, &empty, Value::Null, 401).await;
    expect(&app, M::POST, START, &empty, Value::Null, 401).await;
    expect(&app, M::DELETE, IDENTITY, &empty, Value::Null, 401).await;
    expect(&app, M::DELETE, STOP, &empty, Value::Null, 401).await;
    assert_eq!(
        expect(&app, M::POST, START, &session, Value::Null, 503).await["error"],
        "github_binding_unavailable"
    );
    session.insert("origin", "https://other.test".parse().unwrap());
    expect(&app, M::POST, START, &session, Value::Null, 403).await;
    expect(&app, M::DELETE, IDENTITY, &session, Value::Null, 403).await;
    expect(&app, M::DELETE, STOP, &session, Value::Null, 403).await;
    session.insert("x-chrono-expected-subject", "other".parse().unwrap());
    expect(&app, M::DELETE, IDENTITY, &session, Value::Null, 409).await;
    expect(&app, M::DELETE, STOP, &session, Value::Null, 409).await;
    session.insert("authorization", "Bearer invalid".parse().unwrap());
    expect(&app, M::GET, IDENTITY, &session, Value::Null, 401).await;
    expect(&app, M::HEAD, CALLBACK, &empty, Value::Null, 405).await;

    let spec = expect(&app, M::GET, "/api/openapi.json", &empty, Value::Null, 200).await;
    let discovery = expect(
        &app,
        M::GET,
        "/api/nyxid/openapi.json",
        &empty,
        Value::Null,
        200,
    )
    .await;
    for (path, method) in [
        (IDENTITY, "get"),
        (IDENTITY, "delete"),
        (STOP, "delete"),
        ("/api/auth/github/start", "post"),
        (CALLBACK, "get"),
    ] {
        assert_eq!(
            spec["paths"][path][method]["security"],
            json!([{"BrowserSession": []}])
        );
        assert!(discovery["paths"].get(path).is_none());
    }
    assert!(spec["components"]["schemas"]["GitHubIdentity"]["properties"]["githubId"].is_object());
    let start = &spec["paths"]["/api/auth/github/start"]["post"];
    assert!(start["responses"]["400"].is_object());
    for name in ["delegate", "renew"] {
        assert!(start["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == name && p["required"] == true));
    }

    let b = app.browser.as_ref().unwrap();
    let old_cookie = b.seal(
        "session",
        json!({"user": {"subject":"ada","name":null}, "grant":null}),
        now() + 600,
    );
    let mut legacy = browser(&app, "ada", None);
    legacy.insert(
        "cookie",
        format!("__Host-chrono-session={old_cookie}")
            .parse()
            .unwrap(),
    );
    assert_eq!(
        expect(
            &app,
            M::GET,
            "/api/auth/nyxid/session",
            &legacy,
            Value::Null,
            200
        )
        .await["user"]["subject"],
        "ada"
    );
    assert_eq!(
        expect(&app, M::GET, IDENTITY, &legacy, Value::Null, 401).await["error"],
        "reauthentication_required"
    );
}

#[derive(Default)]
struct ProviderCalls {
    challenges: Mutex<HashMap<String, String>>,
    exchanged: std::sync::atomic::AtomicUsize,
    redirected: std::sync::atomic::AtomicUsize,
    checks: std::sync::atomic::AtomicUsize,
    refreshes: Mutex<Vec<String>>,
    claimed: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

async fn github_app() -> (App, MockServer, Arc<ProviderCalls>) {
    use std::sync::atomic::Ordering::SeqCst;

    let calls = Arc::new(ProviderCalls::default());
    let provider = MockServer::start(
        Router::new().route("/login/oauth/access_token", post({
            let calls = calls.clone();
            move |headers: HeaderMap, Form(form): Form<HashMap<String, String>>| {
                let calls = calls.clone();
                async move {
                    assert_eq!(headers["accept"], "application/json");
                    assert_eq!(form["client_id"], "github-app-client");
                    assert_eq!(form["client_secret"], "github-app-test-secret");
                    if let Some(refresh) = form.get("refresh_token") {
                        assert_eq!(form.len(), 4);
                        assert_eq!(form["grant_type"], "refresh_token");
                        calls.refreshes.lock().unwrap().push(refresh.clone());
                        let id = refresh.strip_prefix("refresh-").unwrap();
                        if id.starts_with("block") {
                            calls.claimed.notify_one();
                            calls.resume.notified().await;
                        }
                        return match id {
                            "rejected" => Json(json!({"error":"bad_refresh_token"})).into_response(),
                            "interrupted" => (StatusCode::BAD_GATEWAY, "upstream lost").into_response(),
                            "unrotated" => Json(json!({"access_token":"fixture-new","token_type":"bearer","expires_in":28800,"refresh_token":refresh,"refresh_token_expires_in":15897600})).into_response(),
                            _ => Json(json!({
                                "access_token": if id == "wrong-user" { "fixture-other-account".to_owned() } else { format!("fixture-next-{id}") },
                                "token_type":"bearer","expires_in":28800,
                                "refresh_token":format!("refresh-next-{id}"),"refresh_token_expires_in":15897600
                            })).into_response(),
                        };
                    }
                    let code = &form["code"];
                    calls.exchanged.fetch_add(1, SeqCst);
                    assert_eq!(form["redirect_uri"], format!("{ORIGIN}{CALLBACK}"));
                    let expected = calls.challenges.lock().unwrap().remove(code).unwrap();
                    assert_eq!(sha256(&form["code_verifier"]), expected);
                    if code == "denied-token" {
                        return (StatusCode::FORBIDDEN, [("x-github-request-id", "ABCD:1100")], Json(json!({"message":"Bad credentials"}))).into_response();
                    }
                    let mut token = json!({"token_type":"bearer", "access_token":format!("fixture-{code}"), "expires_in":28800});
                    if code == "zero" {
                        token["expires_in"] = json!(0);
                    }
                    if code != "no-refresh" {
                        token["refresh_token"] = json!(format!("refresh-{code}"));
                        if code != "no-refresh-ttl" {
                            token["refresh_token_expires_in"] = json!(15897600);
                        }
                    }
                    let token = Json(token);
                    if code == "redirect-token" {
                        return (StatusCode::TEMPORARY_REDIRECT, [("location", "/redirected")], token).into_response();
                    }
                    token.into_response()
                }
            }
        }))
        .route("/applications/github-app-client/token", post({
            let calls = calls.clone();
            move |headers: HeaderMap, axum::Json(body): axum::Json<Value>| {
                let calls = calls.clone();
                async move {
                    assert!(headers["authorization"].to_str().unwrap().starts_with("Basic "));
                    calls.checks.fetch_add(1, SeqCst);
                    match body["access_token"].as_str().unwrap() {
                        "fixture-revoked" => StatusCode::NOT_FOUND,
                        "fixture-check-failed" => StatusCode::SERVICE_UNAVAILABLE,
                        "fixture-rename" => StatusCode::OK,
                        _ => panic!("unexpected token check"),
                    }
                }
            }
        }))
        .route("/user", get(|headers: HeaderMap| async move {
            assert_eq!(headers["user-agent"], "lean4human");
            assert_eq!(headers["accept"], "application/vnd.github+json");
            let token = headers["authorization"].to_str().unwrap();
            let code = token.strip_prefix("Bearer fixture-").unwrap();
            if code == "denied-user" {
                return (StatusCode::FORBIDDEN, [("x-github-request-id", "ABCD:2200")], Json(json!({"message":"Resource not accessible by integration"}))).into_response();
            }
            if code == "non-numeric-id" {
                return Json(json!({"id":"9007199254740993", "login":"wrong-id-type"})).into_response();
            }
            let id = if code == "other-account" { 777 } else { 9_007_199_254_740_993_u64 };
            let login = if code == "rename" { "new-login" } else { "original" };
            let user = Json(json!({"id":id, "login":login, "email":"unused@example.test"}));
            if code == "redirect-user" {
                return (StatusCode::TEMPORARY_REDIRECT, [("location", "/redirected")], user).into_response();
            }
            user.into_response()
        }))
        .route("/redirected", axum::routing::any({
            let calls = calls.clone();
            move || {
                let calls = calls.clone();
                async move {
                    calls.redirected.fetch_add(1, SeqCst);
                    StatusCode::BAD_REQUEST
                }
            }
        }))
    ).await;
    let mut env = settings();
    env.extend([
        ("GITHUB_APP_CLIENT_ID".into(), "github-app-client".into()),
        ("GITHUB_WEBHOOK_SECRET".into(), "app-key".into()),
        (
            "GITHUB_REPOSITORY_WEBHOOK_SECRET".into(),
            "repository-key".into(),
        ),
        (
            "GITHUB_APP_CLIENT_SECRET".into(),
            "github-app-test-secret".into(),
        ),
        (
            "MONGODB_URI".into(),
            std::env::var("TEST_MONGODB_URI").unwrap(),
        ),
        (
            "MONGODB_DATABASE".into(),
            format!("github_test_{}", ObjectId::new()),
        ),
    ]);
    if let Ok(redis) = std::env::var("TEST_REDIS_URL") {
        env.insert("REDIS_URL".into(), redis);
    }
    let mut app = Application::new(defaults(), &env).await.unwrap();
    Arc::get_mut(&mut app)
        .unwrap()
        .github
        .mock_provider(&provider.url);
    (app, provider, calls)
}

async fn github_start(app: &App, session: &HeaderMap, calls: &ProviderCalls, code: &str) -> String {
    let result = expect(app, M::POST, START, session, Value::Null, 200).await;
    let url = Url::parse(result["authorizeUrl"].as_str().unwrap()).unwrap();
    assert_eq!(url.origin().ascii_serialization(), "https://github.com");
    assert_eq!(url.path(), "/login/oauth/authorize");
    let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(query["client_id"], "github-app-client");
    assert_eq!(query["redirect_uri"], format!("{ORIGIN}{CALLBACK}"));
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["scope"], "offline_access");
    calls
        .challenges
        .lock()
        .unwrap()
        .insert(code.into(), query["code_challenge"].clone());
    query["state"].clone()
}

#[test]
fn github_delegation_requires_consent_and_expires_within_eight_hours() {
    use crate::github_binding::{grant_lifetime, refresh_lifetime, renewal_consent};
    for delegate in [false, true] {
        for renew in [false, true] {
            assert_eq!(renewal_consent(delegate, renew), delegate && renew);
        }
    }
    assert_eq!(grant_lifetime(Some(0)), 0);
    assert_eq!(grant_lifetime(Some(1800)), 1800);
    assert_eq!(grant_lifetime(Some(u64::MAX)), 28_800);
    assert_eq!(grant_lifetime(None), 28_800);
    assert_eq!(refresh_lifetime(false, 28_800, Some(15_897_600)), 0);
    assert_eq!(refresh_lifetime(true, 0, Some(15_897_600)), 0);
    assert_eq!(refresh_lifetime(true, 28_800, Some(28_800)), 0);
    assert_eq!(refresh_lifetime(true, 28_800, Some(28_801)), 28_801);
    assert_eq!(refresh_lifetime(true, 28_800, Some(u64::MAX)), 0);
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn github_read_grants_are_private_bound_rotatable_and_revocable() {
    use std::sync::atomic::Ordering::SeqCst;
    let (app, _provider, calls) = github_app().await;
    let signed_in = browser(&app, "one", None);
    let issuer = "https://issuer.test";
    let authorize = |code: &'static str| {
        let (app, calls, session) = (&app, &calls, &signed_in);
        async move {
            let state = github_start(app, session, calls, code).await;
            assert_eq!(
                github_callback(app, session, &state, &format!("code={code}")).await,
                "/zh/account?github=linked"
            );
            app.github.grant(issuer, "one").await.unwrap()
        }
    };
    app.store
        .db
        .collection::<Document>("githubIdentities")
        .insert_one(doc! {
            "issuer":issuer, "subject":"one", "githubId":"9007199254740993", "login":"legacy"
        })
        .await
        .unwrap();
    let legacy = expect(&app, M::GET, IDENTITY, &signed_in, Value::Null, 200).await;
    assert_eq!(legacy["identity"]["login"], "legacy");
    assert_eq!(legacy["delegation"], "none");
    assert_eq!(legacy["renewRequested"], false);
    assert_eq!(
        app.github.grant(issuer, "one").await.err(),
        Some(GrantFailure::Missing)
    );
    let first = authorize("no-refresh").await;
    assert_eq!(first.github_id, "9007199254740993");
    assert_eq!(first.token, "fixture-no-refresh");
    assert!(first.expires_at > now() && first.expires_at <= now() + 28_800);
    assert!(app.github.grant("wrong", "one").await.is_err());
    assert!(app.github.grant(issuer, "two").await.is_err());
    let grants = app.store.db.collection::<Document>("githubOAuthStates");
    let row = grants
        .find_one(doc! {"_id": &first.fingerprint})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.to_string().contains("fixture-"));
    let identity = expect(&app, M::GET, IDENTITY, &signed_in, Value::Null, 200).await;
    assert_eq!(
        identity,
        json!({"enabled": true, "identity": {"githubId":"9007199254740993","login":"original"},
            "delegation":"temporary", "renewRequested":true, "accessExpiresAt":first.expires_at, "refreshExpiresAt":null})
    );
    let replacement = authorize("rename").await;
    assert_ne!(first.fingerprint, replacement.fingerprint);
    app.github.invalidate(&first).await;
    let notify = |key: &'static str, status| {
        let app = &app;
        async move {
            use ring::hmac;
            use std::fmt::Write;
            let body = json!({"action":"revoked", "sender":{"id":9007199254740993_u64}});
            let key = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
            let signature = hmac::sign(&key, body.to_string().as_bytes());
            let mut value = String::from("sha256=");
            for byte in signature.as_ref() {
                write!(value, "{byte:02x}").unwrap();
            }
            let mut headers = HeaderMap::new();
            headers.insert(
                "x-github-event",
                "github_app_authorization".parse().unwrap(),
            );
            headers.insert("x-hub-signature-256", value.parse().unwrap());
            expect(app, M::POST, "/api/github/webhook", &headers, body, status).await;
        }
    };
    notify("repository-key", 400).await;
    assert!(app.github.grant(issuer, "one").await.is_ok());
    assert_eq!(calls.checks.load(SeqCst), 0);
    notify("app-key", 204).await;
    notify("app-key", 204).await;
    assert_eq!(
        app.github.grant(issuer, "one").await.unwrap().token,
        "fixture-rename"
    );
    assert!(app.github.grant(issuer, "one").await.is_ok());
    assert_eq!(calls.checks.load(SeqCst), 1);
    grants
        .update_one(
            doc! {"_id": &replacement.fingerprint},
            doc! {"$set":{"expiresAt":DateTime::from_millis(1)}},
        )
        .await
        .unwrap();
    assert_eq!(
        app.github.grant(issuer, "one").await.err(),
        Some(GrantFailure::Expired)
    );
    let renewal = authorize("renew").await;
    app.github.invalidate(&renewal).await;
    assert!(app.github.grant(issuer, "one").await.is_err());
    assert!(
        !expect(&app, M::GET, IDENTITY, &signed_in, Value::Null, 200).await["identity"].is_null()
    );
    let interrupted = authorize("check-failed").await;
    notify("app-key", 204).await;
    assert_eq!(
        app.github.grant(issuer, "one").await.err(),
        Some(GrantFailure::Unavailable)
    );
    assert!(grants
        .find_one(doc! {"_id": &interrupted.fingerprint})
        .await
        .unwrap()
        .is_some());
    let revoked = authorize("revoked").await;
    notify("app-key", 204).await;
    assert!(app.github.grant(issuer, "one").await.is_err());
    assert!(grants
        .find_one(doc! {"_id": &revoked.fingerprint})
        .await
        .unwrap()
        .is_none());
    authorize("final").await;
    expect(&app, M::DELETE, IDENTITY, &signed_in, Value::Null, 204).await;
    assert!(app.github.grant(issuer, "one").await.is_err());
    app.store.db.drop().await.unwrap();
}

async fn bind_grant(app: &App, session: &HeaderMap, calls: &ProviderCalls, code: &str) -> Value {
    let state = github_start(app, session, calls, code).await;
    assert_eq!(
        github_callback(app, session, &state, &format!("code={code}")).await,
        "/zh/account?github=linked"
    );
    let status = expect(app, M::GET, IDENTITY, session, Value::Null, 200).await;
    assert!(!status.to_string().contains("fixture-"));
    assert!(!status.to_string().contains("refresh-"));
    status
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn github_renewal_needs_consent_and_never_replays_a_failed_exchange() {
    let (app, _provider, calls) = github_app().await;
    let session = browser(&app, "one", None);
    let issuer = "https://issuer.test";
    let states = app.store.db.collection::<Document>("githubOAuthStates");
    for query in [
        "",
        "?delegate=true",
        "?renew=true",
        "?delegate=false&renew=false",
        "?delegate=false&renew=true",
        "?delegate=true&renew=false",
    ] {
        let path = format!("/api/auth/github/start{query}");
        expect(&app, M::POST, &path, &session, Value::Null, 400).await;
    }
    assert_eq!(states.count_documents(doc! {}).await.unwrap(), 0);
    let zero = github_start(&app, &session, &calls, "zero").await;
    assert_eq!(
        github_callback(&app, &session, &zero, "code=zero").await,
        "/zh/account?github=failed"
    );
    assert_eq!(states.count_documents(doc! {}).await.unwrap(), 0);
    assert!(expect(&app, M::GET, IDENTITY, &session, Value::Null, 200).await["identity"].is_null());

    bind_grant(&app, &session, &calls, "consented").await;
    let previous = app.github.grant(issuer, "one").await.unwrap().fingerprint;
    let before = calls.exchanged.load(std::sync::atomic::Ordering::SeqCst);
    for update in [
        doc! {"$unset":{"renew":""}},
        doc! {"$unset":{"delegate":""}},
        doc! {"$set":{"renew":false}},
        doc! {"$set":{"delegate":false}},
    ] {
        let state = github_start(&app, &session, &calls, "legacy").await;
        let id = doc! {"_id":sha256(&state)};
        let flow = states
            .find_one_and_update(id.clone(), update)
            .await
            .unwrap()
            .unwrap();
        assert!(flow.get_bool("delegate").unwrap() && flow.get_bool("renew").unwrap());
        assert_eq!(
            github_callback(&app, &session, &state, "code=legacy").await,
            "/en/account?github=failed"
        );
        assert!(states.find_one(id).await.unwrap().is_some());
    }
    assert_eq!(
        calls.exchanged.load(std::sync::atomic::Ordering::SeqCst),
        before
    );
    let zero = github_start(&app, &session, &calls, "zero").await;
    assert_eq!(
        github_callback(&app, &session, &zero, "code=zero").await,
        "/zh/account?github=failed"
    );
    assert_eq!(
        app.github.grant(issuer, "one").await.unwrap().fingerprint,
        previous
    );
    for code in ["no-refresh", "no-refresh-ttl"] {
        let status = bind_grant(&app, &session, &calls, code).await;
        assert_eq!(status["delegation"], "temporary");
        assert_eq!(status["renewRequested"], true);
        assert!(status["refreshExpiresAt"].is_null());
        app.github
            .set_grant_time(status["accessExpiresAt"].as_u64().unwrap());
        assert_eq!(
            app.github.grant(issuer, "one").await.err(),
            Some(GrantFailure::Expired)
        );
    }
    let status = bind_grant(&app, &session, &calls, "expired-refresh").await;
    assert_eq!(status["delegation"], "renewable");
    assert_eq!(status["renewRequested"], true);
    app.github
        .set_grant_time(status["refreshExpiresAt"].as_u64().unwrap());
    assert_eq!(
        app.github.grant(issuer, "one").await.err(),
        Some(GrantFailure::Expired)
    );
    assert_eq!(
        expect(&app, M::GET, IDENTITY, &session, Value::Null, 200).await["delegation"],
        "expired"
    );
    assert!(calls.refreshes.lock().unwrap().is_empty());
    for (i, code) in ["rejected", "interrupted", "unrotated", "wrong-user"]
        .into_iter()
        .enumerate()
    {
        let status = bind_grant(&app, &session, &calls, code).await;
        app.github
            .set_grant_time(status["accessExpiresAt"].as_u64().unwrap() + 1);
        assert_eq!(
            app.github.grant(issuer, "one").await.err(),
            Some(GrantFailure::RefreshFailed)
        );
        assert_eq!(
            app.github.grant(issuer, "one").await.err(),
            Some(GrantFailure::RefreshFailed)
        );
        assert_eq!(calls.refreshes.lock().unwrap().len(), i + 1);
        assert_eq!(
            expect(&app, M::GET, IDENTITY, &session, Value::Null, 200).await["delegation"],
            "unavailable"
        );
    }
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn github_refresh_is_single_use_and_cannot_restore_a_superseded_binding() {
    let (app, provider, calls) = github_app().await;
    let session = browser(&app, "one", None);
    let issuer = "https://issuer.test";
    let mut env = settings();
    env.insert("GITHUB_APP_CLIENT_ID".into(), "github-app-client".into());
    env.insert(
        "GITHUB_APP_CLIENT_SECRET".into(),
        "github-app-test-secret".into(),
    );
    let mut replica =
        crate::github::GitHub::new(&env, app.browser.as_ref(), &app.store.db).unwrap();
    replica.mock_provider(&provider.url);
    for action in [
        "race", "stop", "revoke", "reject", "rebind", "unlink", "transfer",
    ] {
        let code = format!("block-{action}");
        let status = bind_grant(&app, &session, &calls, &code).await;
        let first = app.github.grant(issuer, "one").await.unwrap();
        assert_eq!(status["accessExpiresAt"], first.expires_at);
        let sealed = app
            .store
            .db
            .collection::<Document>("githubOAuthStates")
            .find_one(doc! {"_id": &first.fingerprint})
            .await
            .unwrap()
            .unwrap();
        assert!(!sealed.to_string().contains(&code));
        app.github.set_grant_time(first.expires_at);
        replica.set_grant_time(first.expires_at);
        assert_eq!(
            expect(&app, M::GET, IDENTITY, &session, Value::Null, 200).await["delegation"],
            "renewable"
        );
        let competing = async {
            tokio::time::timeout(std::time::Duration::from_secs(5), calls.claimed.notified())
                .await
                .unwrap();
            assert!(replica.grant(issuer, "one").await.is_err());
            match action {
                "stop" => {
                    expect(&app, M::DELETE, STOP, &session, Value::Null, 204).await;
                }
                "unlink" | "transfer" => {
                    expect(&app, M::DELETE, IDENTITY, &session, Value::Null, 204).await;
                    if action == "transfer" {
                        bind_grant(&app, &session, &calls, "other-account").await;
                    }
                }
                "revoke" => {
                    replica
                        .revoke(
                            true,
                            br#"{"action":"revoked","sender":{"id":9007199254740993}}"#,
                        )
                        .await
                        .unwrap();
                }
                "reject" => replica.invalidate(&first).await,
                "rebind" => {
                    bind_grant(&app, &session, &calls, "new-consent").await;
                }
                "race" => {}
                _ => unreachable!(),
            }
            calls.resume.notify_one();
        };
        let (result, ()) = tokio::join!(app.github.grant(issuer, "one"), competing);
        assert_eq!(
            calls
                .refreshes
                .lock()
                .unwrap()
                .iter()
                .filter(|v| **v == format!("refresh-{code}"))
                .count(),
            1
        );
        let current = replica.grant(issuer, "one").await;
        if action == "race" {
            let next = result.unwrap();
            assert_eq!(next.token, "fixture-next-block-race");
            assert_ne!(next.fingerprint, first.fingerprint);
            assert_eq!(current.unwrap().fingerprint, next.fingerprint);
            replica.invalidate(&first).await;
            replica.set_grant_time(next.expires_at);
            assert_eq!(
                replica.grant(issuer, "one").await.unwrap().token,
                "fixture-next-next-block-race"
            );
            continue;
        }
        assert!(result.is_err());
        let status = expect(&app, M::GET, IDENTITY, &session, Value::Null, 200).await;
        if action == "rebind" {
            assert_eq!(current.unwrap().token, "fixture-new-consent");
        } else if action == "transfer" {
            let grant = current.unwrap();
            assert_eq!(grant.github_id, "777");
            assert_eq!(grant.token, "fixture-other-account");
            assert_eq!(status["identity"]["githubId"], "777");
        } else {
            assert!(current.is_err());
            assert_eq!(status["identity"].is_null(), action == "unlink");
            if action == "stop" {
                assert_eq!(status["delegation"], "none");
                assert_eq!(status["renewRequested"], false);
                assert_eq!(status["identity"]["githubId"], "9007199254740993");
            }
        }
    }
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
async fn personal_read_exhaustion_is_shared_without_leaking_a_grant() {
    use crate::provisioning::github::{delegate, FailureCode};
    let (app, _provider, calls) = github_app().await;
    let session = browser(&app, "one", None);
    let state = github_start(&app, &session, &calls, "first").await;
    github_callback(&app, &session, &state, "code=first").await;
    app.github.set_grant_time(now() + 28_801);
    let origin = MockServer::start(Router::new().route(
        "/repositories/42/commits/main",
        get(|headers: HeaderMap| async move {
            assert_eq!(headers["authorization"], "Bearer fixture-next-first");
            (
                StatusCode::OK,
                [
                    ("x-ratelimit-remaining", "0".to_owned()),
                    ("x-ratelimit-reset", (now() + 300).to_string()),
                ],
            )
        }),
    ))
    .await;
    let url = origin.url.join("/repositories/42/commits/main").unwrap();
    let client = reqwest::Client::new();
    for (subject, should_delegate) in [("two", false), ("one", true), ("one", false)] {
        delegate::scope(async {
            delegate::authorize(&app, "https://issuer.test", subject, "problem.review").await;
            let mut request = client.get(url.clone()).bearer_auth("app").build().unwrap();
            let response = delegate::send(
                &client,
                &mut request,
                FailureCode::RepositoryUnavailable,
                true,
            )
            .await
            .unwrap();
            assert_eq!(
                match response {
                    delegate::Attempt::User(r) => Some(r.status()),
                    delegate::Attempt::Installation(_) => None,
                },
                should_delegate.then_some(StatusCode::OK)
            );
            assert_eq!(request.headers()["authorization"], "Bearer app");
        })
        .await;
    }
    assert!(app.github.grant("https://issuer.test", "one").await.is_ok());
    assert_eq!(*calls.refreshes.lock().unwrap(), ["refresh-first"]);
    app.store.db.drop().await.unwrap();
}

async fn github_callback(app: &App, browser: &HeaderMap, state: &str, parameter: &str) -> String {
    let mut headers = browser.clone();
    headers.remove("origin");
    let (status, headers, _) = call(
        app,
        M::GET,
        &format!("{CALLBACK}?state={state}&{parameter}"),
        headers,
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(headers["referrer-policy"], "no-referrer");
    headers["location"].to_str().unwrap().to_owned()
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn github_callback_requires_the_original_session_and_consumes_state_once() {
    use std::sync::atomic::Ordering::SeqCst;

    let (app, _provider, calls) = github_app().await;
    let ada = browser(&app, "ada", None);
    let renewed = browser(&app, "ada", None);
    let other = browser(&app, "other", None);
    let state = github_start(&app, &ada, &calls, "same-flow").await;
    for wrong in [&other, &renewed, &HeaderMap::new()] {
        assert_eq!(
            github_callback(&app, wrong, &state, "code=same-flow").await,
            "/en/account?github=failed"
        );
    }
    let mut foreign = ada.clone();
    foreign.insert("origin", "https://elsewhere.test".parse().unwrap());
    let (_, response, _) = call(
        &app,
        M::GET,
        &format!("{CALLBACK}?state={state}&code=same-flow"),
        foreign,
        Value::Null,
    )
    .await;
    assert_eq!(response["location"], "/en/account?github=failed");
    assert_eq!(calls.exchanged.load(SeqCst), 0);

    let (a, b) = tokio::join!(
        github_callback(&app, &ada, &state, "code=same-flow"),
        github_callback(&app, &ada, &state, "code=same-flow"),
    );
    assert_eq!(
        std::collections::BTreeSet::from([a.as_str(), b.as_str()]),
        std::collections::BTreeSet::from([
            "/zh/account?github=linked",
            "/en/account?github=failed",
        ])
    );
    assert_eq!(calls.exchanged.load(SeqCst), 1);

    let cancelled = github_start(&app, &ada, &calls, "cancelled").await;
    assert_eq!(
        github_callback(&app, &ada, &cancelled, "error=access_denied").await,
        "/zh/account?github=cancelled"
    );
    assert_eq!(
        github_callback(&app, &ada, &cancelled, "code=cancelled").await,
        "/en/account?github=failed"
    );

    let expired = github_start(&app, &ada, &calls, "expired").await;
    app.store
        .db
        .collection::<Document>("githubOAuthStates")
        .update_one(
            doc! {"_id":sha256(&expired)},
            doc! {"$set":{"expiresAt": mongodb::bson::DateTime::from_millis(1)}},
        )
        .await
        .unwrap();
    assert_eq!(
        github_callback(&app, &ada, &expired, "code=expired").await,
        "/en/account?github=failed"
    );
    assert_eq!(calls.exchanged.load(SeqCst), 1);
    let malformed = github_start(&app, &renewed, &calls, "non-numeric-id").await;
    assert_eq!(
        github_callback(&app, &renewed, &malformed, "code=non-numeric-id").await,
        "/zh/account?github=failed"
    );
    assert_eq!(
        github_callback(&app, &renewed, &malformed, "code=non-numeric-id").await,
        "/en/account?github=failed"
    );
    assert_eq!(calls.exchanged.load(SeqCst), 2);

    for code in [
        "redirect-token",
        "redirect-user",
        "denied-token",
        "denied-user",
    ] {
        let state = github_start(&app, &ada, &calls, code).await;
        assert_eq!(
            github_callback(&app, &ada, &state, &format!("code={code}")).await,
            "/zh/account?github=failed"
        );
    }
    assert_eq!(calls.redirected.load(SeqCst), 0);
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn github_binding_preserves_both_unique_owners_and_updates_the_same_id() {
    let (app, _provider, calls) = github_app().await;
    let first = browser(&app, "one", None);
    let second = browser(&app, "two", None);
    let first_state = github_start(&app, &first, &calls, "first").await;
    let second_state = github_start(&app, &second, &calls, "second").await;
    assert_eq!(
        expect(&app, M::GET, IDENTITY, &first, Value::Null, 200).await,
        json!({"enabled":true, "identity":null, "delegation":"none", "renewRequested":false,
            "accessExpiresAt":null, "refreshExpiresAt":null})
    );
    let (a, b) = tokio::join!(
        github_callback(&app, &first, &first_state, "code=first"),
        github_callback(&app, &second, &second_state, "code=second"),
    );
    let (winner, loser, subject) = if a.ends_with("linked") {
        assert_eq!(b, "/zh/account?github=conflict");
        (&first, &second, "one")
    } else {
        assert_eq!(a, "/zh/account?github=conflict");
        assert_eq!(b, "/zh/account?github=linked");
        (&second, &first, "two")
    };
    let mapping = |login| json!({"githubId":"9007199254740993","login":login});
    assert_eq!(
        expect(&app, M::GET, IDENTITY, winner, Value::Null, 200).await["identity"],
        mapping("original")
    );
    assert_eq!(
        expect(&app, M::GET, IDENTITY, loser, Value::Null, 200).await["identity"],
        Value::Null
    );

    let rename_state = github_start(&app, winner, &calls, "rename").await;
    assert_eq!(
        github_callback(&app, winner, &rename_state, "code=rename").await,
        "/zh/account?github=linked"
    );
    let other_state = github_start(&app, winner, &calls, "other-account").await;
    assert_eq!(
        github_callback(&app, winner, &other_state, "code=other-account").await,
        "/zh/account?github=conflict"
    );

    let fresh = browser(&app, subject, None);
    assert_eq!(
        expect(&app, M::GET, IDENTITY, &fresh, Value::Null, 200).await["identity"],
        mapping("new-login")
    );
    let row = app
        .store
        .db
        .collection::<Document>("githubIdentities")
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    assert!(row.get_bool("renewRequested").unwrap());
    assert_eq!(
        row.get_str("readGrant").unwrap(),
        app.github
            .grant("https://issuer.test", subject)
            .await
            .unwrap()
            .fingerprint
    );
    assert_eq!(row.get_str("issuer").unwrap(), "https://issuer.test");
    assert_eq!(row.get_str("subject").unwrap(), subject);
    assert_eq!(row.get_str("githubId").unwrap(), "9007199254740993");
    assert_eq!(row.get_str("login").unwrap(), "new-login");

    expect(&app, M::DELETE, IDENTITY, loser, Value::Null, 204).await;
    assert_eq!(
        expect(&app, M::GET, IDENTITY, &fresh, Value::Null, 200).await["identity"],
        mapping("new-login")
    );
    expect(&app, M::DELETE, IDENTITY, &fresh, Value::Null, 204).await;
    assert_eq!(
        expect(&app, M::GET, IDENTITY, winner, Value::Null, 200).await["identity"],
        Value::Null
    );
    let new_owner = github_start(&app, loser, &calls, "transfer").await;
    assert_eq!(
        github_callback(&app, loser, &new_owner, "code=transfer").await,
        "/zh/account?github=linked"
    );
    app.store.db.drop().await.unwrap();
}

pub(crate) fn problem(id: &str, stage: &str, repository: &str, slug: &str) -> Document {
    doc! {
        "problemId": id, "stage": stage, "title": "Proof problem",
        "repository": {"id": repository, "installationId": "123", "url": format!("https://github.com/lean4human/{slug}")},
        "target": {"id": "statement", "digest": VERIFIED_DIGEST, "baselineSha": "a".repeat(40),
            "sourcePath": "Statement.lean", "proofPath": "Proof.lean"},
    }
}

// Start with exactly the normalized fields from the proof producer.
pub(crate) fn proof(
    repository: &str,
    pr: &str,
    author: &str,
    run: &str,
    attempt: i64,
    sha: &str,
) -> Document {
    doc! {
        "repositoryId": repository, "installationId": "123", "verdict": "proved", "pullRequestNumber": pr, "author": {"githubId": author, "login": "old-login"},
        "targetId": "statement", "targetDigest": VERIFIED_DIGEST, "baselineSha": "a".repeat(40),
        "runId": run, "runAttempt": attempt, "proofSha": sha,
        "receiptEvidence": verified_receipt_fixture(),
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn contributions_follow_binding_changes_and_deduplicate_verified_prs_before_paging() {
    let (app, _provider, calls) = github_app().await;
    let ada = browser(&app, "ada", None);
    let other = browser(&app, "other", None);
    let mut other_issuer = ada.clone();
    let cookie = app.browser.as_ref().unwrap().seal(
        "session",
        json!({"user": {"subject":"ada","name":null}, "grant":null, "issuer":"https://other-issuer.test"}),
        now() + 600,
    );
    other_issuer.insert(
        "cookie",
        format!("__Host-chrono-session={cookie}").parse().unwrap(),
    );
    let first_id = "9007199254740993";
    let alternate_id = "777";
    let first_problem_id = "L4H-20261202-120103-ABCD-FirstStatement";
    let problem_id = "L4H-20261202-120102-ABCD-ProvesItsStatement";
    let draft_id = "L4H-20261202-120101-ABCD-DraftStatement";
    let positive = "b".repeat(40);
    let mut retired = problem(first_problem_id, "ready", "103", "retired");
    retired.remove("problemId");
    retired.insert("number", 86_i64);
    let mut first_problem = problem(first_problem_id, "ready", "100", "first");
    first_problem.insert(
        "translations",
        doc! {"en": {"title": "English title"}, "zh": {"title": "中文题名"}},
    );
    app.store
        .db
        .collection("proofProblems")
        .insert_many([
            first_problem,
            problem(problem_id, "ready", "101", "second"),
            problem(draft_id, "draft", "102", "draft"),
            retired,
        ])
        .await
        .unwrap();

    let records = app.store.db.collection::<Document>("proofRecords");
    let mut unattributed = proof("101", "43", first_id, "37", 1, &"d".repeat(40));
    unattributed.remove("author");
    let mut wrong_baseline = proof("100", "90", first_id, "38", 1, &"c".repeat(40));
    wrong_baseline.insert("baselineSha", "d".repeat(40));
    let mut wrong_target = proof("100", "91", first_id, "39", 1, &"e".repeat(40));
    wrong_target.insert("targetId", "other-statement");
    let mut wrong_digest = proof("100", "92", first_id, "40", 1, &"a".repeat(40));
    wrong_digest.insert("targetDigest", "f".repeat(64));
    let mut wrong_installation = proof("100", "94", first_id, "41", 1, &positive);
    wrong_installation.insert("installationId", "124");
    let mut rejected = proof("100", "95", first_id, "42", 1, &positive);
    rejected.insert("verdict", "refuted");
    let mut missing_verdict = proof("100", "96", first_id, "43", 1, &positive);
    missing_verdict.remove("verdict");
    let mut disproof = proof("101", "44", first_id, "44", 1, &"f".repeat(40));
    disproof.insert("verdict", "disproved");
    let mut selected = proof("100", "42", first_id, "10", 2, &positive);
    selected.insert("pullRequestCreatedAt", "2026-11-28T04:05:06Z");
    records
        .insert_many([
            proof("100", "42", first_id, "9", 3, &"c".repeat(40)),
            proof("100", "42", first_id, "10", 1, &"d".repeat(40)),
            selected,
            proof("100", "42", first_id, "10", 2, &"e".repeat(40)),
            proof("100", "52", alternate_id, "12", 1, &"f".repeat(40)),
            proof("101", "42", first_id, "13", 1, &"b".repeat(40)),
            proof("102", "42", first_id, "14", 1, &"c".repeat(40)),
            proof("103", "42", first_id, "14", 1, &"c".repeat(40)),
            proof("100", "93", first_id, "15", 1, "failed-check"),
            wrong_baseline,
            wrong_target,
            wrong_digest,
            wrong_installation,
            rejected,
            missing_verdict,
            disproof,
            unattributed,
        ])
        .await
        .unwrap();
    records
        .insert_many((10..28).map(|pr| {
            proof(
                "100",
                pr.to_string().as_str(),
                first_id,
                "20",
                1,
                &format!("{pr:040x}"),
            )
        }))
        .await
        .unwrap();

    let empty = json!({"githubId":null,"contributions":[],"nextCursor":null});
    assert_eq!(
        expect(&app, M::GET, CONTRIBUTIONS, &ada, Value::Null, 200).await,
        empty
    );
    let state = github_start(&app, &ada, &calls, "rename").await;
    assert_eq!(
        github_callback(&app, &ada, &state, "code=rename").await,
        "/zh/account?github=linked"
    );
    for session in [&other, &other_issuer] {
        assert_eq!(
            expect(&app, M::GET, CONTRIBUTIONS, session, Value::Null, 200).await,
            empty
        );
    }
    let (status, headers, first) =
        call(&app, M::GET, CONTRIBUTIONS, ada.clone(), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(first["githubId"], first_id);
    assert_eq!(first["nextCursor"], "101:42");
    let rows = first["contributions"].as_array().unwrap();
    assert_eq!(rows.len(), 20);
    assert_eq!(
        rows[18],
        json!({
            "problemId":first_problem_id, "problemTitle":"English title", "repositoryId":"100","firstAccepted":false,
            "verdict":"proved", "category":"uncategorized","otherSourceForm":false,
            "pullRequestNumber":"42", "proofSha": positive, "pullRequestCreatedAt":"2026-11-28T04:05:06Z",
            "pullRequestUrl":"https://github.com/lean4human/first/pull/42",
            "commitUrl":format!("https://github.com/lean4human/first/commit/{positive}"),
            "runUrl":"https://github.com/lean4human/first/actions/runs/10/attempts/2",
        })
    );
    assert_eq!(rows[19]["repositoryId"], "101");
    assert_eq!(rows[19]["problemId"], problem_id);
    assert!(rows[19].get("problemNumber").is_none());
    assert_eq!(rows[19]["pullRequestNumber"], "42");
    assert!(rows[19].get("pullRequestCreatedAt").is_none());
    let localized = expect(
        &app,
        M::GET,
        &format!("{CONTRIBUTIONS}?locale=zh"),
        &ada,
        Value::Null,
        200,
    )
    .await;
    let mut expected = first.clone();
    for entry in expected["contributions"].as_array_mut().unwrap() {
        if entry["problemId"] == first_problem_id {
            entry["problemTitle"] = json!("中文题名");
        }
    }
    assert_eq!(localized, expected);

    // A retry of an accepted PR may have a newer run; cite the accepted receipt itself.
    let accepted = records
        .find_one(doc! {"repositoryId":"100","runId":"9"})
        .await
        .unwrap()
        .unwrap()
        .get_object_id("_id")
        .unwrap();
    let problems = app.store.db.collection::<Document>("proofProblems");
    for (merge, marked, run) in [
        ("invalid".to_owned(), false, "10/attempts/2"),
        ("a".repeat(40), true, "9/attempts/3"),
    ] {
        problems
            .update_one(
                doc! {"problemId":first_problem_id},
                doc! {"$set":{"acceptedSolution":{"proofId":accepted,"mergeSha":merge}}},
            )
            .await
            .unwrap();
        let updated = expect(&app, M::GET, CONTRIBUTIONS, &ada, Value::Null, 200).await;
        let first_pr = &updated["contributions"][18];
        assert_eq!(first_pr["firstAccepted"], marked);
        assert!(first_pr["runUrl"].as_str().unwrap().ends_with(run));
        assert_eq!(updated["contributions"][0]["firstAccepted"], false);
    }

    records
        .update_one(
            doc! {"repositoryId": "101", "pullRequestNumber": "43"},
            doc! {"$set": {"author": {"githubId": first_id, "login": "old-login"}}},
        )
        .await
        .unwrap();
    let first = expect(&app, M::GET, CONTRIBUTIONS, &ada, Value::Null, 200).await;
    assert_eq!(first["nextCursor"], "101:42");
    let next = expect(
        &app,
        M::GET,
        &format!("{CONTRIBUTIONS}?cursor=101%3A42"),
        &ada,
        Value::Null,
        200,
    )
    .await;
    assert_eq!(next["contributions"].as_array().unwrap().len(), 2);
    assert_eq!(next["contributions"][1]["pullRequestNumber"], "44");
    assert_eq!(
        next["contributions"][1]["runUrl"],
        "https://github.com/lean4human/second/actions/runs/44/attempts/1"
    );
    assert_eq!(next["contributions"][0]["pullRequestNumber"], "43");
    assert_eq!(next["nextCursor"], Value::Null);

    let original = records
        .find_one(doc! {"repositoryId": "100", "proofSha": &positive})
        .await
        .unwrap()
        .unwrap();
    expect(&app, M::DELETE, IDENTITY, &ada, Value::Null, 204).await;
    assert_eq!(
        expect(&app, M::GET, CONTRIBUTIONS, &ada, Value::Null, 200).await,
        empty
    );
    assert_eq!(
        records
            .find_one(doc! {"repositoryId": "100", "proofSha": &positive})
            .await
            .unwrap(),
        Some(original)
    );
    let state = github_start(&app, &ada, &calls, "other-account").await;
    assert_eq!(
        github_callback(&app, &ada, &state, "code=other-account").await,
        "/zh/account?github=linked"
    );
    let rebound = expect(&app, M::GET, CONTRIBUTIONS, &ada, Value::Null, 200).await;
    assert_eq!(rebound["githubId"], alternate_id);
    assert_eq!(rebound["contributions"].as_array().unwrap().len(), 1);
    assert_eq!(rebound["contributions"][0]["pullRequestNumber"], "52");
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_leaderboard_serves_the_last_background_snapshot() {
    let app = mongo_app().await;
    let guest = HeaderMap::new();
    // The actor completes its first aggregation during startup, before any HTTP read.
    app.leaderboard.wait_for_startup().await;
    let first_id = ObjectId::new();
    let mut first = proof("100", "42", "19", "10", 1, &"b".repeat(40));
    first.insert("_id", first_id);
    let later = proof("100", "43", "20", "11", 1, &"c".repeat(40));
    let mut target = problem(
        "L4H-20261202-120103-ABCD-FirstStatement",
        "ready",
        "100",
        "first",
    );
    target.insert(
        "tags",
        vec![doc! {"category":"form","key":"proved-in-source"}],
    );
    target.insert(
        "acceptedSolution",
        doc! {"proofId": first_id, "mergeSha": "e".repeat(40)},
    );
    app.store
        .db
        .collection("proofProblems")
        .insert_one(target)
        .await
        .unwrap();
    app.store
        .db
        .collection("proofRecords")
        .insert_many([first, later])
        .await
        .unwrap();

    // The empty snapshot was published before this contribution was written.
    let previous = expect(&app, M::GET, LEADERBOARD, &guest, Value::Null, 200).await;
    let updated = time::OffsetDateTime::parse(
        previous["updatedAt"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    assert_eq!(updated.offset(), time::UtcOffset::UTC);
    assert_eq!(
        previous,
        json!({"updatedAt": previous["updatedAt"], "entries":[], "formalizations":[], "openResolutions":[],
            "recentHighlights":[], "totals":{"discoverers":0,"acceptedSolutions":0,"formalizations":0,"openResolutions":0,"uncategorized":0,"otherSourceForms":0}})
    );
    assert_eq!(
        expect(&app, M::GET, LEADERBOARD, &guest, Value::Null, 200).await,
        previous
    );

    app.leaderboard
        .ask(snapshots::RefreshAt(next_snapshot_window(DateTime::now())))
        .await
        .unwrap();
    let current = expect(&app, M::GET, LEADERBOARD, &guest, Value::Null, 200).await;
    assert_eq!(
        current["entries"],
        json!([{"githubId":"19", "login":"old-login", "acceptedSolutions":1,
            "formalizations":1, "openResolutions":0,"otherSourceForms":0, "representative":current["formalizations"][0]["representative"]}])
    );
    assert_eq!(
        current["formalizations"],
        json!([{"githubId":"19","login":"old-login","count":1,
            "representative":{"problemId":"L4H-20261202-120103-ABCD-FirstStatement","verdict":"proved",
                "titleEn":"Proof problem", "verifiedAt":proofs::verified_at(first_id)}}])
    );
    assert_eq!(current["openResolutions"], json!([]));
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn public_leaderboard_counts_only_the_first_landed_solution_of_each_current_target() {
    let app = mongo_app().await;
    let leader = "9007199254740993";
    let mut targets = vec![];
    let mut records = vec![];
    for sequence in 1..=314 {
        let repo = sequence.to_string();
        let problem_id = format!("L4H-20261202-120103-{sequence:04X}-Statement");
        let mut target = problem(
            &problem_id,
            if sequence == 105 { "draft" } else { "ready" },
            &repo,
            &repo,
        );
        let form = |key: &str| doc! {"category":"form", "key":key};
        let tags = match sequence {
            1 => vec![form("proved-in-source"), form("proved-in-source")],
            2 => vec![form("conjecture")],
            3 => vec![form("open-question")],
            4 => vec![form("proved-in-source"), form("conjecture")],
            5 => vec![
                form("other"),
                doc! {"category":"subject","key":"proved-in-source"},
            ],
            6 => vec![form("conjecture"), form("open-question")],
            // More than 100 distinct authors have a positive count in each category.
            109..=209 | 311 | 313 => vec![form("proved-in-source")],
            210..=310 | 312 | 314 => vec![form("open-question")],
            _ => Vec::new(),
        };
        target.insert("tags", tags);
        if sequence == 2 {
            target.insert("references", vec![doc! {"role":"prior-solution"}]);
        }
        let author = match sequence {
            1 | 2 | 103..=108 | 313 | 314 => leader.to_string(),
            3..=102 => (sequence - 1).to_string(),
            311 => "109".to_string(),
            312 => "210".to_string(),
            _ => repo.clone(),
        };
        // The verification second, then the problem ID select a representative.
        // A later ObjectId within the same second has no priority.
        let verified_second = if sequence == 313 { 2 } else { 1 };
        let id = ObjectId::parse_str(format!("{verified_second:08x}{sequence:016x}")).unwrap();
        let mut winner = proof(&repo, "42", &author, &repo, 1, &"b".repeat(40));
        winner.insert("_id", id);
        winner.insert(
            "author",
            doc! {"githubId": &author, "login": format!("user-{author}")},
        );
        if sequence != 1 {
            winner.insert("problemId", &problem_id);
        } // A historic published receipt.
        if matches!(sequence, 2 | 313 | 314) {
            winner.insert("verdict", "disproved");
            winner.insert("author", doc! {"githubId": &author, "login":"renamed"});
        }
        let merge = if sequence == 103 {
            "invalid".into()
        } else {
            "d".repeat(40)
        };
        if sequence != 104 {
            target.insert("acceptedSolution", doc! {"proofId": id, "mergeSha": merge});
        }
        if sequence == 106 {
            winner.insert("targetDigest", "f".repeat(64));
        }
        if sequence == 107 {
            winner.remove("receiptEvidence");
        }
        if sequence == 108 {
            winner.insert("problemId", "wrong-topic");
        }
        // A published decision and later verified update can cite another author.
        let mut later = proof(&repo, "44", "555", "1234", 1, &"c".repeat(40));
        let later_id = ObjectId::new();
        later.insert("_id", later_id);
        target.insert("proofDecision", later_id);
        records.extend([later, winner]);
        targets.push(target);
    }
    app.store
        .db
        .collection("proofProblems")
        .insert_many(targets)
        .await
        .unwrap();
    app.store
        .db
        .collection("proofRecords")
        .insert_many(records)
        .await
        .unwrap();
    let next_window = next_snapshot_window(DateTime::now());
    let (a, b) = tokio::join!(
        app.leaderboard.ask(snapshots::RefreshAt(next_window)),
        app.leaderboard.ask(snapshots::RefreshAt(next_window))
    );
    a.unwrap();
    b.unwrap();
    let result = expect(
        &app,
        M::GET,
        LEADERBOARD,
        &HeaderMap::new(),
        Value::Null,
        200,
    )
    .await;
    let mut expected = vec![
        json!({"githubId":leader, "login":"renamed", "acceptedSolutions":4,
            "formalizations":2, "openResolutions":2,"otherSourceForms":0}),
        json!({"githubId":"109", "login":"user-109", "acceptedSolutions":2,
            "formalizations":2, "openResolutions":0,"otherSourceForms":0}),
        json!({"githubId":"210", "login":"user-210", "acceptedSolutions":2,
            "formalizations":0, "openResolutions":2,"otherSourceForms":0}),
    ];
    expected.extend((2..=98).map(|id| {
        json!({
            "githubId":id.to_string(), "login":format!("user-{id}"), "acceptedSolutions":1,
            "formalizations":0, "openResolutions":i64::from(id == 2), "otherSourceForms":i64::from(id == 4)
        })
    }));
    let mut core_entries = result["entries"].clone();
    for entry in core_entries.as_array_mut().unwrap() {
        assert!(entry
            .as_object_mut()
            .unwrap()
            .remove("representative")
            .is_some());
    }
    assert_eq!(core_entries, Value::Array(expected));
    assert_eq!(
        result["totals"],
        json!({"discoverers":303,"acceptedSolutions":308,
        "formalizations":104,"openResolutions":105,"uncategorized":99,"otherSourceForms":1})
    );

    let entry = |id: &str, login: &str, count: i64, sequence: u32, verdict: &str| {
        json!({"githubId":id, "login":login, "count":count, "representative":{
            "problemId":format!("L4H-20261202-120103-{sequence:04X}-Statement"),
            "verdict":verdict,"titleEn":"Proof problem",
            "verifiedAt":if sequence == 313 {"1970-01-01T00:00:02Z"} else {"1970-01-01T00:00:01Z"}
        }})
    };
    let user = |id: u32, count, sequence| {
        entry(
            &id.to_string(),
            &format!("user-{id}"),
            count,
            sequence,
            "proved",
        )
    };
    let mut formalizations = vec![
        user(109, 2, 109),
        entry(leader, "renamed", 2, 313, "disproved"),
    ];
    formalizations.extend((110..=207).map(|id| user(id, 1, id)));
    assert_eq!(result["formalizations"], Value::Array(formalizations));
    let mut open_resolutions = vec![
        user(210, 2, 210),
        entry(leader, "renamed", 2, 2, "disproved"),
        user(2, 1, 3),
    ];
    open_resolutions.extend((211..=307).map(|id| user(id, 1, id)));
    assert_eq!(result["openResolutions"], Value::Array(open_resolutions));
    app.store.db.drop().await.unwrap();
}
