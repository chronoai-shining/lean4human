use super::*;
use crate::{
    auth::{
        account_return, redirect, secret, sha256, valid_state, verified_browser_session, Browser,
        VerifiedBrowserSession,
    },
    github_binding::GrantAction,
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GrantFailure {
    Missing,
    Expired,
    RefreshFailed,
    Unavailable,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GrantLink {
    #[serde(flatten)]
    identity: Identity,
    read_grant: Option<String>,
    recheck: Option<String>,
    #[serde(default)]
    renew_requested: bool,
    #[serde(default)]
    refresh_claimed: bool,
}

// Only serialized into the authenticated ciphertext. Never returned to readers.
#[derive(Serialize, Deserialize)]
struct Renewable {
    access_token: String,
    access_expires_at: u64,
    refresh_token: String,
}

struct Opened {
    access: Grant,
    refresh: Option<(String, u64)>,
    action: GrantAction,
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
    // verus-boundary ffc3d589d1a9f40cc7db96e8e27744e867411b95a2f79196ed42ebe55382a445 Derives a dedicated ChaCha20-Poly1305 key using HMAC-SHA256 with domain separation.
    fn grant_key(&self, renewable: bool) -> Option<aead::LessSafeKey> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, self.secret.as_bytes());
        let purpose: &[u8] = if renewable {
            b"lean4human:github:delegated-renew:v1"
        } else {
            b"lean4human:github:delegated-read:v1"
        };
        let material = hmac::sign(&key, purpose);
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

    // verus-boundary 8a654bdf4e3bd3737cf5c85f7f40452c3d54ce50a524a5d0d4492cf9f8c5f5fa Seals either a short bearer or a renewable pair using refresh_lifetime, a random nonce and purpose-specific authenticated encryption.
    fn seal_grant(
        &self,
        issuer: &str,
        subject: &str,
        github_id: &str,
        token: Token,
        issued: u64,
        renew: bool,
    ) -> Option<SealedGrant> {
        let access_ttl = github_binding::grant_lifetime(true, token.expires_in);
        let refresh_ttl = github_binding::refresh_lifetime(
            renew,
            token
                .refresh_token
                .as_ref()
                .is_some_and(|v| github_binding::oauth_token(true, v.as_bytes())),
            access_ttl,
            token.refresh_token_expires_in,
        );
        let (kind, mut bytes, ttl) = if refresh_ttl > 0 {
            let pair = Renewable {
                access_token: token.access_token,
                access_expires_at: issued.checked_add(access_ttl)?,
                refresh_token: token.refresh_token?,
            };
            ("renew", serde_json::to_vec(&pair).ok()?, refresh_ttl)
        } else {
            ("read", token.access_token.into_bytes(), access_ttl)
        };
        let expires_at = DateTime::from_millis(
            i64::try_from(issued.checked_add(ttl)?)
                .ok()?
                .checked_mul(1000)?,
        );
        let mut nonce = [0; aead::NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        self.grant_key(refresh_ttl > 0)?
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                self.grant_aad(issuer, subject, github_id, expires_at),
                &mut bytes,
            )
            .ok()?;
        Some(SealedGrant {
            fingerprint: format!("{kind}:{}", B64.encode(nonce)),
            expires_at,
            ciphertext: B64.encode(bytes),
        })
    }

    // verus-boundary e539e26476b92f90b68eb6422dd50b30b6907bb1a0765fe8e7bab2d07d79dde1 Authenticates the linked principal and token purpose, decodes the encrypted payload and passes deadlines to grant_action.
    fn open_grant(
        &self,
        issuer: &str,
        subject: &str,
        link: &GrantLink,
        sealed: SealedGrant,
        now: u64,
    ) -> Option<Opened> {
        let (kind, encoded) = sealed.fingerprint.split_once(':')?;
        let renewable = match kind {
            "read" => false,
            "renew" if link.renew_requested => true,
            _ => return None,
        };
        let github_id = &link.identity.github_id;
        let nonce = B64.decode(encoded).ok()?;
        let mut bytes = B64.decode(sealed.ciphertext).ok()?;
        let token = self
            .grant_key(renewable)?
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(&nonce).ok()?,
                self.grant_aad(issuer, subject, github_id, sealed.expires_at),
                &mut bytes,
            )
            .ok()?;
        let deadline = u64::try_from(sealed.expires_at.timestamp_millis() / 1_000).ok()?;
        let (token, expires_at, refresh) = if renewable {
            let pair: Renewable = serde_json::from_slice(token).ok()?;
            (
                pair.access_token,
                pair.access_expires_at,
                Some((pair.refresh_token, deadline)),
            )
        } else {
            (String::from_utf8(token.to_vec()).ok()?, deadline, None)
        };
        Some(Opened {
            action: github_binding::grant_action(
                now,
                expires_at,
                if renewable { deadline } else { 0 },
                link.recheck.is_some(),
                link.refresh_claimed,
            ),
            access: Grant {
                github_id: github_id.clone(),
                token,
                fingerprint: sealed.fingerprint,
                expires_at,
            },
            refresh,
        })
    }
}

