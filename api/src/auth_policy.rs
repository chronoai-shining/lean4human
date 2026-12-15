#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;

#[derive(Clone, Copy)]
pub enum Text {
    State,
    Bearer,
    Organization,
    ConnectSecret,
}

#[cfg(verus_keep_ghost)]
verus! {
    pub open spec fn alpha_digit(c: u8) -> bool {
        48 <= c <= 57 || 65 <= c <= 90 || 97 <= c <= 122
    }
    pub open spec fn valid_byte(form: Text, i: int, c: u8) -> bool {
        match form {
            Text::Bearer => 33 <= c <= 126 && c != 44,
            Text::Organization if i == 0 => alpha_digit(c),
            _ => alpha_digit(c) || c == 45 || c == 95,
        }
    }
    pub open spec fn valid_length(form: Text, n: nat) -> bool {
        match form {
            Text::State => n == 43,
            Text::Bearer => 1 <= n <= 16384,
            Text::Organization => 1 <= n <= 128,
            Text::ConnectSecret => 0 < n,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == valid_byte(form, i as int, c)))]
fn byte_allowed(form: Text, i: usize, c: u8) -> bool {
    let alnum = (48..=57).contains(&c) || (65..=90).contains(&c) || (97..=122).contains(&c);
    match form {
        Text::Bearer => (33..=126).contains(&c) && c != 44,
        Text::Organization if i == 0 => alnum,
        _ => alnum || c == 45 || c == 95,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (valid_length(form, bytes@.len()) && forall|k:int| 0 <= k < bytes@.len()
           ==> valid_byte(form, k, #[trigger] bytes@[k])),
))]
pub fn valid_text(form: Text, bytes: &[u8]) -> bool {
    let n = bytes.len();
    let length = match form {
        Text::State => n == 43,
        Text::Bearer => (1..=16384).contains(&n),
        Text::Organization => (1..=128).contains(&n),
        Text::ConnectSecret => n > 0,
    };
    if !length {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        valid_length(form, bytes@.len()), i <= bytes@.len(), n == bytes@.len(),
        forall|k:int| 0 <= k < i ==> valid_byte(form, k, #[trigger] bytes@[k]),
        decreases bytes@.len()-i,
    ))]
    while i < n {
        if !byte_allowed(form, i, bytes[i]) {
            return false;
        }
        i += 1;
    }
    true
}

pub enum Channel {
    Browser,
    Service,
    Proxy,
    Invalid,
}
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures
    (route is Browser) == (!authorization && !identity && !delegation),
    (route is Service) == (registered && authorization && !identity && !delegation),
    (route is Proxy) == identity,
    (route is Invalid) == (!identity && (authorization || delegation)
        && !(registered && authorization && !delegation)),
))]
pub fn channel(registered: bool, authorization: bool, identity: bool, delegation: bool) -> Channel {
    if identity {
        Channel::Proxy
    } else if registered && authorization && !delegation {
        Channel::Service
    } else if authorization || delegation {
        Channel::Invalid
    } else {
        Channel::Browser
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == ((https || (local && loopback && http)) && !user_info && !suffix.0 && !suffix.1 && trimmed),
))]
pub fn trusted_endpoint(
    https: bool,
    http: bool,
    local: bool,
    loopback: bool,
    user_info: bool,
    suffix: (bool, bool),
    trimmed: bool,
) -> bool {
    (https || (local && loopback && http)) && !user_info && !suffix.0 && !suffix.1 && trimmed
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (1 <= length <= 256 && !forbidden_character),
))]
pub fn identifier(length: usize, forbidden_character: bool) -> bool {
    (1..=256).contains(&length) && !forbidden_character
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (rs256 && (!proxy || jwt_type) && kid != Some(false) && (!proxy || kid.is_some())),
))]
pub fn jwt_header(rs256: bool, proxy: bool, jwt_type: bool, kid: Option<bool>) -> bool {
    rs256 && (!proxy || jwt_type) && kid.unwrap_or(!proxy)
}

