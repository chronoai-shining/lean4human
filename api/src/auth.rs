mod personal;
pub mod service_setup;
pub(crate) use personal::{account_assertion, identity_assertion};

use super::*;
use crate::auth_policy as policy;
pub(crate) use crate::auth_policy::{org_id, valid_state};
use crate::identity::{endpoint, now, one, Keys, BAD};
use axum::{
    extract::Query,
    http::{
        header::{LOCATION, SET_COOKIE},
        Method,
    },
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64},
    Engine,
};
use mongodb::bson::{doc, DateTime};
use ring::{
    aead, digest,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use tokio::sync::OnceCell;
use url::Url;

const DISCOVERY: &str = "https://api.nyxid.ai/.well-known/openid-configuration";
const ORG_LOGIN: ApiError = ApiError(StatusCode::UNAUTHORIZED, "organization_sign_in_required");
const ORG_DOWN: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "organization_unavailable");
pub(crate) const IDENTITY_HEADER: &str = "x-nyxid-identity-token";
pub(crate) const DELEGATION_HEADER: &str = "x-nyxid-delegation-token";
pub struct Browser {
    pub discovery: Url,
    origin: String,
    cookie_flags: policy::CookieFlags,
    client: String,
    secret: String,
    key: aead::LessSafeKey,
    provider: OnceCell<Provider>,
    keys: Keys,
}
#[derive(Deserialize)]
struct Provider {
    issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    jwks_uri: Url,
    introspection_endpoint: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct User {
    pub subject: String,
    pub name: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Session {
    user: User,
    grant: Option<String>,
    #[serde(default)]
    issuer: Option<String>,
}
// verus-boundary b3183c24f3050a4dc93b2f6b104b2a754d7fd431bf780fd6a6b0b2ec28150d92 Fills the requested array with operating-system randomness through ring::SystemRandom.
fn random<const N: usize>() -> [u8; N] {
    let mut data = [0; N];
    SystemRandom::new()
        .fill(&mut data)
        .expect("system randomness");
    data
}
// verus-boundary af2eb0df8aba28837b58871a3050732151f936e424fb28c13cabb93381413be8 Encodes 32 system-random bytes using the base64 URL-safe encoder.
pub(crate) fn secret() -> String {
    B64.encode(random::<32>())
}
// verus-boundary 1e27ebcc436d471121bda63094263846a8e456a21144fea1936d989b0b30abb6 Encodes the ring SHA-256 digest as unpadded URL-safe Base64 for browser session IDs and PKCE.
pub(crate) fn sha256(value: &str) -> String {
    B64.encode(digest::digest(&digest::SHA256, value.as_bytes()))
}
// verus-boundary a0c47d7ad42f122969668c60b17031e21e08eb87256a0e683afe3c471fca4ed9 Hashes the serialized issuer and subject tuple for authenticated account observations and receipts.
pub(crate) fn account_key(issuer: &str, subject: &str) -> String {
    sha256(&json!([issuer, subject]).to_string())
}
// verus-boundary 0885f84d191ffa6598e5d5a56125fe4cbc019fcd15d4f7b12f696674b4887109 Formats the localized browser return path and optional authentication status.
fn account(lang: Option<&str>, status: Option<&str>) -> String {
    account_return(lang, "auth", status)
}
// verus-boundary 99448cfdb607ac01f70f74cc8316d3ddcfa2152c9903bc288eecf74c12a4871d Looks up the configured locale, applies account_language, and serializes the status in the route’s query parameter.
pub(crate) fn account_return(lang: Option<&str>, parameter: &str, status: Option<&str>) -> String {
    let registered = lang.and_then(registered_locale);
    let lang = policy::account_language(
        registered,
        registered.is_some(),
        LOCALES.default_locale.as_str(),
    );
    format!(
        "/{lang}/account{}",
        status
            .map(|s| format!("?{parameter}={s}"))
            .unwrap_or_default()
    )
}
// verus-boundary ed4e5f9e5c639b5de4d51afda9e1e628bcc421271fc08ff61a9ce8b010cd787c Constructs an Axum 302 response and its Location header.
pub(crate) fn redirect(url: &str) -> Response {
    (StatusCode::FOUND, [(LOCATION, url)], "").into_response()
}
// verus-boundary 03684e0f814f5058f038ae0d3e146ba61271a9b7ab2e7b6ca95dea3edd59e343 Parses the serialized cookie as an HTTP header and appends it to Axum's response.
fn cookie(r: &mut Response, value: String) {
    r.headers_mut()
        .append(SET_COOKIE, value.parse().expect("ASCII cookie"));
}
impl Browser {
    // verus-boundary b9035b68e2cbb9ea7b07fc86767db08736229b8e3953b484cbf9d6897090397d Reads environment settings, parses endpoints through trusted_endpoint, selects cookie_flags for the parsed origin, and constructs the ring AES key from base64.
    pub fn new(env: &Settings) -> std::result::Result<Option<Self>, Box<dyn Error>> {
        if !env.keys().any(|k| k.starts_with("NYXID_OAUTH_")) {
            return Ok(None);
        }
        let field = |k: &str| {
            env.get(k)
                .filter(|v| !v.trim().is_empty())
                .cloned()
                .ok_or(format!("missing {k}"))
        };
        let origin = endpoint(&field("PUBLIC_BASE_URL")?, true)?;
        if origin.path() != "/" {
            return Err("PUBLIC_BASE_URL must be an origin".into());
        }
        let discovery = endpoint(
            env.get("NYXID_OAUTH_DISCOVERY_URL")
                .map_or(DISCOVERY, String::as_str),
            identity::LOCAL_CLUSTER,
        )?;
        let key = STANDARD.decode(field("NYXID_OAUTH_ENCRYPTION_KEY")?)?;
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, &key)
            .map_err(|_| "invalid encryption key length")?;
        Ok(Some(Self {
            cookie_flags: policy::cookie_flags(origin.scheme() == "https"),
            origin: origin.origin().ascii_serialization(),
            client: field("NYXID_OAUTH_CLIENT_ID")?,
            secret: field("NYXID_OAUTH_CLIENT_SECRET")?,
            discovery,
            key: aead::LessSafeKey::new(key),
            provider: OnceCell::new(),
            keys: Keys::new(),
        }))
    }
    // verus-boundary ec13a7b59f4e23826e743dca6632bef1eb21d72d5b106c63029a90b6d4d756c0 Fetches the discovery JSON in a Tokio OnceCell and validates the issuer, authorization endpoint, token endpoint and JWKS URL individually through endpoint/trusted_endpoint; any invalid URL aborts initialization.
    async fn provider(&self, http: &reqwest::Client) -> Result<&Provider> {
        self.provider
            .get_or_try_init(|| async {
                let p: Provider = http
                    .get(self.discovery.clone())
                    .send()
                    .await
                    .map_err(|_| BAD)?
                    .error_for_status()
                    .map_err(|_| BAD)?
                    .json()
                    .await
                    .map_err(|_| BAD)?;
                for s in [
                    p.issuer.as_str(),
                    p.authorization_endpoint.as_str(),
                    p.token_endpoint.as_str(),
                    p.jwks_uri.as_str(),
                ] {
                    endpoint(s, identity::LOCAL_CLUSTER).map_err(|_| BAD)?;
                }
                Ok(p)
            })
            .await
    }
    // verus-boundary f77bc7cdab4e41844396b4f3f5b24a38a808d1eb2c227d1cdf9c188e9913cb6a Compares the serialized discovery URL from the url crate with the hosted NyxID discovery endpoint.
    fn hosted(&self) -> bool {
        self.discovery.as_str() == DISCOVERY
    }
    // verus-boundary a50898d118b706b5d2ef6a9e8e72c41ea965cd63400bc40ae2eacba3b9b2cfa7 Serializes the origin, client, discovery URL and cookie purpose into ring's authenticated associated data.
    fn aad(&self, purpose: &str) -> aead::Aad<Vec<u8>> {
        aead::Aad::from(
            serde_json::to_vec(&(&self.origin, &self.client, &self.discovery, purpose)).unwrap(),
        )
    }
    // verus-boundary 8b11ea3f66bd24d3837448d15e78899f4fd23e1a5c00e56b7a418656403b08fe Serializes expiry and payload, draws a nonce from the OS, and calls ring's authenticated encryption before base64 encoding.
    fn seal<T: Serialize>(&self, purpose: &str, data: T, expires: u64) -> String {
        let nonce = random::<12>();
        let mut bytes = serde_json::to_vec(&(expires, data)).unwrap();
        self.key
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                self.aad(purpose),
                &mut bytes,
            )
            .unwrap();
        B64.encode([nonce.as_slice(), &bytes].concat())
    }
    // verus-boundary f18f51148f4f5a3005107349915ebc8c4ba6a651517c1c33eb47a6061612c8e3 Passes decoded length to sealed_cookie, opens authenticated ciphertext with ring and admits deserialized data using unexpired and the live clock.
    fn open<T: serde::de::DeserializeOwned>(&self, purpose: &str, value: &str) -> Option<T> {
        let mut bytes = B64.decode(value).ok()?;
        if !policy::sealed_cookie(bytes.len()) {
            return None;
        }
        let (nonce, body) = bytes.split_at_mut(12);
        let plain = self
            .key
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(nonce).ok()?,
                self.aad(purpose),
                body,
            )
            .ok()?;
        let (exp, data): (u64, T) = serde_json::from_slice(plain).ok()?;
        policy::unexpired(exp, now()).then_some(data)
    }
    // verus-boundary 9ca20225db719e57f1a4fceea2e3240b418830f7ea56f81b485bdfbc594495ba Renders the prefix and Secure attribute from cookie_flags along with the path, age, and value in a Set-Cookie header.
    fn cookie(&self, purpose: &str, value: &str, age: u64) -> String {
        let secure = self.cookie_flags.secure;
        format!(
            "{}{purpose}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{secure}",
            self.cookie_flags.prefix
        )
    }
    // verus-boundary c01ee42db8b9add1e77aebce8354a4e8c10bec4ee6fcce50ad1781e46b0ffeaf Decodes Axum Cookie header values and splits their serialized name/value pairs.
    fn cookies<'a>(&self, h: &'a HeaderMap) -> impl Iterator<Item = (&'a str, &'a str)> {
        h.get_all("cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|s| s.split(';'))
            .filter_map(|p| p.trim().split_once('='))
    }
    // verus-boundary de3b545afdf139f6fe32387ce06ee1f3a867f8edddbc241c70d942fd3ff3ddb9 Reads the named HTTP cookie and applies readable_cookie to its multiplicity and byte length.
    fn cookie_value<'a>(&self, h: &'a HeaderMap, purpose: &str) -> Option<&'a str> {
        let key = format!("{}{purpose}", self.cookie_flags.prefix);
        let mut matches = self.cookies(h).filter(|(k, _)| *k == key);
        let (_, value) = matches.next()?;
        if !policy::readable_cookie(matches.next().is_some(), value.len()) {
            return None;
        }
        Some(value)
    }
    // verus-boundary 22d3e9cef190b726a7e9290237bfd601fcd6fffc029a2864d56f0a8397862cfe Opens the validated cookie_value under the specified AEAD purpose.
    fn read<T: serde::de::DeserializeOwned>(&self, h: &HeaderMap, purpose: &str) -> Option<T> {
        self.open(purpose, self.cookie_value(h, purpose)?)
    }
    // verus-boundary f01464acf694039747b762f68b0e84cc420d245dc5da7c5cfb066d7cd5acdd73 Reads the singleton Origin header through optional_header and compares its text to the configured public URL.
    pub(crate) fn origin(&self, h: &HeaderMap) -> Result<()> {
        if one(h, "origin")? != Some(&self.origin) {
            return Err(ApiError(StatusCode::FORBIDDEN, "invalid_origin"));
        }
        Ok(())
    }
    // verus-boundary afb88aa7fb24882f2406c85dca1b1b36b60e2eeb01cfa8e053da491f048b8b8d Borrows the origin serialized from the validated public URL for external account redirect and connection checks.
    pub(crate) fn public_origin(&self) -> &str {
        &self.origin
    }
    // verus-boundary 6ac2ee7420f457f028a3128ae42e60469cde1fd86c8614d699c146a7938d8860 Formats the OAuth callback URL against the configured public origin.
    fn callback(&self) -> String {
        format!("{}/api/auth/nyxid/callback", self.origin)
    }
    // verus-boundary 755c52d29690cd6898904a6a3d19e9cf29dc00ec2943700ab1995da0715a041f Enumerates matching serialized flow cookies and filters their state suffixes using verified valid_state.
    fn flows(&self, h: &HeaderMap) -> Vec<String> {
        let prefix = format!("{}flow-", self.cookie_flags.prefix);
        self.cookies(h)
            .filter_map(|(k, _)| k.strip_prefix(&prefix))
            .filter(|s| valid_state(s))
            .map(|s| format!("flow-{s}"))
            .collect()
    }
}
pub(crate) const AUTHORIZE_PATH: &str = "/api/auth/nyxid/authorize";

