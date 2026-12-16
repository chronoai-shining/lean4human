use super::*;
use axum::{body::Body, routing::get, Router};
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry_sdk::{
    error::OTelSdkResult,
    metrics::{data::ResourceMetrics, exporter::PushMetricExporter, Temporality},
    trace::{SpanData, SpanExporter},
};
use std::sync::Arc;
use summer::tracing::instrument::WithSubscriber as _;
use tower::ServiceExt as _;
use tracing_subscriber::layer::SubscriberExt as _;

const SECRET: &str = "s3cr3t-value";

fn settings(pairs: &[(&str, &str)]) -> crate::Settings {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn without_an_endpoint_every_signal_stays_off() {
    let signals = Signals::from_env(&settings(&[
        ("OTEL_METRICS_EXPORTER", "otlp"),
        ("OTEL_LOGS_EXPORTER", "otlp"),
        ("OTEL_SERVICE_NAME", "api"),
    ]));
    assert_eq!(signals, Signals::default());
    let telemetry = Telemetry::build(signals, &Export::Environment);
    assert!(telemetry.metrics.is_none() && telemetry.traces.is_none());
    assert!(!traces_enabled());
}

#[test]
fn platform_settings_enable_metrics_and_traces_and_ignore_logs() {
    let platform = [
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318"),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
        ("OTEL_METRICS_EXPORTER", "otlp"),
        ("OTEL_TRACES_EXPORTER", "otlp"),
    ];
    let both = Signals {
        metrics: true,
        traces: true,
    };
    // Varying only the log settings never changes the selection: logs stay on stdout.
    for logs in [
        &[][..],
        &[("OTEL_LOGS_EXPORTER", "otlp")],
        &[("OTEL_LOGS_EXPORTER", "none")],
        &[
            ("OTEL_LOGS_EXPORTER", "otlp"),
            (
                "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
                "http://logs:4318/v1/logs",
            ),
        ],
    ] {
        let mut env = platform.to_vec();
        env.extend_from_slice(logs);
        assert_eq!(Signals::from_env(&settings(&env)), both, "{logs:?}");
    }
    // A logs-only endpoint enables nothing.
    let logs_only = settings(&[
        (
            "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
            "http://logs:4318/v1/logs",
        ),
        ("OTEL_METRICS_EXPORTER", "otlp"),
        ("OTEL_LOGS_EXPORTER", "otlp"),
        ("OTEL_TRACES_EXPORTER", "otlp"),
    ]);
    assert_eq!(Signals::from_env(&logs_only), Signals::default());
    let mut no_traces = platform.to_vec();
    no_traces[3] = ("OTEL_TRACES_EXPORTER", "none");
    assert!(!Signals::from_env(&settings(&no_traces)).traces);
    let mut disabled = platform.to_vec();
    disabled.push(("OTEL_SDK_DISABLED", "TRUE"));
    assert_eq!(Signals::from_env(&settings(&disabled)), Signals::default());
}

#[test]
fn trace_export_requires_an_explicit_otlp_selector_and_endpoint() {
    let endpoint = (
        "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
        "http://unused.invalid/v1/traces",
    );
    for selector in [
        None,
        Some(""),
        Some("none"),
        Some("console"),
        Some("not-otlp"),
    ] {
        let mut pairs = vec![endpoint];
        if let Some(value) = selector {
            pairs.push(("OTEL_TRACES_EXPORTER", value));
        }
        assert_eq!(Signals::from_env(&settings(&pairs)), Signals::default());
    }
    let opt_in = ("OTEL_TRACES_EXPORTER", "console, otlp");
    assert_eq!(Signals::from_env(&settings(&[opt_in])), Signals::default());
    assert_eq!(
        Signals::from_env(&settings(&[endpoint, opt_in])),
        Signals {
            metrics: false,
            traces: true
        }
    );
}

#[tokio::test]
async fn shared_endpoint_records_metrics_without_implicit_traces() {
    let shared = ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://unused.invalid");
    for pairs in [
        vec![shared],
        vec![
            shared,
            ("OTEL_METRICS_EXPORTER", "otlp"),
            ("OTEL_LOGS_EXPORTER", "otlp"),
        ],
        vec![shared, ("OTEL_TRACES_EXPORTER", "none")],
        vec![(
            "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT",
            "http://unused.invalid/v1/metrics",
        )],
    ] {
        let signals = Signals::from_env(&settings(&pairs));
        assert_eq!(
            signals,
            Signals {
                metrics: true,
                traces: false
            }
        );
        let exporter = Captured::default();
        let provider = SdkMeterProvider::builder()
            .with_periodic_exporter(exporter.clone())
            .build();
        let instruments = Box::leak(Box::new(Instruments::new(&provider.meter(SCOPE))));
        let fields = SpanFields::default();
        let subscriber = tracing_subscriber::registry().with(SpansOnly(fields.clone()));
        let response = async {
            assert!(redis_span("GET").is_disabled());
            routes(Http {
                traces: signals.traces,
                instruments,
            })
            .oneshot(sensitive_request("/api/v1/problems/example"))
            .await
            .unwrap()
        }
        .with_subscriber(subscriber)
        .await;
        assert_eq!(response.status(), 200);
        assert!(fields.0.lock().unwrap().is_empty());
        assert_eq!(fields.1.load(std::sync::atomic::Ordering::SeqCst), 0);
        provider.force_flush().unwrap();
        let data = exporter.0.lock().unwrap().join("\n");
        assert!(data.contains("http.server.request.duration"));
        assert!(data.contains("/api/v1/problems/{problemId}"));
        provider.shutdown().unwrap();
    }
}

#[test]
fn signal_rules_cover_unset_lists_and_signal_endpoints() {
    assert!(signal_enabled(None, None, None, Some("http://c:4318")));
    assert!(signal_enabled(
        None,
        Some("console, otlp"),
        Some("http://c/v1/traces"),
        None
    ));
    assert!(!signal_enabled(
        None,
        Some("none"),
        None,
        Some("http://c:4318")
    ));
    assert!(!signal_enabled(None, Some("otlp"), Some(" "), Some("")));
    assert!(!signal_enabled(
        Some("true"),
        Some("otlp"),
        None,
        Some("http://c:4318")
    ));
    assert!(signal_enabled(
        Some("false"),
        Some("otlp"),
        None,
        Some("http://c:4318")
    ));
}

#[derive(Clone, Default)]
struct Captured(Arc<std::sync::Mutex<Vec<String>>>);

impl PushMetricExporter for Captured {
    async fn export(&self, metrics: &ResourceMetrics) -> OTelSdkResult {
        self.0.lock().unwrap().push(format!("{metrics:?}"));
        Ok(())
    }
    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }
    fn shutdown_with_timeout(&self, _: Duration) -> OTelSdkResult {
        Ok(())
    }
    fn temporality(&self) -> Temporality {
        Temporality::Cumulative
    }
}