#[cfg_attr(verus_keep_ghost, verus_spec(refresh => ensures
    refresh == (age_secs >= 300 || (missing_key && age_secs >= 5)),
))]
pub fn refresh_jwks(age_secs: u64, missing_key: bool) -> bool {
    age_secs >= 300 || (missing_key && age_secs >= 5)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (elapsed.is_none() || (elapsed matches Some(age) && age >= 5)),
))]
pub fn jwks_retry_ready(elapsed: Option<u64>) -> bool {
    match elapsed {
        Some(age) => age >= 5,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (kid != Some(false) && signature != Some(false) && rs256 != Some(false)),
))]
pub fn matching_key(kid: Option<bool>, signature: Option<bool>, rs256: Option<bool>) -> bool {
    kid.unwrap_or(true) && signature.unwrap_or(true) && rs256.unwrap_or(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (audience && !typed && subject && assertion_time
        && (not_before.is_none() || (not_before matches Some(Some(t)) && t < expiry))),
))]
pub fn assertion(
    audience: bool,
    typed: bool,
    subject: bool,
    assertion_time: bool,
    not_before: Option<Option<u64>>,
    expiry: u64,
) -> bool {
    audience
        && !typed
        && subject
        && assertion_time
        && match not_before {
            None => true,
            Some(Some(t)) => t < expiry,
            Some(None) => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (subject && access && delegated && account_read && service_origin
        && (expiry matches Some(t) && t > now)),
))]
pub fn delegation(
    subject: bool,
    access: bool,
    delegated: bool,
    account_read: bool,
    service_origin: bool,
    expiry: Option<u64>,
    now: u64,
) -> bool {
    subject
        && access
        && delegated
        && account_read
        && service_origin
        && match expiry {
            Some(t) => t > now,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (active && subject && issuer && access && (expiry matches Some(t) && t > now)),
))]
pub fn introspected(
    active: bool,
    subject: bool,
    issuer: bool,
    access: bool,
    expiry: Option<u64>,
    now: u64,
) -> bool {
    active
        && subject
        && issuer
        && access
        && match expiry {
            Some(t) => t > now,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (id && org && general && active)))]
pub fn service_owner(id: bool, org: bool, general: bool, active: bool) -> bool {
    id && org && general && active
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (proxy && !has_token && same_subject),
))]
pub fn signed_viewer(proxy: bool, has_token: bool, same_subject: bool) -> bool {
    proxy && !has_token && same_subject
}

pub enum Inventory {
    Ignore,
    Personal,
    Conflict,
}
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures
    (route is Conflict) == ((!id && slug == Some(true)) || (id && personal && slug == Some(false))),
    (route is Personal) == (id && personal && slug != Some(false)),
    (route is Ignore) == ((!id && slug != Some(true)) || (id && !personal)),
))]
pub fn inventory_key(id: bool, slug: Option<bool>, personal: bool) -> Inventory {
    if !id && matches!(slug, Some(true)) || id && personal && matches!(slug, Some(false)) {
        Inventory::Conflict
    } else if id && personal {
        Inventory::Personal
    } else {
        Inventory::Ignore
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (!duplicate && length <= 4096),
))]
pub fn readable_cookie(duplicate: bool, length: usize) -> bool {
    !duplicate && length <= 4096
}

#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures
    count <= existing, existing - count <= 3, existing >= 3 ==> existing - count == 3,
    existing <= 3 ==> count == 0,
))]
pub fn flows_to_clear(existing: usize) -> usize {
    existing.saturating_sub(3)
}

#[cfg_attr(verus_keep_ghost, verus_spec(expiry => ensures
    expiry <= session, expiry as int <= now as int + lifetime.unwrap_or(3600),
    expiry == session || expiry as int == now as int + lifetime.unwrap_or(3600),
))]
pub fn grant_expiry(session: u64, now: u64, lifetime: Option<u64>) -> u64 {
    session.min(now.saturating_add(lifetime.unwrap_or(3600)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (bearer && token_length > 0),
))]
pub fn exchange_token(bearer: bool, token_length: usize) -> bool {
    bearer && token_length > 0
}

