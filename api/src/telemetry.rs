//! OpenTelemetry metrics and traces, with platform settings and optional file-based tuning.
//! Logs are not exported over OTLP; they stay on stdout.
//!
//! Without an OTLP endpoint every signal stays disabled: no exporter, background thread or span
//! is created, and the instruments below record into the no-op global meter.
use axum::{
    extract::{MatchedPath, Request, State},
    middleware::Next,
    response::Response,
};
use opentelemetry::{
    metrics::{Counter, Histogram, Meter, ObservableGauge, UpDownCounter},
    trace::{TraceContextExt as _, TracerProvider as _},
    KeyValue,
};
use opentelemetry_otlp::{MetricExporter, Protocol, SpanExporter, WithExportConfig};
use opentelemetry_sdk::{
    metrics::{PeriodicReader, SdkMeterProvider},
    trace::SdkTracerProvider,
};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use summer::tracing::{self, field, Instrument as _, Span};
use tracing_subscriber::{filter::filter_fn, layer::Context, registry::LookupSpan, Layer};

const SCOPE: &str = "lean4human-api";
/// The longest the API waits for the final telemetry export when it stops.
const SHUTDOWN_BUDGET: Duration = Duration::from_secs(5);
/// Seconds. The semantic-convention advice for `http.server.request.duration`, reused for every
/// duration histogram so all replicas export identical buckets.
const DURATION_BUCKETS: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
];
/// Bounds the label sets that come from data the API does not choose itself.
const MAX_COLLECTIONS: usize = 64;
const MAX_INFLIGHT_COMMANDS: usize = 4096;

// The mounted file can tune existing instrumentation, never select a destination
// or enable a signal. Route names come from Axum, never from the request URI.
#[derive(Default, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Tuning {
    metric_export_interval_ms: Option<u32>,
    export_timeout_ms: Option<u32>,
    shutdown_timeout_ms: Option<u32>,
    additional_error_routes: std::collections::BTreeSet<String>,
}

const MAX_TUNING_BYTES: u64 = 16 * 1024;
static TUNING: OnceLock<Tuning> = OnceLock::new();

impl Tuning {
    // verus-boundary c909c9ed151358a867284f91f70a58d92cc06c7af883f5421adca545b3bd582d Writes a constant JSON warning without disclosing the file path or parser input.
    fn read_or_default(env: &crate::Settings, mut log: impl std::io::Write) -> Self {
        Self::load(env).unwrap_or_else(|_| {
            let _ = writeln!(log, r#"{{"level":"WARN","event":"invalid_otlp_config"}}"#);
            Self::default()
        })
    }

    // verus-boundary 10eb5c7b61f6ee4408f3a690991985722859c1ced209659d035e168711f9a989 Reads the optional mounted JSON and validates SDK timings and Axum route templates.
    fn load(env: &crate::Settings) -> Result<Self, ()> {
        let Some(path) = env.get("L4H_OTLP_CONFIG_PATH") else {
            return Ok(Self::default());
        };
        use std::io::Read as _;
        let mut options = std::fs::File::options();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            // A FIFO must not block startup before we can inspect the descriptor.
            options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
        }
        let file = options.open(path).map_err(|_| ())?;
        let meta = file.metadata().map_err(|_| ())?;
        if !meta.is_file() || meta.len() > MAX_TUNING_BYTES {
            return Err(());
        }
        let mut raw = Vec::new();
        file.take(MAX_TUNING_BYTES + 1)
            .read_to_end(&mut raw)
            .map_err(|_| ())?;
        if raw.len() as u64 > MAX_TUNING_BYTES {
            return Err(());
        }
        let mut config: Self = serde_json::from_slice(&raw).map_err(|_| ())?;
        if config.metric_export_interval_ms.is_some_and(|ms| ms < 1000)
            || config.export_timeout_ms == Some(0)
            || config
                .shutdown_timeout_ms
                .is_some_and(|ms| ms == 0 || u128::from(ms) > SHUTDOWN_BUDGET.as_millis())
            || config.additional_error_routes.iter().any(|route| {
                !route.starts_with('/')
                    || route.contains(['?', '#'])
                    || route.contains(char::is_whitespace)
            })
        {
            return Err(());
        }
        if env.contains_key("OTEL_METRIC_EXPORT_INTERVAL") {
            config.metric_export_interval_ms = None;
        }
        Ok(config)
    }

    // verus-boundary 585155efd4d69e9344485e3c0fdbb1f84a1913b8357feaed275f254458a80758 Gives SDK signal-specific and shared timeout variables priority over the mounted default.
    fn timeout(&self, env: &crate::Settings, signal: &str) -> Option<Duration> {
        if env.contains_key("OTEL_EXPORTER_OTLP_TIMEOUT")
            || env.contains_key(&format!("OTEL_EXPORTER_OTLP_{signal}_TIMEOUT"))
        {
            return None;
        }
        self.export_timeout_ms
            .map(|ms| Duration::from_millis(ms.into()))
    }

    // verus-boundary 0acdf1f171a8d9ed7ab5f9c24662955eb72fd1e6535b7cc7657f7f1e8270f6bb Matches only Axum route templates for bounded HTTP error classification.
    fn detailed_errors(&self, route: &str) -> bool {
        matches!(
            route,
            "/api/v1/paper-works" | "/api/v1/papers" | "/api/v1/problems"
        ) || self.additional_error_routes.contains(route)
    }
}

static TRACES: AtomicBool = AtomicBool::new(false);
static METRICS: AtomicBool = AtomicBool::new(false);
static INSTRUMENTS: OnceLock<Instruments> = OnceLock::new();
/// Which signals export over OTLP. Logs are never one of them: `OTEL_LOGS_EXPORTER` is ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Signals {
    pub(crate) metrics: bool,
    pub(crate) traces: bool,
}

