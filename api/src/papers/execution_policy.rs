//! Execution decisions for one immutable plan. The worker applies the returned
//! next cursor with its receipt in a single write conditioned on the old cursor.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (if tree { leaf && selected && points } else { active }),
))]
pub(crate) fn executable(
    tree: bool,
    leaf: bool,
    selected: bool,
    points: bool,
    active: bool,
) -> bool {
    if tree {
        leaf && selected && points
    } else {
        active
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (active && executable_stage && (selected is None || selected == Some(true))),
))]
pub(crate) fn admitted(active: bool, executable_stage: bool, selected: Option<bool>) -> bool {
    active && executable_stage && selected.unwrap_or(true)
}

/// A second leaf can link a number, never take over its delivery.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == (sibling && live && same_point && same_target && same_publication && unique_match),
))]
pub(crate) fn share_number(
    sibling: bool,
    live: bool,
    same_point: bool,
    same_target: bool,
    same_publication: bool,
    unique_match: bool,
) -> bool {
    sibling && live && same_point && same_target && same_publication && unique_match
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Step {
    Invalid,
    Pause,
    Complete,
    Reserve(i32),
    Resume(i32),
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Invalid) == (total > 512 || cursor < 0 || cursor != receipts || cursor > total ||
        (intent is Some && (intent != Some(cursor) || cursor == total))),
    (r is Pause) == (total <= 512 && 0 <= cursor <= total && cursor == receipts && intent is None && paused),
    (r is Complete) == (total <= 512 && 0 <= cursor == total && cursor == receipts && intent is None && !paused),
    (r is Reserve) == (total <= 512 && 0 <= cursor < total && cursor == receipts && intent is None && !paused),
    (r is Resume) == (total <= 512 && 0 <= cursor < total && cursor == receipts && intent == Some(cursor)),
    r matches Step::Reserve(next) ==> next == receipts + 1 && next <= total,
    r matches Step::Resume(next) ==> next == receipts + 1 && next <= total,
))]
pub(crate) fn step(
    cursor: i32,
    receipts: i32,
    total: usize,
    intent: Option<i32>,
    paused: bool,
) -> Step {
    if total > 512 || cursor < 0 || cursor != receipts || cursor as usize > total {
        return Step::Invalid;
    }
    if let Some(writing) = intent {
        if writing != cursor || cursor as usize == total {
            return Step::Invalid;
        }
        return Step::Resume(cursor + 1);
    }
    if paused {
        Step::Pause
    } else if cursor as usize == total {
        Step::Complete
    } else {
        Step::Reserve(cursor + 1)
    }
}

/// The item used for a receipt is the unique next member of the reviewed plan.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> 0 <= cursor < items@.len() && next == cursor + 1,
    r matches Some(item) ==> *item == items@[cursor as int],
    r matches Some(item) ==> items@.take(cursor as int).push(*item) =~= items@.take(next as int),
))]
pub(crate) fn pending_item<T>(items: &[T], cursor: i32, next: i32) -> Option<&T> {
    if cursor < 0 || next <= 0 || next - 1 != cursor || cursor as usize >= items.len() {
        return None;
    }
    Some(&items[cursor as usize])
}

/// Only a reviewed creation lacking an existing record may allocate a number.
/// The caller passes the result of checking the stored origin and frozen content.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Draft<T> {
    Skip,
    Reuse(T),
    Insert,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Insert) == (existing is None && committed),
    (r is Skip) == (existing is None && !committed),
    r matches Draft::Reuse(x) ==> existing == Some(x),
    existing is Some ==> r is Reuse,
))]
pub(crate) fn draft<T>(existing: Option<T>, committed: bool) -> Draft<T> {
    match existing {
        Some(issued) => Draft::Reuse(issued),
        None if committed => Draft::Insert,
        None => Draft::Skip,
    }
}

#[cfg(verus_keep_ghost)]
verus! {
    /// Following at most `remaining` edges reaches a known terminal locator.
    pub(crate) open spec fn rooted(parents: Seq<Option<usize>>, node: int, remaining: nat) -> bool
        decreases remaining
    {
        0 <= node < parents.len() && match parents[node] {
            None => true,
            Some(parent) => remaining > 0 && rooted(parents, parent as int, (remaining - 1) as nat),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == rooted(parents@, node as int, remaining as nat),
    decreases remaining,
))]
fn has_terminal(parents: &[Option<usize>], node: usize, remaining: usize) -> bool {
    if node >= parents.len() {
        return false;
    }
    match parents[node] {
        None => true,
        Some(parent) => remaining > 0 && has_terminal(parents, parent, remaining - 1),
    }
}

/// With N locators a path to a terminal uses at most N-1 edges. A missing
/// locator is encoded by N; revisiting a cycle uses up the available edges.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r == rooted(parents@, node as int, parents@.len()),
))]
pub(crate) fn resolves(parents: &[Option<usize>], node: usize) -> bool {
    has_terminal(parents, node, parents.len())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Delivery {
    Done,
    Start,
    Resume,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Done) == (ready || deleted),
    (r is Start) == (!ready && !deleted && queued),
    (r is Resume) == (!ready && !deleted && !queued),
))]
pub(crate) fn delivery(ready: bool, deleted: bool, queued: bool) -> Delivery {
    if ready || deleted {
        Delivery::Done
    } else if queued {
        Delivery::Start
    } else {
        Delivery::Resume
    }
}
