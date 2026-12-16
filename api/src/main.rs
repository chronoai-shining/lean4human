mod access_policy;
mod actor_network;
mod agent_disclosures;
mod auth;
mod auth_policy;
mod catalog;
mod catalog_backup;
mod catalog_policy;
mod config_policy;
mod contributions;
mod contributors;
mod discussions;
mod file_routing;
mod github;
mod github_binding;
mod honors;
mod honors_projection;
mod identity;
mod ingress;
mod leaderboard;
mod live;
mod logging;
mod pagination;
mod paper_dispatch;
mod papers;
mod permissions;
mod presence;
mod problem_ids;
mod problems;
mod proofs;
mod provisioning;
mod publication_policy;
mod publishing;
mod replay;
mod repository_policy;
mod research_org;
mod runtime_policy;
mod snapshots;
mod stats;
mod stats_redis;
mod store;
mod tag_filter_budget;
mod tags;
mod telemetry;
#[cfg(test)]
#[path = "../tests/http.rs"]
mod test_http;
mod votes;

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use kameo::actor::{ActorRef, Spawn};
use serde_json::{json, Value};
use std::{collections::HashMap, env, error::Error, sync::Arc, time::Duration};
use summer::{plugin::MutableComponentRegistry, tracing};
use summer_web::{WebConfigurator, WebPlugin};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocaleRegistry {
    default_locale: String,
    locales: Vec<SiteLocale>,
}
#[derive(serde::Deserialize)]
struct SiteLocale {
    code: String,
}
static LOCALES: std::sync::LazyLock<LocaleRegistry> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../../locales.json")).expect("locale registry")
});

// verus-boundary 98f992b4a65eb84a8201ba854974cbe5f9ddfbb725b088c5a8ff9eea01958768 Looks up a code in the compiled JSON locale registry and returns its borrowed canonical spelling.
fn registered_locale(code: &str) -> Option<&'static str> {
    LOCALES
        .locales
        .iter()
        .find(|locale| locale.code == code)
        .map(|locale| locale.code.as_str())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LocaleQuery {
    locale: Option<String>,
}

impl LocaleQuery {
    // verus-boundary 77fd96cbd0b9a61e7317cbd81cc4ef46c5f4560439e4a86fec2b0c17d6a7f499 Decodes the optional locale, passes its registry match to requested_locale and maps a rejected code to the API error.
    fn resolve(&self) -> Result<&'static str> {
        runtime_policy::requested_locale(
            self.locale.is_some(),
            self.locale.as_deref().and_then(registered_locale),
            LOCALES.default_locale.as_str(),
        )
        .ok_or_else(|| invalid("invalid_problem_locale"))
    }
}

// verus-boundary 71a39444068cd24c3c06551adf91faf4a002b3a087b57a4669bb1f6a1de30ebd Creates an iterator over the requested locale and the fallback selected by fallback_locale.
fn display_locales(locale: &str) -> impl Iterator<Item = &str> {
    std::iter::once(locale).chain(runtime_policy::fallback_locale(
        locale == LOCALES.default_locale,
        LOCALES.default_locale.as_str(),
    ))
}