#[test]
fn github_cache_metrics_include_both_read_paths_and_all_outcomes() {
    let exporter = Captured::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let lookups = CacheLookups::new(&provider.meter(SCOPE));
    for cache in ["pinned_file", "ancestry"] {
        for outcome in ["hit", "miss", "bypass", "error"] {
            lookups.record(cache, outcome);
        }
    }
    provider.force_flush().unwrap();
    let batch = exporter.0.lock().unwrap()[0].clone();
    assert!(batch.contains("lean4human.cache.lookups"));
    for cache in ["pinned_file", "ancestry"] {
        assert_eq!(batch.matches(cache).count(), 4);
    }
    for outcome in ["hit", "miss", "bypass", "error"] {
        assert_eq!(batch.matches(outcome).count(), 2);
    }
    provider.shutdown().unwrap();
}

fn sensitive_request(uri: &str) -> axum::http::Request<Body> {
    axum::http::Request::builder()
        .uri(uri)
        .header("authorization", format!("Bearer {SECRET}"))
        .header("cookie", format!("session={SECRET}"))
        .header(crate::auth::IDENTITY_HEADER, SECRET)
        .header(crate::auth::DELEGATION_HEADER, SECRET)
        .body(Body::empty())
        .unwrap()
}

fn routes(http: Http) -> Router {
    Router::new()
        .route("/api/v1/problems/{problemId}", get(|| async { "ok" }))
        .layer(axum::middleware::from_fn_with_state(http, super::http))
}

#[tokio::test]
async fn request_metrics_use_the_route_template_and_no_request_data() {
    let exporter = Captured::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let instruments: &'static Instruments =
        Box::leak(Box::new(Instruments::new(&provider.meter(SCOPE))));
    let uri = format!("/api/v1/problems/{SECRET}?email=someone%40example.org&token={SECRET}");
    let response = routes(Http {
        traces: false,
        instruments,
    })
    .oneshot(sensitive_request(&uri))
    .await
    .unwrap();
    assert_eq!(response.status(), 200);
    let unmatched = routes(Http {
        traces: false,
        instruments,
    })
    .oneshot(sensitive_request(&format!("/{SECRET}")))
    .await
    .unwrap();
    assert_eq!(unmatched.status(), 404);
    provider.force_flush().unwrap();
    let exported = exporter.0.lock().unwrap().join("\n");
    assert!(
        exported.contains("http.server.request.duration"),
        "{exported}"
    );
    assert!(exported.contains("http.server.active_requests"));
    assert!(exported.contains("\"/api/v1/problems/{problemId}\""));
    assert!(exported.contains("\"unmatched\""));
    assert!(exported.contains("http.response.status_code"));
    for leaked in [
        SECRET,
        "someone",
        "example.org",
        "email",
        "token",
        "Bearer",
        "session",
    ] {
        assert!(!exported.contains(leaked), "{leaked} in {exported}");
    }
    provider.shutdown().unwrap();
}

/// Records every span field name and value a trace layer would receive.
#[derive(Clone, Default)]
struct SpanFields(
    Arc<std::sync::Mutex<Vec<(String, String)>>>,
    Arc<std::sync::atomic::AtomicUsize>,
);

impl field::Visit for SpanFields {
    fn record_debug(&mut self, field: &field::Field, value: &dyn std::fmt::Debug) {
        self.0
            .lock()
            .unwrap()
            .push((field.name().to_owned(), format!("{value:?}")));
    }
}

impl<S: tracing::Subscriber> Layer<S> for SpanFields {
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        _: &tracing::span::Id,
        _: Context<'_, S>,
    ) {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        attrs.record(&mut self.clone());
    }
    fn on_record(
        &self,
        _: &tracing::span::Id,
        values: &tracing::span::Record<'_>,
        _: Context<'_, S>,
    ) {
        values.record(&mut self.clone());
    }
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        event.record(&mut self.clone());
    }
}

/// Keeps every finished span so a test can read the trace IDs the SDK would export.
#[derive(Clone, Debug, Default)]
struct ExportedSpans(Arc<std::sync::Mutex<Vec<SpanData>>>);

impl SpanExporter for ExportedSpans {
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        self.0.lock().unwrap().extend(batch);
        Ok(())
    }
}

#[tokio::test]
async fn request_spans_carry_only_method_route_and_status() {
    let fields = SpanFields::default();
    let exported = ExportedSpans::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exported.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(SpansOnly(fields.clone()))
        .with(trace_layer(&provider));
    let uri = format!("/api/v1/problems/{SECRET}?token={SECRET}");
    let response = routes(Http {
        traces: true,
        instruments: instruments(),
    })
    .oneshot(sensitive_request(&uri))
    .with_subscriber(subscriber)
    .await
    .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(fields.1.load(std::sync::atomic::Ordering::SeqCst), 1);
    let fields = fields.0.lock().unwrap().clone();
    let names: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "otel.name",
            "otel.kind",
            "http.request.method",
            "http.route",
            "trace_id",
            "http.response.status_code"
        ]
    );
    assert!(fields.contains(&(
        "http.route".into(),
        "\"/api/v1/problems/{problemId}\"".into()
    )));
    for (_, value) in &fields {
        assert!(!value.contains(SECRET), "{value}");
    }
    // The request log's trace_id is the exported server span's trace ID, not a placeholder.
    let logged = fields
        .iter()
        .find(|(name, _)| name == "trace_id")
        .map(|(_, value)| value.clone())
        .unwrap();
    let spans = exported.0.lock().unwrap().clone();
    let server: Vec<_> = spans
        .iter()
        .filter(|span| span.name == "GET /api/v1/problems/{problemId}")
        .collect();
    assert_eq!(server.len(), 1, "{spans:?}");
    let trace_id = server[0].span_context.trace_id();
    assert_ne!(trace_id, opentelemetry::TraceId::INVALID);
    assert_eq!(logged, trace_id.to_string());
    provider.shutdown().unwrap();
}