// Older, still-live PKCE flows contain the first three tuple members.
#[derive(Deserialize, Serialize)]
struct LoginFlow(String, String, Option<String>, #[serde(default)] bool);

// verus-boundary 5cb54de81cdd7a79e703aae68d69efe7ac75b1ae49db88e3fa147ed655e84a64 Selects the registered locale and preserves the allowed agent-activity return route when redirecting to OAuth.
pub async fn login(State(a): State<App>, Query(q): Query<HashMap<String, String>>) -> Response {
    let lang = q.get("lang").map(String::as_str);
    let Some(b) = &a.browser else {
        return redirect(&account(lang, Some("unavailable")));
    };
    // Establish the callback origin before issuing its host-only flow cookie.
    let registered = lang.and_then(registered_locale);
    let lang = policy::account_language(
        registered,
        registered.is_some(),
        LOCALES.default_locale.as_str(),
    );
    let destination = if q.get("returnTo").map(String::as_str) == Some("agent-activity") {
        "&returnTo=agent-activity"
    } else {
        ""
    };
    redirect(&format!(
        "{}{AUTHORIZE_PATH}?lang={lang}{destination}",
        b.origin
    ))
}

// verus-boundary a1cf19b6f0e2b5065d6f4d48c6c4bdba37cb5529811fa4f6133d3ab19d69c9a1 Reads OIDC discovery and the registered locale, then draws and seals the login state, nonce, activity destination and PKCE verifier.
pub async fn authorize(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let lang = q.get("lang").map(String::as_str);
    let unavailable = || redirect(&account(lang, Some("unavailable")));
    let Some(b) = &a.browser else {
        return unavailable();
    };
    let Ok(provider) = b.provider(&a.http).await else {
        return unavailable();
    };
    let state = secret();
    let nonce = secret();
    let verifier = secret();
    let challenge = sha256(&verifier);
    let mut url = provider.authorization_endpoint.clone();
    url.query_pairs_mut().extend_pairs([
        ("client_id", b.client.as_str()),
        ("response_type", "code"),
        ("scope", "openid profile"),
        ("redirect_uri", &b.callback()),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    let mut r = redirect(url.as_str());
    let purpose = format!("flow-{state}");
    let flows = b.flows(&h);
    for f in flows.iter().take(policy::flows_to_clear(flows.len())) {
        cookie(&mut r, b.cookie(f, "", 0));
    }
    let flow = b.seal(
        &purpose,
        LoginFlow(
            nonce,
            verifier,
            lang.and_then(registered_locale).map(str::to_owned),
            q.get("returnTo").map(String::as_str) == Some("agent-activity"),
        ),
        now() + 600,
    );
    cookie(&mut r, b.cookie(&purpose, &flow, 600));
    r
}
#[derive(Deserialize)]
struct Tokens {
    id_token: String,
    access_token: String,
    expires_in: Option<u64>,
    token_type: String,
}
// verus-boundary df9bf9669e0e23d6e58a5c4db1cd47a57cbe8342605c73a1ff569612cf8f7afa Posts to the OAuth provider, reads cryptographically signed claims, checks OIDC values, stores the encrypted MongoDB grant, and issues the session using exchange_token, login_subject, login_claims, session_end and grant_expiry. display_chars selects at most the first 120 Unicode scalar values of the signed name.
async fn exchange(
    a: &App,
    b: &Browser,
    code: &str,
    verifier: &str,
    nonce: &str,
    response_issuer: Option<&str>,
) -> Result<String> {
    let p = b.provider(&a.http).await?;
    if response_issuer.is_some_and(|issuer| issuer != p.issuer) {
        return Err(BAD);
    }
    let tok: Tokens = a
        .http
        .post(p.token_endpoint.clone())
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &b.callback()),
            ("client_id", &b.client),
            ("client_secret", &b.secret),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .map_err(|_| BAD)?
        .error_for_status()
        .map_err(|_| BAD)?
        .json()
        .await
        .map_err(|_| BAD)?;
    if !policy::exchange_token(
        tok.token_type.eq_ignore_ascii_case("bearer"),
        tok.access_token.len(),
    ) {
        return Err(BAD);
    }
    let c = b
        .keys
        .claims(
            &a.http,
            &p.jwks_uri,
            &p.issuer,
            &[&b.client],
            &tok.id_token,
            false,
        )
        .await?;
    let sub = c["sub"]
        .as_str()
        .filter(|s| policy::login_subject(s.len()))
        .ok_or(BAD)?;
    if !access_policy::login_claims(
        c["nonce"] == nonce,
        c["iat"].as_u64(),
        now(),
        c.get("azp").map(|v| v == &b.client),
        c["aud"].as_array().is_some_and(|aud| aud.len() > 1),
    ) {
        return Err(BAD);
    }
    if c.get("at_hash").is_some_and(|v| {
        v != &B64
            .encode(&digest::digest(&digest::SHA256, tok.access_token.as_bytes()).as_ref()[..16])
    }) {
        return Err(BAD);
    }
    let now = now();
    let until = access_policy::session_end(c["exp"].as_u64().ok_or(BAD)?, now);
    if !policy::unexpired(until, now) {
        return Err(BAD);
    }
    let user = User {
        subject: sub.into(),
        name: c["name"]
            .as_str()
            .map(|s| policy::display_chars(s).into_iter().collect()),
    };
    let id = secret();
    let exp = policy::grant_expiry(until, now, tok.expires_in);
    let cipher = b.seal(&format!("grant:{sub}:{id}"), tok.access_token, exp);
    let grant=async{a.store.grants().await?.insert_one(doc!{"_id":&id,"subject":sub,"ciphertext":cipher,"expiresAt":DateTime::from_millis(exp as i64 *1000)}).await?;Ok::<_,ApiError>(id)}.await.ok();
    Ok(b.cookie(
        "session",
        &b.seal(
            "session",
            Session {
                user,
                grant,
                issuer: Some(p.issuer.clone()),
            },
            until,
        ),
        until - now,
    ))
}
// verus-boundary 907b7d8843571cf758fd4cf8dd3fc259450b7916eddca88f4dede8df1412ddd0 Reads the backwards-compatible four-field LoginFlow and maps login_reply, its destination flag and the OAuth exchange to redirects.
pub async fn callback(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(b) = &a.browser else {
        return redirect(&account(None, Some("unavailable")));
    };
    let Some(state) = q.get("state").filter(|v| valid_state(v)) else {
        return redirect(&account(None, Some("failed")));
    };
    let purpose = format!("flow-{state}");
    let Some(LoginFlow(nonce, verifier, lang, activity)) = b.read(&h, &purpose) else {
        return redirect(&account(None, Some("failed")));
    };
    let lang = lang.as_deref();
    let code = q.get("code");
    let mut r = match policy::login_reply(q.get("error").map(|e| e == "access_denied"), code) {
        policy::LoginReply::Exchange(code) => {
            match exchange(
                &a,
                b,
                code,
                &verifier,
                &nonce,
                q.get("iss").map(String::as_str),
            )
            .await
            {
                Ok(session) => {
                    let mut destination = account(lang, None);
                    if activity {
                        destination.push_str("/agent-activity");
                    }
                    let mut r = redirect(&destination);
                    cookie(&mut r, session);
                    r
                }
                Err(_) => redirect(&account(lang, Some("failed"))),
            }
        }
        policy::LoginReply::Cancelled => redirect(&account(lang, Some("cancelled"))),
        policy::LoginReply::Failed => redirect(&account(lang, Some("failed"))),
    };
    cookie(&mut r, b.cookie(&purpose, "", 0));
    r
}
// verus-boundary b4d50e63d953a19fcefc321116f727632eac30e6865264523ddcca0b87226469 Resolves whether the configured browser is hosted and forwards the request to expected_subject.
fn expected(a: &App, h: &HeaderMap, subject: Option<&str>, proxy: bool) -> Result<()> {
    let browser = a.browser.as_ref().is_some_and(Browser::hosted);
    expected_subject(h, subject, proxy, browser)
}
// verus-boundary 2022a077c42c7abd6e65aa3b3eae3bac7fbbc6638f151956468625b30b55d5b6 Decodes the singleton subject header and supplies the signed-in subject and channel observations to expected_account.
pub(crate) fn expected_subject(
    h: &HeaderMap,
    subject: Option<&str>,
    proxy: bool,
    browser: bool,
) -> Result<()> {
    let Some(value) = one(h, "x-chrono-expected-subject")? else {
        return Ok(());
    };
    let matches = access_policy::expected_account(
        value.is_empty(),
        subject.is_some(),
        subject.is_some_and(|s| !value.is_empty() && value == encoded_subject(s)),
        proxy,
        browser,
    );
    if matches {
        Ok(())
    } else {
        Err(ApiError(StatusCode::CONFLICT, "account_changed"))
    }
}
// verus-boundary 7f11bc69285653f42ebe74e38db942d0fb03199b8dd869962a04ccc55407497e Percent-encodes UTF-8 subject bytes for the expected-subject HTTP header according to literal_subject_byte.
fn encoded_subject(subject: &str) -> String {
    subject
        .bytes()
        .map(|c| {
            if policy::literal_subject_byte(c) {
                (c as char).to_string()
            } else {
                format!("%{c:02X}")
            }
        })
        .collect()
}

pub(crate) struct VerifiedBrowserSession {
    pub issuer: String,
    pub subject: String,
    pub fingerprint: String,
}

// verus-boundary 8bf288db40389a90d8b43d46f00144e9390e2069094f1d073f58d599151a1bd7 Applies cookie_session_allowed, opens the issuer-bound session and compares the expected-subject header before hashing the source cookie.
pub(crate) fn verified_browser_session<'a>(
    app: &'a App,
    headers: &HeaderMap,
) -> Result<(&'a Browser, VerifiedBrowserSession)> {
    if !policy::cookie_session_allowed(
        headers.contains_key("authorization"),
        headers.contains_key(IDENTITY_HEADER),
    ) {
        return Err(LOGIN);
    }
    let browser = app.browser.as_ref().ok_or(LOGIN)?;
    let session_cookie = browser.cookie_value(headers, "session").ok_or(LOGIN)?;
    let session: Session = browser.open("session", session_cookie).ok_or(LOGIN)?;
    let subject = session.user.subject;
    if one(headers, "x-chrono-expected-subject")?
        .is_some_and(|value| value != encoded_subject(&subject))
    {
        return Err(ApiError(StatusCode::CONFLICT, "account_changed"));
    }
    let issuer = session.issuer.ok_or(ApiError(
        StatusCode::UNAUTHORIZED,
        "reauthentication_required",
    ))?;
    Ok((
        browser,
        VerifiedBrowserSession {
            issuer,
            subject,
            fingerprint: sha256(session_cookie),
        },
    ))
}
// verus-boundary 82c13aaf52827dcbca3e8abaeabecfe2241a6c4ad22adbf7115a201d7895ec89 Reads the sealed cookie, applies expected-account validation, and serializes the session summary to JSON.
pub async fn session(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let s = a
        .browser
        .as_ref()
        .and_then(|b| b.read::<Session>(&h, "session"));
    expected(&a, &h, s.as_ref().map(|s| s.user.subject.as_str()), false)?;
    Ok(Json(
        json!({"enabled":a.browser.is_some(),"hostedNyxID":a.browser.as_ref().is_some_and(Browser::hosted),"user":s.map(|s|s.user)}),
    ))
}
// verus-boundary f48c89586d57337974cff11083162b06f2ffa55b18f69c37dd00d3ae07438843 Checks the HTTP origin and expected account, revokes the exact session grant in MongoDB and expires browser cookies.
pub async fn logout(State(a): State<App>, h: HeaderMap) -> Result<Response> {
    let mut r = Json(json!({"enabled":a.browser.is_some(),"user":null})).into_response();
    let session = a
        .browser
        .as_ref()
        .and_then(|b| b.read::<Session>(&h, "session"));
    if let Some(b) = &a.browser {
        b.origin(&h)?;
    }
    expected(
        &a,
        &h,
        session.as_ref().map(|s| s.user.subject.as_str()),
        false,
    )?;
    if let Some(b) = &a.browser {
        if let Some(Session {
            user,
            grant: Some(id),
            ..
        }) = session
        {
            a.store
                .grants()
                .await
                .map_err(|_| ORG_DOWN)?
                .delete_one(doc! {"_id":id,"subject":user.subject})
                .await
                .map_err(|_| ORG_DOWN)?;
        }
        for f in b.flows(&h) {
            cookie(&mut r, b.cookie(&f, "", 0));
        }
        cookie(&mut r, b.cookie("session", "", 0));
    }
    Ok(r)
}
enum ProxyCredential {
    Bearer(String),
    Delegated(String),
}

// verus-boundary daaa178197647ebb94b48c6431a06c85d78166761ec1ed92a20402efc6ccd65f Converts the complete Bearer byte grammar checked by valid_text into the HTTP identity error or a borrowed header value.
fn valid_token(value: &str) -> Result<&str> {
    if !policy::valid_text(policy::Text::Bearer, value.as_bytes()) {
        return Err(BAD);
    }
    Ok(value)
}

#[derive(Serialize)]
pub struct Actor {
    #[serde(flatten)]
    pub user: User,
    pub kind: &'static str,
    #[serde(skip)]
    pub(crate) permission_claims: Option<Value>,
    #[serde(skip)]
    token: Option<ProxyCredential>,
    #[serde(skip)]
    grant: Option<String>,
}
// verus-boundary 34186f7a128fbfa2e53abc48cb1b5d4ecd2c90a70e63e2632725a02bc8868a80 Reads the browser session cookie, applies the required Origin check on writes, and converts the session into an Actor.
fn browser_actor(a: &App, h: &HeaderMap, write: bool) -> Result<Option<Actor>> {
    let Some((browser, session)) = a
        .browser
        .as_ref()
        .and_then(|b| b.read::<Session>(h, "session").map(|session| (b, session)))
    else {
        return Ok(None);
    };
    if write {
        browser.origin(h)?;
    }
    Ok(Some(Actor {
        user: session.user,
        kind: "browser",
        permission_claims: None,
        token: None,
        grant: session.grant,
    }))
}

/// Identifies the organization and publisher for this request's idempotency namespace.
pub(crate) struct PublicationPublisher<'a> {
    organization: &'a Option<String>,
    subject: String,
}

