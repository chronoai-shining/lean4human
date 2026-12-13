//! The HTTP request owns its grant. A spawned worker never inherits it.
use super::{FailureCode, ResponseDiagnostics};
use crate::{github::Grant, repository_policy as policy, stats_redis::SiteRedis, App};
use reqwest::{header, Client, Method, Request, Response};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, OnceLock,
};
use summer::tracing;

#[derive(Clone)]
pub(super) struct UserFingerprint(pub(super) String);

struct Personal {
    app: App,
    grant: Grant,
    blocked: AtomicBool,
}

#[derive(Default)]
struct Context {
    business: OnceLock<&'static str>,
    personal: OnceLock<Arc<Personal>>,
}

// verus-boundary 34fa4b420c0d9fcbc1bc2ec9e60eff4d3bde892a71b34e0e33cace6654a76923 Declares the Tokio task-local key for the current GitHub read context.
fn context() -> &'static tokio::task::LocalKey<Context> {
    tokio::task_local! { static CONTEXT: Context; }
    &CONTEXT
}

// verus-boundary ba22f995045f6615aadfdfc642bbd6ae803be6c8ab11f01aeb532efe398e8296 Runs the Axum request in its own Tokio task-local context.
pub(crate) async fn scope<T>(future: impl std::future::Future<Output = T>) -> T {
    context().scope(Context::default(), future).await
}

// verus-boundary e5548332051fad3fb1e86a65ab2b7683eb2a539f7a3dd20b7756f455eb8f0aae Loads the verified principal's current grant and checks the deployment-scoped Redis pause.
pub(crate) async fn authorize(app: &App, issuer: &str, subject: &str, business: &'static str) {
    if context()
        .try_with(|ctx| ctx.business.set(business).is_ok())
        .ok()
        != Some(true)
    {
        return;
    }
    let Some(grant) = app.github.grant(issuer, subject).await else {
        return;
    };
    if let Some(cache) = app.public_stats.redis() {
        let mut command = redis::cmd("EXISTS");
        command.arg(key(&cache, &grant));
        if cache.execute::<bool>(&mut command).await.unwrap_or(false) {
            return;
        }
    }
    let personal = Arc::new(Personal {
        app: app.clone(),
        grant,
        blocked: AtomicBool::new(false),
    });
    let _ = context().try_with(|ctx| ctx.personal.set(personal));
}

// verus-boundary 0dcb3eb30de5707453826a1bb929afbbcaf77c7c44840316f7792f1a88da8e2e Encodes the Redis core quota key using a digest of the verified GitHub numeric ID.
fn key(cache: &SiteRedis, grant: &Grant) -> String {
    format!(
        "{}:user-core:{}",
        cache.file_prefix,
        crate::auth::sha256(&grant.github_id)
    )
}

// verus-boundary 3378cf87b9c660215988127e3f07c8cf813e3f496c648f5fcf77665a87bafeaf Reads the admitted action name for GitHub operation telemetry.
pub(super) fn business() -> &'static str {
    context()
        .try_with(|ctx| ctx.business.get().copied())
        .ok()
        .flatten()
        .unwrap_or("installation")
}

// verus-boundary 224de1226d35d19a9e3e2074b5175886570b4a448c1c557282dcb101d0876244 Retrieves the active grant from the current request without propagating it to spawned tasks.
fn current() -> Option<Arc<Personal>> {
    context()
        .try_with(|ctx| ctx.personal.get().cloned())
        .ok()
        .flatten()
        .filter(|p| !p.blocked.load(Ordering::Acquire))
}

// verus-boundary d64eecf6bae50b20bd3890f7aef06c4b6789ccd1120047aca5f29a9cfce9f54d Supplies the opaque binding revision to scoped cache keys.
pub(super) fn fingerprint() -> Option<String> {
    current().map(|p| p.grant.fingerprint.clone())
}