type Settings = HashMap<String, String>;
type App = Arc<Application>;
type Result<T> = std::result::Result<T, ApiError>;
#[derive(Debug, Clone, Copy)]
struct ApiError(StatusCode, &'static str);
type JsonError = (StatusCode, Json<Value>);
impl From<ApiError> for JsonError {
    // verus-boundary 4bcd102fb3485109b4a92231f84f8d3b455df667a876e09ad0ff642e58e8f5ea Serializes the internal API error code for the Axum JSON error response.
    fn from(error: ApiError) -> Self {
        (error.0, Json(json!({"error": error.1})))
    }
}
impl IntoResponse for ApiError {
    // verus-boundary e096748dcb22a65f35d96ce621e26546d863475df8baf65b4dc4d6fdcc8a712d Serializes JsonError through Axum and attaches typed 503 and 504 errors to response extensions for telemetry.
    fn into_response(self) -> Response {
        let mut response = JsonError::from(self).into_response();
        if matches!(
            self.0,
            StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
        ) {
            response.extensions_mut().insert(self);
        }
        response
    }
}
impl From<mongodb::error::Error> for ApiError {
    // verus-boundary 76e2c66456d598eca836e0700d702d10b3470494ce8310e0271806a6ff96a413 Maps a MongoDB driver error to the public database_unavailable HTTP response.
    fn from(_: mongodb::error::Error) -> Self {
        Self(StatusCode::SERVICE_UNAVAILABLE, "database_unavailable")
    }
}
// verus-boundary 8f48ea9d61661d07f50de2a73363ac566f3d7c5cf42e5dcc017d91b474252e6c Encodes the supplied validation diagnostic as an Axum HTTP 400 response.
fn invalid(code: &'static str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, code)
}
const MISSING: ApiError = ApiError(StatusCode::NOT_FOUND, "not_found");
const DENIED: ApiError = ApiError(StatusCode::FORBIDDEN, "forbidden");
const CHANGED: ApiError = ApiError(StatusCode::CONFLICT, "visibility_conflict");
const LOGIN: ApiError = ApiError(StatusCode::UNAUTHORIZED, "sign_in_required");
const METHOD: ApiError = ApiError(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed");
pub struct Application {
    disclosure_requests: agent_disclosures::Requests,
    config: catalog::AppConfig,
    spec: Value,
    pub problem_provisioner: provisioning::ProblemProvisioner,
    store: Arc<store::Store>,
    public_stats: stats::PublicStats,
    public_problems: Arc<problems::PublicProblems>,
    problem_votes: Arc<votes::ProblemVotes>,
    leaderboard_feed: live::Feed,
    research: std::sync::Mutex<std::sync::Weak<live::Research>>,
    hot_feed: votes::HotFeed,
    live_slots: Arc<tokio::sync::Semaphore>,
    leaderboard: ActorRef<leaderboard::ContributorBoard>,
    research_board: ActorRef<research_org::Board>,
    research_indexes: tokio::sync::OnceCell<()>,
    research_affiliation_changes: tokio::sync::broadcast::Sender<String>,
    contributor_profiles: contributors::ContributorProfiles,
    catalog_overview: problems::overview_view::LedgerView,
    catalog_taxonomy: ActorRef<problems::CatalogTaxonomyBoard>,
    hot_problems: ActorRef<votes::HotProblemsBoard>,
    identity: identity::Verifier,
    browser: Option<auth::Browser>,
    github: github::GitHub,
    org_base: url::Url,
    organization_id: Option<String>,
    actions: &'static [&'static permissions::Action],
    policy_cache: permissions::PolicyCache,
    http: reqwest::Client,
    github_webhook_key: Option<ring::hmac::Key>,
    github_repository_webhook_key: Option<ring::hmac::Key>,
    proof_wakeup: tokio::sync::Notify,
    pull_wakeup: tokio::sync::Notify,
    paper_decisions: papers::decision::Decisions,
    paper_trees_paused: bool,
    paper_files: papers::files::Storage,
    paper_dispatch: paper_dispatch::Dispatch,
    research_coordinator: live::coordinator::Coordinator,
    actor_network: actor_network::ActorNetwork,
}
impl Application {
    // verus-boundary d6cc5d0a3cc84354844ade585f36d7320f1295dfd19d9839dc89f8dff66dff7b Builds service clients, MongoDB stores, PDF storage and actors using existing organization and configuration checks.
    async fn new(config: Value, env: &Settings) -> std::result::Result<App, &'static str> {
        let mut config = catalog::AppConfig::parse(config, env).map_err(|_| "app_config")?;
        let agent_service =
            catalog::AgentService::from_settings(env).map_err(|_| "catalog_service_config")?;
        // The account links and bundled widget use the hosted NyxID console.
        config.agent_service = runtime_policy::public_service(
            env.get("NYXID_JWT_ISSUER")
                .map(|issuer| issuer == "https://nyx-api.chrono-ai.fun"),
            agent_service.as_ref(),
        )
        .cloned();
        let spec = catalog::document(&config);
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| "initialize_http_client")?;
        let browser = auth::Browser::new(env).map_err(|_| "browser_oauth_config")?;
        let base = env.get("NYXID_BASE_URL").cloned().unwrap_or_else(|| {
            browser.as_ref().map_or("https://api.nyxid.ai".into(), |b| {
                b.discovery.origin().ascii_serialization()
            })
        });
        let org_base =
            identity::endpoint(&base, identity::LOCAL_CLUSTER).map_err(|_| "nyxid_origin")?;
        let deployed_org = env.get("NYXID_ORG_ID");
        let publisher_org = env.get("L4H_PUBLISHER_ORG_ID");
        let organization_id = deployed_org.or(publisher_org).cloned();
        use runtime_policy::OrganizationConfig;
        let organization_config = runtime_policy::organization_config(
            org_base.path() == "/",
            organization_id.as_deref().map(auth::org_id),
            matches!((deployed_org, publisher_org), (Some(a), Some(b)) if a != b),
        );
        if matches!(organization_config, OrganizationConfig::InvalidOrigin) {
            return Err("nyxid_origin");
        }
        let store = Arc::new(
            store::Store::new(env)
                .await
                .map_err(|_| "initialize_database")?,
        );
        let github =
            github::GitHub::new(env, browser.as_ref(), &store.db).map_err(|_| "github_config")?;
        match organization_config {
            OrganizationConfig::ScopeMismatch => return Err("organization_scope_mismatch"),
            OrganizationConfig::InvalidOrganization => return Err("organization_id"),
            _ => {}
        }
        let actor_network =
            actor_network::ActorNetwork::new(store.durable_collection("paperDispatch"));
        let public_stats =
            stats::PublicStats::new(env, store.db.name(), organization_id.as_deref())?;
        let shared = public_stats.enabled();
        let mut problem_provisioner = provisioning::ProblemProvisioner::new(&store.db, env)
            .map_err(|_| "provisioner_config")?;
        problem_provisioner.public_stats = public_stats.clone();
        problem_provisioner.configure_file_routes(
            store.durable_collection("githubFileOwners"),
            actor_network.clone(),
        );
        let app_secret = env
            .get("GITHUB_WEBHOOK_SECRET")
            .filter(|key| !key.is_empty());
        let repository_secret = env
            .get("GITHUB_REPOSITORY_WEBHOOK_SECRET")
            .filter(|key| !key.is_empty());
        if !runtime_policy::separate_webhook_secrets(
            app_secret.is_some(),
            app_secret == repository_secret,
        ) {
            return Err("webhook_secret_collision");
        }
        let identity = identity::Verifier::new(env, &store.db, agent_service.as_ref())
            .map_err(|_| "identity_verifier_config")?;
        let public_problems = Arc::new(problems::PublicProblems::default());
        let problem_votes = Arc::new(votes::ProblemVotes::default());
        let leaderboard_feed = live::Feed::default();
        let hot_feed = votes::HotFeed::default();
        let leaderboard = leaderboard::ContributorBoard::spawn(leaderboard::ContributorSource(
            store.clone(),
            leaderboard_feed.clone(),
            shared,
        ));
        Ok(Arc::new(Self {
            config,
            spec,
            problem_provisioner,
            http,
            github_webhook_key: app_secret
                .map(|secret| ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes())),
            github_repository_webhook_key: repository_secret
                .map(|secret| ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes())),
            proof_wakeup: tokio::sync::Notify::new(),
            pull_wakeup: tokio::sync::Notify::new(),
            disclosure_requests: agent_disclosures::Requests::default(),
            paper_decisions: Default::default(),
            paper_trees_paused: env.get("PAPER_TREES_DISABLED").is_some_and(|v| v == "1"),
            paper_files: papers::files::Storage::new(env)?,
            paper_dispatch: Default::default(),
            research_coordinator: Default::default(),
            actor_network,
            browser,
            github,
            org_base,
            organization_id,
            actions: permissions::ACTIONS,
            policy_cache: Default::default(),
            identity,
            catalog_overview: problems::overview_view::LedgerView::new(store.clone()),
            leaderboard,
            research_board: research_org::Board::spawn(research_org::Source(store.clone())),
            research_indexes: Default::default(),
            research_affiliation_changes: tokio::sync::broadcast::channel(128).0,
            contributor_profiles: contributors::ContributorProfiles::new(store.clone(), 1024),
            catalog_taxonomy: problems::CatalogTaxonomyBoard::spawn(problems::TaxonomySource(
                store.clone(),
                public_problems.clone(),
                shared,
            )),
            hot_problems: votes::HotProblemsBoard::spawn(votes::HotProblemsSource {
                store: store.clone(),
                catalog: public_problems.clone(),
                votes: problem_votes.clone(),
                feed: hot_feed.clone(),
                shared,
            }),
            store,
            public_stats,
            leaderboard_feed,
            research: Default::default(),
            hot_feed,
            live_slots: Arc::new(tokio::sync::Semaphore::new(live::MAX_CONNECTIONS)),
            public_problems,
            problem_votes,
        }))
    }
}
// verus-boundary 805475c70a59713f527c9cf81f4e5fc85a8ee45f65ec0ceb5196b22b3547faaf Wires the portal's Axum routes, ingress with the configured pool size, response headers and diagnostic middleware into Summer.
fn register_routes(portal: &mut summer::app::AppBuilder, app: App) {
    let routes = catalog::routes()
        .route("/api/auth/nyxid/login", get(auth::login))
        .route(auth::AUTHORIZE_PATH, get(auth::authorize))
        .route("/api/auth/nyxid/callback", get(auth::callback))
        .route("/api/auth/nyxid/session", get(auth::session))
        .route("/api/auth/nyxid/logout", post(auth::logout))
        .route("/api/auth/nyxid/service", post(auth::service_setup::start))
        .merge(github::routes())
        .merge(research_org::routes())
        .merge(discussions::routes())
        .merge(agent_disclosures::routes())
        .merge(problems::routes())
        .merge(votes::routes())
        .merge(publishing::routes())
        .merge(papers::routes(app.paper_trees_paused))
        .route(
            "/api/v1/admin/backups/catalog",
            get(catalog_backup::download),
        )
        .merge(permissions::routes())
        .route("/api/v1/account/presence", post(presence::renew))
        .route("/api/v1/admin/presence", get(presence::read))
        .route("/api/v1/account/contributions", get(contributions::list))
        .route("/api/v1/account/honors", get(honors::read))
        .route("/api/v1/contributors/{githubId}", get(contributors::read))
        .route("/api/v1/leaderboard/live", get(live::leaderboard))
        .route("/api/v1/research/live", get(live::research))
        .route("/api/v1/research/access", get(live::binding::access))
        .route("/api/v1/research/dispatch", get(live::binding::upgrade))
        .route("/api/v1/research/presence", get(live::research_presence))
        .route("/api/v1/problems/overview/live", get(live::overview))
        .route("/api/v1/problems/hot/live", get(live::hot))
        .route("/api/v1/leaderboard", get(leaderboard::read))
        .merge(proofs::routes())
        .fallback(|| async { MISSING })
        .method_not_allowed_fallback(|| async { METHOD })
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            agent_disclosures::submission,
        ))
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(ingress::Limits::new(
                app.public_problems.clone(),
                app.store.pool_size,
            )),
            ingress::admit,
        ))
        .layer(axum::middleware::from_fn(logging::request))
        .layer(axum::middleware::from_fn_with_state(
            telemetry::Http::current(),
            telemetry::http,
        ))
        .layer(axum::middleware::from_fn(response_headers))
        .with_state(app.clone());
    portal
        .add_component(app)
        .add_router(routes)
        .add_plugin(WebPlugin);
}

