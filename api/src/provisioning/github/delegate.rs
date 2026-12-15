//! The HTTP request owns its grant. A spawned worker never inherits it.
use super::{FailureCode, ResponseDiagnostics};
use crate::{
    github::{Grant, GrantFailure},
    repository_policy as policy,
    stats_redis::SiteRedis,
    App,
};
use reqwest::{header, Client, Method, Request, Response};
use std::{
    future::Future,
    sync::{Arc, OnceLock},
};
use summer::tracing;
use tokio::sync::OnceCell;

#[derive(Clone)]
pub(super) struct UserFingerprint(pub(super) String);

struct Personal {
    grant: Grant,
    blocked: OnceLock<&'static str>,
}

struct Caller {
    app: App,
    issuer: String,
    subject: String,
    business: &'static str,
    access: OnceCell<Result<Personal, &'static str>>,
}

enum Source {
    Background(&'static str),
    Person(Arc<Caller>),
}

type Context = OnceLock<Source>;

// verus-boundary 34fa4b420c0d9fcbc1bc2ec9e60eff4d3bde892a71b34e0e33cace6654a76923 Declares the Tokio task-local key for the current GitHub read context.
fn context() -> &'static tokio::task::LocalKey<Context> {
    tokio::task_local! { static CONTEXT: Context; }
    &CONTEXT
}

// verus-boundary ba22f995045f6615aadfdfc642bbd6ae803be6c8ab11f01aeb532efe398e8296 Runs the Axum request in its own Tokio task-local context.
pub(crate) async fn scope<T>(future: impl std::future::Future<Output = T>) -> T {
    context().scope(Context::default(), future).await
}

// verus-boundary 4c483af932dc02db48fa710ecd5d19bffeacd0b45cfefb5dc304c488f4c3dfc1 Polls the queue future in a sealed task-local context without an HTTP principal.
pub(crate) async fn background<T>(business: &'static str, future: impl Future<Output = T>) -> T {
    context()
        .scope(OnceLock::from(Source::Background(business)), future)
        .await
}

// verus-boundary 74e2db103cd1d435ba3c8c6d8abca157af79fe565bec71a601cab091ca2db925 Records only the authenticated Axum caller, deferring provider I/O to the first eligible read.
pub(crate) async fn authorize(app: &App, issuer: &str, subject: &str, business: &'static str) {
    let _ = context().try_with(|ctx| {
        ctx.get_or_init(|| {
            Source::Person(Arc::new(Caller {
                app: app.clone(),
                issuer: issuer.into(),
                subject: subject.into(),
                business,
                access: OnceCell::new(),
            }))
        });
    });
}

impl Caller {
    // verus-boundary b2d6b9f43f85afd5befd65430539b2ac66411a28c500a22e3c8cac2416746244 Resolves the binding once for concurrent reads, loads the Redis pause and rechecks live_grant before use.
    async fn personal(&self) -> Result<&Personal, &'static str> {
        let personal = self
            .access
            .get_or_init(|| async {
                let grant = self
                    .app
                    .github
                    .grant(&self.issuer, &self.subject)
                    .await
                    .map_err(|reason| match reason {
                        GrantFailure::Missing => "grant_missing",
                        GrantFailure::Expired => "grant_expired",
                        GrantFailure::RefreshFailed => "refresh_failed",
                        GrantFailure::Unavailable => "grant_unavailable",
                    })?;
                if let Some(cache) = self.app.public_stats.redis() {
                    let mut command = redis::cmd("EXISTS");
                    command.arg(key(&cache, &grant));
                    if cache.execute::<bool>(&mut command).await.unwrap_or(false) {
                        return Err("primary_paused");
                    }
                }
                Ok(Personal {
                    grant,
                    blocked: OnceLock::new(),
                })
            })
            .await
            .as_ref()
            .map_err(|reason| *reason)?;
        let paused = personal.blocked.get().copied();
        if !policy::live_grant(now(), personal.grant.expires_at, paused.is_some()) {
            return Err(paused.unwrap_or("grant_expired"));
        }
        Ok(personal)
    }
}

