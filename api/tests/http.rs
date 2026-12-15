use crate::{router, App};
use axum::{
    body::{to_bytes, Body},
    http::{HeaderMap, Method, Request, StatusCode},
};
use serde_json::{json, Value};
use tower::ServiceExt;

pub(crate) async fn call(
    app: &App,
    method: Method,
    path: &str,
    headers: HeaderMap,
    body: Value,
) -> (StatusCode, HeaderMap, Value) {
    // Simulate current agent clients when a test exercises an existing domain operation.
    // Tests that check missing or malformed declarations call raw_call directly.
    let mut body = body;
    if path.starts_with("/api/v1/")
        && !path.starts_with("/api/v1/account/agent-disclosures/")
        && matches!(
            method,
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        )
        && crate::auth::proxy_request(&headers)
        && body.get("agentDisclosure").is_none()
    {
        if body.is_null() {
            body = json!({});
        }
        if let Some(object) = body.as_object_mut() {
            object.insert("agentDisclosure".into(), json!({"agents":[{"tool":"test-client","model":"fixture-v1","role":"exercise the original route"}]}));
        }
    }
    raw_call(app, method, path, headers, body).await
}

pub(crate) async fn raw_call(
    app: &App,
    method: Method,
    path: &str,
    headers: HeaderMap,
    body: Value,
) -> (StatusCode, HeaderMap, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    req.headers_mut().extend(headers);
    let (parts, body) = router(app.clone())
        .await
        .unwrap()
        .oneshot(req)
        .await
        .unwrap()
        .into_parts();
    let bytes = to_bytes(body, 8 << 20).await.unwrap();
    (
        parts.status,
        parts.headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}
pub(crate) async fn expect(
    app: &App,
    m: Method,
    path: &str,
    h: &HeaderMap,
    body: Value,
    status: u16,
) -> Value {
    let (s, _, value) = call(app, m, path, h.clone(), body).await;
    assert_eq!(s.as_u16(), status);
    value
}

#[path = "public_stats.rs"]
pub(crate) mod public_stats;

#[test]
fn startup_selects_tls_provider_before_dispatch() {
    // The provider is process-wide. Isolate this check from other client tests.
    const CHILD: &str = "L4H_TEST_TLS_STARTUP";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "test_http::startup_selects_tls_provider_before_dispatch",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }

    assert!(rustls::crypto::CryptoProvider::get_default().is_none());
    // The test arguments take the usage-error path without opening any sockets.
    assert_eq!(crate::main(), std::process::ExitCode::FAILURE);
    let provider = rustls::crypto::CryptoProvider::get_default().expect("startup TLS provider");
    rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap();
}