pub enum OrgReply {
    Read,
    SignIn,
    NoMembership,
    Unavailable,
}
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Read) == (status == 200), (r is SignIn) == (status == 401),
    (r is NoMembership) == ((status == 403 || status == 404) && membership),
    (r is Unavailable) == (status != 200 && status != 401 && !(membership && (status == 403 || status == 404))),
))]
pub fn org_reply(status: u16, membership: bool) -> OrgReply {
    match status {
        200 => OrgReply::Read,
        401 => OrgReply::SignIn,
        s if (s == 403 || s == 404) && membership => OrgReply::NoMembership,
        _ => OrgReply::Unavailable,
    }
}

pub enum LoginReply<T> {
    Exchange(T),
    Cancelled,
    Failed,
}
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Exchange) == (error.is_none() && code.is_some()),
    r matches LoginReply::Exchange(value) ==> code == Some(value),
    (r is Cancelled) == (error == Some(true)),
    (r is Failed) == (error == Some(false) || (error.is_none() && code.is_none())),
))]
pub fn login_reply<T>(error: Option<bool>, code: Option<T>) -> LoginReply<T> {
    match (error, code) {
        (Some(true), _) => LoginReply::Cancelled,
        (None, Some(code)) => LoginReply::Exchange(code),
        _ => LoginReply::Failed,
    }
}

pub enum Principal {
    Organization,
    Agent,
    Service,
}
#[cfg_attr(verus_keep_ghost, verus_spec(p => ensures
    (p is Organization) == browser, (p is Agent) == (!browser && proxy),
    (p is Service) == (!browser && !proxy),
))]
pub fn principal(browser: bool, proxy: bool) -> Principal {
    if browser {
        Principal::Organization
    } else if proxy {
        Principal::Agent
    } else {
        Principal::Service
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (admin || member || viewer)))]
pub fn known_role(admin: bool, member: bool, viewer: bool) -> bool {
    admin || member || viewer
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (id && active)))]
pub fn delegated_profile(id: bool, active: bool) -> bool {
    id && active
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (same_origin && same_issuer)))]
pub fn grant_provider(same_origin: bool, same_issuer: bool) -> bool {
    same_origin && same_issuer
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (same_slug && same_origin)))]
pub fn catalog_destination(same_slug: bool, same_origin: bool) -> bool {
    same_slug && same_origin
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (same_origin && valid_secret)))]
pub fn hosted_link(same_origin: bool, valid_secret: bool) -> bool {
    same_origin && valid_secret
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (1 <= length <= 255)))]
pub fn login_subject(length: usize) -> bool {
    (1..=255).contains(&length)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (length <= 16384)))]
pub fn identity_token(length: usize) -> bool {
    length <= 16384
}

/// A catalog override requires a distinct registered service. A second issuer
/// needs its own key source, and cannot replace keys for the primary issuer.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (distinct && audience && ((issuer is None && !keys)
        || (issuer == Some(true) && keys))),
))]
pub fn catalog_override(distinct: bool, audience: bool, issuer: Option<bool>, keys: bool) -> bool {
    distinct && audience && matches!((issuer, keys), (None, false) | (Some(true), true))
}

#[derive(Clone, Copy)]
pub enum Purpose {
    Identity,
    Account,
}