impl PublicationPublisher<'_> {
    // verus-boundary f3d0407aadd0d38c2fa3fad74bf255b587636e7f31e67787448977c6a14ef939 Borrows the authenticated publisher identity for catalog writes.
    pub(crate) fn subject(&self) -> &str {
        &self.subject
    }

    // verus-boundary eaeab901ecdeb6f2d9741c96978467f25a57d97362323897e473fff254f2af6f Serializes the organization, publisher subject and caller key as the MongoDB idempotency key.
    pub(crate) fn request_key(&self, key: &str) -> serde_json::Result<String> {
        serde_json::to_string(&(self.organization, &self.subject, key))
    }
}

// verus-boundary 76657e3d32ad540d341ded7a8b10132e6f95511ecf5e9430fbd0117ad06cc105 Binds the authorized publisher returned for PUBLISH_PROBLEMS to the deployment's organization.
pub(crate) async fn publication_publisher<'a>(
    a: &'a App,
    headers: &HeaderMap,
) -> Result<PublicationPublisher<'a>> {
    let caller = publisher(a, headers, Method::POST, &permissions::PUBLISH_PROBLEMS).await?;
    Ok(PublicationPublisher {
        organization: &a.organization_id,
        subject: caller.subject,
    })
}

// verus-boundary b6434a9ba346543857ff0e138b49250eb5fedcc7a24f66a18c7fdbf055cefed9 Returns the identity authorized for the requested publication action.
pub async fn publisher(
    a: &App,
    h: &HeaderMap,
    method: Method,
    action: &permissions::Action,
) -> Result<User> {
    Ok(publisher_with_role(a, h, method, action).await?.0)
}