struct Provider {
    http: reqwest::Client,
    #[cfg(test)]
    mock_provider: Option<(reqwest::Client, Url)>,
}

// verus-boundary 14a7ae1afa8d35bf8fa27e98938782a35aa007a7788bf9613867a37d97b05b56 Disables redirects and automatic retries for GitHub OAuth exchanges and sets an eight-second timeout.
fn provider_client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(8))
}

enum AuthorizationOperation {
    ExchangeToken,
    RefreshToken,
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

    // verus-boundary 2b6d57e06f3785934332496dab7dc67bcc421c9631e7fa67b7759cc01ad82f49 Executes the GitHub token or user request, records its endpoint in response extensions and decodes the provider response.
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
            AuthorizationOperation::RefreshToken => (
                "refreshUserToken",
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
#[serde(rename_all = "camelCase")]
#[schema(as = GitHubBindingStatus)]
pub(crate) struct Status {
    enabled: bool,
    identity: Option<Identity>,
    /// none, temporary, renewable, expired or unavailable. Reading this never refreshes a grant.
    delegation: &'static str,
    renew_requested: bool,
    /// Unix seconds.
    access_expires_at: Option<u64>,
    /// Unix seconds. Only present for an issued, usable refresh credential.
    refresh_expires_at: Option<u64>,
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
    #[serde(default)]
    renew: bool,
    expires_at: DateTime,
}

pub(crate) struct GitHub {
    oauth: Option<OAuth>,
    provider: Option<Provider>,
    db: Database,
    identities: OnceCell<Collection<Identity>>,
    flows: OnceCell<Collection<Flow>>,
    #[cfg(test)]
    grant_clock: std::sync::atomic::AtomicU64,
}

impl GitHub {
    // verus-boundary 2c2bdbe64514f8bd6f9700673032e74094dea16460f585561f3b5a03a2ce12c2 Reads the two OAuth settings, applies credentials to their presence and constructs the HTTPS provider with the browser callback.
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
            #[cfg(test)]
            grant_clock: Default::default(),
        })
    }

    // verus-boundary c2c2b614f03a896a220c7947589e126603febbebdbd3515bb3798143c133b262 Lazily creates MongoDB's unique issuer/subject and GitHub account indexes.
    async fn identities(&self) -> Result<&Collection<Identity>> {
        self.identities
            .get_or_try_init(|| async {
                let collection = crate::store::durable_collection(&self.db, "githubIdentities")
                    .clone_with_type();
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

    // verus-boundary 79179aa542ff6d48e22613a614f342beb910976dc2632a387fd9b64bbbec4c67 Reads the deployment clock or the controlled OAuth clock in a test replica.
    fn grant_time(&self) -> u64 {
        #[cfg(test)]
        {
            let at = self.grant_clock.load(std::sync::atomic::Ordering::Relaxed);
            if at != 0 {
                return at;
            }
        }
        now()
    }

    #[cfg(test)]
    pub(crate) fn set_grant_time(&self, at: u64) {
        self.grant_clock
            .store(at, std::sync::atomic::Ordering::Relaxed);
    }

    // verus-boundary 2aa8f32ba1197f7d60117eab595b46a4346fb94786ae68576504ceaa90c074c6 Uses MongoDB's existing OAuth TTL collection with durable receipts for ciphertext rotation.
    fn grants(&self) -> Collection<SealedGrant> {
        crate::store::durable_collection(&self.db, "githubOAuthStates").clone_with_type()
    }

    // verus-boundary b98d32077b0d1a0d764a1f5803262c03613325bee2e93cfd5cfe826233033794 Reads an exact principal from the indexed binding collection, including its current grant version.
    async fn link(&self, issuer: &str, subject: &str) -> Result<Option<GrantLink>> {
        Ok(self
            .identities()
            .await?
            .clone_with_type::<GrantLink>()
            .find_one(doc! {"issuer":issuer, "subject":subject})
            .await?)
    }

    // verus-boundary 4afc598a2375d0ca22e01a917a4acf9f81a1beecab12deab2c02faad0708a50a Reads the referenced ciphertext and supplies the current link and clock to open_grant and grant_action.
    async fn open(
        &self,
        issuer: &str,
        subject: &str,
        link: &GrantLink,
    ) -> std::result::Result<Opened, GrantFailure> {
        use GrantFailure::*;
        let version = link.read_grant.as_ref().ok_or(Missing)?;
        let oauth = self.oauth.as_ref().ok_or(Unavailable)?;
        let sealed = self
            .grants()
            .find_one(doc! {"_id":version,"expiresAt":{"$gt":DateTime::now()}})
            .await
            .map_err(|_| Unavailable)?
            .ok_or(Expired)?;
        oauth
            .open_grant(issuer, subject, link, sealed, self.grant_time())
            .ok_or(Unavailable)
    }

    // verus-boundary bd9590907f25645b0d157ae5e8799913a198bd7ff5dba9da088fa05e6106943b Executes grant_action's selected I/O and accepts GitHub checks only for the unchanged recheck nonce and grant version.
    pub(crate) async fn grant(
        &self,
        issuer: &str,
        subject: &str,
    ) -> std::result::Result<Grant, GrantFailure> {
        use GrantFailure::*;
        self.oauth.as_ref().ok_or(Missing)?;
        let link = self
            .link(issuer, subject)
            .await
            .map_err(|_| Unavailable)?
            .ok_or(Missing)?;
        let opened = self.open(issuer, subject, &link).await?;
        let grant = opened.access;
        match opened.action {
            GrantAction::Expired => Err(Expired),
            GrantAction::Suspended => Err(Unavailable),
            GrantAction::Claimed => Err(RefreshFailed),
            GrantAction::Use => Ok(grant),
            GrantAction::Refresh => {
                let (refresh, deadline) = opened.refresh.ok_or(Expired)?;
                self.rotate(issuer, subject, &grant, refresh, deadline)
                    .await
            }
            GrantAction::Recheck => {
                let oauth = self.oauth.as_ref().ok_or(Unavailable)?;
                let provider = self.provider.as_ref().ok_or(Unavailable)?;
                if !provider
                    .valid_token(oauth, &grant.token)
                    .await
                    .ok_or(Unavailable)?
                {
                    self.invalidate(&grant).await;
                    return Err(Missing);
                }
                let updated = self.identities().await.map_err(|_| Unavailable)?.update_one(
                    doc! {"issuer": issuer, "subject": subject, "readGrant": &grant.fingerprint, "recheck": link.recheck},
                    doc! {"$unset": {"recheck": ""}}
                ).await.map_err(|_| Unavailable)?;
                if !github_binding::version_matched(updated.matched_count)
                    || !crate::auth_policy::unexpired(grant.expires_at, self.grant_time())
                {
                    return Err(Unavailable);
                }
                Ok(grant)
            }
        }
    }

    // verus-boundary 554ca660468d5440dda1718e0faad719519163e2fc35377a3df7f1fcd113fd08 Claims one version with a majority MongoDB write, exchanges it once and publishes the sealed successor only on a matching version receipt.
    async fn rotate(
        &self,
        issuer: &str,
        subject: &str,
        old: &Grant,
        refresh: String,
        deadline: u64,
    ) -> std::result::Result<Grant, GrantFailure> {
        use GrantFailure::*;
        let oauth = self.oauth.as_ref().ok_or(Unavailable)?;
        let provider = self.provider.as_ref().ok_or(Unavailable)?;
        let identities = self.identities().await.map_err(|_| Unavailable)?;
        let mut version = doc! {
            "issuer":issuer, "subject":subject, "githubId":&old.github_id,
            "readGrant":&old.fingerprint, "renewRequested":true,
            "recheck":{"$exists":false}, "refreshClaimed":{"$exists":false}
        };
        // No lease or retry. A lost reply may mean GitHub already consumed the token.
        let claim = identities
            .update_one(version.clone(), doc! {"$set":{"refreshClaimed":true}})
            .await
            .map_err(|_| Unavailable)?;
        if !github_binding::version_matched(claim.matched_count) {
            return Err(Unavailable);
        }
        let issued = self.grant_time();
        if !crate::auth_policy::unexpired(deadline, issued) {
            return Err(Expired);
        }
        let request = provider
            .http
            .post("https://github.com/login/oauth/access_token")
            .header("accept", "application/json")
            .form(&[
                ("client_id", oauth.client.as_str()),
                ("client_secret", &oauth.secret),
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh),
            ]);
        let token: Token = provider
            .json(request, AuthorizationOperation::RefreshToken)
            .await
            .map_err(|_| RefreshFailed)?;
        let identity = token_identity(provider, &token)
            .await
            .map_err(|_| RefreshFailed)?;
        let expires_at = issued
            .checked_add(github_binding::grant_lifetime(true, token.expires_in))
            .ok_or(RefreshFailed)?;
        if !github_binding::valid_rotation(
            token.refresh_token.as_deref() != Some(refresh.as_str())
                && token.access_token != old.token,
            identity.github_id == old.github_id,
            crate::auth_policy::unexpired(expires_at, self.grant_time()),
        ) {
            return Err(RefreshFailed);
        }
        let access = token.access_token.clone();
        let successor = oauth
            .seal_grant(issuer, subject, &old.github_id, token, issued, true)
            .ok_or(RefreshFailed)?;
        self.grants()
            .insert_one(&successor)
            .await
            .map_err(|_| RefreshFailed)?;
        version.insert("refreshClaimed", true);
        let receipt = identities
            .update_one(
                version,
                doc! {
                    "$set":{"readGrant": &successor.fingerprint}, "$unset":{"refreshClaimed":""}
                },
            )
            .await
            .map_err(|_| RefreshFailed)?;
        if !github_binding::version_matched(receipt.matched_count) {
            self.discard(&successor.fingerprint).await;
            return Err(Unavailable);
        }
        self.discard(&old.fingerprint).await;
        Ok(Grant {
            github_id: old.github_id.clone(),
            token: access,
            fingerprint: successor.fingerprint,
            expires_at,
        })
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

    // verus-boundary 4db0bed9c0de27bca87e42a0fb54c88ca9cb703ac312238d628ff566e94bb3c1 Cancels only the rejected GitHub account and version, including a concurrent refresh claim.
    pub(crate) async fn invalidate(&self, grant: &Grant) {
        if self
            .stop(doc! {"githubId": &grant.github_id, "readGrant": &grant.fingerprint})
            .await
            .is_err()
        {
            tracing::warn!(event = "github_grant_invalidation_failed");
        }
    }

    // verus-boundary 4fbe3342bb60d5633c5d8b8057cb63e2b8513f969e57bd01eac01a7e761c9403 Detaches the matched grant in one MongoDB operation and removes its previous ciphertext.
    async fn stop(&self, filter: mongodb::bson::Document) -> Result<()> {
        let prior = self
            .identities()
            .await?
            .clone_with_type::<GrantLink>()
            .find_one_and_update(
                filter,
                doc! {"$unset": {
                    "readGrant":"", "recheck":"", "renewRequested":"", "refreshClaimed":""
                }},
            )
            .await?;
        if let Some(version) = prior.and_then(|link| link.read_grant) {
            self.discard(&version).await;
        }
        Ok(())
    }

    // verus-boundary 37a9126929d9d03fe154d8ba64dc8dc1871d37922a367cae9371484f75693250 Deletes a detached MongoDB ciphertext by its random ID. The existing TTL index bounds retention on failure.
    async fn discard(&self, version: &str) {
        if self
            .grants()
            .delete_one(doc! {"_id":version})
            .await
            .is_err()
        {
            tracing::warn!(event = "github_grant_cleanup_failed");
        }
    }

    #[cfg(test)]
    pub(crate) fn mock_provider(&mut self, base: &Url) {
        let provider = self.provider.as_mut().unwrap();
        let http = provider_client().no_proxy().build().unwrap();
        provider.mock_provider = Some((http, base.clone()));
    }

    // verus-boundary a76c44ff3c8092afa7f2b16f05c9a5694eb1810a908a29fabc0fa19211a94a08 Upserts the exact principal/account pair and resolves a MongoDB duplicate-key race by updating the same pair.
    async fn bind(
        &self,
        session: &VerifiedBrowserSession,
        identity: Identity,
        grant: Option<SealedGrant>,
        renew: bool,
    ) -> Result<()> {
        let collection = self.identities().await?.clone_with_type::<GrantLink>();
        let mut exact = principal(session);
        exact.insert("githubId", identity.github_id);
        // Only the link makes this ciphertext usable. Unreferenced rows expire
        // under the existing OAuth TTL even if the binding write is interrupted.
        let update = if let Some(grant) = &grant {
            self.grants().insert_one(grant).await?;
            doc! {"$set": {"login": identity.login, "readGrant": &grant.fingerprint, "renewRequested":renew},
            "$unset": {"recheck": "", "refreshClaimed":""}}
        } else {
            doc! {"$set": {"login": identity.login}, "$unset": {"readGrant": "", "recheck": "", "refreshClaimed":"", "renewRequested":""}}
        };
        let prior = match collection
            .find_one_and_update(exact.clone(), update.clone())
            .upsert(true)
            .await
        {
            Ok(link) => link,
            Err(error) if crate::store::duplicate_key(&error) => {
                // A concurrent insert of this exact pair may have won. Refresh only that pair.
                let prior = collection.find_one_and_update(exact, update).await?;
                if prior.is_none() {
                    if let Some(grant) = grant {
                        self.discard(&grant.fingerprint).await;
                    }
                    return Err(ApiError(StatusCode::CONFLICT, "github_identity_conflict"));
                }
                prior
            }
            Err(error) => return Err(error.into()),
        };
        if let Some(version) = prior.and_then(|link| link.read_grant) {
            self.discard(&version).await;
        }
        Ok(())
    }
}

// verus-boundary 5a9152ff7eee789cfb7c2017ba6c0e38e1a7e9dacd91cb8ab5f9ff9d106063c5 Encodes the browser session issuer and subject as a BSON filter.
fn principal(session: &VerifiedBrowserSession) -> mongodb::bson::Document {
    doc! {"issuer": &session.issuer, "subject": &session.subject}
}

// verus-boundary 35973bca0ffa8c2de73a2f7ad35a94febac7c7d6bbeedf62e4b8182b3feec9b4 Registers the status, unlink, authorization start and callback methods in Axum.
pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/auth/github/identity", get(status).delete(unlink))
        .route(
            "/api/auth/github/delegation",
            axum::routing::delete(stop_delegation),
        )
        .route("/api/auth/github/start", post(start))
        .route(CALLBACK, get(callback).head(|| async { METHOD }))
}

/// Read the signed-in user's GitHub link.
#[utoipa::path(get, path = "/api/auth/github/identity", security(("BrowserSession" = [])),
    responses((status = 200, description = "GitHub linking status and the current linked account", body = Status), (status = 401, description = "NyxID sign-in required"),
        (status = 409, description = "Current subject does not match the expected subject"),
        (status = 503, description = "Database unavailable")))]