impl Signals {
    // verus-boundary 6e5579ae2fb4e49fb3db1082eb2d78956f1a4ee39e1720d612f20d96a3036014 Reads OTEL settings and requires explicit trace exporter selection.
    pub(crate) fn from_env(env: &crate::Settings) -> Self {
        let get = |name: &str| env.get(name).map(String::as_str);
        let enabled = |signal: &str| {
            signal_enabled(
                get("OTEL_SDK_DISABLED"),
                get(&format!("OTEL_{signal}_EXPORTER")),
                get(&format!("OTEL_EXPORTER_OTLP_{signal}_ENDPOINT")),
                get("OTEL_EXPORTER_OTLP_ENDPOINT"),
            )
        };
        Self {
            metrics: enabled("METRICS"),
            // A shared endpoint alone must never opt a metrics-only app into tracing.
            traces: get("OTEL_TRACES_EXPORTER").is_some() && enabled("TRACES"),
        }
    }
}

/// Check the common SDK, exporter list and endpoint rules. The caller separately
/// requires an explicit exporter list for traces.
// verus-boundary 9bc9e91fe33511579f8cb748dec926a288f91699f7e6c52f1e5d44ae1ba0c0f5 Compares the OTEL_SDK_DISABLED, OTEL_*_EXPORTER and OTLP endpoint settings for one signal.
pub(crate) fn signal_enabled(
    sdk_disabled: Option<&str>,
    exporter: Option<&str>,
    signal_endpoint: Option<&str>,
    endpoint: Option<&str>,
) -> bool {
    let present = |value: Option<&str>| value.is_some_and(|v| !v.trim().is_empty());
    !sdk_disabled.is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
        && exporter.is_none_or(|list| list.split(',').any(|v| v.trim() == "otlp"))
        && (present(signal_endpoint) || present(endpoint))
}

/// Where exporters send data. The SDK reads
/// the endpoint, headers and batch limits from the process environment.
enum Export<'a> {
    #[cfg(test)]
    Environment,
    Tuned(&'a Tuning, &'a crate::Settings),
    #[cfg(test)]
    Fixed {
        endpoint: String,
        timeout: Duration,
    },
}

impl Export<'_> {
    // verus-boundary c538072743bfef69f41bc37c7e610e269c8177bfec131a308f4f1d27bf74d19d Configures HTTP protobuf and the optional per-export timeout on the SDK builder.
    fn configure<B: WithExportConfig>(&self, builder: B, _path: &str) -> B {
        let builder = builder.with_protocol(Protocol::HttpBinary);
        match self {
            #[cfg(test)]
            Export::Environment => builder,
            Export::Tuned(config, env) => {
                let signal = if _path == "/v1/metrics" {
                    "METRICS"
                } else {
                    "TRACES"
                };
                match config.timeout(env, signal) {
                    Some(timeout) => builder.with_timeout(timeout),
                    None => builder,
                }
            }
            #[cfg(test)]
            Export::Fixed { endpoint, timeout } => builder
                .with_endpoint(format!("{endpoint}{_path}"))
                .with_timeout(*timeout),
        }
    }
}

/// The SDK providers for the enabled signals. Keep it until shutdown.
#[derive(Default)]
pub(crate) struct Telemetry {
    pub(crate) metrics: Option<SdkMeterProvider>,
    pub(crate) traces: Option<SdkTracerProvider>,
}