// verus-boundary 0dcb3eb30de5707453826a1bb929afbbcaf77c7c44840316f7792f1a88da8e2e Encodes the Redis core quota key using a digest of the verified GitHub numeric ID.
fn key(cache: &SiteRedis, grant: &Grant) -> String {
    format!(
        "{}:user-core:{}",
        cache.file_prefix,
        crate::auth::sha256(&grant.github_id)
    )
}

// verus-boundary 86f02dfcfa45e1cd1b0d87a040ebdda3591f41815611413b4186aeec87a95f4c Reads the admitted action name for GitHub operation telemetry.
pub(super) fn business() -> &'static str {
    context()
        .try_with(|ctx| match ctx.get() {
            Some(Source::Background(name)) => *name,
            Some(Source::Person(caller)) => caller.business,
            None => "unknown",
        })
        .unwrap_or("unknown")
}

// verus-boundary a329589bbb8c103cc1b297e3ba2a592c76c2f575e62916973f1b72f32101bcd8 Retrieves the active grant from the current request without propagating it to spawned tasks.
fn current() -> Result<Arc<Caller>, &'static str> {
    context()
        .try_with(|ctx| match ctx.get() {
            Some(Source::Person(caller)) => Ok(caller.clone()),
            Some(Source::Background(_)) => Err("background"),
            None => Err("unknown"),
        })
        .unwrap_or(Err("unknown"))
}

// verus-boundary 16734595ec0a5551c0fb0584aa7eac313ac95815594cc8a5814a4dd000cb1c4f Supplies the opaque binding revision to scoped cache keys.
pub(super) async fn fingerprint(scoped: bool) -> Option<String> {
    if !scoped {
        return None;
    }
    Some(
        current()
            .ok()?
            .personal()
            .await
            .ok()?
            .grant
            .fingerprint
            .clone(),
    )
}

/// An exact capability issued by the scoped, pinned target reader only.
pub(in crate::provisioning) struct PublicFile {
    pub(super) path: String,
    pub(super) query: String,
}

