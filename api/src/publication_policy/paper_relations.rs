//! A derivation is usable only after all its premises have been resolved.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum Premise {
    Missing,
    Cycle,
    Visit,
    Resolved(bool),
}

/// A back edge within the active path is a cycle. An edge to a node already
/// resolved on another path reuses that node's result, including any gaps.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    (r is Missing) == !known,
    (r is Cycle) == (known && active),
    (r is Visit) == (known && !active && (pending is None)),
    (r is Resolved) == (known && !active && (pending is Some)),
    r matches Premise::Resolved(value) ==> pending == Some(value),
))]
pub(crate) fn premise(known: bool, active: bool, pending: Option<bool>) -> Premise {
    if !known {
        Premise::Missing
    } else if active {
        Premise::Cycle
    } else if let Some(value) = pending {
        Premise::Resolved(value)
    } else {
        Premise::Visit
    }
}