impl Telemetry {
    /// Builds the enabled providers. A signal whose exporter cannot be built stays disabled.
    // verus-boundary 875bb27e6e9b16d60b01fd85c7a0c68b5a04a68b213e4fc9c2f3b3de73b83637 Builds the OTLP exporters and SDK providers for the selected signals, keeping the SDK's environment resource.
    fn build(signals: Signals, export: &Export<'_>) -> Self {
        let unavailable = |signal: &'static str| {
            tracing::warn!(event = "telemetry_exporter_unavailable", signal);
        };
        let metrics = signals
            .metrics
            .then(|| export.configure(MetricExporter::builder().with_http(), "/v1/metrics"))
            .and_then(|builder| builder.build().inspect_err(|_| unavailable("metrics")).ok())
            .map(|exporter| {
                let mut reader = PeriodicReader::builder(exporter);
                let interval = match export {
                    Export::Tuned(config, _) => config.metric_export_interval_ms,
                    #[cfg(test)]
                    _ => None,
                };
                if let Some(ms) = interval {
                    reader = reader.with_interval(Duration::from_millis(ms.into()));
                }
                SdkMeterProvider::builder()
                    .with_reader(reader.build())
                    .build()
            });
        let traces = signals
            .traces
            .then(|| export.configure(SpanExporter::builder().with_http(), "/v1/traces"))
            .and_then(|builder| builder.build().inspect_err(|_| unavailable("traces")).ok())
            .map(|exporter| {
                SdkTracerProvider::builder()
                    .with_batch_exporter(exporter)
                    .build()
            });
        Self { metrics, traces }
    }

    /// Starts the signals selected by the environment and adds their tracing layers to Summer.
    /// Call once, before the Summer application is built.
    // verus-boundary f5f7346cfd7d8100f98bdb363004606fe34a0d8e7fc4435989580a6e4f1eab41 Installs the built providers as the global meter provider and as Summer tracing layers.
    pub(crate) fn start(env: &crate::Settings, portal: &mut summer::app::AppBuilder) -> Self {
        let config = TUNING.get_or_init(|| Tuning::read_or_default(env, std::io::stdout()));
        let telemetry = Self::build(Signals::from_env(env), &Export::Tuned(config, env));
        if let Some(provider) = &telemetry.metrics {
            opentelemetry::global::set_meter_provider(provider.clone());
            METRICS.store(true, Ordering::Relaxed);
        }
        if let Some(provider) = &telemetry.traces {
            TRACES.store(true, Ordering::Relaxed);
            portal.add_layer(trace_layer(provider));
        }
        telemetry
    }

    /// Flushes and stops every provider so the last batch is exported before the process exits.
    /// Waits at most `SHUTDOWN_BUDGET` in total, well inside the pod's termination grace period;
    /// an export still running after that is abandoned with the process.
    // verus-boundary 56a00e1b9f60f893cf9710ee5633e671e08797d29df2a535b777f2ec10a410f3 Stops every provider within the configured, capped shutdown budget.
    pub(crate) async fn shutdown(self) {
        let budget = TUNING
            .get()
            .and_then(|c| c.shutdown_timeout_ms)
            .map_or(SHUTDOWN_BUDGET, |ms| Duration::from_millis(ms.into()));
        self.shutdown_within(budget).await;
    }

    // verus-boundary 4ee9f0de22780c148b6ab440ea6ca6710b3af985b3b573991eeb02b72b583bd3 Runs the blocking SDK shutdown of each provider on a dedicated thread and stops waiting after the budget.
    async fn shutdown_within(self, budget: Duration) {
        if self.metrics.is_none() && self.traces.is_none() {
            return;
        }
        // Start both flushes before waiting. One stalled signal must not consume
        // the other signal's last chance to export. The runtime waits for Tokio
        // blocking tasks at exit, so use detached threads under one deadline.
        let deadline = tokio::time::Instant::now() + budget;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let expected = usize::from(self.traces.is_some()) + usize::from(self.metrics.is_some());
        if let Some(provider) = self.traces {
            let done = tx.clone();
            if std::thread::Builder::new()
                .name("trace-shutdown".into())
                .spawn(move || {
                    let _ = done.send(provider.shutdown_with_timeout(budget).is_ok());
                })
                .is_err()
            {
                tracing::warn!(event = "trace_shutdown_start_failed");
            }
        }
        if let Some(provider) = self.metrics {
            let done = tx.clone();
            if std::thread::Builder::new()
                .name("metric-shutdown".into())
                .spawn(move || {
                    let _ = done.send(provider.shutdown_with_timeout(budget).is_ok());
                })
                .is_err()
            {
                tracing::warn!(event = "metric_shutdown_start_failed");
            }
        }
        drop(tx);
        let mut completed = 0;
        while completed < expected {
            let ok = match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(ok)) => ok,
                Ok(None) => {
                    tracing::warn!(event = "telemetry_shutdown_incomplete");
                    break;
                }
                Err(_) => {
                    tracing::warn!(event = "telemetry_shutdown_timed_out");
                    break;
                }
            };
            completed += 1;
            if !ok {
                tracing::warn!(event = "telemetry_shutdown_failed");
            }
        }
    }
}

/// The exporting trace layer. Only this crate's spans reach it: dependency spans, such as
/// peer-to-peer connection or HTTP library spans with addresses and request URIs, never do.
// verus-boundary 820db928e8e28fca3aa24fe788e9ed88536db9fdb34f75b18b3b4d81ed56c205 Builds the span-only OpenTelemetry layer filtered to this crate's span targets.
pub(crate) fn trace_layer<S>(provider: &SdkTracerProvider) -> impl Layer<S> + Send + Sync + 'static
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a> + Send + Sync,
{
    SpansOnly(tracing_opentelemetry::layer().with_tracer(provider.tracer(SCOPE)))
        .with_filter(filter_fn(|meta| own_target(meta.target())))
}