// verus-boundary 4be3daf282e6176706900694d41e22373f5d4e5f2c896475e4d849363ee20616 Reads live organization membership or the service account grant and returns the admitted identity with its membership role.
pub(crate) async fn publisher_with_role(
    a: &App,
    h: &HeaderMap,
    method: Method,
    action: &permissions::Action,
) -> Result<(User, Option<String>)> {
    let org = a.organization_id.as_deref().ok_or(ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "publishing_unconfigured",
    ))?;
    let actor = publisher_actor(a, h, &method, action).await?;
    let (allowed, role) = publisher_permission(a, org, &actor, action).await?;
    if crate::repository_policy::delegated_caller(
        allowed,
        matches!(actor.kind, "browser" | "proxy"),
        matches!(
            action.id,
            "problem.publish" | "problem.review" | "proof.review"
        ),
        actor
            .permission_claims
            .as_ref()
            .is_some_and(|claims| claims["sa"] == true),
    ) {
        let issuer = match actor.kind {
            "browser" => verified_browser_session(a, h)
                .ok()
                .map(|(_, session)| session.issuer),
            "proxy" => actor
                .permission_claims
                .as_ref()
                .and_then(|claims| claims["iss"].as_str())
                .map(str::to_owned),
            _ => None,
        };
        if let Some(issuer) = issuer {
            crate::provisioning::github::delegate::authorize(
                a,
                &issuer,
                &actor.user.subject,
                action.id,
            )
            .await;
        }
    }
    crate::publication_policy::admitted_publisher(allowed, (actor.user, role)).ok_or(DENIED)
}