// verus-boundary b10df7fd47c1bbbcba9dd90f12a1231e717979834f02565cc02af5bc93a7e1d1 Reads the matched route, method, identity headers and actual downstream response, then writes the headers selected by share_public_response.
async fn response_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    use axum::extract::MatchedPath;
    use axum::http::header::{CACHE_CONTROL, SET_COOKIE, VARY};
    use axum::http::HeaderValue;

    const IDENTITY_HEADERS: [&str; 5] = [
        "cookie",
        "authorization",
        "x-chrono-expected-subject",
        auth::IDENTITY_HEADER,
        auth::DELEGATION_HEADER,
    ];
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let public_route = matches!(
        route,
        Some(
            "/api/app"
                | "/api/v1/leaderboard"
                | "/api/v1/problems"
                | "/api/v1/problems/overview"
                | "/api/v1/problems/subjects"
                | "/api/v1/problems/tags"
                | "/api/v1/problems/{problemId}"
        )
    );
    let read = matches!(
        *request.method(),
        axum::http::Method::GET | axum::http::Method::HEAD
    );
    let identified = IDENTITY_HEADERS
        .iter()
        .any(|name| request.headers().contains_key(*name));
    let mut response = next.run(request).await;
    let status = response.status().as_u16();
    let headers = response.headers_mut();
    let share = runtime_policy::share_public_response(
        public_route,
        read,
        identified,
        status,
        headers.contains_key(SET_COOKIE) || headers.contains_key(CACHE_CONTROL),
    );
    if share {
        headers.insert(
            CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=0, s-maxage=1, must-revalidate"),
        );
        // Shared responses can reach multiple clients. Keep the origin ID in its log.
        headers.remove("x-request-id");
        for name in IDENTITY_HEADERS {
            headers.append(VARY, HeaderValue::from_static(name));
        }
    } else {
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    response
}

