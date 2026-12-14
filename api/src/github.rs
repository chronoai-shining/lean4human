use super::*;
use crate::{
    auth::{
        account_return, redirect, secret, sha256, valid_state, verified_browser_session, Browser,
        VerifiedBrowserSession,
    },
    identity::now,
    provisioning::github::{decode_for, FailureCode, FixedEndpoint},
};
use axum::{
    extract::Query,
    http::{header::USER_AGENT, Method},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine as _};
use mongodb::{
    bson::{doc, oid::ObjectId, DateTime},
    error::{ErrorKind, WriteFailure},
    options::IndexOptions,
    Collection, Database, IndexModel,
};
use ring::{
    aead, hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::sync::OnceCell;
use url::Url;
use utoipa::ToSchema;

const FLOW_LIFETIME: u64 = 600;
const CALLBACK: &str = "/api/auth/github/callback";
const AUTHORIZE: &str = "https://github.com/login/oauth/authorize";
const UNAVAILABLE: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "github_binding_unavailable",
);
const AUTHORIZATION_FAILED: ApiError =
    ApiError(StatusCode::BAD_GATEWAY, "github_authorization_failed");

struct OAuth {
    client: String,
    secret: String,
    callback: String,
}

// Never serialize the decrypted grant or include it in Debug output.
pub(crate) struct Grant {
    pub(crate) github_id: String,
    pub(crate) token: String,
    pub(crate) fingerprint: String,
    pub(crate) expires_at: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GrantLink {
    github_id: String,
    read_grant: String,
    recheck: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SealedGrant {
    #[serde(rename = "_id")]
    fingerprint: String,
    expires_at: DateTime,
    ciphertext: String,
}

impl OAuth {
    // verus-boundary 9ee0977064f80e98b1215c4e1ebbb59683c30e6d556b19253abb82e50f94cc25 Derives a dedicated ChaCha20-Poly1305 key using HMAC-SHA256 with domain separation.
    fn grant_key(&self) -> Option<aead::LessSafeKey> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, self.secret.as_bytes());
        let material = hmac::sign(&key, b"lean4human:github:delegated-read:v1");
        Some(aead::LessSafeKey::new(
            aead::UnboundKey::new(&aead::CHACHA20_POLY1305, material.as_ref()).ok()?,
        ))
    }

    // verus-boundary 508105811c5954ce012bf6a127cbc66906cc7dc2eac9ea6cb12d25968806f2a5 Authenticates the deployment, OAuth client, linked principal and provider expiration as one JSON tuple.
    fn grant_aad(
        &self,
        issuer: &str,
        subject: &str,
        github_id: &str,
        expires_at: DateTime,
    ) -> aead::Aad<Vec<u8>> {
        aead::Aad::from(
            serde_json::to_vec(&(
                &self.callback,
                &self.client,
                issuer,
                subject,
                github_id,
                expires_at.timestamp_millis(),
            ))
            .expect("string and timestamp tuple"),
        )
    }

    // verus-boundary 8c38db46e9cfd471f1b75d5b395c56c47b53b86b37c1cd5beaa3b4b6f49489a6 Seals the bearer with ring using a fresh random nonce as the namespaced MongoDB grant ID.
    fn seal_grant(
        &self,
        issuer: &str,
        subject: &str,
        github_id: &str,
        token: String,
        expires_at: DateTime,
    ) -> Option<SealedGrant> {
        let mut nonce = [0; aead::NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut bytes = token.into_bytes();
        self.grant_key()?
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                self.grant_aad(issuer, subject, github_id, expires_at),
                &mut bytes,
            )
            .ok()?;
        Some(SealedGrant {
            fingerprint: format!("read:{}", B64.encode(nonce)),
            expires_at,
            ciphertext: B64.encode(bytes),
        })
    }