// verus-boundary 045dd8792e9203285108a4f8372bbe358b88ac8f8d264a9baf4155f25168e547 Reads the browser principal and reports delegation_status without token exchange or revocation checks.
pub(crate) async fn status(State(app): State<App>, headers: HeaderMap) -> Result<Json<Status>> {
    let (_, session) = verified_browser_session(&app, &headers)?;
    let mut status = Status {
        enabled: app.github.oauth.is_some(),
        identity: None,
        delegation: "none",
        renew_requested: false,
        access_expires_at: None,
        refresh_expires_at: None,
    };
    if let Some(link) = app.github.link(&session.issuer, &session.subject).await? {
        status.renew_requested = link.renew_requested;
        status.delegation = match app
            .github
            .open(&session.issuer, &session.subject, &link)
            .await
        {
            Ok(opened) => {
                status.access_expires_at = Some(opened.access.expires_at);
                status.refresh_expires_at = opened.refresh.map(|(_, deadline)| deadline);
                github_binding::delegation_status(
                    opened.action,
                    status.refresh_expires_at.is_some(),
                )
            }
            Err(GrantFailure::Missing) => "none",
            Err(GrantFailure::Expired) => "expired",
            Err(_) => "unavailable",
        };
        status.identity = Some(link.identity);
    }
    Ok(Json(status))
}

