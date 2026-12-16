use crate::{runtime_policy, ApiError};
use axum::{
    extract::{MatchedPath, Request, State},
    http::{header::RETRY_AFTER, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Semaphore, time::Instant};

/// The three counters belong to one API replica. Their keys are matched routes
/// installed by Axum. Forwarded client headers never select a counter.
pub(super) struct Limits {
    public_problems: Arc<crate::problems::PublicProblems>,
    in_flight: Arc<Semaphore>,
    admission: crate::telemetry::Admission,
    research_waiters: Semaphore,
    page_requests: Semaphore,
    page_reads: Semaphore,
    epoch: Instant,
    catalog: Mutex<(u64, u32)>,
    votes: Mutex<(u64, u32)>,
    auth: Mutex<(u64, u32)>,
}

impl Limits {
    // verus-boundary 4e24259fb6382207c872a4815ff8b07299c94e0861fa918e43ba4052d2d48462 Allocates process-local handler, waiter and page_read_slots semaphores, clock and route counters for Axum.
    pub(super) fn new(public_problems: Arc<crate::problems::PublicProblems>) -> Self {
        const CAPACITY: usize = 32;
        let in_flight = Arc::new(Semaphore::new(CAPACITY));
        let admission = crate::telemetry::Admission::new(
            &opentelemetry::global::meter("lean4human-api"),
            in_flight.clone(),
            CAPACITY,
        );
        Self {
            public_problems,
            in_flight,
            admission,
            page_requests: Semaphore::new(CAPACITY),
            page_reads: Semaphore::new(runtime_policy::page_read_slots(CAPACITY)),
            // A simultaneous start of 50 watchers can fill 32 handlers.
            research_waiters: Semaphore::new(18),
            epoch: Instant::now(),
            catalog: Default::default(),
            votes: Default::default(),
            auth: Default::default(),
        }
    }
}

impl Limits {
    // verus-boundary 7903c010055bbdafaa648024b593189a7d5bd0985868f4dcfee247956b6166dc Selects a server-registered Axum route counter, samples its clock under the lock and applies origin_window_count.
    fn charge(&self, bucket: &Mutex<(u64, u32)>) -> bool {
        let mut window = bucket.lock().expect("origin counter lock");
        let now = self.epoch.elapsed().as_secs();
        if let Some(count) = runtime_policy::origin_window_count(window.0 == now, window.1, 64) {
            *window = (now, count);
            true
        } else {
            false
        }
    }
}

// verus-boundary 937f60deec8c5a5d3565213bfd551d86b32eaada77fa749131143824b95374e6 Acquires Tokio permits using page_wait_seconds and research_wait_seconds and runs the Axum handler within the original origin_deadline_seconds budget.
pub(super) async fn admit(State(limits): State<Arc<Limits>>, req: Request, next: Next) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str)
        .unwrap_or_default();
    let auth = route.starts_with("/api/auth/nyxid/");
    let list = matches!(route, "/api/v1/problems" | "/api/v1/paper-works");
    let detail = matches!(
        route,
        "/api/v1/problems/{problemId}" | "/api/v1/paper-works/{id}"
    );
    let lane = runtime_policy::origin_lane(
        route == "/api/healthz",
        detail || (list && crate::problems::catalog_search(req.uri().query())),
        route == "/api/v1/problems/{problemId}/vote",
        auth,
    );
    use runtime_policy::OriginLane;
    let within_rate = match lane {
        OriginLane::Health => return next.run(req).await,
        OriginLane::Catalog => limits.charge(&limits.catalog),
        OriginLane::Votes => limits.charge(&limits.votes),
        OriginLane::Auth => limits.charge(&limits.auth),
        OriginLane::Other => true,
    };
    if !within_rate {
        let mut response =
            ApiError(StatusCode::TOO_MANY_REQUESTS, "origin_rate_limited").into_response();
        response
            .headers_mut()
            .insert(RETRY_AFTER, "1".parse().unwrap());
        return response;
    }
    let started = Instant::now();
    let busy = || {
        limits.admission.rejected.add(1, &[]);
        ApiError(StatusCode::SERVICE_UNAVAILABLE, "origin_busy").into_response()
    };
    // Waiting for a list read must not consume a handler needed by unrelated
    // requests. Both permits are released on cancellation or early return.
    let wait = runtime_policy::page_wait_seconds(
        matches!(*req.method(), Method::GET | Method::HEAD),
        route == "/api/v1/problems",
    );
    let _page = if wait > 0 {
        let Ok(request) = limits.page_requests.try_acquire() else {
            return busy();
        };
        let Ok(Ok(read)) = tokio::time::timeout_at(
            started + Duration::from_secs(wait),
            limits.page_reads.acquire(),
        )
        .await
        else {
            return busy();
        };
        Some((request, read))
    } else {
        None
    };
    let _slot = match limits.in_flight.try_acquire() {
        Ok(slot) => slot,
        Err(_) => {
            let wait = runtime_policy::research_wait_seconds(
                req.method() == Method::GET,
                route == "/api/v1/research/access",
                route == "/api/v1/research/dispatch",
            );
            if wait == 0 {
                return busy();
            }
            let Ok(_waiting) = limits.research_waiters.try_acquire() else {
                return busy();
            };
            let Ok(Ok(slot)) = tokio::time::timeout_at(
                started + Duration::from_secs(wait),
                limits.in_flight.acquire(),
            )
            .await
            else {
                return busy();
            };
            slot
        }
    };
    let _handler = limits.admission.admitted();
    let deadline = runtime_policy::origin_deadline_seconds(
        matches!(*req.method(), Method::GET | Method::HEAD),
        route == "/api/v1/admin/backups/catalog",
        auth,
        list || detail
            || matches!(lane, OriginLane::Votes)
            || route == "/api/v1/problems/{problemId}/proofs",
        limits.public_problems.evidence_prepared.initialized(),
    );
    // A WebSocket upgrade returns its handshake response here. The upgraded
    // socket has its own semaphore and heartbeat for the rest of its lifetime.
    tokio::time::timeout_at(started + Duration::from_secs(deadline), next.run(req))
        .await
        .unwrap_or_else(|_| ApiError(StatusCode::GATEWAY_TIMEOUT, "origin_timeout").into_response())
}