/// Unverified routing hints may only select a pinned verifier. Check the
/// signed service again and keep foreign subjects out of account operations.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (selected == signed && (!foreign || (signed && purpose is Identity))),
))]
pub fn catalog_route(selected: bool, signed: bool, foreign: bool, purpose: Purpose) -> bool {
    selected == signed && (!foreign || (signed && matches!(purpose, Purpose::Identity)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(needs => ensures needs == (write && !actor)))]
pub fn needs_login(write: bool, actor: bool) -> bool {
    write && !actor
}

pub enum DeleteScope {
    Registered,
    BrowserOnly,
    MissingCredential,
}
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is BrowserOnly) == (delete && !registered),
    (r is MissingCredential) == (delete && registered && !credential),
    (r is Registered) == (!delete || (registered && credential)),
))]
pub fn proxy_delete(delete: bool, registered: bool, credential: bool) -> DeleteScope {
    if delete && !registered {
        DeleteScope::BrowserOnly
    } else if delete && !credential {
        DeleteScope::MissingCredential
    } else {
        DeleteScope::Registered
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (valid_length(Text::Organization, value.spec_bytes().len()) &&
           forall|k:int| 0 <= k < value.spec_bytes().len() ==> valid_byte(Text::Organization, k, #[trigger] value.spec_bytes()[k])),
))]
pub(crate) fn org_id(value: &str) -> bool {
    valid_text(Text::Organization, value.as_bytes())
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (valid_length(Text::State, value.spec_bytes().len()) &&
           forall|k:int| 0 <= k < value.spec_bytes().len() ==> valid_byte(Text::State, k, #[trigger] value.spec_bytes()[k])),
))]
pub(crate) fn valid_state(value: &str) -> bool {
    valid_text(Text::State, value.as_bytes())
}

pub struct CookieFlags {
    pub prefix: &'static str,
    pub secure: &'static str,
}
#[cfg_attr(verus_keep_ghost, verus_spec(flags => ensures
    flags.prefix@ == if tls {"__Host-chrono-"@} else {"chrono-"@},
    flags.secure@ == if tls {"; Secure"@} else {""@},
))]
pub fn cookie_flags(tls: bool) -> CookieFlags {
    if tls {
        CookieFlags {
            prefix: "__Host-chrono-",
            secure: "; Secure",
        }
    } else {
        CookieFlags {
            prefix: "chrono-",
            secure: "",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(locale => ensures
    registered ==> (requested matches Some(code) ==> locale == code),
    !registered || requested.is_none() ==> locale == default,
))]
pub fn account_language<T>(requested: Option<T>, registered: bool, default: T) -> T {
    match requested {
        Some(code) if registered => code,
        _ => default,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (length >= 12 + 16)))]
pub fn sealed_cookie(length: usize) -> bool {
    length >= 28
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (expiry > now)))]
pub fn unexpired(expiry: u64, now: u64) -> bool {
    expiry > now
}

/// Distinguish an absent optional header from multiple conflicting credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result.is_none() == duplicate, !duplicate ==> result == Some(first),
))]
pub fn optional_header<T>(first: Option<T>, duplicate: bool) -> Option<Option<T>> {
    if duplicate {
        None
    } else {
        Some(first)
    }
}

/// Both halves must be configured before an Origin or a session is consumed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result.is_some() == (service.is_some() && browser.is_some() && hosted),
    result matches Some((s, b)) ==> service == Some(s) && browser == Some(b),
))]
pub fn setup_binding<S, B>(service: Option<S>, browser: Option<B>, hosted: bool) -> Option<(S, B)> {
    match (service, browser) {
        (Some(service), Some(browser)) if hosted => Some((service, browser)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (subject@ == requested@),
))]
pub fn setup_subject(subject: &String, requested: &String) -> bool {
    String::eq(subject, requested)
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    selected.is_some() == same_origin, same_origin ==> selected == Some(issuer),
))]
pub fn registration_issuer(issuer: &str, same_origin: bool) -> Option<&str> {
    if same_origin {
        Some(issuer)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result.is_some() == (candidate matches Some(lang) && lang.len() < 24),
    result.is_some() ==> result == candidate,
))]
pub fn flow_language(candidate: Option<&str>) -> Option<&str> {
    match candidate {
        Some(lang) if lang.len() < 24 => Some(lang),
        _ => None,
    }
}

