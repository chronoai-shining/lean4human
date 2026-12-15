use super::*;
use crate::auth_policy as policy;
use crate::replay::ReplayGuard;
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use mongodb::bson::{doc, Document};
use std::time::Instant;
use tokio::sync::{Mutex, RwLock};
use url::Url;
pub const BAD: ApiError = ApiError(StatusCode::UNAUTHORIZED, "invalid_identity");
pub const DOWN: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "identity_unavailable");
pub const LOCAL_CLUSTER: bool = cfg!(all(feature = "local-cluster", debug_assertions));
// verus-boundary 9aafcd70650fa3caed4052ba0c243724dcfbe43510c05a5cbedeb5ebf7d62ec4 Reads the current JWT timestamp from the jsonwebtoken library.
pub fn now() -> u64 {
    jsonwebtoken::get_current_timestamp()
}
// verus-boundary 7027ebbd52b2841e3b21c05fcfc9d7eacee74767eabfb63e3471f56f974de799 Parses a URL, normalizes scheme, loopback and URL components, and enforces trusted_endpoint before returning it.
pub fn endpoint(raw: &str, local: bool) -> std::result::Result<Url, Box<dyn Error>> {
    let u = Url::parse(raw)?;
    let loopback = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !policy::trusted_endpoint(
        u.scheme() == "https",
        u.scheme() == "http",
        local,
        loopback,
        !u.username().is_empty() || u.password().is_some(),
        (u.query().is_some(), u.fragment().is_some()),
        raw.trim() == raw,
    ) {
        return Err("invalid trusted endpoint".into());
    }
    Ok(u)
}
// verus-boundary fed3e0960e10f54fd9eab1126b113ebccae7de88b2ceba67bffac7f6498377fd Supplies the multimap’s first entry and duplicate observation to optional_header before decoding the selected value as HTTP text.
pub fn one<'a>(h: &'a HeaderMap, k: &str) -> Result<Option<&'a str>> {
    let mut values = h.get_all(k).iter();
    let first = values.next();
    policy::optional_header(first, values.next().is_some())
        .ok_or(BAD)?
        .map(|v| v.to_str().map_err(|_| BAD))
        .transpose()
}
// verus-boundary d42e6356be96babca6145a75d00a75ae8836857000852eb71f0d7e45fa91072e Uses Rust's Unicode tables for whitespace/control classification and applies identifier to that result and the UTF-8 byte length.
pub fn ident(s: &str) -> bool {
    policy::identifier(
        s.len(),
        s.chars().any(|c| c.is_control() || c.is_whitespace()),
    )
}
pub struct Keys {
    snapshot: RwLock<Option<(Instant, Arc<JwkSet>)>>,
    // A fetch holds this guard, never the snapshot lock. Its timestamp survives
    // a failed or cancelled fetch, so waiters also share the retry cooldown.
    last_attempt: Mutex<Option<Instant>>,
}

impl Keys {
    // verus-boundary b2e3c827588d877574b0620806b7b46db227e85afe033c6e5f4dcd1ea1faf40c Creates an empty JWKS snapshot and a separate Tokio refresh mutex.
    pub fn new() -> Self {
        Self {
            snapshot: RwLock::new(None),
            last_attempt: Mutex::new(None),
        }
    }

    // verus-boundary a13e349425658da040340ef33bf8d78fce9c649d43f8cecbf1c32b74be5edc26 Reads the cached snapshot time and key presence and applies refresh_jwks before sharing the set.
    async fn cached(&self, kid: Option<&str>) -> Option<Arc<JwkSet>> {
        let snapshot = self.snapshot.read().await;
        let (at, set) = snapshot.as_ref()?;
        let missing = kid.is_some_and(|id| set.find(id).is_none());
        (!policy::refresh_jwks(at.elapsed().as_secs(), missing)).then(|| set.clone())
    }

