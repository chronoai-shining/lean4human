#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// An ObjectId identifies a whole UTC second. Do not apportion boundary seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (bound && shared && start <= at && at + 1000 <= confirmed
        && (end.is_none() || at + 1000 <= end.unwrap())),
))]
pub fn covers(
    bound: bool,
    shared: bool,
    start: i64,
    end: Option<i64>,
    confirmed: i64,
    at: i64,
) -> bool {
    if !bound || !shared || at < start || at > i64::MAX - 1000 {
        return false;
    }
    let limit = at + 1000;
    limit <= confirmed
        && match end {
            Some(t) => limit <= t,
            None => true,
        }
}

/// None requires rebuilding from durable sources, Some(0) is a duplicate window.
#[cfg_attr(verus_keep_ghost, verus_spec(n => ensures
    n.is_some() == (same_epoch && before <= sequence && sequence - before <= len),
    n.is_some() ==> n.unwrap() == sequence - before,
))]
pub fn suffix(same_epoch: bool, before: u64, sequence: u64, len: usize) -> Option<usize> {
    if !same_epoch || before > sequence || sequence - before > len as u64 {
        None
    } else {
        Some((sequence - before) as usize)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result.is_some() == (first.is_some() && !more),
    result.is_some() ==> result == first,
))]
pub fn unique<T>(first: Option<T>, more: bool) -> Option<T> {
    if more {
        None
    } else {
        first
    }
}
