#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(ok =>
    ensures ok == (published && listed && consent)
))]
pub fn visible(published: bool, listed: bool, consent: bool) -> bool {
    published && listed && consent
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed == (published && opted_in)
))]
pub fn discoverable(published: bool, opted_in: bool) -> bool {
    published && opted_in
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok =>
    ensures ok == (name <= 256 && subject <= 320 && !invalid)
))]
pub fn valid_filters(name: usize, subject: usize, invalid: bool) -> bool {
    name <= 256 && subject <= 320 && !invalid
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures
        (offset as int + (limit as int) < total) ==> next == Some((offset + limit) as u64),
        (offset as int + limit as int >= total) ==> next.is_none()
))]
pub fn next_page(offset: u64, limit: u64, total: u64) -> Option<u64> {
    match offset.checked_add(limit) {
        Some(end) if end < total => Some(end),
        _ => None,
    }
}
