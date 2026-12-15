//! Decisions for a single fixed source, independent of the original submission.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(k => ensures
    0 <= k < 98304,
    field < 6 ==> field as int * 16384 <= k < (field as int + 1) * 16384,
    field < 6 ==> k as int == field as int * 16384 + (hash as int % 16384),
))]
pub(crate) fn bucket(field: u8, hash: u16) -> i32 {
    (field % 6) as i32 * 16384 + (hash % 16384) as i32
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == ((round && digest && !tree && !revision) ||
        (!round && !digest && tree && revision && positive)),
))]
pub(crate) fn target(
    round: bool,
    digest: bool,
    tree: bool,
    revision: bool,
    positive: bool,
) -> bool {
    (round && digest && !tree && !revision) || (!round && !digest && tree && revision && positive)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (owner && same_source && same_work && live && !withdrawn),
))]
pub(crate) fn publish(
    owner: bool,
    same_source: bool,
    same_work: bool,
    live: bool,
    withdrawn: bool,
) -> bool {
    owner && same_source && same_work && live && !withdrawn
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (withdraw != metadata && !(clear && (withdraw || supplied_doi))),
))]
pub(crate) fn operation(withdraw: bool, metadata: bool, clear: bool, supplied_doi: bool) -> bool {
    withdraw != metadata && !(clear && (withdraw || supplied_doi))
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    next.is_some() <==> (expected == current && 0 <= current < i64::MAX && (!withdraw || active)),
    next matches Some(n) ==> n as int == current as int + 1,
))]
pub(crate) fn next_version(
    expected: i64,
    current: i64,
    withdraw: bool,
    active: bool,
) -> Option<i64> {
    if expected != current || current < 0 || (withdraw && !active) {
        return None;
    }
    current.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (same_owner && same_payload),
))]
pub(crate) fn replay(same_owner: bool, same_payload: bool) -> bool {
    same_owner && same_payload
}

// A proposal on a private record has no authority over the shared number.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result.0 == (clear && registrant),
    result.1 == (!clear && public && supplied && (!occupied || (registrant && !same))),
    result.2 == (!clear && public && supplied && occupied && !same && !registrant),
    !(result.0 && result.1),
    !public ==> !result.1 && !result.2,
))]
pub(crate) fn registration(
    public: bool,
    supplied: bool,
    clear: bool,
    occupied: bool,
    same: bool,
    registrant: bool,
) -> (bool, bool, bool) {
    (
        clear && registrant,
        !clear && public && supplied && (!occupied || (registrant && !same)),
        !clear && public && supplied && occupied && !same && !registrant,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (recorded && matches_current),
))]
pub(crate) fn display_doi(recorded: bool, matches_current: bool) -> bool {
    recorded && matches_current
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (length == 10 && canonical && valid_calendar && !year_zero),
))]
pub(crate) fn date(length: usize, canonical: bool, valid_calendar: bool, year_zero: bool) -> bool {
    length == 10 && canonical && valid_calendar && !year_zero
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (!both || !reversed),
))]
pub(crate) fn chronology(both: bool, reversed: bool) -> bool {
    !both || !reversed
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (valid && unique && allowed),
))]
pub(crate) fn term(valid: bool, unique: bool, allowed: bool) -> bool {
    valid && unique && allowed
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    next.is_some() <==> (state < 11 && digit < 10),
    next matches Some(v) ==> v < 11 && v as int == ((state as int + digit as int) * 2) % 11,
))]
pub(crate) fn orcid_step(state: u8, digit: u8) -> Option<u8> {
    if state < 11 && digit < 10 {
        Some(((state + digit) * 2) % 11)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    valid == (state < 11 && check <= 10 && check as int == (12 - state as int) % 11),
))]
pub(crate) fn orcid_check(state: u8, check: u8) -> bool {
    state < 11 && check <= 10 && check == (12 - state) % 11
}