// verus-boundary fa65ff19790b081e3cfc6a4fb32da6f892f9b7dcb7c556cf416d767aa71c4f0e Obtains the authenticated actor for a publication action and binds the browser subject without consuming a signed assertion twice.
async fn publisher_actor(
    a: &App,
    h: &HeaderMap,
    method: &Method,
    action: &permissions::Action,
) -> Result<Actor> {
    if direct_bearer_request(h) {
        action_actor(a, h, method, Some(action)).await?.ok_or(LOGIN)
    } else {
        let actor = request_actor(a, h, method, true).await?.ok_or(LOGIN)?;
        expected_subject(
            h,
            Some(&actor.user.subject),
            actor.kind == "proxy",
            actor.kind == "browser",
        )?;
        Ok(actor)
    }
}

// verus-boundary 4b32cfb5201ca02fa138a2363ebfdd3cbb2ca3bd8ecf287d9c78398b48033881 Looks up the existing organization role or scoped service account grant for the authenticated publishing actor.
async fn publisher_permission(
    a: &App,
    org: &str,
    actor: &Actor,
    action: &permissions::Action,
) -> Result<(bool, Option<String>)> {
    if actor.kind == "service_account" {
        Ok((
            permissions::service_account_allowed(a, actor, org, action).await?,
            None,
        ))
    } else {
        let token = actor.verified_token(a).await?;
        let role = org_role(a, org, &token).await?.ok_or(DENIED)?;
        let allowed = permissions::allowed(
            a,
            org,
            actor.organization_principal(&role),
            action,
            actor.permission_claims.as_ref(),
        )
        .await?;
        Ok((allowed, Some(role)))
    }
}

// verus-boundary 4821d2237007b5b8f560ea45a9621f89ce04a015449a9a584b59607699716e29 Passes the request's three credential-header flags to channel and selects the direct service account route.
fn direct_bearer_request(h: &HeaderMap) -> bool {
    matches!(
        policy::channel(
            true,
            h.contains_key("authorization"),
            h.contains_key(IDENTITY_HEADER),
            h.contains_key(DELEGATION_HEADER)
        ),
        policy::Channel::Service
    )
}

// verus-boundary 3e3443fe7d124156b862c3025608fdb9ff2d6694fc6e7d8af6a1990ed8f9ba0c Checks the signed service token and requested scope predicate, confirms the subject through provider userinfo and returns the verified issuer.
async fn service_account_actor(
    a: &App,
    headers: &HeaderMap,
    token: &str,
    accepts_scope: impl Fn(&str) -> bool,
) -> Result<(Actor, String)> {
    let browser = a.browser.as_ref().ok_or(BAD)?;
    let provider = browser.provider(&a.http).await?;
    let claims = browser
        .keys
        .claims(
            &a.http,
            &provider.jwks_uri,
            &provider.issuer,
            &[&provider.issuer],
            token,
            false,
        )
        .await?;
    if !access_policy::service_token(
        claims["sa"] == true,
        claims["token_type"] == "access",
        claims["exp"].as_u64(),
        now(),
    ) {
        return Err(BAD);
    }
    let subject = claims["sub"]
        .as_str()
        .filter(|subject| permissions::service_account_id(subject))
        .ok_or(BAD)?;
    if !claims["scope"]
        .as_str()
        .is_some_and(|scope| scope.split_ascii_whitespace().any(accepts_scope))
    {
        return Err(DENIED);
    }
    let user = User {
        subject: subject.into(),
        name: None,
    };
    let profile = verify_userinfo(a, &user, token).await?;
    agent_disclosures::authenticated(a, headers, &provider.issuer, &user.subject).await?;
    Ok((
        Actor {
            user,
            kind: "service_account",
            permission_claims: Some(profile),
            token: None,
            grant: None,
        },
        provider.issuer.clone(),
    ))
}

// verus-boundary 582a1e18f321376fff417c732bd17e6954ef88c92a88b77c7ea798b60bdcfe70 Passes the three HTTP credential-header flags to channel to distinguish browser sessions from proxy requests.
pub(crate) fn proxy_request(h: &HeaderMap) -> bool {
    !matches!(
        policy::channel(
            false,
            h.contains_key("authorization"),
            h.contains_key(IDENTITY_HEADER),
            h.contains_key(DELEGATION_HEADER)
        ),
        policy::Channel::Browser
    )
}

// verus-boundary 577970a37f3e8a1967e30676db0083f38f0a66ce9a3adb246781e0b53cf1b806 Verifies the signed proxy assertion and serializes its subject and verified display_chars name.
async fn proxy_user(a: &App, h: &HeaderMap) -> Result<(User, Value)> {
    if !h.contains_key(IDENTITY_HEADER) {
        return Err(BAD);
    }
    let c = a.identity.verify(&a.http, h).await?;
    let user = User {
        subject: c["sub"].as_str().unwrap().into(),
        name: c["name"]
            .as_str()
            .map(|s| policy::display_chars(s).into_iter().collect()),
    };
    agent_disclosures::authenticated(a, h, c["iss"].as_str().ok_or(BAD)?, &user.subject).await?;
    Ok((user, c))
}

// verus-boundary 05893f1772b537fe0a73dd95c2a5cdc9279070067ec01ea587053123694eb72b Parses the singleton Authorization header's case-insensitive Bearer scheme and passes the value to valid_token.
fn forwarded_bearer(h: &HeaderMap) -> Result<Option<&str>> {
    one(h, "authorization")?
        .map(|value| {
            let (_, token) = value
                .split_once(' ')
                .filter(|(kind, _)| kind.eq_ignore_ascii_case("bearer"))
                .ok_or(BAD)?;
            valid_token(token)
        })
        .transpose()
}

// verus-boundary 7bb8b4d13e1dc8780a92c752a339b665be8587d9b77db49c7628b00076b7e3bc Reads the singleton delegation header or the forwarded Authorization header and applies valid_token to their text.
fn proxy_credential(h: &HeaderMap) -> Result<Option<ProxyCredential>> {
    match one(h, DELEGATION_HEADER)? {
        Some(value) => Ok(Some(ProxyCredential::Delegated(
            valid_token(value)?.to_owned(),
        ))),
        None => Ok(forwarded_bearer(h)?.map(|value| ProxyCredential::Bearer(value.to_owned()))),
    }
}