    // verus-boundary adbf87421bdd065ed4c8d3d026c6f4dde6780befb54db27cb450beb17114cc70 Opens the authenticated bearer for this exact binding and applies unexpired at the time of decryption.
    fn open_grant(
        &self,
        issuer: &str,
        subject: &str,
        github_id: String,
        sealed: SealedGrant,
    ) -> Option<Grant> {
        let nonce = B64.decode(sealed.fingerprint.strip_prefix("read:")?).ok()?;
        let mut bytes = B64.decode(sealed.ciphertext).ok()?;
        let token = self
            .grant_key()?
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(&nonce).ok()?,
                self.grant_aad(issuer, subject, &github_id, sealed.expires_at),
                &mut bytes,
            )
            .ok()?;
        let expires_at = u64::try_from(sealed.expires_at.timestamp_millis() / 1_000).ok()?;
        crate::auth_policy::unexpired(expires_at, now()).then_some(Grant {
            github_id,
            token: String::from_utf8(token.to_vec()).ok()?,
            fingerprint: sealed.fingerprint,
            expires_at,
        })
    }
}

struct Provider {
    http: reqwest::Client,
    #[cfg(test)]
    mock_provider: Option<(reqwest::Client, Url)>,
}

// verus-boundary fb6142dca85ce8db1a90450b6979c5c5d7acc323d1f9d0bdb133ee7635552984 Configures reqwest redirect handling and an eight-second network timeout for GitHub.
fn provider_client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
}

enum AuthorizationOperation {
    ExchangeToken,
    ReadUser,
}

impl Provider {
    // verus-boundary c376643c8eb2f91c3dcca1f75fda9d9b4e1d50f8ed46d0da02dca1d3295938ad Uses GitHub's app-authenticated token check after a revocation notification that may refer to an older grant.
    async fn valid_token(&self, oauth: &OAuth, token: &str) -> Option<bool> {
        let http = &self.http;
        let origin = Url::parse("https://api.github.com/").ok()?;
        #[cfg(test)]
        let (http, origin) = match &self.mock_provider {
            Some((http, origin)) => (http, origin.clone()),
            None => (http, origin),
        };
        let mut url = origin;
        url.path_segments_mut()
            .ok()?
            .extend(["applications", &oauth.client, "token"]);
        let response = http
            .post(url)
            .basic_auth(&oauth.client, Some(&oauth.secret))
            .header(USER_AGENT, "lean4human")
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
            .json(&serde_json::json!({"access_token": token}))
            .send()
            .await
            .ok()?;
        github_binding::token_check(response.status().as_u16())
    }

    // verus-boundary 0925ab1bfa5e37ec473d11f36372d132e833ccf27220fc01c8414295aea01316 Executes the GitHub token or user request, records its endpoint in response extensions and decodes the provider response.
    async fn json<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
        operation: AuthorizationOperation,
    ) -> Result<T> {
        let code = FailureCode::UserAuthorizationFailed;
        let (operation, method, endpoint) = match operation {
            AuthorizationOperation::ExchangeToken => (
                "exchangeUserToken",
                Method::POST,
                "/login/oauth/access_token",
            ),
            AuthorizationOperation::ReadUser => ("readAuthorizedUser", Method::GET, "/user"),
        };
        let request = request.build().map_err(|_| {
            tracing::warn!(event = "github_request_failed", error_code = ?code, operation, failure = "build_request");
            AUTHORIZATION_FAILED
        })?;
        let http = &self.http;
        #[cfg(test)]
        let (http, request) = if let Some((mock, base)) = &self.mock_provider {
            let mut request = request;
            *request.url_mut() = base.join(request.url().path()).unwrap();
            (mock, request)
        } else {
            (http, request)
        };
        let mut response = match http.execute(request).await {
            Ok(response) => response,
            Err(cause) => {
                let failure = if cause.is_timeout() {
                    "timeout"
                } else if cause.is_connect() {
                    "connect"
                } else {
                    "request"
                };
                tracing::warn!(event = "github_request_failed", error_code = ?code, %method, endpoint, operation, failure);
                return Err(AUTHORIZATION_FAILED);
            }
        };
        response.extensions_mut().insert(method);
        response.extensions_mut().insert(FixedEndpoint(endpoint));
        let expected = if response.status().is_success() {
            response.status()
        } else {
            StatusCode::OK
        };
        decode_for(response, expected, code, Some(operation))
            .await
            .map_err(|_| AUTHORIZATION_FAILED)
    }
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = GitHubIdentity)]
pub(crate) struct Identity {
    /// GitHub's positive numeric user ID, preserved as a decimal string.
    pub github_id: String,
    pub login: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Binding {
    #[serde(rename = "_id")]
    pub(crate) id: ObjectId,
    pub(crate) github_id: String,
}

#[derive(Serialize, ToSchema)]
#[schema(as = GitHubBindingStatus)]
pub(crate) struct Status {
    enabled: bool,
    identity: Option<Identity>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = GitHubAuthorization)]