/// Return a prefix of at most 120 Unicode scalar values, even for multibyte names.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result@ == value@.take(if value@.len() <= 120 { value@.len() as int } else { 120 }),
))]
pub fn display_chars(value: &str) -> Vec<char> {
    let mut chars = value.chars();
    let mut output = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant output@.len() <= 120, output@.len() <= value@.len(),
            output@ == value@.take(output@.len() as int),
            chars@ == (output@.len() as int, value@),
        decreases 120 - output@.len(),
    ))]
    while output.len() < 120 {
        match chars.next() {
            Some(c) => output.push(c),
            None => return output,
        }
    }
    output
}

pub enum ReplayStream {
    Registered,
    Personal,
    Rejected,
}

/// Registered services bind to the configured audience; personal connections use the
/// portal origin and carry NyxID service-account identifiers for both service and subject.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures
    (route is Registered) == (registered && configured_audience),
    (route is Personal) == (!registered && personal_audience && service_id && subject_id),
    (route is Rejected) == (!(registered && configured_audience)
        && !(!registered && personal_audience && service_id && subject_id)),
))]
pub fn replay_stream(
    registered: bool,
    configured_audience: bool,
    personal_audience: bool,
    service_id: bool,
    subject_id: bool,
) -> ReplayStream {
    if registered && configured_audience {
        ReplayStream::Registered
    } else if !registered && personal_audience && service_id && subject_id {
        ReplayStream::Personal
    } else {
        ReplayStream::Rejected
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (!bearer && !assertion),
))]
pub fn cookie_session_allowed(bearer: bool, assertion: bool) -> bool {
    !bearer && !assertion
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (if proxy { !service_account } else { !agent_only }),
))]
pub fn paper_account(proxy: bool, service_account: bool, agent_only: bool) -> bool {
    if proxy {
        !service_account
    } else {
        !agent_only
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plain => ensures
    plain == (alpha_digit(c) || c == 45 || c == 95 || c == 46 || c == 33 ||
              c == 126 || c == 42 || c == 39 || c == 40 || c == 41),
))]
pub fn literal_subject_byte(c: u8) -> bool {
    (48..=57).contains(&c)
        || (65..=90).contains(&c)
        || (97..=122).contains(&c)
        || matches!(c, 45 | 95 | 46 | 33 | 126 | 42 | 39 | 40 | 41)
}

/// Normalized fields from NyxID's live personal-connection record.
pub struct PersonalConnection {
    pub identity: bool,
    pub slug: bool,
    pub personal: bool,
    pub active: bool,
    pub custom: bool,
    pub catalog_id: bool,
    pub catalog_slug: bool,
    pub node_id: bool,
    pub node_binding: bool,
    pub endpoint: bool,
    pub jwt: bool,
    pub audience: bool,
    pub delegates: bool,
    pub scope: bool,
    pub forward_disabled: bool,
    pub no_auth: bool,
    pub no_credential: bool,
    pub no_api_key: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (
    c.identity && c.slug && c.personal && c.active && c.custom && !c.catalog_id && !c.catalog_slug
    && !c.node_id && !c.node_binding && c.endpoint && c.jwt && c.audience && c.delegates && c.scope
    && c.forward_disabled && c.no_auth && c.no_credential && c.no_api_key),
))]
pub fn personal_connection(c: PersonalConnection) -> bool {
    c.identity
        && c.slug
        && c.personal
        && c.active
        && c.custom
        && !c.catalog_id
        && !c.catalog_slug
        && !c.node_id
        && !c.node_binding
        && c.endpoint
        && c.jwt
        && c.audience
        && c.delegates
        && c.scope
        && c.forward_disabled
        && c.no_auth
        && c.no_credential
        && c.no_api_key
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (issued as int <= now as int + 5
    && now < expires && issued < expires && expires as int <= issued as int + 300),
))]
pub fn personal_token_time(issued: u64, expires: u64, now: u64) -> bool {
    issued <= now.saturating_add(5) && expires > now && issued < expires && expires - issued <= 300
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (audience && !service_account && live_delegation && timely)))]
pub fn personal_token(
    audience: bool,
    service_account: bool,
    live_delegation: bool,
    timely: bool,
) -> bool {
    audience && !service_account && live_delegation && timely
}