    // verus-boundary db90812e4643f4d66e586c94681e5e14b4ff316288c5b91cb3cc0bae266a83a2 Rechecks the snapshot after acquiring the refresh guard, applies jwks_retry_ready, awaits the provider and publishes its result.
    async fn key_set(
        &self,
        kid: Option<&str>,
        fetch: impl std::future::Future<Output = Result<JwkSet>>,
    ) -> Result<Arc<JwkSet>> {
        if let Some(set) = self.cached(kid).await {
            return Ok(set);
        }
        let mut last_attempt = self.last_attempt.lock().await;
        if let Some(set) = self.cached(kid).await {
            return Ok(set);
        }
        if !policy::jwks_retry_ready(last_attempt.map(|at| at.elapsed().as_secs())) {
            return Err(DOWN);
        }
        *last_attempt = Some(Instant::now());
        let result = fetch.await;
        let at = Instant::now();
        *last_attempt = Some(at);
        let set = Arc::new(result?);
        *self.snapshot.write().await = Some((at, set.clone()));
        Ok(set)
    }

    // verus-boundary 56f64feb4d20cc52ad502487bd75a0a41d40d09d3a592c706a7bf521dab75220 Parses the header, acquires a JWKS snapshot and applies matching_key and jsonwebtoken signature, issuer, audience and time validation.
    pub async fn claims(
        &self,
        http: &reqwest::Client,
        uri: &Url,
        issuer: &str,
        audiences: &[&str],
        token: &str,
        proxy: bool,
    ) -> Result<Value> {
        let header = decode_header(token).map_err(|_| BAD)?;
        let kid = header.kid.as_deref();
        if !policy::jwt_header(
            header.alg == Algorithm::RS256,
            proxy,
            header.typ.as_deref() == Some("JWT"),
            kid.map(ident),
        ) {
            return Err(BAD);
        }
        let keys = self
            .key_set(kid, async {
                http.get(uri.clone())
                    .send()
                    .await
                    .map_err(|_| DOWN)?
                    .error_for_status()
                    .map_err(|_| DOWN)?
                    .json()
                    .await
                    .map_err(|_| DOWN)
            })
            .await?;
        let mut matching = keys.keys.iter().filter(|k| {
            policy::matching_key(
                kid.map(|v| k.common.key_id.as_deref() == Some(v)),
                k.common
                    .public_key_use
                    .as_ref()
                    .map(|usage| *usage == jsonwebtoken::jwk::PublicKeyUse::Signature),
                k.common
                    .key_algorithm
                    .map(|a| a == jsonwebtoken::jwk::KeyAlgorithm::RS256),
            )
        });
        let key = DecodingKey::from_jwk(matching.next().ok_or(BAD)?).map_err(|_| BAD)?;
        if matching.next().is_some() {
            return Err(BAD);
        }
        let mut v = Validation::new(Algorithm::RS256);
        v.set_issuer(&[issuer]);
        v.set_audience(audiences);
        v.validate_nbf = true;
        v.leeway = 5;
        v.set_required_spec_claims(&["iss", "sub", "aud", "exp"]);
        Ok(decode::<Value>(token, &key, &v).map_err(|_| BAD)?.claims)
    }
}
struct Authority {
    issuer: String,
    jwks: Url,
    keys: Keys,
}

struct CatalogBinding {
    id: String,
    audience: String,
    authority: Option<Authority>,
}

struct Proxy {
    primary: Authority,
    catalog: Option<CatalogBinding>,
    audience: String,
    services: HashMap<String, Document>,
    personal: Document,
    replay: ReplayGuard,
}

pub struct Verifier {
    proxy: Option<Proxy>,
}
impl Verifier {
    // verus-boundary 33359b2e6c738638430c4886dc0fbf9f68b1ccb63ba9bb45c5024a3c258b96ed Reads the initialization state of the optional proxy service registry.
    pub fn configured(&self) -> bool {
        self.proxy.is_some()
    }

