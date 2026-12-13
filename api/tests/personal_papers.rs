use super::*;
use crate::test_http::{call, expect};
use axum::extract::Path;

const PERSON: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const AUTHOR: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const CONNECTION: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const OTHER: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
const ISSUER: &str = "https://issuer.test";
const ME: &str = "/api/v1/me";
const ACTIVITY: &str = "/api/v1/account/agent-activity";

fn proof(subject: &str) -> (Value, Value) {
    let at = now();
    (
        json!({"iss":ISSUER,"sub":subject,"aud":ORIGIN,"iat":at,"exp":at+60,"jti":ObjectId::new().to_hex(),"nyx_service_id":CONNECTION}),
        json!({"iss":ISSUER,"sub":subject,"aud":ISSUER,"iat":at,"exp":at+300,"jti":ObjectId::new().to_hex(),
            "token_type":"access","delegated":true,"delegation_origin":"service","scope":"account:read","act":{"sub":"personal-portal"}}),
    )
}

fn headers(assertion: &Value, delegation: &Value) -> HeaderMap {
    let mut result = HeaderMap::new();
    result.insert(IDENTITY_HEADER, signed(assertion).parse().unwrap());
    result.insert(DELEGATION_HEADER, signed(delegation).parse().unwrap());
    result
}

fn personal(subject: &str) -> HeaderMap {
    let (identity, delegation) = proof(subject);
    headers(&identity, &delegation)
}

fn personal_key() -> Value {
    json!({"id":CONNECTION,"slug":"personal-portal","is_active":true,"credential_source":{"type":"personal"},
        "source":"custom","has_node_binding":false,"endpoint_url":ORIGIN,"identity_propagation_mode":"jwt","identity_jwt_audience":ORIGIN,
        "inject_delegation_token":true,"delegation_token_scope":"account:read","forward_access_token":false,
        "auth_method":"none","credential_type":"none"})
}