pub(crate) struct Authorization {
    authorize_url: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Flow {
    #[serde(rename = "_id")]
    state_hash: String,
    session: String,
    verifier: String,
    lang: Option<String>,
    #[serde(default)]
    delegate: bool,
    expires_at: DateTime,
}

pub(crate) struct GitHub {
    oauth: Option<OAuth>,
    provider: Option<Provider>,
    db: Database,
    identities: OnceCell<Collection<Identity>>,
    flows: OnceCell<Collection<Flow>>,
}

impl GitHub {
    // verus-boundary 74c9375de8af309a30d317b68ba4f5e7ab93904467220118d65cc2cf00fe28a5 Reads the two OAuth settings, applies credentials to their presence and constructs the HTTPS provider with the browser callback.
    pub(crate) fn new(
        env: &Settings,
        browser: Option<&Browser>,
        db: &Database,
    ) -> std::result::Result<Self, Box<dyn Error>> {
        let client = env.get("GITHUB_APP_CLIENT_ID");
        let secret = env.get("GITHUB_APP_CLIENT_SECRET");
        let oauth = match github_binding::credentials(
            client.map(|v| !v.trim().is_empty()),
            secret.map(|v| !v.trim().is_empty()),
        ) {
            github_binding::Credentials::Disabled => None,
            github_binding::Credentials::Enabled => {
                let browser = browser.ok_or("GitHub binding requires NyxID browser sign-in")?;
                Some(OAuth {
                    client: client.cloned().ok_or("missing GitHub client ID")?,
                    secret: secret.cloned().ok_or("missing GitHub client secret")?,
                    callback: format!("{}{CALLBACK}", browser.public_origin()),
                })
            }
            github_binding::Credentials::Invalid => {
                return Err(
                    "configure both GITHUB_APP_CLIENT_ID and GITHUB_APP_CLIENT_SECRET".into(),
                )
            }
        };
        let provider = if oauth.is_some() {
            Some(Provider {
                http: provider_client().https_only(true).build()?,
                #[cfg(test)]
                mock_provider: None,
            })
        } else {
            None
        };
        Ok(Self {
            oauth,
            provider,
            db: db.clone(),
            identities: OnceCell::new(),
            flows: OnceCell::new(),
        })
    }

    // verus-boundary 0d4647dc5c453a2d2c536e901a3fc99d0ff6bbb13921c4c85fa706f63c6a57d5 Lazily creates MongoDB's unique issuer/subject and GitHub account indexes.
    async fn identities(&self) -> Result<&Collection<Identity>> {
        self.identities
            .get_or_try_init(|| async {
                let collection = self.db.collection("githubIdentities");
                collection
                    .create_indexes([
                        IndexModel::builder()
                            .keys(doc! {"issuer": 1, "subject": 1})
                            .options(
                                IndexOptions::builder()
                                    .name("nyxid_principal".to_owned())
                                    .unique(true)
                                    .build(),
                            )
                            .build(),
                        IndexModel::builder()
                            .keys(doc! {"githubId": 1})
                            .options(
                                IndexOptions::builder()
                                    .name("github_account".to_owned())
                                    .unique(true)
                                    .build(),
                            )
                            .build(),
                    ])
                    .await?;
                Ok(collection)
            })
            .await
    }