    // verus-boundary be66dce32f5da1e5812ae7758c43b752c5408aa0c25de33f9790439aff927ce3 Loads environment settings, validates trusted endpoints and identifiers, and builds distinct replay scopes and opens their shared MongoDB collection.
    pub fn new(
        env: &Settings,
        db: &mongodb::Database,
        agent_service: Option<&catalog::AgentService>,
    ) -> std::result::Result<Self, Box<dyn Error>> {
        let names = [
            "NYXID_JWT_ISSUER",
            "NYXID_JWKS_URL",
            "NYXID_JWT_AUDIENCE",
            "NYXID_SERVICE_ID",
        ];
        let additional = env.get("NYXID_ADDITIONAL_SERVICE_IDS");
        let catalog_aud = env.get("NYXID_CATALOG_JWT_AUDIENCE");
        let catalog_issuer = env.get("NYXID_CATALOG_JWT_ISSUER");
        let catalog_keys = env.get("NYXID_CATALOG_JWKS_URL");
        let separate = catalog_aud.is_some() || catalog_issuer.is_some() || catalog_keys.is_some();
        let proxy = if separate
            || additional.is_some()
            || names.iter().any(|n| env.contains_key(*n))
        {
            let [issuer, url, aud, svc] =
                names.map(|n| env.get(n).map(String::as_str).unwrap_or(""));
            endpoint(issuer, LOCAL_CLUSTER)?;
            if aud.trim().is_empty() || !ident(svc) {
                return Err("incomplete NYXID JWT settings".into());
            }
            let mut services = HashMap::new();
            let configured = std::iter::once(svc).chain(
                additional
                    .into_iter()
                    .flat_map(|ids| ids.split(',').map(str::trim)),
            );
            for id in configured {
                if !ident(id) {
                    return Err("invalid trusted NyxID service ID".into());
                }
                services.insert(
                    id.to_owned(),
                    doc! { "issuer": issuer, "audience": aud, "service": id },
                );
            }
            let catalog = if separate {
                let service = agent_service
                    .filter(|s| s.catalog_slug.is_some())
                    .ok_or("missing NyxID catalog binding")?;
                let id = &service.id;
                if !policy::catalog_override(
                    !services.contains_key(id),
                    catalog_aud.is_some_and(|v| ident(v)),
                    catalog_issuer.map(|v| v != issuer),
                    catalog_keys.is_some(),
                ) {
                    return Err("invalid NyxID catalog identity settings".into());
                }
                let audience = catalog_aud.ok_or("missing catalog audience")?;
                let authority = if let Some(other) = catalog_issuer {
                    endpoint(other, LOCAL_CLUSTER)?;
                    Some(Authority {
                        issuer: other.clone(),
                        jwks: endpoint(catalog_keys.ok_or("missing catalog keys")?, LOCAL_CLUSTER)?,
                        keys: Keys::new(),
                    })
                } else {
                    None
                };
                let signer = catalog_issuer.map_or(issuer, String::as_str);
                services.insert(
                    id.clone(),
                    doc! {"issuer": signer, "audience": audience, "service": id},
                );
                Some(CatalogBinding {
                    id: id.clone(),
                    audience: audience.clone(),
                    authority,
                })
            } else {
                if let Some(service) = agent_service {
                    services.insert(
                        service.id.clone(),
                        doc! {"issuer": issuer, "audience": aud, "service": &service.id},
                    );
                }
                None
            };
            Some(Proxy {
                primary: Authority {
                    issuer: issuer.into(),
                    jwks: endpoint(url, LOCAL_CLUSTER)?,
                    keys: Keys::new(),
                },
                catalog,
                audience: aud.into(),
                services,
                personal: doc! { "issuer": issuer },
                replay: ReplayGuard::new(db, env)?,
            })
        } else {
            None
        };
        Ok(Self { proxy })
    }
    // verus-boundary bbe2a46d0ec4b9f259c23ae7b2104f129140dc964723622bd0264c93476984c8 Runs verify_connection with registered-service audiences for ordinary proxy requests.
    pub async fn verify(&self, http: &reqwest::Client, h: &HeaderMap) -> Result<Value> {
        Ok(self
            .verify_connection(http, h, None, policy::Purpose::Account)
            .await?
            .0)
    }