/// Whether a span target belongs to this crate: exactly its name, or a module path under it.
/// A bare prefix is not enough, so a dependency named like this crate plus a suffix never matches.
// verus-boundary 8125247d4a478ac5563d093f64c94859ce510d881a839bf1dde9c3262c5c2304 Compares a span target with this crate name exactly or as the name followed by "::".
fn own_target(target: &str) -> bool {
    target
        .strip_prefix(env!("CARGO_CRATE_NAME"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

/// Whether request and client spans are created. False until a trace exporter starts.
// verus-boundary d4805fe08dec60c9100af2c03bc1b0335916f3b3bdfaa79f1a2aaf2dcc02ba63 Reads the process-wide flag set when the trace provider starts.
pub(crate) fn traces_enabled() -> bool {
    TRACES.load(Ordering::Relaxed)
}

struct CacheLookups(Counter<u64>);

impl CacheLookups {
    // verus-boundary 22c01de1049a954fc80ff372af4aed7105199bf3d1be825d1c8ae917678c5fa6 Creates the fixed GitHub cache lookup counter from the supplied meter.
    fn new(meter: &Meter) -> Self {
        Self(
            meter
                .u64_counter("lean4human.cache.lookups")
                .with_unit("{lookup}")
                .build(),
        )
    }

    // verus-boundary 8b1415d8dd8546ec7ef0fe5793b09fdbd7c6f5fac339242d68a37aa3f87f302e Records a fixed set of cache and outcome labels on the supplied meter.
    fn record(&self, cache: &'static str, outcome: &'static str) {
        self.0.add(
            1,
            &[
                KeyValue::new("cache", cache),
                KeyValue::new("outcome", outcome),
            ],
        );
    }
}

// verus-boundary 381e4f9840fd1b11b3b5671fdda4bf4b9584d0d726579fd1ed38c7a81896e26a Uses one process-wide counter for pinned files and commit ancestry.
pub(crate) fn cache_lookup(cache: &'static str, outcome: &'static str) {
    static LOOKUPS: OnceLock<CacheLookups> = OnceLock::new();
    LOOKUPS
        .get_or_init(|| CacheLookups::new(&opentelemetry::global::meter(SCOPE)))
        .record(cache, outcome);
}

pub(crate) struct Instruments {
    http_duration: Histogram<f64>,
    http_active: UpDownCounter<i64>,
    db_duration: Histogram<f64>,
    phase_duration: Histogram<f64>,
    job_duration: Histogram<f64>,
    jobs_active: UpDownCounter<i64>,
}

impl Instruments {
    // verus-boundary 8830fa3eef01225971e87668937a646ca8de9e2559e6397b6282edcb2224e62e Creates the OpenTelemetry instruments on the supplied meter.
    pub(crate) fn new(meter: &Meter) -> Self {
        let histogram = |name: &'static str, description: &'static str| {
            meter
                .f64_histogram(name)
                .with_unit("s")
                .with_description(description)
                .with_boundaries(DURATION_BUCKETS.to_vec())
                .build()
        };
        Self {
            phase_duration: histogram(
                "lean4human.api.phase.duration",
                "Wall time in an API list phase, including database waits.",
            ),
            job_duration: histogram(
                "lean4human.job.duration",
                "Elapsed time per scheduled work attempt.",
            ),
            jobs_active: meter
                .i64_up_down_counter("lean4human.job.active")
                .with_unit("{job}")
                .build(),
            http_duration: histogram(
                "http.server.request.duration",
                "Duration of HTTP server requests.",
            ),
            http_active: meter
                .i64_up_down_counter("http.server.active_requests")
                .with_unit("{request}")
                .with_description("Number of active HTTP server requests.")
                .build(),
            db_duration: histogram(
                "db.client.operation.duration",
                "Duration of database client operations.",
            ),
        }
    }
}

// verus-boundary e05ef5692f1738e46a4481a8d3a6c6fabfa34af7d659528f98e464b1d9220b34 Returns the process instruments, created from the global meter provider on first use.
fn instruments() -> &'static Instruments {
    INSTRUMENTS.get_or_init(|| Instruments::new(&opentelemetry::global::meter(SCOPE)))
}

/// A dropped request still accounts for the elapsed time in its current phase.
pub(crate) struct Phase {
    metrics: &'static Instruments,
    start: Instant,
    operation: &'static str,
    label: &'static str,
}

// verus-boundary f908f9e99393bfdf9a6c840e901744fa66fbd735721020e38640f84a670249b4 Starts a monotonic timer with fixed list and phase labels.
pub(crate) fn phase(operation: &'static str, label: &'static str) -> Phase {
    Phase {
        metrics: instruments(),
        start: Instant::now(),
        operation,
        label,
    }
}

impl Drop for Phase {
    // verus-boundary 4d3d8622bb5fcc25007e85b7335b92ec58e55398b80e731d76066decf41c9fa8 Records the duration once as the phase leaves scope.
    fn drop(&mut self) {
        self.metrics.phase_duration.record(
            self.start.elapsed().as_secs_f64(),
            &[
                KeyValue::new("operation", self.operation),
                KeyValue::new("phase", self.label),
            ],
        );
    }
}

pub(crate) struct Job {
    metrics: &'static Instruments,
    start: Instant,
    labels: [KeyValue; 2],
    outcome: &'static str,
}

// verus-boundary b75a39c438c8a43f587ac1953c498c174c02a408fd758c3bc8c2cf722514582c Starts a scoped observation of background work.
pub(crate) fn job(name: &'static str, trigger: &'static str) -> Job {
    Job::start(instruments(), name, trigger)
}

impl Job {
    // verus-boundary 1f2462b9f5ebc1d472249729d5c970161773587afe162f161dce82b7f6888ab3 Counts an active worker and starts a monotonic timer.
    fn start(metrics: &'static Instruments, name: &'static str, trigger: &'static str) -> Self {
        let labels = [
            KeyValue::new("job", name),
            KeyValue::new("trigger", trigger),
        ];
        metrics.jobs_active.add(1, &labels);
        Self {
            metrics,
            start: Instant::now(),
            labels,
            outcome: "cancelled",
        }
    }

    // verus-boundary a8a1037deeaa8a0dcd00bf156a65ccb14496a769d1c2041c1d5331fd26a1ae69 Maps the task result to a fixed measurement label.
    pub(crate) fn finish(&mut self, ok: bool) {
        self.outcome = if ok { "ok" } else { "error" };
    }
}

impl Drop for Job {
    // verus-boundary eaa05573faa51684095ee16d454a5ffa3723d39fb141e7c88d3aacd2cfea6374 Balances the active job counter and exports one elapsed time even if cancelled.
    fn drop(&mut self) {
        self.metrics.jobs_active.add(-1, &self.labels);
        self.metrics.job_duration.record(
            self.start.elapsed().as_secs_f64(),
            &[
                self.labels[0].clone(),
                self.labels[1].clone(),
                KeyValue::new("outcome", self.outcome),
            ],
        );
    }
}

/// Handler slots exclude health checks and requests waiting for admission.
pub(crate) struct Admission {
    _used: ObservableGauge<i64>,
    _peak: ObservableGauge<i64>,
    peak: Arc<Mutex<Occupancy>>,
    pub(crate) rejected: Counter<u64>,
}

#[derive(Default)]
struct Occupancy {
    active: usize,
    high: usize,
}

pub(crate) struct Handler<'a>(&'a Mutex<Occupancy>);

impl Drop for Handler<'_> {
    // verus-boundary 4f7923b9334deeb04de39ab444bbf48e85ce4ec1256428c4aac3c77105a586b0 Ends the admission observation on all paths including cancellation.
    fn drop(&mut self) {
        let mut counts = self.0.lock().unwrap_or_else(|e| e.into_inner());
        counts.active -= 1;
    }
}