#[cfg(test)]
impl Limits {
    pub(crate) fn with_test_meter(
        meter: &opentelemetry::metrics::Meter,
    ) -> (Arc<Self>, Arc<Semaphore>) {
        let mut limits = Self::new(Default::default());
        let slots = limits.in_flight.clone();
        limits.admission =
            crate::telemetry::Admission::new(meter, slots.clone(), slots.available_permits());
        (Arc::new(limits), slots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request as HttpRequest, routing::get, Router};
    use tower::ServiceExt;

    async fn call(router: &Router, path: &str) -> Response {
        let request = HttpRequest::get(path).body(Body::empty()).unwrap();
        router.clone().oneshot(request).await.unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn slow_problem_pages_leave_capacity_for_other_reads_and_recover() {
        const PAGE: &str = "/api/v1/problems";
        let limits = Arc::new(Limits::new(Default::default()));
        let router = Router::new()
            .route(
                PAGE,
                get(|| async { tokio::time::sleep(Duration::from_millis(500)).await }),
            )
            .route("/api/app", get(|| async {}))
            .route(
                "/other",
                get(|| async { std::future::pending::<()>().await }),
            )
            .route("/api/v1/problems/tags", get(|| async {}))
            .route("/api/auth/nyxid/session", get(|| async {}))
            .route("/api/healthz", get(|| async {}))
            .layer(axum::middleware::from_fn_with_state(limits.clone(), admit));
        let mut pending = Vec::new();
        for _ in 0..32 {
            let mut page = Box::pin(call(&router, PAGE));
            assert!(futures_util::poll!(&mut page).is_pending());
            pending.push(page);
        }
        let started = Instant::now();
        assert_eq!(
            call(&router, PAGE).await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        for path in [
            "/api/app",
            "/api/v1/problems/tags",
            "/api/auth/nyxid/session",
            "/api/healthz",
        ] {
            assert_eq!(call(&router, path).await.status(), StatusCode::OK, "{path}");
        }
        assert_eq!(started.elapsed(), Duration::ZERO);
        assert_eq!(limits.in_flight.available_permits(), 1);
        let mut other = Box::pin(call(&router, "/other"));
        assert!(futures_util::poll!(&mut other).is_pending());
        assert_eq!(limits.in_flight.available_permits(), 0);
        assert_eq!(
            call(&router, "/api/app").await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(call(&router, "/api/healthz").await.status(), StatusCode::OK);
        drop(other);
        assert_eq!(call(&router, "/api/app").await.status(), StatusCode::OK);
        let completed = futures_util::future::join_all(pending).await;
        assert!(completed.iter().all(|v| v.status() == StatusCode::OK));
        assert_eq!(started.elapsed(), Duration::from_secs(1));
        assert_eq!(limits.in_flight.available_permits(), 32);
        assert_eq!(call(&router, PAGE).await.status(), StatusCode::OK);
    }

    #[tokio::test(start_paused = true)]
    async fn page_queue_respects_deadline_cancellation_and_head() {
        const PAGE: &str = "/api/v1/problems";
        let limits = Arc::new(Limits::new(Default::default()));
        let router = Router::new()
            .route(PAGE, get(|| async {}))
            .layer(axum::middleware::from_fn_with_state(limits.clone(), admit));
        let full = limits.page_reads.acquire_many(31).await.unwrap();
        let mut queued = Box::pin(call(&router, PAGE));
        assert!(futures_util::poll!(&mut queued).is_pending());
        assert_eq!(limits.page_requests.available_permits(), 31);
        drop(queued);
        assert_eq!(limits.page_requests.available_permits(), 32);
        let start = Instant::now();
        let req = HttpRequest::head(PAGE).body(Body::empty()).unwrap();
        let response = router.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(start.elapsed(), Duration::from_secs(2));
        assert_eq!(limits.page_requests.available_permits(), 32);
        assert_eq!(limits.in_flight.available_permits(), 32);
        drop(full);
        assert_eq!(call(&router, PAGE).await.status(), StatusCode::OK);
    }

    #[tokio::test(start_paused = true)]
    async fn origin_rejects_full_capacity_and_recovers_across_route_groups_and_seconds() {
        let limits = Arc::new(Limits::new(Default::default()));
        let router = Router::new()
            .route("/api/healthz", get(|| async {}))
            .route("/api/v1/problems", get(|| async {}))
            .route("/api/v1/problems/{problemId}", get(|| async {}))
            .route("/api/v1/problems/{problemId}/vote", get(|| async {}))
            .route("/api/auth/nyxid/session", get(|| async {}))
            .layer(axum::middleware::from_fn_with_state(limits.clone(), admit));
        let all = limits.in_flight.acquire_many(32).await.unwrap();
        assert_eq!(call(&router, "/api/healthz").await.status(), StatusCode::OK);
        assert_eq!(
            call(&router, "/api/v1/problems").await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        drop(all);
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..64 {
            assert_eq!(
                call(&router, "/api/v1/problems?q=math").await.status(),
                StatusCode::OK
            );
        }
        assert_eq!(
            call(&router, "/api/v1/problems?locale=en").await.status(),
            StatusCode::OK
        );
        assert_eq!(
            call(&router, "/api/v1/problems?%71=math").await.status(),
            StatusCode::TOO_MANY_REQUESTS
        );
        let limited = call(&router, "/api/v1/problems/example").await;
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(limited.headers()[RETRY_AFTER], "1");
        assert_eq!(
            call(&router, "/api/v1/problems/example/vote")
                .await
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            call(&router, "/api/auth/nyxid/session").await.status(),
            StatusCode::OK
        );
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(
            call(&router, "/api/v1/problems/example").await.status(),
            StatusCode::OK
        );
    }

    #[tokio::test(start_paused = true)]
    async fn paper_works_share_catalog_budget_and_recover_after_saturation() {
        let limits = Arc::new(Limits::new(Default::default()));
        let router = Router::new()
            .route("/api/v1/problems", get(|| async {}))
            .route("/api/v1/paper-works", get(|| async {}))
            .route("/api/v1/paper-works/{id}", get(|| async {}))
            .layer(axum::middleware::from_fn_with_state(limits.clone(), admit));
        let search = "/api/v1/problems?q=math";
        let detail = "/api/v1/paper-works/example";
        let page = "/api/v1/paper-works?cursor=example";
        for _ in 0..2 {
            for _ in 0..63 {
                assert_eq!(call(&router, search).await.status(), StatusCode::OK);
            }
            assert_eq!(
                call(&router, "/api/v1/paper-works?q=math").await.status(),
                StatusCode::OK
            );
            assert_eq!(
                call(&router, detail).await.status(),
                StatusCode::TOO_MANY_REQUESTS
            );
            assert_eq!(call(&router, page).await.status(), StatusCode::OK);

            let full = limits.in_flight.acquire_many(32).await.unwrap();
            let limited = call(&router, detail).await;
            assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(limited.headers()[RETRY_AFTER], "1");
            assert_eq!(
                call(&router, page).await.status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
            drop(full);
            assert_eq!(call(&router, page).await.status(), StatusCode::OK);
            tokio::time::advance(Duration::from_millis(999)).await;
            assert_eq!(
                call(&router, search).await.status(),
                StatusCode::TOO_MANY_REQUESTS
            );
            tokio::time::advance(Duration::from_millis(1)).await;
            assert_eq!(call(&router, detail).await.status(), StatusCode::OK);
            tokio::time::advance(Duration::from_secs(1)).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn research_start_waits_only_for_a_bounded_burst() {
        const ACCESS: &str = "/api/v1/research/access";
        const SOCKET: &str = "/api/v1/research/dispatch";
        let limits = Arc::new(Limits::new(Default::default()));
        let router = Router::new()
            .route(ACCESS, get(|| async {}))
            .route(SOCKET, get(|| async {}))
            .route("/api/v1/research/presence", get(|| async {}))
            .layer(axum::middleware::from_fn_with_state(limits.clone(), admit));
        let all = limits.in_flight.acquire_many(32).await.unwrap();
        let mut burst = Vec::new();
        for path in [ACCESS, SOCKET].into_iter().cycle().take(18) {
            let mut pending = Box::pin(call(&router, path));
            assert!(futures_util::poll!(&mut pending).is_pending());
            burst.push(pending);
        }
        let started = Instant::now();
        for path in [ACCESS, SOCKET, "/api/v1/research/presence"] {
            assert_eq!(
                call(&router, path).await.status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
        assert_eq!(started.elapsed(), Duration::ZERO);
        drop(burst.pop());
        let mut replacement = Box::pin(call(&router, SOCKET));
        assert!(futures_util::poll!(&mut replacement).is_pending());
        tokio::time::advance(Duration::from_millis(1999)).await;
        assert!(futures_util::poll!(&mut replacement).is_pending());
        tokio::time::advance(Duration::from_millis(1)).await;
        assert_eq!(replacement.await.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(started.elapsed(), Duration::from_secs(2));
        for request in burst {
            assert_eq!(request.await.status(), StatusCode::SERVICE_UNAVAILABLE);
        }
        let mut access = Box::pin(call(&router, ACCESS));
        let mut socket = Box::pin(call(&router, SOCKET));
        assert!(futures_util::poll!(&mut access).is_pending());
        assert!(futures_util::poll!(&mut socket).is_pending());
        drop(all);
        assert_eq!(access.await.status(), StatusCode::OK);
        assert_eq!(socket.await.status(), StatusCode::OK);
        assert_eq!(limits.in_flight.available_permits(), 32);
    }

    #[tokio::test(start_paused = true)]
    async fn origin_deadline_releases_slot_and_preserves_long_operation_budget() {
        async fn delayed() {
            tokio::time::sleep(Duration::from_secs(21)).await;
        }
        let limits = Arc::new(Limits::new(Default::default()));
        let router = Router::new()
            .route("/api/v1/problems", get(delayed).post(delayed))
            .route("/api/v1/admin/backups/catalog", get(delayed))
            .layer(axum::middleware::from_fn_with_state(limits.clone(), admit));
        assert_eq!(
            call(&router, "/api/v1/problems").await.status(),
            StatusCode::OK
        );
        limits.public_problems.evidence_prepared.set(()).unwrap();
        assert_eq!(
            call(&router, "/api/v1/problems").await.status(),
            StatusCode::GATEWAY_TIMEOUT
        );
        assert_eq!(limits.in_flight.available_permits(), 32);
        assert_eq!(
            call(&router, "/api/v1/admin/backups/catalog")
                .await
                .status(),
            StatusCode::OK
        );
        let write = HttpRequest::post("/api/v1/problems")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            router.oneshot(write).await.unwrap().status(),
            StatusCode::OK
        );
    }
}
