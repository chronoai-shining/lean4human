use crate::auth::{DELEGATION_HEADER, IDENTITY_HEADER};
use axum::{
    extract::{MatchedPath, Request},
    middleware::Next,
    response::Response,
};
use std::time::Instant;
use summer::tracing::{event, Level};
use uuid::Uuid;

// verus-boundary 48af8a0aa052e282b5a53740923f3af2c3803aa528b2170bf224edfc26836c3b Declares the Tokio task-local key for the current HTTP request.
pub(crate) fn http_request_id() -> &'static tokio::task::LocalKey<Uuid> {
    tokio::task_local! { static REQUEST_ID: Uuid; }
    &REQUEST_ID
}

/// A completed operation. Callers supply stable names so the same query works across replicas.
// verus-boundary da8243c96429388d08c20148fb667729f0e2f4fdac7a205f3a4bc5ac408fc37e Emits the measured monotonic duration and the caller's operation and outcome to tracing.
pub(crate) fn operation_timing(operation: &'static str, outcome: &'static str, started: Instant) {
    let duration_ms = started.elapsed().as_secs_f64() * 1000.0;
    event!(
        Level::INFO,
        event = "operation_timing",
        operation,
        outcome,
        duration_ms
    );
}

// verus-boundary f65cefd57c23bfed302bea27c1fd1ad6d7a67e167da1f1f46cc30d96df6e172f Awaits the supplied operation, records its latency and result label, and returns the original result.
pub(crate) async fn timed_result<T, E>(
    operation: &'static str,
    work: impl std::future::IntoFuture<Output = Result<T, E>>,
) -> Result<T, E> {
    let started = Instant::now();
    let result = work.await;
    operation_timing(
        operation,
        if result.is_ok() { "ok" } else { "error" },
        started,
    );
    result
}

// verus-boundary dc9dff082b95644c089facefbe2efc7b43318032019e68bc525fad3b22265e31 Reads matched Axum routes and credential-header presence, assigns a request ID and emits the level and diagnostic payload selected by request_log.
pub(super) async fn request(mut request: Request, next: Next) -> Response {
    let started = Instant::now();
    let id = Uuid::new_v4();
    request.extensions_mut().insert(id);
    let request_id = id.to_string();
    // Extension methods and unmatched paths can contain arbitrary user input.
    let method = request.method().clone();
    let method = match method.as_str() {
        known @ ("GET" | "HEAD" | "POST" | "PUT" | "DELETE" | "PATCH" | "OPTIONS" | "CONNECT"
        | "TRACE") => known,
        _ => "OTHER",
    };
    let matched = request.extensions().get::<MatchedPath>().cloned();
    let route = matched.as_ref().map_or("unmatched", MatchedPath::as_str);
    let credential_headers = matches!(
        (method, route),
        ("GET", "/api/v1/me")
            | (
                "POST",
                "/api/v1/papers" | "/api/v1/papers/review-task" | "/api/v1/papers/reviews"
            )
    )
    .then(|| {
        (
            request.headers().contains_key(IDENTITY_HEADER),
            request.headers().contains_key(DELEGATION_HEADER),
        )
    });
    let mut response = http_request_id()
        .scope(
            id,
            crate::provisioning::github::delegate::scope(next.run(request)),
        )
        .await;
    response.headers_mut().insert(
        "x-request-id",
        request_id.parse().expect("UUID is an ASCII header value"),
    );
    let status = response.status();
    let duration_ms = started.elapsed().as_millis() as u64;
    macro_rules! completion {
        ($level:expr $(, $field:ident)*) => {
            event!($level, event = "http_request", %request_id, method, route, status = status.as_u16(), duration_ms $(, $field)*)
        };
    }
    use crate::runtime_policy::RequestLog;
    match crate::runtime_policy::request_log(
        status.as_u16(),
        credential_headers,
        response
            .extensions()
            .get::<crate::problems::CatalogFailure>(),
        route == "/api/healthz",
    ) {
        RequestLog::Credentials((identity_header_present, delegation_header_present)) => {
            completion!(
                Level::WARN,
                identity_header_present,
                delegation_header_present
            );
        }
        RequestLog::Catalog(failure) => {
            let catalog_stage = failure.stage;
            let error_kind = failure.kind;
            let mongodb_code = failure.code;
            completion!(Level::ERROR, catalog_stage, error_kind, mongodb_code);
        }
        RequestLog::Error => completion!(Level::ERROR),
        RequestLog::Warning => completion!(Level::WARN),
        RequestLog::Debug => completion!(Level::DEBUG),
        RequestLog::Info => completion!(Level::INFO),
    }
    response
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        future::Future,
        io::{self, Write},
        sync::{Arc, Mutex},
    };
    use summer::tracing::instrument::WithSubscriber;

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    pub(crate) async fn capture<T>(work: impl Future<Output = T>) -> (T, Vec<serde_json::Value>) {
        let bytes = Buffer::default();
        let writer = bytes.clone();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_writer(move || writer.clone())
            .finish();
        let result = work.with_subscriber(subscriber).await;
        let bytes = bytes.0.lock().unwrap();
        let records = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        (result, records)
    }
}