// verus-boundary c7b278416e6d2e6d55788797555c6bb7583381d37f6d9dba0c2f393921830761 Loads signed proxy claims or the sealed browser session and maps proxy_delete outcomes to the route's HTTP errors.
async fn request_actor(
    a: &App,
    h: &HeaderMap,
    method: &Method,
    registered_action: bool,
) -> Result<Option<Actor>> {
    let write = method != Method::GET;
    let actor = if proxy_request(h) {
        let (user, claims) = proxy_user(a, h).await?;
        let scope = policy::proxy_delete(
            method == Method::DELETE,
            registered_action,
            h.contains_key(DELEGATION_HEADER) || h.contains_key("authorization"),
        );
        if matches!(scope, policy::DeleteScope::BrowserOnly) {
            return Err(ApiError(StatusCode::FORBIDDEN, "browser_write_required"));
        }
        let token = proxy_credential(h)?;
        if matches!(scope, policy::DeleteScope::MissingCredential) {
            return Err(DENIED);
        }
        Some(Actor {
            user,
            kind: "proxy",
            permission_claims: Some(claims),
            token,
            grant: None,
        })
    } else {
        browser_actor(a, h, write)?
    };
    Ok(actor)
}

// verus-boundary 1d8daa5bab96bea3b98efa29653c03a06bc3cb7e2c8be4f1a6c0242ce3b8913e Forwards the HTTP request to action_actor without a registered service action.
pub async fn actor(a: &App, h: &HeaderMap, method: &Method) -> Result<Option<Actor>> {
    action_actor(a, h, method, None).await
}

/// Direct service credentials are accepted only by routes that pass their registered action.
// verus-boundary 9bf5289483a7abe172010be9c7690105309f605dfe2f383dc33eb496499bd760 Dispatches registered service credentials or request_actor, enforces the expected account and maps needs_login to the HTTP response.
pub async fn action_actor(
    a: &App,
    h: &HeaderMap,
    method: &Method,
    action: Option<&permissions::Action>,
) -> Result<Option<Actor>> {
    let registered = action.filter(|action| a.actions.iter().any(|entry| entry.id == action.id));
    if let Some(action) = registered {
        if direct_bearer_request(h) {
            expected(a, h, None, true)?;
            let token = forwarded_bearer(h)?.ok_or(BAD)?;
            let required_scope = action.scope(a);
            return service_account_actor(a, h, token, |scope| scope == required_scope)
                .await
                .map(|(actor, _)| Some(actor));
        }
    }
    let actor = request_actor(a, h, method, registered.is_some()).await?;
    expected(
        a,
        h,
        actor.as_ref().map(|u| u.user.subject.as_str()),
        actor.as_ref().is_some_and(|u| u.kind == "proxy"),
    )?;
    if policy::needs_login(method != Method::GET, actor.is_some()) {
        return Err(LOGIN);
    }
    Ok(actor)
}
/// Return the verified issuer and subject for a private author declaration.
// verus-boundary 152829d13bd734beac8467722184aaed27f71891f1c88f74c32667d67500c01f Opens the sealed same-origin session, validates a signed proxy assertion, or resolves a signed site-scoped service token with live provider userinfo.
pub(crate) async fn disclosure_principal(
    app: &App,
    headers: &HeaderMap,
    method: &Method,
) -> Result<(String, String)> {
    if direct_bearer_request(headers) {
        expected(app, headers, None, true)?;
        let token = forwarded_bearer(headers)?.ok_or(BAD)?;
        let (actor, issuer) = service_account_actor(app, headers, token, |scope| {
            app.actions.iter().any(|action| action.scope(app) == scope)
        })
        .await?;
        return Ok((issuer, actor.user.subject));
    }
    if proxy_request(headers) {
        let claims = account_assertion(app, headers).await?;
        proxy_credential(headers)?;
        let subject = claims["sub"].as_str().ok_or(BAD)?;
        expected(app, headers, Some(subject), true)?;
        return Ok((
            claims["iss"].as_str().ok_or(BAD)?.to_owned(),
            subject.to_owned(),
        ));
    }
    let (browser, session) = verified_browser_session(app, headers)?;
    if method != Method::GET {
        browser.origin(headers)?;
    }
    Ok((session.issuer, session.subject))
}

/// The same issuer and subject name an account in its browser and delegated Agent sessions.
// verus-boundary 4d359f4892b0a8e2a9f89fd2d0377b2c9b88635adb1aef56cda429f19b77b627 Verifies proxy credentials or opens the issuer-bound browser session, applies paper_account, and checks browser write origins.
pub(crate) async fn paper_principal(
    app: &App,
    headers: &HeaderMap,
    method: &Method,
    agent_only: bool,
) -> Result<(String, String, &'static str)> {
    if proxy_request(headers) {
        let claims = account_assertion(app, headers).await?;
        proxy_credential(headers)?;
        let subject = claims["sub"].as_str().ok_or(BAD)?;
        expected(app, headers, Some(subject), true)?;
        if !policy::paper_account(true, claims["sa"] == true, agent_only) {
            return Err(DENIED);
        }
        agent_disclosures::authenticated(app, headers, claims["iss"].as_str().ok_or(BAD)?, subject)
            .await?;
        return Ok((
            claims["iss"].as_str().ok_or(BAD)?.to_owned(),
            subject.to_owned(),
            "proxy",
        ));
    }
    let (browser, session) = verified_browser_session(app, headers)?;
    if !policy::paper_account(false, false, agent_only) {
        return Err(DENIED);
    }
    if method != Method::GET {
        browser.origin(headers)?;
    }
    Ok((session.issuer, session.subject, "browser"))
}
// verus-boundary b7ad7ba45d68f413430e014fbd3d23204882eef18624b4fbfb80afdf290d7800 Makes the bearer-authenticated HTTP request and translates the response with org_reply before decoding its JSON.
async fn read_org(a: &App, path: &str, token: &str, membership: bool) -> Result<Value> {
    let reply = a
        .http
        .get(a.org_base.join(path).map_err(|_| ORG_DOWN)?)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| ORG_DOWN)?;
    match policy::org_reply(reply.status().as_u16(), membership) {
        policy::OrgReply::SignIn => Err(ORG_LOGIN),
        policy::OrgReply::NoMembership => Ok(Value::Null),
        policy::OrgReply::Read => reply.json().await.map_err(|_| ORG_DOWN),
        policy::OrgReply::Unavailable => Err(ORG_DOWN),
    }
}
// verus-boundary 2fb7f25e13b87b9d4847918948fd94ddec205f926ec7bc688733f96ec7ca0e40 Fetches the provider's userinfo JSON and requires its subject to match the current user.
async fn verify_userinfo(a: &App, user: &User, token: &str) -> Result<Value> {
    let profile = read_org(a, "/oauth/userinfo", token, false).await?;
    if profile["sub"] != user.subject {
        return Err(BAD);
    }
    Ok(profile)
}

// verus-boundary 4f9fa4b68a2b2da9eb614157fe4dc801c09459e6f16f8913bade918f9034488b Fetches the matching organization's live membership from the provider and decodes its role with known_role.
async fn org_role(a: &App, id: &str, token: &str) -> Result<Option<String>> {
    let row = read_org(a, &format!("/api/v1/orgs/{id}/authorization"), token, true).await?;
    if row.is_null() {
        return Ok(None);
    }
    if row["id"] != id {
        return Err(ORG_DOWN);
    }
    Ok(Some(role(&row)?.into()))
}