#[cfg(test)]
async fn router(app: App) -> std::result::Result<Router, Box<dyn Error>> {
    let mut portal = summer::App::new();
    portal.use_config_str(include_str!("../config/app.toml"));
    register_routes(&mut portal, app);
    Ok(summer_web::finalize_router(&portal.build().await?, ""))
}

// verus-boundary ffa072a134b537dcbb8d224db3a55d0ca259b1b7a8c022270ff1520def9e13da Reads and deserializes app.config.json before building the application and reporting the failed startup stage.
async fn load_application(env: &Settings) -> std::result::Result<App, &'static str> {
    let config = std::fs::read_to_string(
        env.get("APP_CONFIG_PATH")
            .map(String::as_str)
            .unwrap_or("../app.config.json"),
    )
    .map_err(|_| "read_config")?;
    let config = serde_json::from_str(&config).map_err(|_| "parse_config")?;
    Application::new(config, env).await
}

#[tokio::main]
// verus-boundary 8283ddb51cd54de03d0ef7486c6c639d5f9b029edfb1fc2f6c08a24a07446e17 Sets the process TLS provider, dispatches CLI arguments to serving or repair, validates a single problem ID with the production parser, and reports the outcome.
async fn main() -> std::process::ExitCode {
    // MongoDB and the HTTP stack enable different rustls providers. Select one
    // before either command constructs a client, preserving any existing default.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let arguments: Vec<String> = env::args().skip(1).collect();
    let result = match arguments.as_slice() {
        [] => serve().await,
        [cmd] if cmd == "rebuild-public-evidence" => rebuild_evidence(None).await,
        [cmd, id] if cmd == "rebuild-public-evidence" && problem_ids::valid(id) => {
            rebuild_evidence(Some(id)).await
        }
        _ => Err("usage: chrono-app-api [rebuild-public-evidence [PROBLEM_ID]]"),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(stage) => {
            eprintln!("{stage}");
            tracing::error!(event = "service_failed", stage);
            std::process::ExitCode::FAILURE
        }
    }
}

