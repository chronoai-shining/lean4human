//! Decisions for paper review tickets, capacity and account credit.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const REDUNDANT_SEATS: i32 = 1;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const REFEREES_REQUIRED: i32 = 1;

/// Reject timestamps whose two-hour deadline cannot be stored in a BSON date.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> issued_ms as int + 7_200_000 <= i64::MAX,
    r matches Some(deadline) ==> deadline == issued_ms as int + 7_200_000,
))]
pub(crate) fn expires_at(issued_ms: i64) -> Option<i64> {
    issued_ms.checked_add(7_200_000)
}

/// Reclaiming a legacy invitation occupies a seat without introducing a debit.
#[cfg_attr(verus_keep_ghost, verus_spec(terms => ensures
    terms.0 == (claimed == Some(true)),
    terms.1 == (if penalty == Some(1i32) { 1u8 } else { 0u8 }),
))]
pub(crate) fn ticket_terms(claimed: Option<bool>, penalty: Option<i32>) -> (bool, u8) {
    (
        matches!(claimed, Some(true)),
        if matches!(penalty, Some(1)) { 1 } else { 0 },
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const DISPATCH_PAGE_SIZE: i64 = 20;

/// An empty source still supplied a measurement. Only a double outage hides the summary.
#[cfg_attr(verus_keep_ghost, verus_spec(show => ensures show == (recent || workload)))]
pub(crate) fn review_activity_available(recent: bool, workload: bool) -> bool {
    recent || workload
}

/// One-based pages over the current deadline order. MongoDB's skip is signed.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> page > 0,
    r matches Some(skip) ==> skip == (page as int - 1) * 20 && skip >= 0,
))]
pub(crate) fn dispatch_offset(page: u32) -> Option<i64> {
    if page == 0 {
        return None;
    }
    Some((page as i64 - 1) * DISPATCH_PAGE_SIZE)
}

/// The DB filters eligible rows before random sampling. Recompute their capacity
/// from the stored inputs for the reservation that the actor will actually use.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (if adjudicating { 2int } else { threshold as int - approvals as int + 1 }) - claimed as int,
))]
pub(crate) fn remaining(adjudicating: bool, threshold: i32, approvals: i32, claimed: i32) -> i64 {
    let required = if adjudicating {
        REFEREES_REQUIRED as i64
    } else {
        (threshold as i64) - (approvals as i64)
    };
    required + (REDUNDANT_SEATS as i64) - (claimed as i64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r <==> reserved as int + 1 <= available as int,
))]
pub(crate) fn can_reserve(available: usize, reserved: usize) -> bool {
    reserved < available
}

/// Some(n) removes this exact expired ticket and adds n to the timeout count.
/// A missing ticket, including one already removed, produces no update.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> (deadline matches Some(d) && d <= now),
    r == Some(1i64) <==> (marked && (deadline matches Some(d) && d <= now)),
    r == Some(0i64) <==> (!marked && (deadline matches Some(d) && d <= now)),
))]
pub(crate) fn collect_timeout(deadline: Option<i64>, marked: bool, now: i64) -> Option<i64> {
    match deadline {
        Some(d) if d <= now => Some(if marked { 1 } else { 0 }),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> earned >= 0 && missed >= 0,
    r matches Some(balance) ==> balance == earned as int - missed as int,
    earned >= 0 && missed > earned ==> (r matches Some(balance) && balance < 0),
))]
pub(crate) fn balance(earned: i64, missed: i64) -> Option<i64> {
    if earned < 0 || missed < 0 {
        return None;
    }
    Some(earned - missed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Standing {
    Normal,
    Downgraded,
    Banned,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == 0 <==> standing is Banned,
    r == 2 <==> standing is Normal && credits >= 3,
    r == 1 <==> standing is Downgraded || (standing is Normal && credits < 3),
))]
pub(crate) fn submission_limit(standing: Standing, credits: i64) -> i32 {
    match standing {
        Standing::Normal if credits >= 3 => 2,
        Standing::Normal | Standing::Downgraded => 1,
        Standing::Banned => 0,
    }
}

// The storage adapter applies Some(delta) by matching this ticket's exact id,
// atomically removing it and incrementing its owner's counter. Its next snapshot
// therefore contains None for that id. Check composition at arbitrary timestamps.
#[cfg(verus_keep_ghost)]
verus! {
    fn atomic_timeout_and_replay(deadline: i64, first: i64, retry: i64, marked: bool) -> (result: (Option<i64>, Option<i64>))
        requires deadline <= first,
        ensures result.0 == Some(if marked { 1i64 } else { 0i64 }), result.1.is_none(),
    {
        let change = collect_timeout(Some(deadline), marked, first);
        assert(change == Some(if marked { 1i64 } else { 0i64 }));
        let replay = collect_timeout(None, marked, retry);
        assert(replay is None);
        (change, replay)
    }

    fn early_cancellation_and_replay(deadline: i64, close: i64, later: i64, marked: bool) -> (result: (Option<i64>, Option<i64>))
        requires close < deadline,
        ensures result.0.is_none(), result.1.is_none(),
    {
        let due_at_close = collect_timeout(Some(deadline), marked, close);
        assert(due_at_close is None);
        // The cancellation predicate removes this live ticket.
        let replay = collect_timeout(None, marked, later);
        assert(replay is None);
        (due_at_close, replay)
    }
}
