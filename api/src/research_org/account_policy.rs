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

#[cfg_attr(verus_keep_ghost, verus_spec(output => ensures
    output.0 == (published && listed),
    output.1 == (published && discoverable),
))]
pub fn visibility(published: bool, listed: bool, discoverable: bool) -> (bool, bool) {
    (published && listed, published && discoverable)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (length <= 500 && !unsafe_chars),
))]
pub fn description_allowed(length: usize, unsafe_chars: bool) -> bool {
    length <= 500 && !unsafe_chars
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (0 < bytes <= 2048 && !unsafe_chars && valid_https && clean_authority),
))]
pub fn link_allowed(
    bytes: usize,
    unsafe_chars: bool,
    valid_https: bool,
    clean_authority: bool,
) -> bool {
    bytes > 0 && bytes <= 2048 && !unsafe_chars && valid_https && clean_authority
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