/// Stop delegated reads and renewal without deleting the verified GitHub identity.
#[utoipa::path(delete, path = "/api/auth/github/delegation", security(("BrowserSession" = [])),
    responses((status = 204, description = "Delegation absent"),
        (status = 401, description = "NyxID sign-in required"),
        (status = 403, description = "Origin does not match PUBLIC_BASE_URL"),
        (status = 409, description = "Current subject does not match the expected subject"),
        (status = 503, description = "Database unavailable")))]
// verus-boundary fe0e526bb56d38a8db6723fba43a59a965e2c9b4284d9c9913312ba87b5d2f8a Verifies the browser session and Origin before detaching the current principal's grant.
pub(crate) async fn stop_delegation(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let (browser, session) = verified_browser_session(&app, &headers)?;
    browser.origin(&headers)?;
    app.github.stop(principal(&session)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Remove the signed-in user's GitHub link.
#[utoipa::path(delete, path = "/api/auth/github/identity", security(("BrowserSession" = [])),
    responses((status = 204, description = "GitHub link absent"),
        (status = 401, description = "NyxID sign-in required"),
        (status = 403, description = "Origin does not match PUBLIC_BASE_URL"),
        (status = 409, description = "Current subject does not match the expected subject"),
        (status = 503, description = "Database unavailable")))]
