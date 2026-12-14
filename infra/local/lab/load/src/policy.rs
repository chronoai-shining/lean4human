#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// A confirmed business error outranks gaps in the workload generator.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r == 1) == (failed || good < completed),
    (r == 0) == (!failed && planned > 0 && planned == sent && sent == completed && completed == good),
    r <= 2,
))]
pub fn verdict(planned: u64, sent: u64, completed: u64, good: u64, failed: bool) -> u8 {
    if failed || good < completed {
        1
    } else if planned == 0 || planned != sent || sent != completed || completed != good {
        2
    } else {
        0
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r == 1) == (a == 1 || b == 1),
    (r == 0) == (a == 0 && b == 0),
    r <= 2,
))]
pub fn combine(a: u8, b: u8) -> u8 {
    if a == 1 || b == 1 {
        1
    } else if a == 0 && b == 0 {
        0
    } else {
        2
    }
}

/// The experiment owns this problem. No other voter can change the count.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (voted && after > 0 && if prior { after == before } else { after == before + 1 }),
))]
pub fn consistent_vote(before: u64, prior: bool, after: u64, voted: bool) -> bool {
    voted
        && after > 0
        && if prior {
            after == before
        } else {
            after - 1 == before
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r == 0) == (acknowledged > 0 && consistent),
    (r == 1) == (!consistent && (changed || acknowledged > 0)),
    r <= 2,
))]
pub fn audit_status(acknowledged: u64, consistent: bool, changed: bool) -> u8 {
    if consistent && acknowledged > 0 {
        0
    } else if !consistent && (changed || acknowledged > 0) {
        1
    } else {
        2
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == ((slot == 0 || slot == 6) && authenticated),
))]
pub fn vote_slot(slot: u64, authenticated: bool) -> bool {
    authenticated && (slot == 0 || slot == 6)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (same_subject && same_problem && has_cookie),
))]
pub fn renewal(same_subject: bool, same_problem: bool, has_cookie: bool) -> bool {
    same_subject && same_problem && has_cookie
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (lag_ns <= 25000000 && pending < 512),
))]
pub fn capacity(lag_ns: u128, pending: usize) -> bool {
    lag_ns <= 25_000_000 && pending < 512
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (0 < base <= 5000 && 0 < seconds <= 86400),
))]
pub fn within_budget(base: u64, seconds: u64) -> bool {
    base > 0 && base <= 5000 && seconds > 0 && seconds <= 86_400
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (status == 429 || status == 503 || status == 504),
))]
pub fn rejected(status: u16) -> bool {
    matches!(status, 429 | 503 | 504)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (!denial && status == if vote {204u16} else if socket {101u16} else {200u16}),
))]
pub fn expected_body_status(status: u16, vote: bool, socket: bool, denial: bool) -> bool {
    !denial
        && status
            == if vote {
                204
            } else if socket {
                101
            } else {
                200
            }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (valid_epoch && valid_ids && sequence <= 9007199254740991 && length == if sequence < 128 { sequence } else { 128 }),
))]
pub fn receipt(sequence: u64, length: u64, valid_epoch: bool, valid_ids: bool) -> bool {
    valid_epoch && valid_ids && sequence <= 9_007_199_254_740_991 && length == sequence.min(128)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (2 <= connections <= 512 && 1 <= seconds <= 900),
))]
pub fn socket_budget(connections: usize, seconds: u64) -> bool {
    (2..=512).contains(&connections) && (1..=900).contains(&seconds)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (same_epoch && next >= previous),
))]
pub fn receipt_progress(same_epoch: bool, previous: u64, next: u64) -> bool {
    same_epoch && next >= previous
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r == 2) == (lost == 0 && recovered == 0),
    (r == 0) == (1 <= lost <= 3 && lost == recovered),
    r <= 2,
))]
pub fn socket_exit(lost: u32, recovered: u32) -> u8 {
    if lost == 0 && recovered == 0 {
        2
    } else if (1..=3).contains(&lost) && lost == recovered {
        0
    } else {
        1
    }
}