impl Admission {
    // verus-boundary d9f273605292b945b63639f5932822a093a439fdb0c9745de9abddaf3d4ebcf7 Observes the HTTP semaphore and records rejected admissions.
    pub(crate) fn new(meter: &Meter, slots: Arc<tokio::sync::Semaphore>, capacity: usize) -> Self {
        let _used = meter
            .i64_observable_gauge("lean4human.http.handlers.used")
            .with_unit("{request}")
            .with_callback(move |observer| {
                observer.observe(
                    capacity.saturating_sub(slots.available_permits()) as i64,
                    &[KeyValue::new("lean4human.capacity", capacity as i64)],
                );
            })
            .build();
        let rejected = meter
            .u64_counter("lean4human.http.handlers.rejected")
            .with_unit("{request}")
            .build();
        let peak = Arc::new(Mutex::new(Occupancy::default()));
        let observed = peak.clone();
        let _peak = meter
            .i64_observable_gauge("lean4human.http.handlers.peak")
            .with_description("Peak observed occupied handler slots since the last collection.")
            .with_unit("{request}")
            .with_callback(move |observer| {
                // Serialize collection, admission and release. Never hold this lock
                // while publishing observations or running application work.
                let high = {
                    let mut counts = observed.lock().unwrap_or_else(|e| e.into_inner());
                    let high = counts.high;
                    counts.high = counts.active;
                    high
                };
                observer.observe(
                    high as i64,
                    &[KeyValue::new("lean4human.capacity", capacity as i64)],
                );
            })
            .build();
        Self {
            _used,
            _peak,
            peak,
            rejected,
        }
    }

    // verus-boundary 3569fd6db837e6c8b8cc183660b10d961a81a6b35d29d60588936d93478e5492 Starts counting a handler after its semaphore permit has been acquired.
    pub(crate) fn admitted(&self) -> Handler<'_> {
        let mut counts = self.peak.lock().unwrap_or_else(|e| e.into_inner());
        counts.active += 1;
        counts.high = counts.high.max(counts.active);
        Handler(&self.peak)
    }
}

/// The `http.request.method` value: a known method or `_OTHER`, never caller-chosen text.
// verus-boundary 1b6a1dcad1598fe9df3721ce527dbeb9c106cc57934834c4edb799fca15da217 Maps an HTTP method to the bounded semantic-convention set.
pub(crate) fn method_label(method: &axum::http::Method) -> &'static str {
    match method.as_str() {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "DELETE" => "DELETE",
        "PATCH" => "PATCH",
        "OPTIONS" => "OPTIONS",
        "CONNECT" => "CONNECT",
        "TRACE" => "TRACE",
        _ => "_OTHER",
    }
}

/// Request metric attributes. The route is Axum's matched template, so IDs in the path, the
/// query string and every header stay out of the label set.
// verus-boundary 99aaa26cf18fc8e7d19ce6cef2b8121e3385cb417ec9dbc7c7021f603238c692 Assembles the semantic-convention attributes from the route template, method and status.
pub(crate) fn http_attributes(method: &'static str, route: &str, status: u16) -> [KeyValue; 3] {
    [
        KeyValue::new("http.request.method", method),
        KeyValue::new("http.route", route.to_owned()),
        KeyValue::new("http.response.status_code", i64::from(status)),
    ]
}

/// Middleware state: the instruments and whether request spans are created.
#[derive(Clone, Copy)]
pub(crate) struct Http {
    pub(crate) traces: bool,
    pub(crate) instruments: &'static Instruments,
}

impl Http {
    // verus-boundary c98352ca1f6bef412329088262669e758cfd41b7b3f062589dc8e8ced560242e Reads the process instruments and trace flag for the HTTP middleware.
    pub(crate) fn current() -> Self {
        Self {
            traces: traces_enabled(),
            instruments: instruments(),
        }
    }
}