// verus-boundary 37d794e5d0dd074c257b2fbaf51dac6721ff9c727e5bbea86a3ffaf43acc590a Checks the request Origin and deletes this session principal's MongoDB link.
pub(crate) async fn unlink(State(app): State<App>, headers: HeaderMap) -> Result<StatusCode> {
    let (browser, session) = verified_browser_session(&app, &headers)?;
    browser.origin(&headers)?;
    let prior = app
        .github
        .identities()
        .await?
        .clone_with_type::<GrantLink>()
        .find_one_and_delete(principal(&session))
        .await?;
    if let Some(version) = prior.and_then(|link| link.read_grant) {
        app.github.discard(&version).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(crate) struct StartQuery {
    lang: Option<String>,
    #[serde(default)]
    delegate: bool,
    #[serde(default)]
    renew: bool,
}

/// Start GitHub App user authorization for the current browser session.
#[utoipa::path(post, path = "/api/auth/github/start", security(("BrowserSession" = [])),
    params(("lang" = Option<String>, Query, description = "Account page locale for the return redirect"),
        ("delegate" = Option<bool>, Query, description = "Authorize GitHub reads for this user"),
        ("renew" = Option<bool>, Query, description = "With delegate=true, request offline_access for renewal on eligible reads")),
    responses((status = 200, description = "GitHub authorization URL for the current browser session", body = Authorization),
        (status = 401, description = "NyxID sign-in required"),
        (status = 403, description = "Origin does not match PUBLIC_BASE_URL"),
        (status = 409, description = "Current subject does not match the expected subject"),
        (status = 503, description = "GitHub authorization or database unavailable")))]
