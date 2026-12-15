#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// An identity-only flow never grants delegated access. Without a shorter
/// provider lifetime, limit the local delegation to eight hours.
#[cfg_attr(verus_keep_ghost, verus_spec(ttl => ensures
    ttl <= 28800,
    !delegate ==> ttl == 0,
    delegate ==> ttl == match expires_in {
        Some(seconds) if seconds < 28800 => seconds,
        _ => 28800u64,
    },
))]
pub fn grant_lifetime(delegate: bool, expires_in: Option<u64>) -> u64 {
    if !delegate {
        return 0;
    }
    match expires_in {
        Some(seconds) if seconds < 28_800 => seconds,
        _ => 28_800,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (delegate && renew),
))]
pub fn renewal_consent(delegate: bool, renew: bool) -> bool {
    delegate && renew
}

/// Never infer a refresh lifetime from an access token or from a missing TTL.
#[cfg_attr(verus_keep_ghost, verus_spec(ttl => ensures
    ttl <= 15897600,
    ttl == match expires_in {
        Some(s) if consent && valid && access_ttl > 0 && access_ttl < s <= 15897600 => s,
        _ => 0u64,
    },
))]
pub fn refresh_lifetime(
    consent: bool,
    valid: bool,
    access_ttl: u64,
    expires_in: Option<u64>,
) -> u64 {
    match expires_in {
        Some(s) if consent && valid && access_ttl > 0 && access_ttl < s && s <= 15_897_600 => s,
        _ => 0,
    }
}

#[derive(Clone, Copy)]
pub enum GrantAction {
    Use,
    Recheck,
    Refresh,
    Expired,
    Suspended,
    Claimed,
}

/// A claimed refresh is spent even if the process died before receiving a reply.
/// A revocation can be cleared only by checking a still valid access token.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    (action is Claimed) == claimed,
    (action is Suspended) == (!claimed && recheck && access <= now),
    (action is Recheck) == (!claimed && recheck && now < access),
    (action is Use) == (!claimed && !recheck && now < access),
    (action is Refresh) == (!claimed && !recheck && access <= now && now < refresh),
    (action is Expired) == (!claimed && !recheck && access <= now && refresh <= now),
))]
pub fn grant_action(
    now: u64,
    access: u64,
    refresh: u64,
    recheck: bool,
    claimed: bool,
) -> GrantAction {
    if claimed {
        GrantAction::Claimed
    } else if recheck {
        if now < access {
            GrantAction::Recheck
        } else {
            GrantAction::Suspended
        }
    } else if now < access {
        GrantAction::Use
    } else if now < refresh {
        GrantAction::Refresh
    } else {
        GrantAction::Expired
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures
    status == match action {
        GrantAction::Use => if renewable { "renewable" } else { "temporary" },
        GrantAction::Refresh => "renewable",
        GrantAction::Expired => "expired",
        _ => "unavailable",
    },
))]
pub fn delegation_status(action: GrantAction, renewable: bool) -> &'static str {
    match action {
        GrantAction::Use if !renewable => "temporary",
        GrantAction::Use | GrantAction::Refresh => "renewable",
        GrantAction::Expired => "expired",
        _ => "unavailable",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (changed && same_account && live),
))]
pub fn valid_rotation(changed: bool, same_account: bool, live: bool) -> bool {
    changed && same_account && live
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (matched == 1),))]
pub fn version_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (app_signature && revoked && sender != 0),
))]
pub fn revocation(app_signature: bool, revoked: bool, sender: u64) -> bool {
    app_signature && revoked && sender != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures
    (outcome == Some(true)) == (status == 200),
    (outcome == Some(false)) == (status == 404),
    outcome.is_none() == (status != 200 && status != 404),
))]
pub fn token_check(status: u16) -> Option<bool> {
    match status {
        200 => Some(true),
        404 => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub enum Callback<'a> {
    Exchange(&'a str),
    Cancelled,
    Failed,
}

/// The caller has already consumed a state belonging to the browser session.
/// A provider error and a code together are inconsistent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result is Exchange) == (provider_denial.is_none() &&
        (code matches Some(c) && 0 < c.len() <= 2048)),
    (result is Cancelled) == (provider_denial == Some(true) && code.is_none()),
    result matches Callback::Exchange(sent) ==> code matches Some(original) && sent@ == original@,
))]
pub fn callback<'a>(provider_denial: Option<bool>, code: Option<&'a str>) -> Callback<'a> {
    match (provider_denial, code) {
        (None, Some(c)) if matches!(c.len(), 1..=2048) => Callback::Exchange(c),
        (Some(true), None) => Callback::Cancelled,
        _ => Callback::Failed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (id > 0 && 0 < login.len() <= 255 && forall|i:int|
        0 <= i < login.len() ==> ({
            let b = #[trigger] login@[i];
            48 <= b <= 57 || 65 <= b <= 90 || 97 <= b <= 122 || b == 45 || b == 95
        })),
))]
pub fn verified_identity(id: u64, login: &[u8]) -> bool {
    if id == 0 || login.is_empty() || login.len() > 255 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= login.len(), forall|j:int| 0 <= j < i ==> ({
            let b = #[trigger] login@[j];
            48 <= b <= 57 || 65 <= b <= 90 || 97 <= b <= 122 || b == 45 || b == 95
        }),
        decreases login.len() - i,
    ))]
    while i < login.len() {
        let b = login[i];
        if !matches!(b, 48..=57 | 65..=90 | 97..=122 | 45 | 95) {
            return false;
        }
        i += 1;
    }
    true
}

/// GitHub's OAuth exchange must return a nonempty printable ASCII bearer token.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (bearer && token@.len() > 0 && forall|i:int| 0 <= i < token@.len() ==>
        33 <= #[trigger] token@[i] <= 126),
))]
pub fn oauth_token(bearer: bool, token: &[u8]) -> bool {
    if !bearer || token.is_empty() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= token.len(),
        forall|j:int| 0 <= j < i ==> 33 <= #[trigger] token@[j] <= 126, decreases token.len() - i))]
    while i < token.len() {
        if !(33..=126).contains(&token[i]) {
            return false;
        }
        i += 1;
    }
    true
}

/// Distinguish a disabled OAuth integration from a partially supplied credential pair.
#[derive(Clone, Copy)]
pub enum Credentials {
    Disabled,
    Enabled,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    (result is Disabled) == (client.is_none() && secret.is_none()),
    (result is Enabled) == (client == Some(true) && secret == Some(true)),
))]
pub fn credentials(client: Option<bool>, secret: Option<bool>) -> Credentials {
    match (client, secret) {
        (None, None) => Credentials::Disabled,
        (Some(true), Some(true)) => Credentials::Enabled,
        _ => Credentials::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == match status { None => "linked", Some(409u16) => "conflict", Some(503u16) => "unavailable", _ => "failed" },
))]
pub fn binding_result(status: Option<u16>) -> &'static str {
    match status {
        None => "linked",
        Some(409) => "conflict",
        Some(503) => "unavailable",
        _ => "failed",
    }
}