// verus-boundary 2b15ce958cad28355f842a1a19b9c2029b4d9236095bb06a01b072e64ea56300 Recognizes only the controlled GitHub repository GET routes the site uses for public Git and PR data.
fn public_path(path: &str) -> bool {
    let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
    let suffix = match parts.as_slice() {
        ["repositories", id, tail @ ..] if super::valid_id(id) => tail,
        ["repos", owner, _, tail @ ..] if *owner == super::repository_owner() => tail,
        _ => return false,
    };
    matches!(
        suffix,
        ["commits" | "compare" | "branches", _, ..]
            | ["git", "commits" | "trees" | "ref", _, ..]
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

// verus-boundary 492d95c100383671908c26f299a2c7cd5234131a4378615687199f07dad75021 Replaces the authorization header on a clone of the admitted GET only. Uses delegate_read for admission.
fn delegated_request(request: &Request, grant: &Grant, scoped: bool) -> Option<Request> {
    let url = request.url();
    let github = url.origin() == url::Url::parse("https://api.github.com").ok()?.origin();
    #[cfg(test)]
    let github = github || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
    if !policy::delegate_read(
        scoped && github,
        request.method() == Method::GET,
        public_path(url.path()),
        now(),
        grant.expires_at,
        false,
    ) {
        return None;
    }
    let mut request = request.try_clone()?;
    let mut bearer = header::HeaderValue::from_str(&format!("Bearer {}", grant.token)).ok()?;
    bearer.set_sensitive(true);
    request.headers_mut().insert(header::AUTHORIZATION, bearer);
    Some(request)
}

// verus-boundary f6533629c59ba66146e2990b00b00d9e763b096f94fdb7cf1e5e3570bc8412b9 Sends an approved personal GET, consumes rate-limit headers, and applies personal_pause and installation_fallback.
pub(crate) async fn send(
    client: &Client,
    original: &mut Request,
    code: FailureCode,
    scoped: bool,
) -> reqwest::Result<Option<Response>> {
    let Some(personal) = current() else {
        return Ok(None);
    };
    let grant = &personal.grant;
    let Some(request) = delegated_request(original, grant, scoped) else {
        return Ok(None);
    };
    let started = std::time::Instant::now();
    let mut response = client.execute(request).await?;
    response.extensions_mut().insert(Method::GET);
    response
        .extensions_mut()
        .insert(UserFingerprint(grant.fingerprint.clone()));
    let info = ResponseDiagnostics::new(code, &response);
    let status = response.status().as_u16();
    let reset = info.reset.unwrap_or_default();
    let exhausted = policy::personal_pause(info.remaining == Some(0), now(), reset);
    let fallback = policy::installation_fallback(status, exhausted, info.retry_after.is_some());
    tracing::info!(
        event = "operation_timing",
        operation = "github_rest_read_headers",
        business = business(),
        credential = "user",
        method = "GET",
        endpoint = info.endpoint,
        http_status = status,
        fallback,
        duration_ms = started.elapsed().as_secs_f64() * 1000.0,
        rate_limit = info.rate_limit,
        rate_limit_remaining = info.remaining,
        rate_limit_used = info.used,
        rate_limit_reset = info.reset,
        rate_limit_resource = info.resource.as_deref(),
    );
    if exhausted || status == 401 {
        personal.blocked.store(true, Ordering::Release);
    }
    if exhausted {
        if let Some(cache) = personal.app.public_stats.redis() {
            let mut command = redis::cmd("SET");
            command
                .arg(key(&cache, grant))
                .arg(1)
                .arg("EXAT")
                .arg(reset);
            let _ = cache.execute::<()>(&mut command).await;
        }
    }
    if status == 401 {
        personal.app.github.invalidate(grant).await;
    }
    if fallback {
        original.headers_mut().remove(header::IF_NONE_MATCH);
        return Ok(None);
    }
    Ok(Some(response))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let personal = delegated_request(&original, &grant, true).unwrap();
        assert_eq!(personal.headers()[header::AUTHORIZATION], "Bearer mine");
        assert!(personal.headers()[header::AUTHORIZATION].is_sensitive());
        assert_eq!(original.headers()[header::AUTHORIZATION], "Bearer app");
        assert!(delegated_request(&original, &grant, false).is_none());
        for request in [
            client.post(url),
            client.get("https://example.org/repositories/42/commits/main"),
            client.get("https://api.github.com/repositories/42/actions/secrets"),
            client.get("https://api.github.com/repos/other/repo/pulls"),
        ] {
            assert!(delegated_request(&request.build().unwrap(), &grant, true).is_none());
        }
        assert!(delegated_request(
            &original,
            &Grant {
                expires_at: now(),
                ..grant
            },
            true
        )
        .is_none());
    }

    #[test]
    fn quota_boundaries_and_authorized_fallback() {
        assert!(policy::delegated_caller(true, true, true, false));
        assert!(!policy::delegated_caller(true, true, true, true));
        assert!(!policy::delegated_caller(false, true, true, false));
        assert!(policy::personal_pause(true, 100, 110));
        assert!(!policy::personal_pause(false, 100, 110));
        assert!(!policy::personal_pause(true, 110, 110));
        assert!(!policy::delegate_read(true, true, true, 10, 11, true));
        for status in [403, 429] {
            assert!(policy::installation_fallback(status, true, false));
            assert!(!policy::installation_fallback(status, false, false));
            assert!(!policy::installation_fallback(status, true, true));
        }
        assert!(policy::installation_fallback(401, false, false));
        assert!(!policy::installation_fallback(500, true, false));
        assert!(!policy::installation_fallback(200, true, false));
    }
}