#[test]
fn only_this_crates_spans_are_exported() {
    let exported = ExportedSpans::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exported.clone())
        .build();
    let dispatch =
        tracing::Dispatch::new(tracing_subscriber::registry().with(trace_layer(&provider)));
    tracing::dispatcher::with_default(&dispatch, || {
        // Dependency spans can carry peer addresses, peer IDs and request URIs.
        drop(tracing::debug_span!(target: "libp2p_swarm", "dial").entered());
        drop(tracing::debug_span!(target: "tower_http::trace::on_request", "request").entered());
        drop(tracing::debug_span!(target: "hyper_util::client", "connect").entered());
        // A crate whose name only starts with this crate's name is still a dependency.
        drop(tracing::info_span!(target: "chrono_app_api_extra", "lookalike").entered());
        drop(tracing::info_span!(target: "chrono_app_api_extra::peer", "lookalike").entered());
        // This crate's own module paths, and its bare name, are exported.
        drop(tracing::info_span!(target: "chrono_app_api", "crate").entered());
        let _span = tracing::info_span!("http.server.request").entered();
    });
    let names: Vec<String> = exported
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|span| span.name.to_string())
        .collect();
    assert_eq!(names, ["crate", "http.server.request"]);
    provider.shutdown().unwrap();
}

#[test]
fn own_target_is_this_crate_or_a_module_under_it() {
    // The span targets above are literals; they test this crate only while its name is this.
    assert_eq!(env!("CARGO_CRATE_NAME"), "chrono_app_api");
    for (target, own) in [
        ("chrono_app_api", true),
        ("chrono_app_api::telemetry", true),
        ("chrono_app_api::telemetry::tests", true),
        ("chrono_app_api_extra", false),
        ("chrono_app_api_extra::peer", false),
        ("chrono_app_apix::y", false),
        ("chrono_app_api:x", false),
        ("chrono_app", false),
        ("", false),
        ("libp2p_swarm", false),
    ] {
        assert_eq!(own_target(target), own, "{target}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_stops_waiting_after_its_budget() {
    let collector = StalledCollector::start();
    let signals = Signals::from_env(&settings(&[
        ("OTEL_EXPORTER_OTLP_ENDPOINT", collector.endpoint.as_str()),
        ("OTEL_TRACES_EXPORTER", "otlp"),
    ]));
    // Each export to the stalled collector waits its full 3 s timeout.
    let telemetry = Telemetry::build(
        signals,
        &Export::Fixed {
            endpoint: collector.endpoint.clone(),
            timeout: Duration::from_secs(3),
        },
    );
    let provider = telemetry.traces.clone().unwrap();
    let dispatch =
        tracing::Dispatch::new(tracing_subscriber::registry().with(trace_layer(&provider)));
    tracing::dispatcher::with_default(&dispatch, || {
        drop(tracing::info_span!("http.server.request").entered());
    });
    let meter = telemetry.metrics.as_ref().unwrap().meter(SCOPE);
    Instruments::new(&meter)
        .http_duration
        .record(0.01, &http_attributes("GET", "/api/app", 200));
    let stopping = Instant::now();
    telemetry.shutdown_within(Duration::from_millis(300)).await;
    let waited = stopping.elapsed();
    let paths = collector.close();
    assert!(waited < Duration::from_millis(1500), "{waited:?}");
    for expected in ["/v1/metrics", "/v1/traces"] {
        assert!(paths.contains(expected), "collector saw {paths:?}");
    }
}

/// Set in the child copy of this test binary: the stalled collector's endpoint.
const EXIT_CHILD: &str = "L4H_TELEMETRY_EXIT_CHILD";

/// The child: a multi-thread runtime like `#[tokio::main]` exports to a stalled collector,
/// stops telemetry within 300 ms, then drops the runtime and lets the process exit.
fn stalled_exit_child(endpoint: String) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let signals = Signals::from_env(&settings(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint.as_str()),
            ("OTEL_TRACES_EXPORTER", "otlp"),
        ]));
        // Each export to the stalled collector waits its full 20 s timeout.
        let telemetry = Telemetry::build(
            signals,
            &Export::Fixed {
                endpoint,
                timeout: Duration::from_secs(20),
            },
        );
        let provider = telemetry.traces.clone().unwrap();
        let dispatch =
            tracing::Dispatch::new(tracing_subscriber::registry().with(trace_layer(&provider)));
        tracing::dispatcher::with_default(&dispatch, || {
            drop(tracing::info_span!("http.server.request").entered());
        });
        let meter = telemetry.metrics.as_ref().unwrap().meter(SCOPE);
        Instruments::new(&meter)
            .http_duration
            .record(0.01, &http_attributes("GET", "/api/app", 200));
        telemetry.shutdown_within(Duration::from_millis(300)).await;
    });
    drop(runtime);
}

#[test]
fn process_exit_is_bounded_with_a_stalled_exporter() {
    if let Ok(endpoint) = std::env::var(EXIT_CHILD) {
        return stalled_exit_child(endpoint);
    }
    let collector = StalledCollector::start();
    let started = Instant::now();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "telemetry::tests::process_exit_is_bounded_with_a_stalled_exporter",
            "--test-threads=1",
            "--quiet",
        ])
        .env(EXIT_CHILD, &collector.endpoint)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    let lived = started.elapsed();
    assert!(status.success(), "{status}");
    // Start-up, the 300 ms budget and exit. A teardown that waits for the stalled export lives
    // past 5 s (the SDK caps its own wait there), far beyond this bound.
    assert!(
        lived < Duration::from_secs(3),
        "the process lived {lived:?}"
    );
    // The bound held while an export was actually stuck: the span batch reached the collector.
    let paths = collector.close();
    assert!(paths.contains("/v1/traces"), "collector saw {paths:?}");
    assert!(
        paths
            .iter()
            .all(|p| p == "/v1/traces" || p == "/v1/metrics"),
        "collector saw {paths:?}"
    );
}

/// A collector that accepts connections, reports each request path and never answers.
struct StalledCollector {
    endpoint: String,
    paths: std::sync::mpsc::Receiver<String>,
    seen: Vec<String>,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl StalledCollector {
    fn start() -> Self {
        use std::io::{BufRead as _, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let (sender, paths) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut held = Vec::new();
            while !stopping.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(1)))
                            .unwrap();
                        let mut line = String::new();
                        let _ = BufReader::new(&stream).read_line(&mut line);
                        if let Some(path) = line.split_whitespace().nth(1) {
                            let _ = sender.send(path.to_owned());
                        }
                        held.push(stream);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Self {
            endpoint,
            paths,
            seen: Vec::new(),
            stop,
            thread,
        }
    }

    /// Waits until every path has been requested at least once since the collector started.
    fn await_contact(&mut self, expected: &[&str], deadline: Instant) {
        while !expected
            .iter()
            .all(|path| self.seen.iter().any(|s| s == path))
        {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.paths.recv_timeout(left) {
                Ok(path) => self.seen.push(path),
                Err(_) => panic!("collector saw only {:?}, expected {expected:?}", self.seen),
            }
        }
    }

