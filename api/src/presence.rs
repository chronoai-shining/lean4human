//! Recent activity observed from confirmed submissions and visible browser sessions.
use crate::{auth, permissions, ApiError, App, Result};
use axum::{
    extract::State,
    http::{HeaderMap, Method, StatusCode},
    Json,
};
use mongodb::bson::DateTime;
use serde::Serialize;
use std::time::Duration;
use utoipa::ToSchema;

pub(crate) const WINDOW_SECONDS: u32 = 90;
const UNAVAILABLE: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "presence_unavailable");

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Sample {
    active_accounts: u64,
    window_seconds: u32,
    observed_at: String,
}

// verus-boundary 987269657610fee5789070ef6f505dc5b836ec5ba934f4dfce0c6e5ed9a6539e Reads the server-side count and sample clock, leaving the result unknown on a missing or unavailable transport.
pub(crate) async fn review_agents(app: &App) -> Option<(u64, i64)> {
    app.public_stats.redis()?.review_presence(None).await.ok()
}

// verus-boundary 87be7406a682beda482367a0067fb00673ddc85c14e2ce16b9cfc032800b1999 Records an authenticated claim or review receipt with a bounded Redis write that cannot replace the original response.
pub(crate) async fn observe_review_agent(app: &App, account: &str) {
    if let Some(redis) = app.public_stats.redis() {
        let _ = tokio::time::timeout(
            Duration::from_millis(100),
            redis.review_presence(Some(account)),
        )
        .await;
    }
}

// verus-boundary 318678726eab5e3ec6eb4f5cedd30cab6da9ac9df29cc4248f231536c644e07b Writes the authenticated receipt owner's expiring observation through the shared Redis client with a bounded deadline; telemetry cannot change the business response.
pub(crate) async fn observe_submission(app: &App, owner: &str) {
    if let Some(redis) = app.public_stats.redis() {
        let _ = tokio::time::timeout(Duration::from_millis(100), redis.presence(Some(owner))).await;
    }
}

#[utoipa::path(post, path="/api/v1/account/presence", operation_id="renewBrowserPresence",
    security(("BrowserSession"=[])), responses((status=204,description="The visible browser session renewed its 90-second activity window."),
    (status=401,description="Sign in."),(status=403,description="A same-origin browser request is required."),(status=503,description="Activity observation is unavailable.")))]
// verus-boundary c5a61306aa71c2a1f27aec7f6c097a249e4db739f7cb3fa29ca9fc1035341608 Opens the verified browser session, checks the write origin and records its authenticated account digest.
pub(crate) async fn renew(State(app): State<App>, headers: HeaderMap) -> Result<StatusCode> {
    let (browser, session) = auth::verified_browser_session(&app, &headers)?;
    browser.origin(&headers)?;
    let owner = auth::account_key(&session.issuer, &session.subject);
    app.public_stats
        .redis()
        .ok_or(UNAVAILABLE)?
        .presence(Some(&owner))
        .await
        .map_err(|_| UNAVAILABLE)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path="/api/v1/admin/presence", operation_id="readAdminPresence",
    security(("BrowserSession"=[])), responses((status=200,body=Sample,description="Distinct accounts observed during the last 90 seconds and the store sampling time."),
    (status=401,description="Sign in."),(status=403,description="A current organization administrator is required."),(status=503,description="Activity observation is unavailable.")))]
// verus-boundary da19266e34a9792c2b8770b8547510210bf452a066ae0126e5329435bc21ac91 Checks the live administrator role and pinned browser subject before reading only the distinct count and Redis observation time.
pub(crate) async fn read(State(app): State<App>, headers: HeaderMap) -> Result<Json<Sample>> {
    let (_, actor) = permissions::administrator(&app, &headers, &Method::GET).await?;
    auth::expected_subject(&headers, Some(&actor.user.subject), false, true)?;
    let (active_accounts, observed_ms) = app
        .public_stats
        .redis()
        .ok_or(UNAVAILABLE)?
        .presence(None)
        .await
        .map_err(|_| UNAVAILABLE)?;
    Ok(Json(Sample {
        active_accounts,
        window_seconds: WINDOW_SECONDS,
        observed_at: DateTime::from_millis(observed_ms)
            .try_to_rfc3339_string()
            .map_err(|_| UNAVAILABLE)?,
    }))
}