// verus-boundary 50b601e001a354091f94f63cff59a12e3e34362ca1249ba7bcd190fd41a76856 Parses the provider introspection URL with trusted_endpoint and posts the OAuth client secret only to the token endpoint's origin.
async fn introspect(a: &App, browser: &Browser, provider: &Provider, token: &str) -> Result<Value> {
    // Send credentials only to the origin that receives this OAuth client's secret.
    let remote = provider
        .introspection_endpoint
        .as_deref()
        .and_then(|value| endpoint(value, true).ok())
        .filter(|url| url.origin() == provider.token_endpoint.origin())
        .ok_or(ORG_DOWN)?;
    let form = [
        ("token", token),
        ("token_type_hint", "access_token"),
        ("client_id", browser.client.as_str()),
        ("client_secret", browser.secret.as_str()),
    ];
    a.http
        .post(remote)
        .form(&form)
        .send()
        .await
        .map_err(|_| ORG_DOWN)?
        .error_for_status()
        .map_err(|_| ORG_DOWN)?
        .json()
        .await
        .map_err(|_| ORG_DOWN)
}

// verus-boundary 13704bc118e26079325f4af0616e0f78aea7e63ec8bd0136fb5eb42630afc675 Checks the headers, signed assertion, provider and delegation using grant_provider and delegation, then supplies fresh HTTP profile and membership facts to grant_administrator.
pub(crate) async fn grant_administrator<'a>(
    a: &'a App,
    h: &HeaderMap,
    org: &str,
) -> Result<(&'a str, String)> {
    if h.contains_key("authorization") {
        return Err(BAD);
    }
    expected(a, h, None, true)?;
    let delegation = valid_token(one(h, DELEGATION_HEADER)?.ok_or(LOGIN)?)?;
    let assertion = a.identity.verify(&a.http, h).await?;
    let (issuer, subject) = verified_grant_administrator(a, org, &assertion, delegation).await?;
    agent_disclosures::authenticated(a, h, issuer, &subject).await?;
    Ok((issuer, subject))
}

// verus-boundary 58c932761238da6769922e60144aa51c999b02d126310fc7efc5cb24fd981bc0 Authenticate a read-only account connection once, reusing its personal profile or checking a registered service delegation.
pub(crate) async fn monitoring_administrator(a: &App, h: &HeaderMap, org: &str) -> Result<String> {
    if h.contains_key("authorization") {
        return Err(BAD);
    }
    expected(a, h, None, true)?;
    let delegation = valid_token(one(h, DELEGATION_HEADER)?.ok_or(LOGIN)?)?;
    let (assertion, profile) = personal::account_connection(a, h, policy::Purpose::Account).await?;
    if let Some((profile, expires)) = profile {
        let subject = assertion["sub"]
            .as_str()
            .filter(|s| permissions::service_account_id(s))
            .ok_or(DENIED)?;
        current_administrator(a, org, subject, delegation, &profile, expires).await?;
        return Ok(subject.to_owned());
    }
    let (_, subject) = verified_grant_administrator(a, org, &assertion, delegation).await?;
    Ok(subject)
}

// verus-boundary 874847fb8b5f412eedd0b6fc244b681c8d94b06dbc6e8d1f7c868a74861d69ad Verifies the delegation and fetches the exact live administrator membership for an already authenticated proxy assertion.
async fn verified_grant_administrator<'a>(
    a: &'a App,
    org: &str,
    assertion: &Value,
    delegation: &str,
) -> Result<(&'a str, String)> {
    let browser = a.browser.as_ref().ok_or(ORG_DOWN)?;
    let subject = assertion["sub"]
        .as_str()
        .filter(|id| permissions::service_account_id(id))
        .ok_or(DENIED)?;
    let provider = browser.provider(&a.http).await?;
    if !policy::grant_provider(
        a.org_base.origin() == provider.token_endpoint.origin(),
        assertion["iss"] == provider.issuer,
    ) {
        return Err(ORG_DOWN);
    }
    let claims = browser
        .keys
        .claims(
            &a.http,
            &provider.jwks_uri,
            &provider.issuer,
            &[&provider.issuer],
            delegation,
            false,
        )
        .await?;
    let trusted_delegation = policy::delegation(
        claims["sub"] == subject,
        claims["token_type"] == "access",
        claims["delegated"] == true,
        claims["scope"] == "account:read",
        claims["delegation_origin"] == "service",
        claims["exp"].as_u64(),
        now(),
    );
    if !trusted_delegation {
        return Err(DENIED);
    }
    let profile = read_org(a, "/api/v1/users/me", delegation, true).await?;
    current_administrator(
        a,
        org,
        subject,
        delegation,
        &profile,
        claims["exp"].as_u64().ok_or(DENIED)?,
    )
    .await?;
    Ok((&provider.issuer, subject.to_owned()))
}

// verus-boundary 785d4ab7555b6eb99470e2d5186b44d941e001927fff30044499db27cccbd629 Fetch the current exact organization membership for a verified delegation and bind the returned identity, role and revocation to the checked profile.
async fn current_administrator(
    a: &App,
    org: &str,
    subject: &str,
    delegation: &str,
    profile: &Value,
    expires: u64,
) -> Result<()> {
    let membership = read_org(
        a,
        &format!("/api/v1/orgs/{org}/members/{subject}/authorization"),
        delegation,
        true,
    )
    .await?;
    // Organization keys can project admin at the organization endpoint itself.
    // Require a personal account and its exact, current membership instead.
    if permissions::decision::grant_administrator(
        policy::unexpired(expires, now()),
        profile["id"] == subject,
        profile["user_type"] == "person",
        profile["is_active"] == true,
        membership["user_id"] == subject,
        membership["role"] == "admin",
        membership.get("revoked_at") == Some(&Value::Null),
    ) {
        Ok(())
    } else {
        Err(DENIED)
    }
}

// verus-boundary e90b2f3c7930b85429f84ff492f0a401269bd0a4950fc687b9cffb46387d1e66 Authenticates a single actor and reuses its signed assertion when checking a personal administrator as an alternative to the paper moderation grant.
pub(crate) async fn paper_policy_reader(a: &App, h: &HeaderMap) -> Result<()> {
    let org = a.organization_id.as_deref().ok_or(ORG_DOWN)?;
    let action = &permissions::MODERATE_PAPERS;
    let actor = publisher_actor(a, h, &Method::GET, action).await?;
    let regular = publisher_permission(a, org, &actor, action).await;
    match &regular {
        Ok((true, _)) => return Ok(()),
        Ok((_, Some(role)))
            if permissions::decision::browser_administrator(
                actor.kind == "browser",
                role == "admin",
            ) =>
        {
            return Ok(())
        }
        _ => (),
    }
    let ordinary_error = regular.err().unwrap_or(DENIED);
    if let (Some(ProxyCredential::Delegated(token)), Some(claims)) =
        (&actor.token, &actor.permission_claims)
    {
        if !h.contains_key("authorization") {
            return match verified_grant_administrator(a, org, claims, token).await {
                Ok(_) => Ok(()),
                Err(strict) if ordinary_error.0 == StatusCode::FORBIDDEN => Err(strict),
                Err(_) => Err(ordinary_error),
            };
        }
    }
    Err(ordinary_error)
}

impl Actor {
    // verus-boundary d1c9da6c44af1a60066a8bd1cf0842b72fc4567ff1a09bcd3925b8bd0ed131c8 Maps the verified principal classification to the permissions API's concrete borrowed role or account identifier.
    pub fn organization_principal<'a>(&'a self, role: &'a str) -> permissions::Principal<'a> {
        match policy::principal(self.kind == "browser", self.kind == "proxy") {
            policy::Principal::Organization => permissions::Principal::OrganizationRole(role),
            policy::Principal::Agent => permissions::Principal::AgentRole(role),
            policy::Principal::Service => {
                permissions::Principal::ServiceAccount(&self.user.subject)
            }
        }
    }