struct Active(&'static Instruments, [KeyValue; 1]);

impl Drop for Active {
    // verus-boundary bb78c458ceeade5de1c39a516f560743c98072ae58a1f29597cf4427eddaf3b1 Decrements the active request counter when the request completes or is cancelled.
    fn drop(&mut self) {
        self.0.http_active.add(-1, &self.1);
    }
}

/// Records request duration and active requests, and opens one server span per request when
/// traces are enabled. For selected 503/504 errors, classify the typed API error without reading the body.
// verus-boundary a043223f0bee30a78d07b17126e55b3669613f2eda4be703de715b65f3538b50 Converts Axum response metadata to bounded OTLP request metrics and wraps the handler in a server span.
pub(crate) async fn http(State(http): State<Http>, request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = method_label(request.method());
    let route = request.extensions().get::<MatchedPath>().cloned();
    let route = route.as_ref().map_or("unmatched", MatchedPath::as_str);
    let active = [KeyValue::new("http.request.method", method)];
    http.instruments.http_active.add(1, &active);
    let _active = Active(http.instruments, active);
    let span = if http.traces {
        tracing::info_span!(
            "http.server.request",
            otel.name = format!("{method} {route}"),
            otel.kind = "server",
            http.request.method = method,
            http.route = route,
            http.response.status_code = field::Empty,
            trace_id = field::Empty,
        )
    } else {
        Span::none()
    };
    let response = async {
        if http.traces {
            let trace_id = opentelemetry::Context::current()
                .span()
                .span_context()
                .trace_id();
            Span::current().record("trace_id", field::display(trace_id));
        }
        next.run(request).await
    }
    .instrument(span.clone())
    .await;
    let status = response.status().as_u16();
    span.record("http.response.status_code", status);
    let elapsed = started.elapsed().as_secs_f64();
    let attrs = http_attributes(method, route, status);
    if matches!(status, 503 | 504) && TUNING.get_or_init(Tuning::default).detailed_errors(route) {
        let code = response.extensions().get::<crate::ApiError>().map(|e| e.1);
        let cause = match code {
            Some("origin_timeout") if status == 504 => "origin_timeout",
            _ if status == 504 => "other_504",
            Some("origin_busy") => "origin_busy",
            Some("database_unavailable") => "database_unavailable",
            Some("invalid_paper_record") => "invalid_paper_record",
            Some("catalog_data_unavailable") => "catalog_data_unavailable",
            _ => "other_503",
        };
        let [method, route, status] = attrs;
        http.instruments.http_duration.record(
            elapsed,
            &[method, route, status, KeyValue::new("error.type", cause)],
        );
    } else {
        http.instruments.http_duration.record(elapsed, &attrs);
    }
    response
}

/// A child span for a Redis command, or a disabled span when traces are off.
// verus-boundary 1eeb96725d1d0b9fbd3669ea455918c0f3fdbfa2bfdce31ebb9ccf259c53acb3 Creates a database client span with the static command name when traces are enabled.
pub(crate) fn redis_span(operation: &'static str) -> Span {
    if traces_enabled() {
        tracing::info_span!(
            "db.client",
            otel.name = format!("redis {operation}"),
            otel.kind = "client",
            db.system.name = "redis",
            db.operation.name = operation,
        )
    } else {
        Span::none()
    }
}

/// A Redis command name such as `GET` or `EVAL`. Keys and arguments are never read.
// verus-boundary 2c2c1bfbf7ea125caa884ade362c330ced65d5fd13dcc677c8aeaf952bf5cb9b Reads the first Redis argument and keeps it only when it looks like a command name.
pub(crate) fn redis_command(cmd: &redis::Cmd) -> &'static str {
    const KNOWN: [&str; 27] = [
        "DEL", "EVAL", "EVAL_RO", "EVALSHA", "EXISTS", "EXPIRE", "GET", "GETRANGE", "HMGET",
        "HGET", "HGETALL", "HSET", "INCR", "INCRBY", "MGET", "PEXPIRE", "PING", "PUBLISH", "SADD",
        "SET", "SMEMBERS", "SREM", "XADD", "XRANGE", "ZADD", "ZRANGE", "ZREM",
    ];
    let first = match cmd.args_iter().next() {
        Some(redis::Arg::Simple(bytes)) => bytes,
        _ => return "_OTHER",
    };
    KNOWN
        .iter()
        .find(|name| name.as_bytes().eq_ignore_ascii_case(first))
        .copied()
        .unwrap_or("_OTHER")
}

/// Records one Redis command made through the shared connection manager.
// verus-boundary 3ce9426d62abb5acca41e050bb6cf2933f8cac15315d1b588d059553ea485e16 Records the database client histogram for a Redis command and its error flag.
pub(crate) fn redis(
    operation: &'static str,
    purpose: &'static str,
    failed: bool,
    elapsed: Duration,
) {
    instruments().redis(operation, purpose, failed, elapsed);
}

impl Instruments {
    // verus-boundary 8eff5e4cd073d13b91cce1412df503b7c762a9d4f01f2340e16676d140270f7a Records a fixed set of operation labels on the supplied meter.
    fn redis(
        &self,
        operation: &'static str,
        purpose: &'static str,
        failed: bool,
        elapsed: Duration,
    ) {
        let mut attributes = vec![
            KeyValue::new("db.system.name", "redis"),
            KeyValue::new("lean4human.redis.purpose", purpose),
            KeyValue::new("db.operation.name", operation),
        ];
        if failed {
            attributes.push(KeyValue::new("error.type", "redis"));
        }
        self.db_duration.record(elapsed.as_secs_f64(), &attributes);
    }
}

/// Process-local slot labels keep server addresses out of telemetry. Keep ready
/// connection IDs across a clear until the driver checks them in or closes them.
#[derive(Default)]
struct MongoPool {
    created: bool,
    closed: bool,
    ambiguous: bool,
    ready: std::collections::HashSet<u32>,
    used: std::collections::HashSet<u32>,
}