    /// Stops accepting connections and returns every distinct path that was requested.
    fn close(mut self) -> std::collections::BTreeSet<String> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().unwrap();
        self.seen.extend(self.paths.try_iter());
        self.seen.into_iter().collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unresponsive_collector_never_blocks_recording() {
    let mut collector = StalledCollector::start();
    // The platform may ask for OTLP logs too; only metrics and traces may reach the collector.
    let signals = Signals::from_env(&settings(&[
        ("OTEL_EXPORTER_OTLP_ENDPOINT", collector.endpoint.as_str()),
        ("OTEL_TRACES_EXPORTER", "otlp"),
        (
            "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
            collector.endpoint.as_str(),
        ),
        ("OTEL_LOGS_EXPORTER", "otlp"),
    ]));
    let telemetry = Telemetry::build(
        signals,
        &Export::Fixed {
            endpoint: collector.endpoint.clone(),
            timeout: Duration::from_millis(200),
        },
    );
    let tracer = telemetry.traces.as_ref().unwrap().tracer(SCOPE);
    let dispatch = tracing::Dispatch::new(tracing_subscriber::registry().with(SpansOnly(
        tracing_opentelemetry::layer().with_tracer(tracer),
    )));
    let meter = telemetry.metrics.as_ref().unwrap().meter(SCOPE);
    let instruments = Instruments::new(&meter);
    // Fill more than one span batch so the exporter reaches the stalled collector first.
    tracing::dispatcher::with_default(&dispatch, || {
        for _ in 0..1_024 {
            let _span = tracing::info_span!("http.server.request").entered();
        }
    });
    collector.await_contact(&["/v1/traces"], Instant::now() + Duration::from_secs(15));
    let started = Instant::now();
    tracing::dispatcher::with_default(&dispatch, || {
        for _ in 0..20_000 {
            let _span = tracing::info_span!("http.server.request").entered();
            tracing::info!(
                event = "operation_timing",
                operation = "load",
                outcome = "ok"
            );
            instruments
                .http_duration
                .record(0.01, &http_attributes("GET", "/api/app", 200));
        }
    });
    let recorded = started.elapsed();
    assert!(
        recorded < Duration::from_secs(2),
        "recording waited for the exporter: {recorded:?}"
    );
    let stopping = Instant::now();
    telemetry.shutdown().await;
    assert!(stopping.elapsed() < Duration::from_secs(20));
    // Shutdown exported the final metrics to the same collector.
    collector.await_contact(&["/v1/metrics"], Instant::now() + Duration::from_secs(5));
    let paths = collector.close();
    assert_eq!(
        paths,
        ["/v1/metrics", "/v1/traces"].map(String::from).into(),
        "no other signal, logs included, may reach the collector"
    );
}

#[test]
fn database_labels_are_bounded_names_never_arguments() {
    use mongodb::bson::doc;
    let find = doc! {"find": "proofProblems", "filter": {"email": SECRET}};
    assert_eq!(command_collection("find", &find), Some("proofProblems"));
    let more = doc! {"getMore": 42_i64, "collection": "threads"};
    assert_eq!(command_collection("getMore", &more), Some("threads"));
    assert_eq!(command_collection("ping", &doc! {"ping": 1}), None);
    assert_eq!(mongo_operation("find"), "find");
    assert_eq!(mongo_operation(SECRET), "_OTHER");

    let mut commands = MongoCommands::default();
    commands.start(1, Some("proofProblems"));
    commands.start(2, Some("bad name/with spaces"));
    assert_eq!(
        commands.inflight.get(&1).map(|c| &**c),
        Some("proofProblems")
    );
    assert!(!commands.inflight.contains_key(&2));
    for n in 0..100 {
        commands.start(10 + n, Some(&format!("c{n}")));
    }
    assert_eq!(commands.collections.len(), MAX_COLLECTIONS);
    assert_eq!(commands.inflight.get(&109).map(|c| &**c), Some("_OTHER"));

    let mut cmd = redis::cmd("set");
    cmd.arg(SECRET).arg(SECRET);
    assert_eq!(redis_command(&cmd), "SET");
    assert_eq!(redis_command(&redis::cmd("eval_ro")), "EVAL_RO");
    assert_eq!(redis_command(&redis::cmd(SECRET)), "_OTHER");
}

#[tokio::test(flavor = "multi_thread")]
async fn metrics_only_shutdown_attempts_export_even_if_collector_stalls() {
    let collector = StalledCollector::start();
    let signals = Signals::from_env(&settings(&[
        ("OTEL_EXPORTER_OTLP_ENDPOINT", collector.endpoint.as_str()),
        ("OTEL_METRICS_EXPORTER", "otlp"),
    ]));
    let telemetry = Telemetry::build(
        signals,
        &Export::Fixed {
            endpoint: collector.endpoint.clone(),
            timeout: Duration::from_secs(3),
        },
    );
    assert!(telemetry.traces.is_none());
    let meter = telemetry.metrics.as_ref().unwrap().meter(SCOPE);
    Instruments::new(&meter)
        .http_duration
        .record(0.02, &http_attributes("GET", "/api/v1/paper-works", 503));
    let start = Instant::now();
    telemetry.shutdown_within(Duration::from_millis(500)).await;
    let elapsed = start.elapsed();
    let paths = collector.close();
    assert!(elapsed < Duration::from_millis(1500), "{elapsed:?}");
    assert_eq!(paths, [String::from("/v1/metrics")].into_iter().collect());
}

#[test]
fn saturation_is_visible_even_after_capacity_recovers() {
    let exporter = Captured::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let slots = Arc::new(tokio::sync::Semaphore::new(32));
    let admission = Admission::new(&provider.meter(SCOPE), slots.clone(), 32);
    let all = slots.try_acquire_many(32).unwrap();
    admission.rejected.add(1, &[]);
    provider.force_flush().unwrap();
    drop(all);
    provider.force_flush().unwrap();
    let batches = exporter.0.lock().unwrap().clone();
    for (batch, used) in batches.iter().zip([32, 0]) {
        assert!(
            batch.contains("lean4human.http.handlers.used")
                && batch.contains("lean4human.capacity"),
            "{batch}"
        );
        assert!(
            batch.contains(&format!("value: {used},"))
                || batch.contains(&format!("value: {used} }}")),
            "{batch}"
        );
        assert!(
            batch.contains("lean4human.http.handlers.rejected"),
            "{batch}"
        );
    }
    assert!(batches.len() >= 2);
    provider.shutdown().unwrap();
}

#[derive(Default, Clone, Debug)]
struct RequestSnapshot {
    causes: HashMap<String, u64>,
    responses: HashMap<(String, String, String), u64>,
    active: Vec<i64>,
    rejected: u64,
    invalid: Vec<String>,
}

#[derive(Default, Clone)]
struct RequestExport(Arc<Mutex<RequestSnapshot>>);

impl PushMetricExporter for RequestExport {
    async fn export(&self, metrics: &ResourceMetrics) -> OTelSdkResult {
        use opentelemetry_sdk::metrics::data::{AggregatedMetrics as A, MetricData as D};
        let mut snapshot = RequestSnapshot::default();
        for metric in metrics.scope_metrics().flat_map(|s| s.metrics()) {
            match (metric.name(), metric.data()) {
                ("http.server.request.duration", A::F64(D::Histogram(h))) => {
                    for p in h.data_points() {
                        let attrs: HashMap<_, _> = p
                            .attributes()
                            .map(|a| (a.key.as_str(), a.value.to_string()))
                            .collect();
                        let cause = attrs.get("error.type").cloned().unwrap_or_default();
                        snapshot.responses.insert(
                            (
                                attrs.get("http.route").cloned().unwrap_or_default(),
                                attrs
                                    .get("http.response.status_code")
                                    .cloned()
                                    .unwrap_or_default(),
                                cause.clone(),
                            ),
                            p.count(),
                        );
                        if attrs.len() != 4
                            || p.attributes().count() != 4
                            || attrs.get("http.request.method").map(String::as_str) != Some("GET")
                            || attrs.get("http.route").map(String::as_str)
                                != Some("/api/v1/paper-works")
                            || attrs.get("http.response.status_code").map(String::as_str)
                                != Some("503")
                            || snapshot.causes.insert(cause, p.count()).is_some()
                        {
                            snapshot
                                .invalid
                                .push("unexpected duration attributes".to_owned());
                        }
                    }
                }
                ("http.server.active_requests", A::I64(D::Sum(s))) => {
                    snapshot.active.extend(s.data_points().map(|p| p.value()));
                }
                ("lean4human.http.handlers.rejected", A::U64(D::Sum(s))) => {
                    snapshot.rejected = s.data_points().map(|p| p.value()).sum();
                }
                _ => {}
            }
        }
        if format!("{metrics:?}").contains(SECRET) {
            snapshot.invalid.push("private marker".to_owned());
        }
        *self.0.lock().unwrap() = snapshot;
        Ok(())
    }
    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }
    fn shutdown_with_timeout(&self, _: Duration) -> OTelSdkResult {
        Ok(())
    }
    fn temporality(&self) -> Temporality {
        Temporality::Cumulative
    }
}