    // verus-boundary 33c34333dc5349958f30b985596f4038cf29930d5f3580b040c81987c5295e7b Fetches the named account over authenticated HTTP and passes the returned identity, owner, purpose and status into service_owner.
    pub(crate) async fn verify_service_account_owner(
        &self,
        a: &App,
        org: &str,
        subject: &str,
    ) -> Result<bool> {
        let token = self.verified_token(a).await?;
        let account = read_org(
            a,
            &format!("/api/v1/admin/service-accounts/{subject}"),
            &token,
            true,
        )
        .await?;
        Ok(policy::service_owner(
            account["id"] == subject,
            account["owner_id"] == org,
            account["purpose"] == "general",
            account["is_active"] == true,
        ))
    }

    // verus-boundary df79288855b0314e38cff47d0f6686fd7083f00412913769d5ceb3b931379acd Loads OIDC discovery and passes its issuer and the organization/token URL origin comparison to registration_issuer.
    pub(crate) async fn verified_account_registration_issuer(a: &App) -> Result<&str> {
        let provider = a
            .browser
            .as_ref()
            .ok_or(ORG_DOWN)?
            .provider(&a.http)
            .await?;
        policy::registration_issuer(
            &provider.issuer,
            a.org_base.origin() == provider.token_endpoint.origin(),
        )
        .ok_or(ORG_DOWN)
    }

    // verus-boundary 096aacc3d1bf36c0098c9d4cf48f217c3e5095a37faf8dfb87e7f74dfcd261cd Queries MongoDB by grant, subject and database expiry, then opens the ciphertext bound to that subject and grant.
    async fn browser_grant(&self, a: &App) -> Result<String> {
        let id = self.grant.as_ref().ok_or(ORG_LOGIN)?;
        let sub = &self.user.subject;
        let row = a
            .store
            .grants()
            .await
            .map_err(|_| ORG_DOWN)?
            .find_one(doc! {"_id":id,"subject":sub,"expiresAt":{"$gt":DateTime::now()}})
            .await
            .map_err(|_| ORG_DOWN)?
            .ok_or(ORG_LOGIN)?;
        a.browser
            .as_ref()
            .and_then(|b| {
                b.open(
                    &format!("grant:{sub}:{id}"),
                    row.get_str("ciphertext").ok()?,
                )
            })
            .ok_or(ORG_LOGIN)
    }

    // verus-boundary c669c4a20b3d5467a9cfcd435d665a2aec65537b3e800875531f032d3ab82e5f Opens the current browser grant and passes live token-introspection fields and current time to introspected.
    pub(crate) async fn introspect_browser_identity(&self, a: &App) -> Result<Value> {
        let browser = a.browser.as_ref().ok_or(LOGIN)?;
        let provider = browser.provider(&a.http).await?;
        let token = self.browser_grant(a).await?;
        let data = introspect(a, browser, provider, &token).await?;
        if !policy::introspected(
            data["active"] == true,
            data["sub"] == self.user.subject,
            data["iss"] == provider.issuer,
            data["token_type"] == "access",
            data["exp"].as_u64(),
            now(),
        ) {
            return Err(ORG_DOWN);
        }
        Ok(data)
    }

    /// Resolve the current person's direct membership, including rejoin time.
    // verus-boundary 01cd5a80d947094091c45c77b71b61d614a3e7d4225497052da3b53b8dc02d62 Read membership authorization evidence with the verified browser token for this exact principal.
    pub(crate) async fn own_membership(&self, a: &App, org: &str) -> Result<Value> {
        let subject = &self.user.subject;
        if !org_id(org) || !org_id(subject) || org == subject {
            return Err(DENIED);
        }
        let token = self.verified_token(a).await?;
        read_org(
            a,
            &format!("/api/v1/orgs/{org}/members/{subject}/authorization"),
            &token,
            true,
        )
        .await
    }

    // verus-boundary 5228ce878a952567ef5c3f9a41cf430823d756f84800de15680a037ff31d1d59 Checks delegated accounts with delegated_profile, loads browser grants when needed, and verifies other token subjects through provider userinfo.
    async fn verified_token(&self, a: &App) -> Result<String> {
        if let Some(ProxyCredential::Delegated(token)) = &self.token {
            let account = read_org(a, "/api/v1/users/me/authorization", token, true).await?;
            if !policy::delegated_profile(
                account["id"] == self.user.subject,
                account["is_active"] == true,
            ) {
                return Err(BAD);
            }
            return Ok(token.clone());
        }
        let token = if let Some(ProxyCredential::Bearer(t)) = &self.token {
            t.clone()
        } else {
            self.browser_grant(a).await?
        };
        verify_userinfo(a, &self.user, &token).await?;
        Ok(token)
    }
    // verus-boundary 51865f2125a37d17b2850ba04077e3abbe5f0a4f9af813dce104da29a5c3616f Parses the organizations API response, validates each identifier and role and serializes the public rows.
    pub async fn organizations(&self, a: &App) -> Result<Vec<Value>> {
        self.organization_rows(a, false).await
    }
    // verus-boundary 60bdf37ebe7ec47413c21f556dd1d6a3e0db2b6a8cb5dbf460a779b938077e7d Decode the verified NyxID organization list and optionally include avatar data for administrator settings.
    pub(crate) async fn organization_rows(&self, a: &App, with_avatar: bool) -> Result<Vec<Value>> {
        let data = read_org(a, "/api/v1/orgs", &self.verified_token(a).await?, false).await?;
        data["orgs"]
            .as_array()
            .ok_or(ORG_DOWN)?
            .iter()
            .map(|r| {
                let name = r["display_name"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .or(r["slug"].as_str())
                    .filter(|v| !v.is_empty() && v.len() <= 1024)
                    .ok_or(ORG_DOWN)?;
                if !r["id"].as_str().is_some_and(org_id) {
                    return Err(ORG_DOWN);
                }
                let mut row = json!({"id":r["id"],"role":role(r)?,"name":name});
                if with_avatar {
                    row["avatarUrl"] = r["avatar_url"].clone();
                }
                Ok(row)
            })
            .collect()
    }
    // verus-boundary b5b313ad904afe0cb70ca3dd6eefd9ed9a0360820399efb65067cf81a5675eb7 Validates org_id, evaluates signed_viewer and otherwise reads the current organizational role from the provider.
    pub async fn role(&self, a: &App, id: &str) -> Result<Option<String>> {
        if !org_id(id) {
            return Ok(None);
        }
        if policy::signed_viewer(
            self.kind == "proxy",
            self.token.is_some(),
            self.user.subject == id,
        ) {
            // A matching signed subject proves access to its organization’s reads.
            // Grant organizational write roles only from a live membership response.
            return Ok(Some("viewer".into()));
        }
        org_role(a, id, &self.verified_token(a).await?).await
    }
}
// verus-boundary 8206219cc9ca8308a8ba673e47b425ea1fe49a0488b6c35b0ce73d80f30fde2a Reads the provider's your_role JSON string and applies known_role to its three supported spellings.
fn role(row: &Value) -> Result<&str> {
    row["your_role"]
        .as_str()
        .filter(|r| policy::known_role(*r == "admin", *r == "member", *r == "viewer"))
        .ok_or(ORG_DOWN)
}

#[cfg(test)]
#[path = "../tests/behavior.rs"]
pub(crate) mod tests;
