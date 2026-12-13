//! Limits and decisions for private paper revisions.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (requested && !paused),
))]
pub(crate) fn tree_access(paused: bool, requested: bool) -> bool {
    requested && !paused
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (count <= 32768 && bytes <= 33554432),
))]
pub(crate) fn graph_fits(count: i64, bytes: i64) -> bool {
    count <= 32768 && bytes <= 33554432
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (count > 0 && count <= 128),
))]
pub(crate) fn batch_size(count: usize) -> bool {
    count > 0 && count <= 128
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (bytes <= 65536),
))]
pub(crate) fn point_size(bytes: usize) -> bool {
    bytes <= 65536
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (count <= 512 && bytes <= 1048576),
))]
pub(crate) fn leaf_fits(count: usize, bytes: usize) -> bool {
    count <= 512 && bytes <= 1048576
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (first > 0 && first <= last && parent_first <= first && last <= parent_last),
))]
pub(crate) fn in_range(first: u32, last: u32, parent_first: u32, parent_last: u32) -> bool {
    first > 0 && first <= last && parent_first <= first && last <= parent_last
}

/// Traverse from the designated root only. Accept each node once, then require
/// an exact count so even a disconnected cycle cannot escape validation.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (first_visit && depth <= 32 && fanout <= 256),
))]
pub(crate) fn visit(first_visit: bool, depth: usize, fanout: usize) -> bool {
    first_visit && fanout <= 256 && depth <= 32
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (declared > 0 && declared == visited && declared <= 2048),
))]
pub(crate) fn complete(declared: usize, visited: usize) -> bool {
    declared > 0 && declared <= 2048 && declared == visited
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (text || source || points || children),
))]
pub(crate) fn has_material(text: bool, source: bool, points: bool, children: bool) -> bool {
    text || source || points || children
}

/// A parent reviews the boundaries between children even if its pages match a leaf.
#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures
    ok == (has_source && child_count == 0),
))]
pub(crate) fn external_leaf(has_source: bool, child_count: usize) -> bool {
    has_source && child_count == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures
    r is Some <==> expected == current && 0 <= current < i64::MAX,
    r matches Some(next) ==> next == current + 1,
))]
pub(crate) fn next_revision(expected: i64, current: i64) -> Option<i64> {
    if expected != current || current < 0 {
        None
    } else {
        current.checked_add(1)
    }
}