// verus-boundary 07c94d002ea4a1109f3e21d6fffb7c7808c633c0ee63fa08d0b49c3a42527aaa Translates MongoDB CMAP events to bounded OpenTelemetry pool measurements.
pub(crate) fn mongo_pool_handler(
    meter: &Meter,
    max: u32,
) -> mongodb::event::EventHandler<mongodb::event::cmap::CmapEvent> {
    use mongodb::event::cmap::CmapEvent as E;
    use mongodb::options::ServerAddress;
    let ambiguous = meter.u64_gauge("lean4human.mongodb.pool.ambiguous").build();
    let count = meter
        .u64_gauge("db.client.connection.count")
        .with_unit("{connection}")
        .build();
    let capacity = meter
        .u64_gauge("db.client.connection.max")
        .with_unit("{connection}")
        .build();
    // A cancelled checkout can omit its terminal event. Starts cannot measure
    // queue depth, and the pinned driver reports failures without a timeout cause.
    let failures = meter
        .u64_counter("lean4human.mongodb.checkout.failures")
        .with_unit("{failure}")
        .build();
    let wait = meter
        .f64_histogram("db.client.connection.wait_time")
        .with_unit("s")
        .with_boundaries(DURATION_BUCKETS.to_vec())
        .build();
    let pools = Mutex::new(HashMap::<ServerAddress, (usize, MongoPool)>::new());
    mongodb::event::EventHandler::callback(move |event: E| {
        let address = match &event {
            E::PoolCreated(e) => &e.address,
            E::PoolClosed(e) => &e.address,
            E::ConnectionReady(e) => &e.address,
            E::ConnectionClosed(e) => &e.address,
            E::ConnectionCheckoutFailed(e) => &e.address,
            E::ConnectionCheckedOut(e) => &e.address,
            E::ConnectionCheckedIn(e) => &e.address,
            _ => return,
        };
        let Ok(mut pools) = pools.lock() else { return };
        if matches!(event, E::PoolCreated(_)) && !pools.contains_key(address) {
            let Some(slot) = (0..32).find(|n| !pools.values().any(|(i, _)| i == n)) else {
                return;
            };
            pools.insert(address.clone(), (slot, MongoPool::default()));
        }
        let Some((slot, pool)) = pools.get_mut(address) else {
            return;
        };
        let mut attrs = [
            KeyValue::new("db.system.name", "mongodb"),
            KeyValue::new("db.client.connection.pool.name", format!("mongo-{slot}")),
            KeyValue::new("db.client.connection.state", "used"),
        ];
        let base = &attrs[..2];
        // A cancelled checkout can finish after PoolClosed. CMAP does not
        // identify the generation, so never reuse an address within this client.
        if matches!(event, E::PoolCreated(_)) {
            pool.ambiguous = pool.created;
            pool.created = true;
        } else if pool.closed || pool.ambiguous {
            return;
        }
        if pool.ambiguous {
            pool.ready.clear();
            pool.used.clear();
            ambiguous.record(1, base);
            capacity.record(0, base);
            count.record(0, &attrs);
            attrs[2] = KeyValue::new("db.client.connection.state", "idle");
            count.record(0, &attrs);
            return;
        }
        ambiguous.record(0, base);
        match &event {
            E::ConnectionReady(e) => {
                pool.ready.insert(e.connection_id);
            }
            E::ConnectionClosed(e) => {
                pool.ready.remove(&e.connection_id);
                pool.used.remove(&e.connection_id);
            }
            E::ConnectionCheckedOut(e) => {
                pool.ready.insert(e.connection_id);
                pool.used.insert(e.connection_id);
                wait.record(e.duration.as_secs_f64(), base);
            }
            E::ConnectionCheckedIn(e) => {
                pool.used.remove(&e.connection_id);
            }
            E::ConnectionCheckoutFailed(_) => {
                failures.add(1, base);
                return;
            }
            E::PoolClosed(_) => {
                pool.closed = true;
                pool.ready.clear();
                pool.used.clear();
            }
            _ => {}
        }
        let closed = matches!(event, E::PoolClosed(_));
        let used = pool.used.len() as u64;
        capacity.record(if closed { 0 } else { u64::from(max) }, base);
        count.record(used, &attrs);
        attrs[2] = KeyValue::new("db.client.connection.state", "idle");
        count.record(pool.ready.len() as u64 - used, &attrs);
    })
}

/// MongoDB command monitoring for `db.client.operation.duration`. Only the command name and the
/// collection name are read from a started command; documents, filters and replies are not.
#[derive(Default)]
struct MongoCommands {
    inflight: HashMap<i32, Arc<str>>,
    collections: Vec<Arc<str>>,
}

impl MongoCommands {
    // verus-boundary f02df2a8923359dc539bc4a0dca2d76761dd44e13df7e0e012b937144aa5fe91 Interns a collection name from the started command, capping distinct names and in-flight entries.
    fn start(&mut self, request_id: i32, collection: Option<&str>) {
        let Some(collection) = collection.filter(|name| {
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        }) else {
            return;
        };
        let name = match self.collections.iter().find(|c| &***c == collection) {
            Some(name) => name.clone(),
            None if self.collections.len() < MAX_COLLECTIONS => {
                let name: Arc<str> = collection.into();
                self.collections.push(name.clone());
                name
            }
            None => "_OTHER".into(),
        };
        if self.inflight.len() >= MAX_INFLIGHT_COMMANDS {
            // Cancelled commands report no completion. Forget them rather than grow.
            self.inflight.clear();
        }
        self.inflight.insert(request_id, name);
    }
}

/// The collection a command targets: the string value of its first key, or `collection` for
/// `getMore`.
// verus-boundary 1f75987e33d34799a7048e4a4d4158a30743728b837da26b60020e6cede8b530 Reads the collection name field of a MongoDB command document.
fn command_collection<'a>(
    command_name: &str,
    command: &'a mongodb::bson::Document,
) -> Option<&'a str> {
    if command_name == "getMore" {
        return command.get_str("collection").ok();
    }
    command.iter().next().and_then(|(_, value)| value.as_str())
}