impl RequestExport {
    fn check(&self, provider: &SdkMeterProvider, causes: &HashMap<String, u64>, rejected: u64) {
        provider.force_flush().unwrap();
        let snapshot = self.0.lock().unwrap().clone();
        assert!(snapshot.invalid.is_empty(), "{snapshot:?}");
        assert_eq!(&snapshot.causes, causes);
        assert_eq!(snapshot.rejected, rejected);
        if !causes.is_empty() {
            assert_eq!(snapshot.active, [0]);
        }
    }
}
#[tokio::test]
async fn paper_list_503_metrics_distinguish_known_causes_without_exporting_arbitrary_codes() {
    use axum::http::StatusCode;
    let exporter = RequestExport::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let instruments = Box::leak(Box::new(Instruments::new(&provider.meter(SCOPE))));
    let mut causes = HashMap::new();
    for code in [
        "origin_busy",
        "database_unavailable",
        "invalid_paper_record",
        "catalog_data_unavailable",
        SECRET,
    ] {
        let router = Router::new()
            .route(
                "/api/v1/paper-works",
                get(move || async move { crate::ApiError(StatusCode::SERVICE_UNAVAILABLE, code) }),
            )
            .layer(axum::middleware::from_fn_with_state(
                Http {
                    traces: false,
                    instruments,
                },
                http,
            ));
        let response = router
            .oneshot(sensitive_request("/api/v1/paper-works?locale=zh"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["error"],
            code
        );
        let cause = if code == SECRET { "other_503" } else { code };
        causes.insert(cause.to_owned(), 1);
        exporter.check(&provider, &causes, 0);
    }
    provider.shutdown().unwrap();
}

#[tokio::test]
async fn paper_list_busy_is_counted_only_when_admission_denies_the_request() {
    use axum::http::StatusCode;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let exporter = RequestExport::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let meter = provider.meter(SCOPE);
    let instruments = Box::leak(Box::new(Instruments::new(&meter)));
    let (limits, slots) = crate::ingress::Limits::with_test_meter(&meter);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let router = Router::new()
        .route(
            "/api/v1/paper-works",
            get(move || async move {
                seen.fetch_add(1, Ordering::SeqCst);
                crate::ApiError(StatusCode::SERVICE_UNAVAILABLE, "database_unavailable")
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            limits,
            crate::ingress::admit,
        ))
        .layer(axum::middleware::from_fn_with_state(
            Http {
                traces: false,
                instruments,
            },
            http,
        ));
    let mut causes = HashMap::new();
    exporter.check(&provider, &causes, 0);
    let mut permits = Some(slots.try_acquire_many(32).unwrap());
    for (expected, count) in [("origin_busy", 0), ("database_unavailable", 1)] {
        let response = router
            .clone()
            .oneshot(sensitive_request("/api/v1/paper-works?locale=zh"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["error"],
            expected
        );
        assert_eq!(calls.load(Ordering::SeqCst), count);
        causes.insert(expected.to_owned(), 1);
        exporter.check(&provider, &causes, 1);
        drop(permits.take());
        assert_eq!(slots.available_permits(), 32);
    }
    provider.shutdown().unwrap();
}

#[derive(Clone, Default)]
struct PoolExport(Arc<Mutex<HashMap<String, f64>>>);

impl PushMetricExporter for PoolExport {
    async fn export(&self, metrics: &ResourceMetrics) -> OTelSdkResult {
        use opentelemetry_sdk::metrics::data::{AggregatedMetrics as A, MetricData as D};
        let mut values = self.0.lock().unwrap();
        values.clear();
        for metric in metrics.scope_metrics().flat_map(|s| s.metrics()) {
            let key = |attrs: Vec<&KeyValue>| {
                let mut parts = vec![metric.name().to_string()];
                for attr in attrs {
                    assert!(!attr.value.to_string().contains(SECRET));
                    if attr.key.as_str() != "db.system.name" {
                        parts.push(attr.value.to_string());
                    }
                }
                parts[1..].sort();
                parts.join("/")
            };
            match metric.data() {
                A::U64(D::Gauge(g)) => {
                    for p in g.data_points() {
                        values.insert(key(p.attributes().collect()), p.value() as f64);
                    }
                }
                A::U64(D::Sum(s)) => {
                    for p in s.data_points() {
                        values.insert(key(p.attributes().collect()), p.value() as f64);
                    }
                }
                A::F64(D::Histogram(h)) => {
                    for p in h.data_points() {
                        values.insert(
                            format!("{}:count", key(p.attributes().collect())),
                            p.count() as f64,
                        );
                        values.insert(key(p.attributes().collect()), p.sum());
                    }
                }
                _ => panic!("unexpected instrument"),
            }
        }
        Ok(())
    }
    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }
    fn shutdown_with_timeout(&self, _: Duration) -> OTelSdkResult {
        Ok(())
    }
    fn temporality(&self) -> Temporality {
        Temporality::Cumulative
    }
}

#[test]
fn mongo_pool_ignores_abandoned_checkouts_and_reports_observed_failures() {
    use mongodb::event::{cmap::*, EventHandler};
    let exporter = PoolExport::default();
    let provider = SdkMeterProvider::builder()
        .with_view(|instrument| {
            // The SDK can omit unused counters from every exported batch.
            assert!(!matches!(
                instrument.name(),
                "db.client.connection.pending_requests" | "db.client.connection.timeouts"
            ));
            None
        })
        .with_periodic_exporter(exporter.clone())
        .build();
    let EventHandler::Callback(send) = mongo_pool_handler(&provider.meter(SCOPE), 8) else {
        panic!()
    };
    let snapshot = || {
        provider.force_flush().unwrap();
        exporter.0.lock().unwrap().clone()
    };
    macro_rules! event {
        ($kind:ident, $ty:ty, $host:expr, $json:expr) => {{
            let mut e: $ty = serde_json::from_value($json).unwrap();
            e.address = mongodb::options::ServerAddress::parse($host).unwrap();
            send(CmapEvent::$kind(e));
        }};
    }
    use serde_json::json;
    for host in [SECRET, "secondary"] {
        event!(PoolCreated, PoolCreatedEvent, host, json!({}));
        event!(
            ConnectionReady,
            ConnectionReadyEvent,
            host,
            json!({"connectionId":1})
        );
        event!(
            ConnectionCheckoutStarted,
            ConnectionCheckoutStartedEvent,
            host,
            json!({})
        );
    }
    // The first checkout on this pool was cancelled after starting. Only the
    // second checkout produces a terminal event. The other server is still waiting.
    event!(
        ConnectionCheckoutStarted,
        ConnectionCheckoutStartedEvent,
        SECRET,
        json!({})
    );
    let mut out: ConnectionCheckedOutEvent =
        serde_json::from_value(json!({"connectionId":1})).unwrap();
    out.address = mongodb::options::ServerAddress::parse(SECRET).unwrap();
    out.duration = Duration::from_millis(125);
    send(CmapEvent::ConnectionCheckedOut(out));
    let v = snapshot();
    assert_eq!(v["db.client.connection.max/mongo-0"], 8.);
    assert_eq!(v["db.client.connection.count/mongo-0/used"], 1.);
    assert_eq!(v["db.client.connection.count/idle/mongo-1"], 1.);
    assert_eq!(v["db.client.connection.wait_time/mongo-0"], 0.125);
    assert_eq!(v["db.client.connection.wait_time/mongo-0:count"], 1.);
    event!(
        ConnectionCheckoutFailed,
        ConnectionCheckoutFailedEvent,
        "secondary",
        json!({"reason":"connectionError"})
    );
    event!(
        ConnectionCheckedIn,
        ConnectionCheckedInEvent,
        SECRET,
        json!({"connectionId":1})
    );
    let v = snapshot();
    assert_eq!(v["db.client.connection.count/mongo-0/used"], 0.);
    assert_eq!(v["db.client.connection.count/idle/mongo-0"], 1.);
    assert!(
        !v.keys()
            .any(|key| key.starts_with("db.client.connection.pending_requests/")),
        "{v:?}"
    );
    assert!(!v
        .keys()
        .any(|key| key.starts_with("db.client.connection.timeouts/")));
    assert_eq!(v["lean4human.mongodb.checkout.failures/mongo-1"], 1.);
    event!(
        ConnectionCheckoutStarted,
        ConnectionCheckoutStartedEvent,
        "secondary",
        json!({})
    );
    event!(
        ConnectionCheckoutFailed,
        ConnectionCheckoutFailedEvent,
        "secondary",
        json!({"reason":"connectionError"})
    );
    let v = snapshot();
    assert_eq!(v["lean4human.mongodb.checkout.failures/mongo-1"], 2.);
    assert_eq!(v["db.client.connection.count/mongo-0/used"], 0.);
    assert_eq!(v["db.client.connection.count/idle/mongo-0"], 1.);
    event!(
        ConnectionClosed,
        ConnectionClosedEvent,
        SECRET,
        json!({"connectionId":1,"reason":"idle"})
    );
    event!(PoolClosed, PoolClosedEvent, "secondary", json!({}));
    let v = snapshot();
    assert_eq!(v["db.client.connection.count/idle/mongo-0"], 0.);
    assert_eq!(v["db.client.connection.max/mongo-1"], 0.);
    // Late connection events can outlive a closed pool even without overlap.
    event!(PoolClosed, PoolClosedEvent, SECRET, json!({}));
    event!(PoolCreated, PoolCreatedEvent, SECRET, json!({}));
    event!(
        ConnectionCheckedOut,
        ConnectionCheckedOutEvent,
        SECRET,
        json!({"connectionId":1})
    );
    let v = snapshot();
    assert_eq!(v["db.client.connection.count/mongo-0/used"], 0.);
    assert_eq!(v["lean4human.mongodb.pool.ambiguous/mongo-0"], 1.);
    // The driver provides no generation ID when two pools overlap.
    event!(PoolCreated, PoolCreatedEvent, "independent", json!({}));
    let assert_quarantined = || {
        let v = snapshot();
        assert_eq!(v["lean4human.mongodb.pool.ambiguous/mongo-0"], 1.);
        assert_eq!(v["db.client.connection.max/mongo-0"], 0.);
        assert_eq!(v["db.client.connection.count/mongo-0/used"], 0.);
        assert_eq!(v["db.client.connection.count/idle/mongo-0"], 0.);
        assert_eq!(v["db.client.connection.wait_time/mongo-0:count"], 1.);
        assert_eq!(v["db.client.connection.max/mongo-2"], 8.);
        assert_eq!(v["lean4human.mongodb.pool.ambiguous/mongo-2"], 0.);
    };
    event!(PoolCreated, PoolCreatedEvent, SECRET, json!({}));
    assert_quarantined();
    event!(
        ConnectionReady,
        ConnectionReadyEvent,
        SECRET,
        json!({"connectionId":1})
    );
    event!(PoolClosed, PoolClosedEvent, SECRET, json!({}));
    assert_quarantined();
    event!(
        ConnectionReady,
        ConnectionReadyEvent,
        SECRET,
        json!({"connectionId":2})
    );
    let v = snapshot();
    assert_eq!(v["db.client.connection.max/mongo-0"], 0.);
    assert_eq!(v["db.client.connection.count/mongo-0/used"], 0.);
    assert_eq!(v["db.client.connection.count/idle/mongo-0"], 0.);
    assert_eq!(v["lean4human.mongodb.pool.ambiguous/mongo-0"], 1.);
    event!(PoolClosed, PoolClosedEvent, SECRET, json!({}));
    assert_quarantined();
    event!(PoolCreated, PoolCreatedEvent, SECRET, json!({}));
    event!(
        ConnectionReady,
        ConnectionReadyEvent,
        SECRET,
        json!({"connectionId":1})
    );
    event!(
        ConnectionCheckedOut,
        ConnectionCheckedOutEvent,
        SECRET,
        json!({"connectionId":1})
    );
    event!(
        ConnectionClosed,
        ConnectionClosedEvent,
        SECRET,
        json!({"connectionId":1,"reason":"error"})
    );
    assert_quarantined();
    let v = snapshot();
    assert_eq!(v["lean4human.mongodb.pool.ambiguous/mongo-0"], 1.);
    assert_eq!(v["db.client.connection.max/mongo-0"], 0.);
    assert_eq!(v["db.client.connection.count/idle/mongo-0"], 0.);
    provider.shutdown().unwrap();
}

#[tokio::test]
async fn pressure_observations_are_bounded_and_recover_after_collection() {
    use axum::http::StatusCode;
    let exporter = Captured::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let meter = provider.meter(SCOPE);
    let metrics: &'static Instruments = Box::leak(Box::new(Instruments::new(&meter)));
    let slots = Arc::new(tokio::sync::Semaphore::new(8));
    let admission = Admission::new(&meter, slots.clone(), 8);
    {
        let _held = slots.try_acquire_many(7).unwrap();
        let _handlers: Vec<_> = (0..7).map(|_| admission.admitted()).collect();
    }
    metrics.redis(
        redis_command(&redis::cmd("get")),
        "session",
        false,
        Duration::from_millis(2),
    );
    metrics.redis(
        redis_command(&redis::cmd(SECRET)),
        "cache",
        true,
        Duration::from_millis(4),
    );
    for (path, status, code) in [
        ("/api/v1/problems", StatusCode::TOO_MANY_REQUESTS, SECRET),
        (
            "/api/v1/problems",
            StatusCode::SERVICE_UNAVAILABLE,
            "database_unavailable",
        ),
        (
            "/api/v1/papers",
            StatusCode::GATEWAY_TIMEOUT,
            "origin_timeout",
        ),
        ("/api/v1/paper-works", StatusCode::GATEWAY_TIMEOUT, SECRET),
        ("/api/v1/papers", StatusCode::SERVICE_UNAVAILABLE, SECRET),
    ] {
        let app = Router::new()
            .route(
                path,
                get(move || async move { crate::ApiError(status, code) }),
            )
            .layer(axum::middleware::from_fn_with_state(
                Http {
                    traces: false,
                    instruments: metrics,
                },
                http,
            ));
        let response = app.oneshot(sensitive_request(path)).await.unwrap();
        assert_eq!(response.status(), status);
    }
    for result in [Some(true), Some(false), None] {
        let mut task = Job::start(metrics, "ledger", "periodic");
        if let Some(ok) = result {
            task.finish(ok);
        }
    }
    drop(Phase {
        metrics,
        start: Instant::now(),
        operation: "problems",
        label: "read",
    });
    provider.force_flush().unwrap();
    provider.force_flush().unwrap();
    let held = slots.try_acquire_many(8).unwrap();
    let handlers: Vec<_> = (0..8).map(|_| admission.admitted()).collect();
    provider.force_flush().unwrap();
    drop(handlers);
    drop(held);
    provider.force_flush().unwrap();
    provider.force_flush().unwrap();
    let batches = exporter.0.lock().unwrap().clone();
    for (i, n) in [7, 0, 8, 8, 0].into_iter().enumerate() {
        let batch = &batches[i];
        let peak = batch
            .split("lean4human.http.handlers.peak")
            .nth(1)
            .unwrap()
            .split("Metric {")
            .next()
            .unwrap();
        assert!(
            peak.contains(&format!("value: {n},")) || peak.contains(&format!("value: {n} }}")),
            "{peak}"
        );
        assert!(!batch.contains(SECRET));
        for name in [
            "lean4human.api.phase.duration",
            "lean4human.job.duration",
            "lean4human.job.active",
            "cancelled",
            "periodic",
            "database_unavailable",
            "origin_timeout",
            "other_504",
            "429",
            "lean4human.redis.purpose",
            "session",
            "_OTHER",
            "other_503",
        ] {
            assert!(batch.contains(name), "missing {name}");
        }
    }
    provider.shutdown().unwrap();
}

#[test]
fn peak_collection_keeps_cross_thread_admissions_until_release() {
    use std::sync::Barrier;
    let exporter = Captured::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let admission = Admission::new(
        &provider.meter(SCOPE),
        Arc::new(tokio::sync::Semaphore::new(32)),
        32,
    );
    let gate = Barrier::new(2);
    let flushed = std::thread::scope(|scope| {
        scope.spawn(|| {
            let held = admission.admitted();
            gate.wait();
            gate.wait();
            drop(held);
        });
        gate.wait();
        let flushed = provider.force_flush();
        gate.wait();
        flushed
    });
    flushed.unwrap();
    provider.force_flush().unwrap();
    provider.force_flush().unwrap();
    let batches = exporter.0.lock().unwrap().clone();
    for (batch, high) in batches.iter().zip([1, 1, 0]) {
        let point = batch
            .split("lean4human.http.handlers.peak")
            .nth(1)
            .unwrap()
            .split("Metric {")
            .next()
            .unwrap();
        assert!(
            point.contains(&format!("value: {high},"))
                || point.contains(&format!("value: {high} }}")),
            "{point}"
        );
    }
    assert_eq!(batches.len(), 3);
    provider.shutdown().unwrap();
}

#[tokio::test(start_paused = true)]
async fn ingress_throttle_and_deadline_are_exported() {
    use axum::http::StatusCode;
    let exporter = RequestExport::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let meter = provider.meter(SCOPE);
    let (limits, slots) = crate::ingress::Limits::with_test_meter(&meter);
    let router = Router::new()
        .route("/api/auth/nyxid/session", get(|| async {}))
        .route(
            "/api/v1/papers",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(60)).await;
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            limits,
            crate::ingress::admit,
        ))
        .layer(axum::middleware::from_fn_with_state(
            Http {
                traces: false,
                instruments: Box::leak(Box::new(Instruments::new(&meter))),
            },
            http,
        ));
    for n in 0..65 {
        let response = router
            .clone()
            .oneshot(sensitive_request("/api/auth/nyxid/session"))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            if n < 64 {
                StatusCode::OK
            } else {
                StatusCode::TOO_MANY_REQUESTS
            }
        );
    }
    let response = router
        .oneshot(sensitive_request("/api/v1/papers"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(slots.available_permits(), 32);
    provider.force_flush().unwrap();
    let snapshot = exporter.0.lock().unwrap().clone();
    assert_eq!(
        snapshot.responses,
        HashMap::from([
            (
                (
                    "/api/auth/nyxid/session".into(),
                    "200".into(),
                    String::new()
                ),
                64
            ),
            (
                (
                    "/api/auth/nyxid/session".into(),
                    "429".into(),
                    String::new()
                ),
                1
            ),
            (
                (
                    "/api/v1/papers".into(),
                    "504".into(),
                    "origin_timeout".into()
                ),
                1
            ),
        ])
    );
    assert!(!snapshot
        .invalid
        .iter()
        .any(|reason| reason == "private marker"));
    provider.shutdown().unwrap();
}

#[test]
fn mounted_tuning_respects_the_platform_and_only_matches_route_templates() {
    let dir = std::env::temp_dir().join(format!("l4h-tuning-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("otlp.json");
    let mut env = settings(&[("L4H_OTLP_CONFIG_PATH", path.to_str().unwrap())]);
    assert!(Tuning::load(&env).is_err());
    std::fs::write(
        &path,
        r#"{"metric_export_interval_ms":15000,"export_timeout_ms":3000,
        "shutdown_timeout_ms":2000,"additional_error_routes":["/api/v1/items/{id}"]}"#,
    )
    .unwrap();
    let config = Tuning::load(&env).unwrap();
    assert_eq!(config.metric_export_interval_ms, Some(15000));
    assert_eq!(
        config.timeout(&env, "METRICS"),
        Some(Duration::from_secs(3))
    );
    assert_eq!(config.shutdown_timeout_ms, Some(2000));
    assert!(config.detailed_errors("/api/v1/papers"));
    assert!(config.detailed_errors("/api/v1/items/{id}"));
    assert!(!config.detailed_errors("/api/v1/items/7"));
    assert!(!config.detailed_errors("unmatched"));
    assert_eq!(Signals::from_env(&env), Signals::default());
    env.insert("OTEL_EXPORTER_OTLP_METRICS_TIMEOUT".into(), "2500".into());
    env.insert("OTEL_METRIC_EXPORT_INTERVAL".into(), String::new());
    assert!(Tuning::load(&env)
        .unwrap()
        .metric_export_interval_ms
        .is_none());
    env.insert("OTEL_METRIC_EXPORT_INTERVAL".into(), "18000".into());
    let overridden = Tuning::load(&env).unwrap();
    assert_eq!(overridden.metric_export_interval_ms, None);
    assert_eq!(overridden.timeout(&env, "METRICS"), None);
    assert_eq!(
        overridden.timeout(&env, "TRACES"),
        Some(Duration::from_secs(3))
    );
    env.insert("OTEL_EXPORTER_OTLP_TIMEOUT".into(), "4000".into());
    assert_eq!(overridden.timeout(&env, "TRACES"), None);
    for bad in [
        "{",
        r#"{"endpoint":"not-permitted"}"#,
        r#"{"traces":true}"#,
        r#"{"metric_export_interval_ms":0}"#,
        r#"{"shutdown_timeout_ms":5001}"#,
        r#"{"export_timeout_ms":0}"#,
        r#"{"additional_error_routes":["/items?x=1"]}"#,
    ] {
        std::fs::write(&path, bad).unwrap();
        assert!(Tuning::load(&env).is_err());
    }
    std::fs::write(
        &path,
        format!("{{}}{}", " ".repeat(MAX_TUNING_BYTES as usize)),
    )
    .unwrap();
    assert!(Tuning::load(&env).is_err());
    std::fs::write(&path, SECRET).unwrap();
    let mut warning = Vec::new();
    let fallback = Tuning::read_or_default(&env, &mut warning);
    assert_eq!(fallback.export_timeout_ms, None);
    assert_eq!(
        String::from_utf8(warning).unwrap(),
        "{\"level\":\"WARN\",\"event\":\"invalid_otlp_config\"}\n"
    );
    std::fs::remove_file(path).unwrap();
    env.insert("L4H_OTLP_CONFIG_PATH".into(), dir.to_str().unwrap().into());
    assert!(Tuning::load(&env).is_err());
    std::fs::remove_dir(dir).unwrap();
    let defaults = Tuning::load(&crate::Settings::new()).unwrap();
    assert!(!defaults.detailed_errors("/api/v1/items/{id}"));
    assert!(defaults.detailed_errors("/api/v1/paper-works"));
}

#[test]
fn mounted_interval_reaches_the_collector_before_shutdown() {
    const CHILD: &str = "L4H_TEST_MOUNTED_INTERVAL";
    if std::env::var_os(CHILD).is_some() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let env = std::env::vars().collect::<crate::Settings>();
        let mut portal = summer::App::new();
        let sdk = Telemetry::start(&env, &mut portal);
        assert!(sdk.traces.is_none());
        Instruments::new(&sdk.metrics.as_ref().unwrap().meter(SCOPE))
            .http_duration
            .record(0.01, &http_attributes("GET", "/api/app", 200));
        // Wait for the parent to confirm a periodic export before any shutdown flush.
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "exported");
        return;
    }
    let collector = StalledCollector::start();
    let path = std::env::temp_dir().join(format!("l4h-export-{}.json", std::process::id()));
    let mut file = std::fs::File::create_new(&path).unwrap();
    use std::io::Write as _;
    file.write_all(br#"{"metric_export_interval_ms":1000,"export_timeout_ms":250}"#)
        .unwrap();
    drop(file);
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "telemetry::tests::mounted_interval_reaches_the_collector_before_shutdown",
            "--quiet",
        ])
        .env_clear()
        .env(CHILD, "1")
        .env("L4H_OTLP_CONFIG_PATH", &path)
        .env("OTEL_EXPORTER_OTLP_ENDPOINT", &collector.endpoint)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let observed = collector.paths.recv_timeout(Duration::from_secs(5));
    let _ = child.stdin.take().unwrap().write_all(b"exported\n");
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            break child.wait().unwrap();
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    std::fs::remove_file(path).unwrap();
    let _ = collector.close();
    assert!(status.success());
    assert_eq!(observed.unwrap(), "/v1/metrics");
}