struct MockIdentity {
    key: Arc<Mutex<Value>>,
    profile: Arc<Mutex<Value>>,
    service: MockServer,
    settings: Settings,
}
impl MockIdentity {
    async fn new() -> Self {
        let key = Arc::new(Mutex::new(personal_key()));
        let profile = Arc::new(Mutex::new(
            json!({"id":PERSON,"user_type":"person","is_active":true}),
        ));
        let service = MockServer::start(
            Router::new()
                .route("/jwks", get(jwks))
                .route(
                    "/api/v1/orgs/portal/members/{id}/authorization",
                    get(|Path(id): Path<String>| async move {
                        let role = if id == PERSON { "admin" } else { "member" };
                        Json(json!({"user_id":id,"role":role,"revoked_at":null}))
                    }),
                )
                .route(
                    "/api/v1/keys/{id}",
                    get({
                        let key = key.clone();
                        move |Path(id): Path<String>, headers: HeaderMap| {
                            let value = key.lock().unwrap().clone();
                            async move {
                                assert_eq!(id, CONNECTION);
                                assert!(headers["authorization"]
                                    .to_str()
                                    .unwrap()
                                    .starts_with("Bearer ey"));
                                Json(value)
                            }
                        }
                    }),
                )
                .route(
                    "/api/v1/users/me",
                    get({
                        let profile = profile.clone();
                        move |headers: HeaderMap| {
                            let value = profile.lock().unwrap().clone();
                            async move {
                                assert!(headers["authorization"]
                                    .to_str()
                                    .unwrap()
                                    .starts_with("Bearer ey"));
                                Json(value)
                            }
                        }
                    }),
                ),
        )
        .await;
        let mut settings = mongo_settings();
        for (key, value) in [
            ("NYXID_JWT_ISSUER", ISSUER),
            ("NYXID_SERVICE_ID", "registered"),
            ("NYXID_JWKS_URL", "https://issuer.test/jwks"),
            ("NYXID_JWT_AUDIENCE", "registered-portal"),
            ("NYXID_ORG_ID", "portal"),
        ] {
            settings.insert(key.into(), value.into());
        }
        Self {
            key,
            profile,
            service,
            settings,
        }
    }
    async fn app(&self) -> App {
        let mut app = Application::new(defaults(), &self.settings).await.unwrap();
        let state = Arc::get_mut(&mut app).unwrap();
        let base = &self.service.url;
        state.org_base = base.clone();
        state.identity.test_key_url(base.join("jwks").unwrap());
        assert!(state
            .browser
            .as_ref()
            .unwrap()
            .provider
            .set(Provider {
                issuer: ISSUER.into(),
                authorization_endpoint: base.join("authorize").unwrap(),
                token_endpoint: base.join("token").unwrap(),
                jwks_uri: base.join("jwks").unwrap(),
                introspection_endpoint: None
            })
            .is_ok());
        app
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn personal_connection_reads_identity_and_uses_account_bound_paper_routes() {
    let upstream = MockIdentity::new().await;
    let app = upstream.app().await;
    let once = personal(PERSON);
    assert_eq!(
        expect(&app, M::GET, ME, &once, Value::Null, 200).await,
        json!({"subject":PERSON,"serviceId":CONNECTION})
    );
    let second_instance = upstream.app().await;
    expect(&second_instance, M::GET, ACTIVITY, &once, Value::Null, 401).await;
    let monitor = "/api/v1/admin/research/dispatch";
    let delegated = personal(PERSON);
    let sample = expect(&app, M::GET, monitor, &delegated, Value::Null, 200).await;
    assert_eq!(sample["subject"], PERSON);
    expect(
        &second_instance,
        M::GET,
        monitor,
        &delegated,
        Value::Null,
        401,
    )
    .await;
    upstream.profile.lock().unwrap()["id"] = json!(AUTHOR);
    expect(&app, M::GET, monitor, &personal(AUTHOR), Value::Null, 403).await;
    upstream.profile.lock().unwrap()["id"] = json!(PERSON);
    let (identity, mut expired) = proof(PERSON);
    expired["exp"] = json!(now() - 120);
    expect(
        &app,
        M::GET,
        monitor,
        &headers(&identity, &expired),
        Value::Null,
        401,
    )
    .await;
    let concurrent = personal(PERSON);
    let (a, b) = tokio::join!(
        call(&app, M::GET, ME, concurrent.clone(), Value::Null),
        call(&second_instance, M::GET, ME, concurrent, Value::Null)
    );
    assert!(
        (a.0 == StatusCode::OK && b.0 == StatusCode::UNAUTHORIZED)
            || (b.0 == StatusCode::OK && a.0 == StatusCode::UNAUTHORIZED)
    );
    expect(
        &app,
        M::GET,
        "/api/v1/admin/papers/cases",
        &personal(PERSON),
        Value::Null,
        401,
    )
    .await;
    let (mut registered, _) = proof(PERSON);
    registered["aud"] = json!("registered-portal");
    registered["nyx_service_id"] = json!("registered");
    let mut trusted = HeaderMap::new();
    trusted.insert(IDENTITY_HEADER, signed(&registered).parse().unwrap());
    expect(&app, M::GET, ME, &trusted, Value::Null, 200).await;
    expect(&app, M::GET, ME, &trusted, Value::Null, 401).await;

    upstream.profile.lock().unwrap()["id"] = json!(AUTHOR);
    let input = inventory('a');
    for (declared, error) in [
        (None, "agent_disclosure_required"),
        (
            Some(
                json!({"agents":[{"tool":"test","model":"fixture-v2","role":"author"},{"tool":"test","model":" UnKnOw ","role":"review"}]}),
            ),
            "agent_disclosure_real_model_required",
        ),
    ] {
        let mut content = input.clone();
        if let Some(value) = declared {
            content["agentDisclosure"] = value;
        }
        let (status, headers, body) =
            crate::test_http::raw_call(&app, M::POST, PAPERS, personal(AUTHOR), content).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], error);
        assert!(!headers.contains_key("x-agent-disclosure-id"));
    }
    let (status, headers, paper) = call(&app, M::POST, PAPERS, personal(AUTHOR), input).await;
    assert_eq!(status, StatusCode::OK);
    let receipt_path = format!(
        "/api/v1/account/agent-disclosures/{}",
        headers["x-agent-disclosure-id"].to_str().unwrap()
    );
    let receipt = expect(
        &app,
        M::GET,
        &receipt_path,
        &personal(AUTHOR),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(receipt["objectId"], paper["id"]);
    assert_eq!(receipt["outcome"], "accepted");
    assert_eq!(receipt["reference"], PAPERS);

    assert_eq!(
        expect(
            &app,
            M::GET,
            MINE,
            &browser(&app, AUTHOR, None),
            Value::Null,
            200
        )
        .await["papers"][0]["id"],
        paper["id"]
    );
    assert!(
        expect(&app, M::POST, CLAIM, &personal(AUTHOR), Value::Null, 200).await["paper"].is_null()
    );
    upstream.profile.lock().unwrap()["id"] = json!(PERSON);
    let task = expect(&app, M::POST, CLAIM, &personal(PERSON), Value::Null, 200).await;
    assert_eq!(task["paper"]["id"], paper["id"]);
    let report = ballot(&task);
    expect(&app, M::POST, CAST, &personal(PERSON), report.clone(), 200).await;
    let review = format!("{ACTIVITY}/{}/review", paper["id"].as_str().unwrap());
    assert_eq!(
        expect(&app, M::GET, &review, &personal(PERSON), Value::Null, 200).await["report"],
        report
    );
    let web = expect(
        &app,
        M::GET,
        ACTIVITY,
        &browser(&app, PERSON, None),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(
        web,
        expect(&app, M::GET, ACTIVITY, &personal(PERSON), Value::Null, 200).await
    );
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn personal_connection_enforces_signed_delegation_and_live_owned_connection() {
    let upstream = MockIdentity::new().await;
    let app = upstream.app().await;
    for (field, invalid) in [
        ("nyx_service_id", json!("not-a-uuid")),
        ("aud", json!("registered-portal")),
        ("iss", json!("https://other.test")),
        ("jti", json!("")),
        ("exp", json!(now() + 600)),
    ] {
        let (mut a, d) = proof(PERSON);
        a[field] = invalid;
        expect(&app, M::GET, ME, &headers(&a, &d), Value::Null, 401).await;
    }
    for (field, invalid) in [
        ("sub", json!(OTHER)),
        ("iss", json!("https://other.test")),
        ("aud", json!(ORIGIN)),
        ("scope", json!("account:read proxy")),
        ("exp", json!(now() + 3600)),
        ("iat", json!(now() + 40)),
        ("delegation_origin", json!("oauth")),
        ("delegated", json!(false)),
        ("sa", json!(true)),
        ("token_type", json!("refresh")),
    ] {
        let (a, mut d) = proof(PERSON);
        d[field] = invalid;
        expect(&app, M::GET, ME, &headers(&a, &d), Value::Null, 401).await;
    }
    let (a, mut d) = proof(PERSON);
    d["act"]["sub"] = json!("another-service");
    expect(&app, M::GET, ME, &headers(&a, &d), Value::Null, 403).await;
    let mut forwarded = personal(PERSON);
    let delegation = forwarded.remove(DELEGATION_HEADER).unwrap();
    forwarded.insert(
        "authorization",
        format!("Bearer {}", delegation.to_str().unwrap())
            .parse()
            .unwrap(),
    );
    expect(&app, M::GET, ME, &forwarded, Value::Null, 401).await;
    for (field, invalid) in [
        ("id", json!(OTHER)),
        ("is_active", json!(false)),
        ("credential_source", json!({"type":"org"})),
        ("catalog_service_id", json!(OTHER)),
        ("catalog_service_slug", json!("catalogue")),
        ("node_id", json!(OTHER)),
        ("has_node_binding", json!(true)),
        ("source", json!("catalog")),
        ("endpoint_url", json!("https://other.test")),
        ("endpoint_url", json!(format!("{ORIGIN}/nested"))),
        ("identity_propagation_mode", json!("headers")),
        ("identity_jwt_audience", json!("wrong")),
        ("inject_delegation_token", json!(false)),
        ("delegation_token_scope", json!("proxy")),
        ("forward_access_token", json!(true)),
        ("auth_method", json!("bearer")),
        ("api_key_id", json!(OTHER)),
        ("credential_type", json!("oauth2")),
    ] {
        let mut record = personal_key();
        record[field] = invalid;
        *upstream.key.lock().unwrap() = record;
        expect(&app, M::GET, ME, &personal(PERSON), Value::Null, 403).await;
    }
    *upstream.key.lock().unwrap() = personal_key();
    for (field, invalid) in [
        ("id", json!(OTHER)),
        ("is_active", json!(false)),
        ("user_type", json!("service_account")),
    ] {
        let mut record = json!({"id":PERSON,"is_active":true,"user_type":"person"});
        record[field] = invalid;
        *upstream.profile.lock().unwrap() = record;
        expect(&app, M::GET, ME, &personal(PERSON), Value::Null, 403).await;
    }
    app.store.db.drop().await.unwrap();
}