    // verus-boundary f89cb47c5ef5f5e4a78b70faf7a0dca0ffd87fe09f4cf14bc1337e690e3b0b93 Lazily creates the MongoDB TTL index over GitHub OAuth state expiration.
    async fn flows(&self) -> Result<&Collection<Flow>> {
        self.flows
            .get_or_try_init(|| async {
                let collection = self.db.collection("githubOAuthStates");
                collection
                    .create_index(
                        IndexModel::builder()
                            .keys(doc! {"expiresAt": 1})
                            .options(IndexOptions::builder().expire_after(Duration::ZERO).build())
                            .build(),
                    )
                    .await?;
                Ok(collection)
            })
            .await
    }

    // verus-boundary 6f79f3c5ead8eae33c137107d819eb5da06faeefae70e5a4f4363cb2791c6996 Reads the current issuer/subject pair from the indexed MongoDB identities collection.
    pub(crate) async fn identity(
        &self,
        session: &VerifiedBrowserSession,
    ) -> Result<Option<Identity>> {
        Ok(self
            .identities()
            .await?
            .find_one(principal(session))
            .await?)
    }

    // verus-boundary 78d35258e61cf69d9f1265bca1f7015aaa5100fb91d24802e269ce26204661a7 Projects the MongoDB object ID and GitHub account for this verified browser principal.
    pub(crate) async fn binding(
        &self,
        session: &VerifiedBrowserSession,
    ) -> Result<Option<Binding>> {
        Ok(self
            .db
            .collection::<Binding>("githubIdentities")
            .find_one(principal(session))
            .projection(doc! {"_id": 1, "githubId": 1})
            .await?)
    }

    // verus-boundary 0da6f87178d7d684f420c60f0b26dc19a9752622e8b42f683cc58209b6ed95ec Reads the current link and its unexpired ciphertext with MongoDB, authenticating the link in open_grant.
    pub(crate) async fn grant(&self, issuer: &str, subject: &str) -> Option<Grant> {
        let oauth = self.oauth.as_ref()?;
        let link = self
            .db
            .collection::<GrantLink>("githubIdentities")
            .find_one(doc! {"issuer": issuer, "subject": subject, "readGrant": {"$type": "string"}})
            .await
            .ok()??;
        let sealed = self
            .db
            .collection::<SealedGrant>("githubOAuthStates")
            .find_one(doc! {"_id": &link.read_grant, "expiresAt": {"$gt": DateTime::now()}})
            .await
            .ok()??;
        let grant = oauth.open_grant(issuer, subject, link.github_id, sealed)?;
        if let Some(recheck) = link.recheck {
            if !self
                .provider
                .as_ref()?
                .valid_token(oauth, &grant.token)
                .await?
            {
                self.invalidate(&grant).await;
                return None;
            }
            // A new delivery, link change or new authorization supersedes this result.
            let updated = self.identities().await.ok()?.update_one(
                doc! {"issuer": issuer, "subject": subject, "readGrant": &grant.fingerprint, "recheck": recheck},
                doc! {"$unset": {"recheck": ""}}
            ).await.ok()?;
            if updated.matched_count != 1 {
                return None;
            }
        }
        Some(grant)
    }

    // verus-boundary 37031f26de3c5ff9dcef9f7a84c356b2246093e9cb606c729c2a2bbdc38ccb25 Verifies the sender via revocation and suspends the linked GitHub grant in MongoDB before acknowledging the callback.
    pub(crate) async fn revoke(&self, app_signature: bool, body: &[u8]) -> Result<StatusCode> {
        #[derive(Deserialize)]
        struct Sender {
            id: u64,
        }
        #[derive(Deserialize)]
        struct Event {
            action: String,
            sender: Sender,
        }
        let bad = ApiError(StatusCode::BAD_REQUEST, "invalid_github_revocation");
        let event: Event = serde_json::from_slice(body).map_err(|_| bad)?;
        if !github_binding::revocation(app_signature, event.action == "revoked", event.sender.id) {
            return Err(bad);
        }
        self.identities()
            .await?
            .update_one(
                doc! {"githubId": event.sender.id.to_string(), "readGrant": {"$type": "string"}},
                doc! {"$set": {"recheck": secret()}},
            )
            .await?;
        Ok(StatusCode::NO_CONTENT)
    }