/// Offline repair uses the same database settings and evidence rules as the live writers.
// verus-boundary 600becaf250c2737b76d6d5cd50aa28050335d128030527c024d06b6d0dd68f7 Opens the configured MongoDB, invokes the selected repair operation and reports the matched document or database error.
async fn rebuild_evidence(id: Option<&str>) -> std::result::Result<(), &'static str> {
    let store = store::Store::new(&env::vars().collect())
        .await
        .map_err(|_| "open_database")?;
    store.initialize_catalog_indexes().await.map_err(|e| e.1)?;
    papers::work_sources::reconcile(&store, true, id)
        .await
        .map_err(|e| e.1)?;
    match id {
        Some(id) => {
            if !problems::public_evidence::rebuild_one(&store, id)
                .await
                .map_err(|e| e.1)?
            {
                return Err("ready_problem_not_found");
            }
            println!("reconciled {id}");
        }
        None => {
            problems::public_evidence::reconcile(&store)
                .await
                .map_err(|e| e.1)?;
            println!("reconciled public catalog evidence");
        }
    }
    Ok(())
}

// verus-boundary 15fbb969cfaa002f2b3c1cf2ee46987c4fb05a173ec8a7d18ff833cc8400a56b Starts the existing server and background workers, including the independent Paper search index preparation, and handles shutdown.
async fn serve() -> std::result::Result<(), &'static str> {
    let env = env::vars().collect::<Settings>();
    provisioning::github::configure_repository_owner(
        env.get("L4H_GITHUB_ORGANIZATION").map(String::as_str),
    )
    .map_err(|_| "invalid_github_repository_owner")?;
    let mut portal = summer::App::new();
    portal.use_config_str(include_str!("../config/app.toml"));
    let telemetry = telemetry::Telemetry::start(&env, &mut portal);
    let app = match load_application(&env).await {
        Ok(app) => app,
        Err(stage) => {
            // Install the configured formatter even when the application cannot start.
            let built = portal.build().await;
            telemetry.shutdown().await;
            built.map_err(|_| "initialize_runtime")?;
            return Err(stage);
        }
    };
    register_routes(&mut portal, app.clone());
    let started = async {
        let runtime = portal.build().await.map_err(|_| "initialize_runtime")?;
        let api = summer_web::finalize_router(&runtime, "");
        let port = env
            .get("PORT")
            .map_or(Ok(3001), |p| p.parse::<u16>())
            .map_err(|_| "parse_port")?;
        let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
            .await
            .map_err(|_| "bind_listener")?;
        let port = listener
            .local_addr()
            .map_err(|_| "read_listener_address")?
            .port();
        Ok::<_, &'static str>((runtime, api, listener, port))
    }
    .await;
    // A failed start still exports what was recorded so far.
    let (_runtime, api, listener, port) = match started {
        Ok(started) => started,
        Err(stage) => {
            telemetry.shutdown().await;
            return Err(stage);
        }
    };
    let background_app = app.clone();
    let indexes = tokio::spawn(async move {
        match background_app.store.initialize_catalog_indexes().await {
            Ok(()) => tracing::info!(event = "catalog_indexes_initialized"),
            Err(ApiError(_, code)) => {
                tracing::warn!(event = "catalog_indexes_initialization_failed", code)
            }
        }
        match background_app
            .public_problems
            .evidence_collection(&background_app.store)
            .await
        {
            Ok(_) => tracing::info!(event = "catalog_public_evidence_ready"),
            Err(failure) => tracing::error!(
                event = "catalog_public_evidence_prepare_failed",
                stage = failure.stage
            ),
        }
        if let Err(ApiError(_, code)) = live::history::prepare(&background_app).await {
            tracing::warn!(event = "research_history_prepare_failed", code);
        }
        match honors_projection::initialize_index(&background_app.store).await {
            Ok(()) => tracing::info!(event = "honors_projection_index_initialized"),
            Err(ApiError(_, code)) => {
                tracing::warn!(
                    event = "honors_projection_index_initialization_failed",
                    code
                )
            }
        }
        tokio::join!(honors_projection::run(&background_app), async {
            match papers::work_sources::prepare(&background_app).await {
                Ok(_) => tracing::info!(event = "catalog_work_sources_ready"),
                Err(ApiError(_, code)) => {
                    tracing::warn!(event = "catalog_work_sources_prepare_failed", code)
                }
            }
            // Only discovery text queries depend on these indexes.
            match papers::discovery::prepare_search(&background_app).await {
                Ok(()) => tracing::info!(event = "paper_search_indexes_ready"),
                Err(ApiError(_, code)) => {
                    tracing::warn!(event = "paper_search_indexes_unavailable", code)
                }
            }
        },);
    });
    let projection_app = app.clone();
    let organization_projection =
        tokio::spawn(async move { research_org::projection::run(&projection_app).await });
    let publisher = stats::run(&app);
    tokio::pin!(publisher);
    tracing::info!(event = "service_listening", port);
    let server =
        axum::serve(listener, api).with_graceful_shutdown(summer::signal::shutdown_signal("api"));
    let served = tokio::select! {
        result = server => result,
        _ = &mut publisher => unreachable!(),
        _ = provisioning::ProblemProvisioner::run_pending_publishers(&app) => unreachable!(),
        _ = proofs::run_pending(&app) => unreachable!(),
        _ = papers::execution::run_pending(&app) => unreachable!(),
    };
    indexes.abort();
    organization_projection.abort();
    let _ = organization_projection.await;
    let _ = indexes.await;
    let dispatch = app.paper_dispatch.shutdown(&app).await;
    let coordinator = app.research_coordinator.shutdown().await;
    let provisioner = app.problem_provisioner.shutdown().await;
    app.actor_network.shutdown().await;
    let stops = tokio::join!(
        app.leaderboard.stop_gracefully(),
        app.catalog_taxonomy.stop_gracefully(),
        app.hot_problems.stop_gracefully(),
        app.research_board.stop_gracefully(),
    );
    tokio::join!(
        app.leaderboard.wait_for_shutdown(),
        app.catalog_taxonomy.wait_for_shutdown(),
        app.hot_problems.wait_for_shutdown(),
        app.research_board.wait_for_shutdown(),
    );
    // Export the last metric and span batches before the process exits.
    telemetry.shutdown().await;
    provisioner.map_err(|_| "stop_github_actors")?;
    dispatch.map_err(|_| "stop_paper_dispatch")?;
    coordinator.map_err(|_| "stop_research_coordinator")?;
    stops.0.map_err(|_| "stop_leaderboard")?;
    stops.1.map_err(|_| "stop_catalog_taxonomy")?;
    stops.2.map_err(|_| "stop_hot_problems")?;
    stops.3.map_err(|_| "stop_research_board")?;
    served.map_err(|_| "serve_http")?;
    tracing::info!(event = "service_stopped");
    Ok(())
}