    /// Registered services retain their own replay scope. Ordinary account endpoints can also
    /// validate unregistered connections against the portal origin and an online NyxID delegation.
    // verus-boundary a3207f1ddec46df14df01b7542dfee020f1171ee7963bafc0cd6b1a4bb358f38 Validates the signed token and its audience, applies assertion and replay_stream, and claims the token ID under the selected persistent replay scope.
    pub(crate) async fn verify_connection(
        &self,
        http: &reqwest::Client,
        h: &HeaderMap,
        personal_origin: Option<&str>,
        purpose: policy::Purpose,
    ) -> Result<(Value, bool)> {
        let proxy = self.proxy.as_ref().ok_or(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "identity_not_configured",
        ))?;
        let token = one(h, "x-nyxid-identity-token")?
            .filter(|v| policy::identity_token(v.len()))
            .ok_or(BAD)?;
        // This hint selects only a locally configured key set. No claim is
        // consumed until signature verification and the signed route check.
        let catalog = proxy.catalog.as_ref().filter(|binding| {
            jsonwebtoken::dangerous::insecure_decode_claims::<Value>(token)
                .is_ok_and(|hint| hint["nyx_service_id"] == binding.id)
        });
        let foreign = catalog.and_then(|binding| binding.authority.as_ref());
        let authority = foreign.unwrap_or(&proxy.primary);
        let audience = catalog.map_or(&proxy.audience, |binding| &binding.audience);
        let c = authority
            .keys
            .claims(
                http,
                &authority.jwks,
                &authority.issuer,
                &[audience, personal_origin.unwrap_or(audience)],
                token,
                true,
            )
            .await?;
        let iat = c["iat"].as_u64().ok_or(BAD)?;
        let exp = c["exp"].as_u64().ok_or(BAD)?;
        let now = now();
        if !policy::assertion(
            c["aud"] == *audience || personal_origin.is_some_and(|origin| c["aud"] == origin),
            c.get("token_type").is_some(),
            c["sub"].as_str().is_some_and(ident),
            access_policy::assertion_time(iat, exp, now),
            c.get("nbf").map(|v| v.as_u64()),
            exp,
        ) {
            return Err(BAD);
        }
        let id = c["jti"].as_str().filter(|v| ident(v)).ok_or(BAD)?;
        let service = c["nyx_service_id"].as_str().ok_or(BAD)?;
        if !policy::catalog_route(
            catalog.is_some(),
            proxy
                .catalog
                .as_ref()
                .is_some_and(|binding| binding.id == service),
            foreign.is_some(),
            purpose,
        ) {
            return Err(BAD);
        }
        let registered = proxy.services.get(service);
        let scope = match policy::replay_stream(
            registered.is_some(),
            c["aud"] == *audience,
            personal_origin.is_some_and(|origin| c["aud"] == origin),
            permissions::service_account_id(service),
            c["sub"]
                .as_str()
                .is_some_and(permissions::service_account_id),
        ) {
            policy::ReplayStream::Registered => registered.ok_or(BAD)?,
            policy::ReplayStream::Personal => &proxy.personal,
            policy::ReplayStream::Rejected => return Err(BAD),
        };
        proxy.replay.claim(scope, id, exp).await?;
        Ok((c, registered.is_none()))
    }
}

#[cfg(test)]
impl Verifier {
    pub fn test_key_url(&mut self, url: Url) {
        self.proxy.as_mut().unwrap().primary.jwks = url;
    }

