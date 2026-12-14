#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (same_person && active && known_role && (!managing || admin)),
))]
pub fn allowed(
    same_person: bool,
    active: bool,
    known_role: bool,
    managing: bool,
    admin: bool,
) -> bool {
    same_person && active && known_role && (!managing || admin)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (same_membership && same_join && same_binding && same_github),
))]
pub fn continuous(
    same_membership: bool,
    same_join: bool,
    same_binding: bool,
    same_github: bool,
) -> bool {
    same_membership && same_join && same_binding && same_github
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (!share || (selected && !revoke)),
))]
pub fn valid_selection(selected: bool, share: bool, revoke: bool) -> bool {
    !share || (selected && !revoke)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures ok == (published || !listed)))]
pub fn valid_profile(published: bool, listed: bool) -> bool {
    published || !listed
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    next.is_some() == (0 <= observed < i64::MAX && observed == expected),
    next matches Some(n) ==> n == observed + 1,
))]
pub fn next_version(observed: i64, expected: i64) -> Option<i64> {
    if observed >= 0 && observed == expected {
        observed.checked_add(1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (previous && !withdrawn),
))]
pub fn retain_disclosure(previous: bool, withdrawn: bool) -> bool {
    previous && !withdrawn
}