    // verus-boundary 2c2219c963a01239e45df358bb5f7ac16dd5253280cf8e202e34c80c2e02f6af Deletes only the rejected ciphertext by its unique MongoDB ID, preserving later authorizations.
    pub(crate) async fn invalidate(&self, grant: &Grant) {
        if self
            .db
            .collection::<SealedGrant>("githubOAuthStates")
            .delete_one(doc! {"_id": &grant.fingerprint})
            .await
            .is_err()
        {
            tracing::warn!(event = "github_grant_invalidation_failed");
        }
    }

    #[cfg(test)]
    pub(crate) fn mock_provider(&mut self, base: &Url) {
        let provider = self.provider.as_mut().unwrap();
        let http = provider_client().no_proxy().build().unwrap();
        provider.mock_provider = Some((http, base.clone()));
    }

    // verus-boundary d7809dbcc2c1acdbd9d719ff0bbdc0a2ecefceb5ba4bdca65b84ad948a73ad9f Upserts the exact principal/account pair and resolves a MongoDB duplicate-key race by updating the same pair.
    async fn bind(
        &self,
        session: &VerifiedBrowserSession,
        identity: Identity,
        grant: Option<SealedGrant>,
    ) -> Result<()> {
        let collection = self.identities().await?;
        let mut exact = principal(session);
        exact.insert("githubId", identity.github_id);
        // Only the link makes this ciphertext usable. Unreferenced rows expire
        // under the existing OAuth TTL even if the binding write is interrupted.
        let update = if let Some(grant) = grant {
            self.db
                .collection::<SealedGrant>("githubOAuthStates")
                .insert_one(&grant)
                .await?;
            doc! {"$set": {"login": identity.login, "readGrant": grant.fingerprint}, "$unset": {"recheck": ""}}
        } else {
            doc! {"$set": {"login": identity.login}, "$unset": {"readGrant": "", "recheck": ""}}
        };
        match collection
            .update_one(exact.clone(), update.clone())
            .upsert(true)
            .await
        {
            Ok(_) => Ok(()),
            Err(error)
                if matches!(error.kind.as_ref(),
                    ErrorKind::Write(WriteFailure::WriteError(error)) if error.code == 11000
                ) =>
            {
                // A concurrent insert of this exact pair may have won. Refresh only that pair.
                if collection.update_one(exact, update).await?.matched_count == 1 {
                    return Ok(());
                }
                Err(ApiError(StatusCode::CONFLICT, "github_identity_conflict"))
            }
            Err(error) => Err(error.into()),
        }
    }
}

// verus-boundary 5a9152ff7eee789cfb7c2017ba6c0e38e1a7e9dacd91cb8ab5f9ff9d106063c5 Encodes the browser session issuer and subject as a BSON filter.
fn principal(session: &VerifiedBrowserSession) -> mongodb::bson::Document {
    doc! {"issuer": &session.issuer, "subject": &session.subject}
}

// verus-boundary e3a0738430c433813475835c5a0fcf21dc14dc324adff9dca90022c70e63bda8 Registers the status, unlink, authorization start and callback methods in Axum.
pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/auth/github/identity", get(status).delete(unlink))
        .route("/api/auth/github/start", post(start))
        .route(CALLBACK, get(callback).head(|| async { METHOD }))
}

/// Read the signed-in user's GitHub link.
#[utoipa::path(get, path = "/api/auth/github/identity", security(("BrowserSession" = [])),
    responses((status = 200, description = "GitHub linking status and the current linked account", body = Status), (status = 401, description = "NyxID sign-in required"),
        (status = 409, description = "Current subject does not match the expected subject"),
        (status = 503, description = "Database unavailable")))]
// verus-boundary a7b9bce3f1381886abd7c3f194da7bf7a54e1541d473d2b35cdd0ed4f7d85e0f Reads the verified browser session and its stored identity for the JSON status response.
pub(crate) async fn status(State(app): State<App>, headers: HeaderMap) -> Result<Json<Status>> {
    let (_, session) = verified_browser_session(&app, &headers)?;
    Ok(Json(Status {
        enabled: app.github.oauth.is_some(),
        identity: app.github.identity(&session).await?,
    }))
}