// verus-boundary 80d1c4c79a2ac49718e7f2b42cbd90994f017be2c07d6a9072bc2fccad42e6e9 Builds GitHub's PKCE URL and inserts its verifier, state hash, session and flow_language into MongoDB.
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
    let renew = github_binding::renewal_consent(query.delegate, query.renew);
    let mut url = Url::parse(AUTHORIZE).expect("GitHub authorize URL");
    url.query_pairs_mut().extend_pairs([
        ("client_id", oauth.client.as_str()),
        ("redirect_uri", &oauth.callback),
        ("state", &state),
        ("code_challenge", &sha256(&verifier)),
        ("code_challenge_method", "S256"),
    ]);
    if renew {
        url.query_pairs_mut().append_pair("scope", "offline_access");
    }
    app.github
        .flows()
        .await?
        .insert_one(Flow {
            state_hash: sha256(&state),
            session: session.fingerprint,
            verifier,
            delegate: query.delegate,
            renew,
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
// verus-boundary 1c426011181e52f374a7430769f8c7ee9df5e898ed0599d1311db4799ad825f6 Atomically consumes the browser's unexpired state, exchanges the code and redirects using callback and binding_result.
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
        let issued = app.github.grant_time();
        let (identity, token) = fetch_identity(oauth, provider, code, &flow.verifier).await?;
        let ttl = github_binding::grant_lifetime(flow.delegate, token.expires_in);
        let grant = if ttl == 0 {
            None
        } else {
            Some(
                oauth
                    .seal_grant(
                        &session.issuer,
                        &session.subject,
                        &identity.github_id,
                        token,
                        issued,
                        flow.renew,
                    )
                    .ok_or(UNAVAILABLE)?,
            )
        };
        app.github.bind(&session, identity, grant, flow.renew).await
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
    refresh_token: Option<String>,
    refresh_token_expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct GitHubUser {
    id: u64,
    login: String,
}

// verus-boundary 4f7243fad91c28ad3af01df9af7b84fb25c960f14cbab5048a2c840de0a41b65 Exchanges a one-time PKCE code over HTTPS and passes the reply to token_identity.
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
    Ok((token_identity(provider, &token).await?, token))
}

// verus-boundary ec5940b80b5f00568559913de9cf43d3dae700955250f74b7c5c65e4007943b0 Validates oauth_token and fetches the GitHub numeric account over HTTPS for verified_identity.
async fn token_identity(provider: &Provider, token: &Token) -> Result<Identity> {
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
    Ok(Identity {
        github_id: user.id.to_string(),
        login: user.login,
    })
}