// verus-boundary 667ac11cc0fc5d10146e3648cc0d4f09d3a9b82322d28cf0bed680440bda28e7 Binds one reqwest path and query to the future that owns its cache miss.
fn file_context() -> &'static tokio::task::LocalKey<(PublicFile, Result<(), &'static str>)> {
    tokio::task_local! { static FILE: (PublicFile, Result<(), &'static str>); }
    &FILE
}

impl PublicFile {
    // verus-boundary 16224c5d2503bdf68c5b23ea6af9e84a600f18072c0cd4ecd12836d5df40ae19 Looks up a personal grant after the Redis miss and freezes the decision for the origin fetch.
    pub(in crate::provisioning) async fn route<T>(
        self,
        fetch: impl Future<Output = T>,
    ) -> (bool, impl Future<Output = T>) {
        let access = match current() {
            Ok(caller) => caller.personal().await.map(|_| ()),
            Err(reason) => Err(reason),
        };
        (access.is_ok(), file_context().scope((self, access), fetch))
    }
}

// verus-boundary 739d77fb38944b0e20c9237b983ed814ae89c061220eebcfb2c1bea69dd3ffa7 Recognizes only the controlled GitHub repository GET routes the site uses for public Git and PR data.
fn public_path(path: &str) -> bool {
    let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
    let suffix = match parts.as_slice() {
        ["repositories", id, tail @ ..] if super::valid_id(id) => tail,
        ["repos", owner, _, tail @ ..] if *owner == super::repository_owner() => tail,
        _ => return false,
    };
    matches!(
        suffix,
        ["commits" | "compare" | "branches", _]
            | ["commits", _, "pulls"]
            | ["git", "commits" | "trees", _]
            | ["git", "ref", "heads", _, ..]
            | ["pulls"]
            | ["pulls", _]
    )
}

// verus-boundary aeffede6d582cfc910ca83727c24f088cdddbb2d8f56cc588730177d655533ea Gets UNIX seconds from the host clock for verified grant and quota deadlines.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// verus-boundary a8ae405a04fe90d6d108220ac9e0382a71c4016bcc18fccc42792e9b7471bd79 Matches the reqwest origin, method, public Git paths or exact scoped file before asking for a grant.
fn admit(request: &Request, scoped: bool) -> Result<(), &'static str> {
    let url = request.url();
    let github = url.origin() == url::Url::parse("https://api.github.com").unwrap().origin();
    #[cfg(test)]
    let github = github || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
    let file = file_context()
        .try_with(|(expected, access)| {
            (url.path() == expected.path && url.query() == Some(expected.query.as_str()))
                .then_some(*access)
        })
        .ok()
        .flatten();
    match policy::delegate_read(
        scoped && github && url.username().is_empty() && url.password().is_none(),
        request.method() == Method::GET,
        file.is_some() || public_path(url.path()),
    ) {
        policy::ReadRoute::Unscoped => Err("unscoped"),
        policy::ReadRoute::NotGet => Err("not_get"),
        policy::ReadRoute::Unsupported => Err("unsupported_path"),
        policy::ReadRoute::Eligible => file.unwrap_or(Ok(())),
    }
}

// verus-boundary 5596be4218a8227330989e456fecfef1558e512ee971456b1d38a0c9d26f3ff1 Replaces the authorization header on a clone of the admitted GET only.
fn delegated_request(request: &Request, grant: &Grant) -> Option<Request> {
    let mut request = request.try_clone()?;
    let mut bearer = header::HeaderValue::from_str(&format!("Bearer {}", grant.token)).ok()?;
    bearer.set_sensitive(true);
    request.headers_mut().insert(header::AUTHORIZATION, bearer);
    Some(request)
}

pub(crate) enum Attempt {
    User(Response),
    Installation(&'static str),
}

// verus-boundary be7134b0b7f0ae6c17ec6163eae181784c913cdeed55e93314e6f15bbdeb224a Executes an eligible personal GET, records the actual credential and applies personal_pause and installation_fallback.
pub(crate) async fn send(
    client: &Client,
    original: &mut Request,
    code: FailureCode,
    scoped: bool,
) -> reqwest::Result<Attempt> {
    let caller = match current() {
        Ok(caller) => caller,
        Err(reason) => return Ok(Attempt::Installation(reason)),
    };
    if let Err(reason) = admit(original, scoped) {
        return Ok(Attempt::Installation(reason));
    }
    let personal = match caller.personal().await {
        Ok(personal) => personal,
        Err(reason) => {
            if matches!(caller.access.get(), Some(Ok(_))) {
                original.headers_mut().remove(header::IF_NONE_MATCH);
            }
            return Ok(Attempt::Installation(reason));
        }
    };
    let grant = &personal.grant;
    let Some(request) = delegated_request(original, grant) else {
        original.headers_mut().remove(header::IF_NONE_MATCH);
        return Ok(Attempt::Installation("grant_unusable"));
    };
    let started = std::time::Instant::now();
    let mut response = client.execute(request).await.inspect_err(|cause| {
        tracing::info!(
            event = "operation_timing",
            operation = "github_rest_read_headers",
            business = business(),
            credential = "user",
            delegation = "personal",
            outcome = super::transport_outcome(cause),
            method = "GET",
            endpoint = super::endpoint(original.url()),
            duration_ms = started.elapsed().as_secs_f64() * 1000.0,
        );
    })?;
    let elapsed = started.elapsed();
    response.extensions_mut().insert(Method::GET);
    response
        .extensions_mut()
        .insert(UserFingerprint(grant.fingerprint.clone()));
    let info = ResponseDiagnostics::new(code, &response);
    let status = response.status().as_u16();
    let reset = info.reset.unwrap_or_default();
    let exhausted = policy::personal_pause(info.remaining == Some(0), now(), reset);
    let retry_after = response.headers().contains_key(header::RETRY_AFTER);
    let primary = if exhausted && matches!(status, 403 | 429) && !retry_after {
        super::primary_limit(&mut response).await
    } else {
        false
    };
    let fallback = policy::installation_fallback(status, exhausted, retry_after, primary);
    tracing::info!(
        event = "operation_timing",
        operation = "github_rest_read_headers",
        business = business(),
        credential = "user",
        delegation = "personal",
        outcome = super::http_outcome(status),
        method = "GET",
        endpoint = info.endpoint,
        http_status = status,
        fallback,
        duration_ms = elapsed.as_secs_f64() * 1000.0,
        rate_limit = info.rate_limit,
        rate_limit_remaining = info.remaining,
        rate_limit_used = info.used,
        rate_limit_reset = info.reset,
        rate_limit_resource = info.resource.as_deref(),
        retry_after_seconds = info.retry_after,
    );
    if status == 401 {
        let _ = personal.blocked.set("grant_rejected");
        caller.app.github.invalidate(grant).await;
    }
    if policy::remember_personal_pause(status, exhausted, primary) {
        let _ = personal.blocked.set("primary_paused");
        if let Some(cache) = caller.app.public_stats.redis() {
            let mut command = redis::cmd("SET");
            command
                .arg(key(&cache, grant))
                .arg(1)
                .arg("EXAT")
                .arg(reset);
            let _ = cache.execute::<()>(&mut command).await;
        }
    }
    if fallback {
        original.headers_mut().remove(header::IF_NONE_MATCH);
        return Ok(Attempt::Installation(match status {
            401 => "fallback_unauthorized",
            404 => "fallback_not_found",
            _ => "fallback_primary",
        }));
    }
    Ok(Attempt::User(response))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::tests::{defaults, settings, MockServer};
    use crate::provisioning::{
        file_reads::ReadScope,
        github::{ReadSession, Repository},
        tests::github_at,
    };
    use axum::{
        http::{HeaderMap, StatusCode},
        routing::get,
        Json, Router,
    };
    use serde_json::json;

    async fn fixture(app: &App, who: &str) {
        authorize(app, "issuer", who, "problem.review").await;
        let caller = current().unwrap();
        let grant = Grant {
            github_id: who.into(),
            fingerprint: format!("revision-{who}"),
            token: format!("token-{who}"),
            expires_at: now() + 300,
        };
        assert!(caller
            .access
            .set(Ok(Personal {
                grant,
                blocked: OnceLock::new()
            }))
            .is_ok());
    }

    #[tokio::test]
    async fn background_masks_personal_grants_even_when_polled_inside_a_request() {
        let app = crate::Application::new(defaults(), &settings())
            .await
            .unwrap();
        scope(async {
            fixture(&app, "7").await;
            assert_eq!(business(), "problem.review");
            background("proof.pull", async {
                authorize(&app, "issuer", "8", "proof.review").await;
                assert_eq!(business(), "proof.pull");
                assert!(matches!(current(), Err("background")));
                assert_eq!(tokio::spawn(async { business() }).await.unwrap(), "unknown");
            })
            .await;
            assert_eq!(business(), "problem.review");
            assert_eq!(
                current().unwrap().personal().await.unwrap().grant.github_id,
                "7"
            );
        })
        .await;
        assert_eq!(business(), "unknown");
    }

    #[tokio::test]
    async fn only_a_supported_read_may_start_a_grant_lookup() {
        let app = crate::Application::new(defaults(), &settings())
            .await
            .unwrap();
        let client = Client::new();
        scope(async {
            authorize(&app, "issuer", "7", "problem.publish").await;
            let caller = current().unwrap();
            for (builder, scoped, reason) in [
                (client.get("https://api.github.com/repos/lean4human/test"), true, "unsupported_path"),
                (client.get("https://api.github.com/repositories/42/contents/a"), true, "unsupported_path"),
                (client.get("https://api.github.com/repos/lean4human/test/contents/a"), true, "unsupported_path"),
                (client.get("https://api.github.com/repos/lean4human/test/collaborators/a/permission"), true, "unsupported_path"),
                (client.get("https://api.github.com/repos/lean4human/test/branches/main/protection"), true, "unsupported_path"),
                (client.get("https://api.github.com/repositories/42/commits/main/check-runs"), true, "unsupported_path"),
                (client.post("https://api.github.com/graphql"), true, "not_get"),
                (client.get("https://api.github.com/repositories/42/commits/main"), false, "unscoped"),
                (client.get("https://example.org/repositories/42/commits/main"), true, "unscoped"),
            ] {
                let mut req = builder.bearer_auth("app").build().unwrap();
                assert!(matches!(send(&client, &mut req, FailureCode::RepositoryUnavailable, scoped).await.unwrap(),
                    Attempt::Installation(actual) if actual == reason));
                assert!(caller.access.get().is_none());
            }
        }).await;
    }

    #[tokio::test]
    async fn named_contents_needs_a_matching_public_repository_path_and_fixed_revision() {
        let app = crate::Application::new(defaults(), &settings())
            .await
            .unwrap();
        let server = MockServer::start(Router::new().route(
            "/repos/lean4human/example/contents/a",
            get(|headers: HeaderMap| async move {
                headers["authorization"].to_str().unwrap().to_owned()
            }),
        ))
        .await;
        let github = github_at(server.url.clone())
            .with_quota(&app.store.db)
            .unwrap();
        let session = ReadSession::new(&github, "installation".into(), ReadScope::Target(42));
        let mut repo: Repository = serde_json::from_value(json!({
            "id":42, "owner":{"id":1,"login":"lean4human"}, "full_name":"lean4human/example",
            "private":false, "visibility":"public", "default_branch":"main"
        }))
        .unwrap();
        let revision = "a".repeat(40);
        let client = Client::new();
        let fetch = |path: &str, sha: &str| {
            let url = server
                .url
                .join(&format!(
                    "/repos/lean4human/example/contents/{path}?ref={sha}"
                ))
                .unwrap();
            let mut request = client.get(url).bearer_auth("installation").build().unwrap();
            let client = &client;
            async move {
                Ok(
                    match send(
                        client,
                        &mut request,
                        FailureCode::TargetReadUnavailable,
                        true,
                    )
                    .await
                    .unwrap()
                    {
                        Attempt::User(response) => response.bytes().await.unwrap().to_vec(),
                        Attempt::Installation(reason) => reason.as_bytes().to_vec(),
                    },
                )
            }
        };
        for who in ["7", "8"] {
            scope(async {
                fixture(&app, who).await;
                let bytes = session
                    .read_target_file(&repo, &revision, "a", true, fetch("a", &revision))
                    .await
                    .unwrap();
                assert_eq!(bytes, format!("Bearer token-{who}").as_bytes());
                for (path, sha, named) in [
                    ("b", revision.as_str(), true),
                    ("a", "main", true),
                    ("a", revision.as_str(), false),
                ] {
                    let denied = session
                        .read_target_file(&repo, &revision, "a", named, fetch(path, sha))
                        .await
                        .unwrap();
                    assert_eq!(denied, b"unsupported_path");
                }
            })
            .await;
        }
        for (private, visibility) in [
            (true, Some("public")),
            (false, None),
            (false, Some("internal")),
        ] {
            repo.private = private;
            repo.visibility = visibility.map(str::to_owned);
            scope(async {
                fixture(&app, "7").await;
                assert_eq!(
                    session
                        .read_target_file(&repo, &revision, "a", true, fetch("a", &revision))
                        .await
                        .unwrap(),
                    b"unsupported_path"
                );
            })
            .await;
        }
        repo.id = 43;
        assert_eq!(
            session
                .read_target_file(&repo, &revision, "a", true, fetch("a", &revision))
                .await
                .unwrap_err()
                .code,
            FailureCode::InstallationScope
        );
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn personal_files_do_not_fill_shared_caches_and_warm_hits_skip_grants() {
        use crate::{actor_network::ActorNetwork, provisioning::file_reads::RedisFile};
        let app = crate::Application::new(defaults(), &settings())
            .await
            .unwrap();
        let redis = SiteRedis::new(
            &std::env::var("TEST_REDIS_URL").unwrap(),
            &format!("test_delegation_{}", mongodb::bson::oid::ObjectId::new()),
            std::env::var("TEST_REDIS_CA_FILE").ok().as_deref(),
        )
        .unwrap();
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = calls.clone();
        let server = MockServer::start(Router::new().route(
            "/repos/lean4human/example/contents/a",
            get(move |headers: HeaderMap| {
                log.lock()
                    .unwrap()
                    .push(headers["authorization"].to_str().unwrap().to_owned());
                async { "file" }
            }),
        ))
        .await;
        let db = &app.store.db;
        let mut github = github_at(server.url.clone()).with_quota(db).unwrap();
        github.configure_file_routes(
            db.collection("owners"),
            ActorNetwork::new(db.collection("swarm")),
            Some(redis.clone()),
        );
        let repo: Repository = serde_json::from_value(json!({
            "id":42, "owner":{"id":1,"login":"lean4human"}, "full_name":"lean4human/example",
            "private":false, "visibility":"public", "default_branch":"main"
        }))
        .unwrap();
        let revision = "a".repeat(40);
        let reader = || ReadSession::new(&github, "installation".into(), ReadScope::Target(42));
        let (_, key) = reader().shared_file(42, &revision, "a").unwrap().unwrap();
        let entry = RedisFile::new(&redis, &key);
        for who in ["7", "8"] {
            scope(async {
                fixture(&app, who).await;
                let session = reader();
                let fetch = async {
                    let request = session
                        .target_read(&repo, "contents/a")
                        .query(&[("ref", &revision)]);
                    let response =
                        super::super::send(request, FailureCode::TargetReadUnavailable).await?;
                    Ok(response.bytes().await.unwrap().to_vec())
                };
                assert_eq!(
                    session
                        .read_target_file(&repo, &revision, "a", true, fetch)
                        .await
                        .unwrap(),
                    b"file"
                );
                assert!(entry.load().await.unwrap().is_none());
            })
            .await;
        }
        assert_eq!(*calls.lock().unwrap(), ["Bearer token-7", "Bearer token-8"]);
        entry.fill(b"verified installation bytes").await;
        scope(async {
            authorize(&app, "issuer", "9", "problem.publish").await;
            let bytes = reader()
                .read_target_file(&repo, &revision, "a", true, async {
                    panic!("warm files do not fetch")
                })
                .await
                .unwrap();
            assert_eq!(bytes, b"verified installation bytes");
            assert!(current().unwrap().access.get().is_none());
        })
        .await;
        github.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_secondary_limit_never_retries_with_the_installation() {
        let app = crate::Application::new(defaults(), &settings())
            .await
            .unwrap();
        let server = MockServer::start(Router::new().route(
            "/repositories/42/commits/{name}",
            get(
                |axum::extract::Path(name): axum::extract::Path<String>| async move {
                    let message = match name.as_str() {
                        "secondary" => "You have exceeded a secondary rate limit",
                        "primary" => "API rate limit exceeded",
                        _ => "unrecognized",
                    };
                    (
                        StatusCode::FORBIDDEN,
                        [
                            ("x-ratelimit-remaining", "0".into()),
                            ("x-ratelimit-reset", (now() + 300).to_string()),
                        ],
                        Json(json!({"message":message})),
                    )
                },
            ),
        ))
        .await;
        let client = Client::new();
        for name in ["primary", "secondary", "unknown"] {
            scope(async {
                fixture(&app, "7").await;
                let url = server.url.join(&format!("repositories/42/commits/{name}")).unwrap();
                let mut request = client.get(url).bearer_auth("app").header(header::IF_NONE_MATCH, "\"user\"").build().unwrap();
                let result = send(&client, &mut request, FailureCode::TargetReadUnavailable, true).await.unwrap();
                if name == "primary" {
                    assert!(matches!(result, Attempt::Installation("fallback_primary")));
                    assert!(!request.headers().contains_key(header::IF_NONE_MATCH));
                    assert!(matches!(send(&client, &mut request, FailureCode::TargetReadUnavailable, true).await.unwrap(), Attempt::Installation("primary_paused")));
                } else {
                    assert!(matches!(result, Attempt::User(response) if response.status() == StatusCode::FORBIDDEN));
                }
            }).await;
        }
    }

    #[test]
    fn only_personal_get_is_rewritten_and_original_is_intact() {
        let grant = Grant {
            github_id: "7".into(),
            fingerprint: "f".into(),
            token: "mine".into(),
            expires_at: now() + 300,
        };
        let client = Client::new();
        let url = "https://api.github.com/repositories/42/commits/main";
        let original = client.get(url).bearer_auth("app").build().unwrap();
        admit(&original, true).unwrap();
        for path in ["commits/main/pulls", "git/ref/heads/review/123"] {
            let request = client
                .get(format!("https://api.github.com/repositories/42/{path}"))
                .build()
                .unwrap();
            admit(&request, true).unwrap();
        }
        let personal = delegated_request(&original, &grant).unwrap();
        assert_eq!(personal.headers()[header::AUTHORIZATION], "Bearer mine");
        assert!(personal.headers()[header::AUTHORIZATION].is_sensitive());
        assert_eq!(original.headers()[header::AUTHORIZATION], "Bearer app");
        assert_eq!(admit(&original, false), Err("unscoped"));
        for request in [
            client.post(url),
            client.get("https://example.org/repositories/42/commits/main"),
            client.get("https://api.github.com/repositories/42/actions/secrets"),
            client.get("https://api.github.com/repos/other/repo/pulls"),
        ] {
            assert!(admit(&request.build().unwrap(), true).is_err());
        }
        assert!(!policy::live_grant(
            grant.expires_at,
            grant.expires_at,
            false
        ));
    }

    #[test]
    fn quota_boundaries_and_authorized_fallback() {
        assert!(policy::delegated_caller(true, true, true, false));
        assert!(!policy::delegated_caller(true, true, true, true));
        assert!(!policy::delegated_caller(false, true, true, false));
        assert!(policy::personal_pause(true, 100, 110));
        assert!(!policy::personal_pause(false, 100, 110));
        assert!(!policy::personal_pause(true, 110, 110));
        assert!(!policy::live_grant(10, 11, true));
        for status in [200, 204, 304] {
            assert!(policy::remember_personal_pause(status, true, false));
            assert!(!policy::remember_personal_pause(status, false, false));
        }
        for status in [403, 429] {
            assert!(policy::remember_personal_pause(status, true, true));
            assert!(!policy::remember_personal_pause(status, true, false));
            assert!(policy::installation_fallback(status, true, false, true));
            assert!(!policy::installation_fallback(status, false, false, true));
            assert!(!policy::installation_fallback(status, true, true, true));
            assert!(!policy::installation_fallback(status, true, false, false));
        }
        assert!(policy::installation_fallback(401, false, false, false));
        assert!(policy::installation_fallback(404, false, false, false));
        assert!(!policy::installation_fallback(500, true, false, false));
        assert!(!policy::installation_fallback(200, true, false, false));
    }
}