/// Remove the signed-in user's GitHub link.
#[utoipa::path(delete, path = "/api/auth/github/identity", security(("BrowserSession" = [])),
    responses((status = 204, description = "GitHub link absent"),
        (status = 401, description = "NyxID sign-in required"),
        (status = 403, description = "Origin does not match PUBLIC_BASE_URL"),
        (status = 409, description = "Current subject does not match the expected subject"),
        (status = 503, description = "Database unavailable")))]
// verus-boundary f2b641b4db2fbf7005cc8c5bbb82854c64583f9df54b704d07d8c31e0e62b4cf Checks the request Origin and deletes this session principal's MongoDB link.
pub(crate) async fn unlink(State(app): State<App>, headers: HeaderMap) -> Result<StatusCode> {
    let (browser, session) = verified_browser_session(&app, &headers)?;
    browser.origin(&headers)?;
    app.github
        .identities()
        .await?
        .delete_one(principal(&session))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(crate) struct StartQuery {
    lang: Option<String>,
    #[serde(default)]
    delegate: bool,
}

/// Start GitHub App user authorization for the current browser session.
#[utoipa::path(post, path = "/api/auth/github/start", security(("BrowserSession" = [])),
    params(("lang" = Option<String>, Query, description = "Account page locale for the return redirect"),
        ("delegate" = Option<bool>, Query, description = "Authorize short-lived GitHub reads for this user")),
    responses((status = 200, description = "GitHub authorization URL for the current browser session", body = Authorization),
        (status = 401, description = "NyxID sign-in required"),
        (status = 403, description = "Origin does not match PUBLIC_BASE_URL"),
        (status = 409, description = "Current subject does not match the expected subject"),
        (status = 503, description = "GitHub authorization or database unavailable")))]
// verus-boundary 46f97c3e8f28235a1733034e6ce551f67f3a6f85ff1a3ef99611f257188a065b Builds GitHub's PKCE URL and inserts its verifier, state hash, session and flow_language into MongoDB.
pub(crate) async fn start(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<StartQuery>,
) -> Result<Json<Authorization>> {
    let (browser, session) = verified_browser_session(&app, &headers)?;
    browser.origin(&headers)?;
    let oauth = app.github.oauth.as_ref().ok_or(UNAVAILABLE)?;
    let state = secret();
    let verifier = secret();
    let mut url = Url::parse(AUTHORIZE).expect("GitHub authorize URL");
    url.query_pairs_mut().extend_pairs([
        ("client_id", oauth.client.as_str()),
        ("redirect_uri", &oauth.callback),
        ("state", &state),
        ("code_challenge", &sha256(&verifier)),
        ("code_challenge_method", "S256"),
    ]);
    app.github
        .flows()
        .await?
        .insert_one(Flow {
            state_hash: sha256(&state),
            session: session.fingerprint,
            verifier,
            delegate: query.delegate,
            lang: crate::auth_policy::flow_language(query.lang.as_deref()).map(str::to_owned),
            expires_at: DateTime::from_millis((now() + FLOW_LIFETIME) as i64 * 1000),
        })
        .await?;
    Ok(Json(Authorization {
        authorize_url: url.into(),
    }))
}

#[derive(Deserialize)]
pub(crate) struct CallbackQuery {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

/// Verify the one-time GitHub authorization and return to the account page.
#[utoipa::path(get, path = "/api/auth/github/callback", security(("BrowserSession" = [])),
    params(("state" = String, Query), ("code" = Option<String>, Query), ("error" = Option<String>, Query)),
    responses((status = 302, description = "Redirect to the account page with the authorization outcome")))]