/// A MongoDB command event handler when OTLP metrics are enabled, otherwise none so the driver
/// keeps command monitoring off.
// verus-boundary a4d1f979361126bf08a6425bc841c80b8fb78351e05deae69d4d62fd409eec89 Builds the MongoDB driver command callback that records database client durations.
pub(crate) fn mongo_command_handler(
) -> Option<mongodb::event::EventHandler<mongodb::event::command::CommandEvent>> {
    use mongodb::event::command::CommandEvent;
    if !METRICS.load(Ordering::Relaxed) {
        return None;
    }
    let commands = Mutex::new(MongoCommands::default());
    Some(mongodb::event::EventHandler::callback(
        move |event: CommandEvent| {
            let (request_id, command_name, duration, error) = match event {
                CommandEvent::Started(started) => {
                    let collection = command_collection(&started.command_name, &started.command);
                    commands
                        .lock()
                        .unwrap()
                        .start(started.request_id, collection);
                    return;
                }
                CommandEvent::Succeeded(done) => {
                    (done.request_id, done.command_name, done.duration, None)
                }
                CommandEvent::Failed(failed) => (
                    failed.request_id,
                    failed.command_name,
                    failed.duration,
                    Some(mongo_error_type(&failed.failure)),
                ),
                _ => return,
            };
            let collection = commands.lock().unwrap().inflight.remove(&request_id);
            let mut attributes = vec![
                KeyValue::new("db.system.name", "mongodb"),
                KeyValue::new("db.operation.name", mongo_operation(&command_name)),
            ];
            if let Some(collection) = collection {
                attributes.push(KeyValue::new("db.collection.name", collection.to_string()));
            }
            if let Some(error) = error {
                attributes.push(KeyValue::new("error.type", error));
            }
            instruments()
                .db_duration
                .record(duration.as_secs_f64(), &attributes);
        },
    ))
}

// verus-boundary 324c3a3de451d3456ca05a920e30b02e227c6bebf30f0ace1b330c6c0ba8c20b Maps a MongoDB command name to a bounded set of operation names.
fn mongo_operation(name: &str) -> &'static str {
    const KNOWN: [&str; 20] = [
        "aggregate",
        "bulkWrite",
        "commitTransaction",
        "abortTransaction",
        "count",
        "createIndexes",
        "delete",
        "distinct",
        "endSessions",
        "find",
        "findAndModify",
        "getMore",
        "hello",
        "insert",
        "isMaster",
        "killCursors",
        "listCollections",
        "listIndexes",
        "ping",
        "update",
    ];
    KNOWN
        .iter()
        .find(|known| **known == name)
        .copied()
        .unwrap_or("_OTHER")
}

// verus-boundary 24e3af6041de9126d02d0ac6c8e30b51c6b96f2045186f12780c28f54741de12 Classifies a MongoDB driver error into a bounded error.type value.
fn mongo_error_type(error: &mongodb::error::Error) -> &'static str {
    use mongodb::error::ErrorKind;
    match error.kind.as_ref() {
        ErrorKind::Command(_) => "command",
        ErrorKind::Write(_) => "write",
        ErrorKind::Io(_) => "io",
        ErrorKind::ServerSelection { .. } => "server_selection",
        ErrorKind::Authentication { .. } => "authentication",
        _ => "_OTHER",
    }
}

/// Forwards span lifecycle to the trace layer but not events, so log fields never become span
/// events or attributes.
pub(crate) struct SpansOnly<L>(pub(crate) L);

impl<S, L> Layer<S> for SpansOnly<L>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    L: Layer<S>,
{
    // verus-boundary 876150f75a595b5ac08281c725f7f08f6dab4d77151453be958623c090272369 Forwards layer registration to the wrapped trace layer.
    fn on_layer(&mut self, subscriber: &mut S) {
        self.0.on_layer(subscriber);
    }
    // verus-boundary b0d5e256af17a8f6fb4b508e0c4c697e9d9bc99b35d87bdc2a3887768895e0b3 Forwards span creation to the wrapped trace layer.
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        id: &tracing::span::Id,
        ctx: Context<'_, S>,
    ) {
        self.0.on_new_span(attrs, id, ctx);
    }
    // verus-boundary 573be67c4038847d6da735b987b03fc337fe419f6beb87c5ac5fc0fae5df3ae1 Forwards recorded span fields to the wrapped trace layer.
    fn on_record(
        &self,
        id: &tracing::span::Id,
        values: &tracing::span::Record<'_>,
        ctx: Context<'_, S>,
    ) {
        self.0.on_record(id, values, ctx);
    }
    // verus-boundary 312991d160baacae8ea16eab36e6065ba599f1110ac0bf64b63648f6a4aa8c9f Forwards span links to the wrapped trace layer.
    fn on_follows_from(
        &self,
        id: &tracing::span::Id,
        follows: &tracing::span::Id,
        ctx: Context<'_, S>,
    ) {
        self.0.on_follows_from(id, follows, ctx);
    }
    // verus-boundary c4374cf9c419aef141dc31a7c86e0a1f06c0899e994e06c3414e5c572975ac3a Forwards span entry to the wrapped trace layer.
    fn on_enter(&self, id: &tracing::span::Id, ctx: Context<'_, S>) {
        self.0.on_enter(id, ctx);
    }
    // verus-boundary 284c5bc986b48967bea3507112d0f0c93c3b8ef1d2427d449775694ca55d57a3 Forwards span exit to the wrapped trace layer.
    fn on_exit(&self, id: &tracing::span::Id, ctx: Context<'_, S>) {
        self.0.on_exit(id, ctx);
    }
    // verus-boundary ed6ab36dabe5e42fc9e1efdee14c2d53cda59bb72415babf5b44d8becd9320d3 Forwards span close to the wrapped trace layer.
    fn on_close(&self, id: tracing::span::Id, ctx: Context<'_, S>) {
        self.0.on_close(id, ctx);
    }
    // verus-boundary 2936b4e1b31b36d9059118b1e0b3e411396bc4d33246d48bbc4ed6eedb4a2622 Forwards span ID changes to the wrapped trace layer.
    fn on_id_change(&self, old: &tracing::span::Id, new: &tracing::span::Id, ctx: Context<'_, S>) {
        self.0.on_id_change(old, new, ctx);
    }
}

#[cfg(test)]
mod tests;