    pub fn test_catalog_url(&mut self, url: Url) {
        self.proxy
            .as_mut()
            .unwrap()
            .catalog
            .as_mut()
            .unwrap()
            .authority
            .as_mut()
            .unwrap()
            .jwks = url;
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;
    use crate::auth::tests::{jwks, signed_with_kid};
    use futures_util::future::join_all;

    #[tokio::test]
    async fn cached_signatures_finish_while_one_rotation_is_in_flight() {
        let cache = Keys::new();
        let fixture: JwkSet = serde_json::from_value(jwks().await.0).unwrap();
        let mut rotated = fixture.clone();
        rotated.keys[0].common.key_id = Some("next".into());
        let old = Instant::now() - Duration::from_secs(5);
        cache
            .key_set(Some("test"), async { Ok(fixture) })
            .await
            .unwrap();
        cache.snapshot.write().await.as_mut().unwrap().0 = old;
        *cache.last_attempt.lock().await = Some(old);
        let payload = json!({"sub":"user","iss":"issuer","aud":"service","exp":now()+60});
        let token = signed_with_kid(&payload, "test");
        let next_token = signed_with_kid(&payload, "next");
        let http = reqwest::Client::new();
        let uri = Url::parse("http://127.0.0.1:0/unused").unwrap();
        let started = tokio::sync::Notify::new();
        let rotation = cache.key_set(Some("next"), async {
            started.notify_one();
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(rotated)
        });
        let readers = async {
            started.notified().await;
            let checks =
                (0..4).map(|_| cache.claims(&http, &uri, "issuer", &["service"], &token, true));
            let start = Instant::now();
            let claims = tokio::time::timeout(Duration::from_millis(250), join_all(checks))
                .await
                .expect("valid signatures must finish during the provider delay");
            let elapsed = start.elapsed();
            assert!(elapsed < Duration::from_millis(250), "{elapsed:?}");
            eprintln!("4 cached signatures during a 5-second JWKS rotation: {elapsed:?}");
            for claim in claims {
                assert_eq!(claim.unwrap()["sub"], "user");
            }
            cache
                .key_set(Some("next"), async { panic!("duplicate JWKS fetch") })
                .await
        };
        let (first, second) = tokio::join!(rotation, readers);
        assert!(Arc::ptr_eq(&first.unwrap(), &second.unwrap()));
        assert_eq!(
            cache
                .claims(&http, &uri, "issuer", &["service"], &next_token, true)
                .await
                .unwrap()["sub"],
            "user"
        );
        assert_eq!(
            cache
                .claims(&http, &uri, "issuer", &["service"], &token, true)
                .await
                .unwrap_err()
                .0,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn expired_keys_fail_closed_and_failed_or_cancelled_refresh_retries_after_cooldown() {
        let cache = Keys::new();
        let fixture: JwkSet = serde_json::from_value(jwks().await.0).unwrap();
        let expired = Instant::now() - Duration::from_secs(300);
        *cache.snapshot.write().await = Some((expired, Arc::new(fixture.clone())));
        assert_eq!(
            cache
                .key_set(Some("test"), async { Err(DOWN) })
                .await
                .unwrap_err()
                .0,
            DOWN.0
        );
        assert_eq!(
            cache
                .key_set(Some("test"), async {
                    panic!("retried failed refresh early")
                })
                .await
                .unwrap_err()
                .0,
            DOWN.0
        );
        let ready = Instant::now() - Duration::from_secs(5);
        *cache.last_attempt.lock().await = Some(ready);
        {
            let mut pending = Box::pin(cache.key_set(Some("test"), std::future::pending()));
            assert!(futures_util::poll!(pending.as_mut()).is_pending());
        }
        assert_eq!(
            cache
                .key_set(Some("test"), async {
                    panic!("retried cancelled refresh early")
                })
                .await
                .unwrap_err()
                .0,
            DOWN.0
        );
        *cache.last_attempt.lock().await = Some(ready);
        assert!(cache
            .key_set(Some("test"), async { Ok(fixture) })
            .await
            .unwrap()
            .find("test")
            .is_some());
    }
}