// verus-boundary d05e8848f857f0d998c52bc8bbdcaf02b575f81cb3269a09159de5b098e69de4 Atomically consumes the browser's unexpired state, exchanges the code and redirects using callback and binding_result.
pub(crate) async fn callback(
    State(app): State<App>,
    headers: HeaderMap,
    query: std::result::Result<Query<CallbackQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let account = |lang, marker| redirect(&account_return(lang, "github", Some(marker)));
    let (Ok((browser, session)), Ok(Query(query))) =
        (verified_browser_session(&app, &headers), query)
    else {
        return account(None, "failed");
    };
    // Top-level redirects from GitHub omit Origin. If supplied, require this app's origin.
    if headers.contains_key("origin") && browser.origin(&headers).is_err() {
        return account(None, "failed");
    }
    let Some(oauth) = &app.github.oauth else {
        return account(None, "unavailable");
    };
    let Some(provider) = &app.github.provider else {
        return account(None, "unavailable");
    };
    let Some(state) = query.state.as_deref().filter(|s| valid_state(s)) else {
        return account(None, "failed");
    };
    let flow = async {
        app.github
            .flows()
            .await?
            .find_one_and_delete(doc! {
                "_id": sha256(state),
                "session": &session.fingerprint,
                "expiresAt": {"$gt": DateTime::now()},
            })
            .await
            .map_err(ApiError::from)
    }
    .await;
    let flow = match flow {
        Ok(Some(flow)) => flow,
        Ok(None) => return account(None, "failed"),
        Err(_) => return account(None, "unavailable"),
    };
    let lang = flow.lang.as_deref();
    let denial = query.error.as_deref().map(|e| e == "access_denied");
    let code = match github_binding::callback(denial, query.code.as_deref()) {
        github_binding::Callback::Exchange(code) => code,
        github_binding::Callback::Cancelled => return account(lang, "cancelled"),
        github_binding::Callback::Failed => return account(lang, "failed"),
    };
    let result = async {
        let issued = now();
        let (identity, token) = fetch_identity(oauth, provider, code, &flow.verifier).await?;
        let ttl = github_binding::grant_lifetime(flow.delegate, token.expires_in);
        let grant = if ttl == 0 {
            None
        } else {
            let expires_at = DateTime::from_millis(((issued + ttl) * 1000) as i64);
            Some(
                oauth
                    .seal_grant(
                        &session.issuer,
                        &session.subject,
                        &identity.github_id,
                        token.access_token,
                        expires_at,
                    )
                    .ok_or(UNAVAILABLE)?,
            )
        };
        app.github.bind(&session, identity, grant).await
    }
    .await;
    let marker = github_binding::binding_result(result.err().map(|error| error.0.as_u16()));
    account(lang, marker)
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    token_type: String,
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct GitHubUser {
    id: u64,
    login: String,
}

// verus-boundary 63ffe1b6084142543ac95d3ddc78c5ed1b7222ecdff98235bffd6b6d18778880 Exchanges the code over HTTPS, validates bearer bytes with oauth_token and checks the GitHub user with verified_identity.
async fn fetch_identity(
    oauth: &OAuth,
    provider: &Provider,
    code: &str,
    verifier: &str,
) -> Result<(Identity, Token)> {
    let exchange = provider
        .http
        .post("https://github.com/login/oauth/access_token")
        .header("accept", "application/json")
        .form(&[
            ("client_id", oauth.client.as_str()),
            ("client_secret", &oauth.secret),
            ("code", code),
            ("redirect_uri", &oauth.callback),
            ("code_verifier", verifier),
        ]);
    let token: Token = provider
        .json(exchange, AuthorizationOperation::ExchangeToken)
        .await?;
    if !github_binding::oauth_token(
        token.token_type.eq_ignore_ascii_case("bearer"),
        token.access_token.as_bytes(),
    ) {
        return Err(AUTHORIZATION_FAILED);
    }
    let user = provider
        .http
        .get("https://api.github.com/user")
        .header(USER_AGENT, "lean4human")
        .header("accept", "application/vnd.github+json")
        .header("x-github-api-version", "2022-11-28")
        .bearer_auth(&token.access_token);
    let user: GitHubUser = provider
        .json(user, AuthorizationOperation::ReadUser)
        .await?;
    if !github_binding::verified_identity(user.id, user.login.as_bytes()) {
        return Err(AUTHORIZATION_FAILED);
    }
    Ok((
        Identity {
            github_id: user.id.to_string(),
            login: user.login,
        },
        token,
    ))
}
