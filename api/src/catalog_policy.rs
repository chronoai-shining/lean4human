//! Decisions for public catalog queries, contributor history and voting.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]
#[path = "catalog_policy/portal.rs"]
pub(crate) mod portal;

use std::cmp::Ordering;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Four public feeds share notifications. Three also publish a shared snapshot.
#[cfg_attr(
    not(verus_keep_ghost),
    derive(
        Clone,
        Copy,
        Debug,
        serde::Deserialize,
        Eq,
        Hash,
        PartialEq,
        serde::Serialize
    )
)]
pub(crate) enum FeedKind {
    Hot,
    Honors,
    Ledger,
    Taxonomy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(shared => ensures
    shared == (kind is Hot || kind is Honors || kind is Ledger),
    !shared == (kind is Taxonomy),
))]
pub(crate) fn shared_stats_payload(kind: FeedKind) -> bool {
    !matches!(kind, FeedKind::Taxonomy)
}

#[derive(Clone, Copy)]
pub(crate) enum PublicCatalogChange {
    Membership,
    Metadata,
    Verdict,
}

/// Membership changes affect all catalog views. Metadata affects presentation and
/// classification. A verdict changes open membership and the ledger's counts.
#[cfg_attr(verus_keep_ghost, verus_spec(affected => ensures
    affected == ((kind is Hot)
        || ((kind is Ledger) && !(change is Metadata))
        || ((kind is Taxonomy) && !(change is Verdict))),
))]
pub(crate) fn catalog_change_affects(change: PublicCatalogChange, kind: FeedKind) -> bool {
    match kind {
        FeedKind::Hot => true,
        FeedKind::Ledger => !matches!(change, PublicCatalogChange::Metadata),
        FeedKind::Taxonomy => !matches!(change, PublicCatalogChange::Verdict),
        FeedKind::Honors => false,
    }
}

/// A live reader advances only when a producer observes a newer committed window.
#[cfg_attr(verus_keep_ghost, verus_spec(advance =>
    ensures advance <==> previous.is_none() || (previous matches Some(old) && old < window),
))]
pub fn advances_window(previous: Option<i64>, window: i64) -> bool {
    match previous {
        Some(last) => window > last,
        None => true,
    }
}

pub struct FilterState {
    pub valid_key: bool,
    pub legacy_alias_seen: bool,
    pub legacy_parameter: bool,
    pub has_keys: bool,
    pub duplicate: bool,
    pub selects_all: bool,
    pub already_all: bool,
}

pub enum FilterAction {
    Append,
    Keep,
    Reject,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures
        (action matches FilterAction::Keep) <==> s.valid_key && !s.legacy_alias_seen
            && !(s.legacy_parameter && s.has_keys) && s.duplicate,
        (action matches FilterAction::Append) <==> s.valid_key && !s.legacy_alias_seen
            && !(s.legacy_parameter && s.has_keys) && !s.duplicate
            && !(s.has_keys && (s.selects_all || s.already_all)),
        (action matches FilterAction::Reject) <==> !s.valid_key || s.legacy_alias_seen
            || (s.legacy_parameter && s.has_keys) || (!s.duplicate && s.has_keys && (s.selects_all || s.already_all)),
))]
pub fn system_filter(s: FilterState) -> FilterAction {
    if !s.valid_key || s.legacy_alias_seen || s.legacy_parameter && s.has_keys {
        FilterAction::Reject
    } else if s.duplicate {
        FilterAction::Keep
    } else if s.has_keys && (s.selects_all || s.already_all) {
        FilterAction::Reject
    } else {
        FilterAction::Append
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures accepted <==> room && bytes > 0 && !control && (bytes <= byte_limit || chars <= legacy_limit),
))]
pub fn editorial_key(
    room: bool,
    bytes: usize,
    chars: usize,
    control: bool,
    byte_limit: usize,
    legacy_limit: usize,
) -> bool {
    room && bytes != 0 && (bytes <= byte_limit || chars <= legacy_limit) && !control
}

#[cfg_attr(verus_keep_ghost, verus_spec(applies =>
    ensures applies <==> !typed_system && !explicit_status,
))]
pub fn default_unproved(typed_system: bool, explicit_status: bool) -> bool {
    !typed_system && !explicit_status
}

pub enum Direction {
    Initial,
    Older,
    Newer,
}

#[cfg_attr(verus_keep_ghost, verus_spec(direction =>
    ensures
        direction.is_none() <==> after && before,
        (direction matches Some(Direction::Initial)) <==> !after && !before,
        (direction matches Some(Direction::Older)) <==> !after && before,
        (direction matches Some(Direction::Newer)) <==> after && !before,
))]
pub fn direction(after: bool, before: bool) -> Option<Direction> {
    match (after, before) {
        (false, false) => Some(Direction::Initial),
        (false, true) => Some(Direction::Older),
        (true, false) => Some(Direction::Newer),
        (true, true) => None,
    }
}

pub struct Cursors {
    pub older: bool,
    pub newer: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(c =>
    ensures
        c.older <==> nonempty && (more || (dir matches Direction::Newer)),
        c.newer <==> nonempty && ((dir matches Direction::Older) || ((dir matches Direction::Newer) && more)),
))]
pub fn page_cursors(dir: &Direction, nonempty: bool, more: bool) -> Cursors {
    Cursors {
        older: nonempty && (more || matches!(dir, Direction::Newer)),
        newer: nonempty
            && match dir {
                Direction::Initial => false,
                Direction::Older => true,
                Direction::Newer => more,
            },
    }
}

pub enum VoterView {
    Account,
    Anonymous,
    AuthenticationError,
}

#[cfg_attr(verus_keep_ghost, verus_spec(view =>
    ensures (view matches VoterView::Account) <==> valid_session,
        (view matches VoterView::Anonymous) <==> !valid_session && !expected_subject,
        (view matches VoterView::AuthenticationError) <==> !valid_session && expected_subject,
))]
pub fn voter_view(expected_subject: bool, valid_session: bool) -> VoterView {
    if valid_session {
        VoterView::Account
    } else if expected_subject {
        VoterView::AuthenticationError
    } else {
        VoterView::Anonymous
    }
}

pub enum Vote {
    Cast,
    Missing,
    Resolved,
}
#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures (outcome matches Vote::Missing) <==> ready.is_none(),
        (outcome matches Vote::Cast) <==> ready == Some(false),
        (outcome matches Vote::Resolved) <==> ready == Some(true),
))]
pub fn vote(ready: Option<bool>) -> Vote {
    match ready {
        None => Vote::Missing,
        Some(true) => Vote::Resolved,
        Some(false) => Vote::Cast,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok =>
    ensures ok <==> canonical_digits && !starts_with_zero && fits_u64,
))]
pub fn cursor_id(canonical_digits: bool, starts_with_zero: bool, fits_u64: bool) -> bool {
    !starts_with_zero && canonical_digits && fits_u64
}

#[cfg_attr(verus_keep_ghost, verus_spec(ok =>
    ensures ok <==> target_github && !query && !fragment,
))]
pub fn github_origin(target_github: bool, query: bool, fragment: bool) -> bool {
    target_github && !query && !fragment
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed <==> http_family && host && !user && !password,
))]
pub fn external_url(http_family: bool, host: bool, user: bool, password: bool) -> bool {
    http_family && host && !user && !password
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed <==> has_value && !dot && !control,
))]
pub fn path_segment(has_value: bool, dot: bool, control: bool) -> bool {
    has_value && !dot && !control
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures allowed <==> starts_lower && words_valid && bytes <= limit,
))]
pub fn english_key(bytes: usize, limit: usize, starts_lower: bool, words_valid: bool) -> bool {
    bytes <= limit && starts_lower && words_valid
}

pub enum BindingObservation {
    BeforeRead,
    AfterRead { same_account: bool },
}
pub enum ContributionAccess {
    Empty,
    Query,
    Publish,
    Changed,
}
#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures
        (outcome matches ContributionAccess::Empty) <==> !initial_binding && (observation matches BindingObservation::BeforeRead),
        (outcome matches ContributionAccess::Query) <==> initial_binding && (observation matches BindingObservation::BeforeRead),
        (outcome matches ContributionAccess::Publish) <==> (observation matches BindingObservation::AfterRead { same_account: true }),
        (outcome matches ContributionAccess::Changed) <==> (observation matches BindingObservation::AfterRead { same_account: false }),
))]
pub fn contribution_access(
    initial_binding: bool,
    observation: BindingObservation,
) -> ContributionAccess {
    match observation {
        BindingObservation::BeforeRead if initial_binding => ContributionAccess::Query,
        BindingObservation::BeforeRead => ContributionAccess::Empty,
        BindingObservation::AfterRead { same_account: true } => ContributionAccess::Publish,
        BindingObservation::AfterRead {
            same_account: false,
        } => ContributionAccess::Changed,
    }
}

pub enum SystemCategory {
    Status,
    Background,
    Contribution,
    Editorial,
}

#[cfg_attr(verus_keep_ghost, verus_spec(include =>
    ensures include <==> match category {
        SystemCategory::Status => matches_status,
        SystemCategory::Background => matches_role || (no_roles && unknown),
        SystemCategory::Contribution => verified_kind,
        SystemCategory::Editorial => false,
    },
))]
pub fn show_system_tag(
    category: SystemCategory,
    matches_status: bool,
    matches_role: bool,
    no_roles: bool,
    unknown: bool,
    verified_kind: bool,
) -> bool {
    match category {
        SystemCategory::Status => matches_status,
        SystemCategory::Background if no_roles && unknown => true,
        SystemCategory::Background => matches_role,
        SystemCategory::Contribution => verified_kind,
        SystemCategory::Editorial => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit =>
    ensures limit <= 100,
        system <= 100 ==> limit as int + system as int == 100,
        system > 100 ==> limit == 0,
))]
pub fn editorial_options_limit(system: usize) -> usize {
    100_usize.saturating_sub(system)
}

/// Rank selected tags first, then rank by distinct ready problem count.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures
    left_selected && !right_selected ==> order == Ordering::Less,
    !left_selected && right_selected ==> order == Ordering::Greater,
    !left_selected && !right_selected && left_count > 0 && right_count == 0
        ==> order == Ordering::Less,
    left_selected == right_selected && left_count > right_count ==> order == Ordering::Less,
    left_selected == right_selected && left_count < right_count ==> order == Ordering::Greater,
    left_selected == right_selected && left_count == right_count ==> order == Ordering::Equal,
))]
pub(crate) fn editorial_tag_order(
    left_selected: bool,
    left_count: u64,
    right_selected: bool,
    right_count: u64,
) -> Ordering {
    match (left_selected, right_selected) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => right_count.cmp(&left_count),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(quota =>
    ensures
        categories == 0 ==> quota == 0,
        categories > 0 ==> quota == limit / categories,
        categories > 0 ==> quota * categories <= limit,
        categories > 0 && limit >= categories ==> quota >= 1,
))]
pub fn editorial_category_quota(limit: usize, categories: usize) -> usize {
    if categories == 0 {
        return 0;
    }
    let quota = limit / categories;
    #[cfg(verus_keep_ghost)]
    proof! {
        use vstd::arithmetic::div_mod::{lemma_div_non_zero, lemma_fundamental_div_mod, lemma_mod_bound};
        use vstd::arithmetic::mul::lemma_mul_is_commutative;
        lemma_fundamental_div_mod(limit as int, categories as int);
        lemma_mod_bound(limit as int, categories as int);
        lemma_mul_is_commutative(quota as int, categories as int);
        if limit >= categories {
            lemma_div_non_zero(limit as int, categories as int);
        }
    }
    quota
}

#[cfg_attr(verus_keep_ghost, verus_spec(visible =>
    ensures visible <==> settled && has_accepted_proof && valid_repository,
))]
pub fn inscription_visible(
    settled: bool,
    has_accepted_proof: bool,
    valid_repository: bool,
) -> bool {
    settled && has_accepted_proof && valid_repository
}

#[cfg_attr(verus_keep_ghost, verus_spec(consistent =>
    ensures consistent <==> total as int == unproved as int + proved as int + disproved as int,
))]
pub fn overview_totals_consistent(total: u64, unproved: u64, proved: u64, disproved: u64) -> bool {
    total as u128 == unproved as u128 + proved as u128 + disproved as u128
}

#[derive(Clone, Copy)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(
        PartialEq,
        Eq,
        Debug,
        serde::Serialize,
        serde::Deserialize,
        utoipa::ToSchema
    )
)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "kebab-case"))]
pub enum HonorCategory {
    Formalization,
    OpenResolution,
    Uncategorized,
}

/// The v1 category groups all first solutions outside the two boards together.
/// The subset flag identifies an explicit definition or other source form.
#[derive(Clone, Copy)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(
        Debug,
        PartialEq,
        Eq,
        serde::Serialize,
        serde::Deserialize,
        utoipa::ToSchema
    )
)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "camelCase"))]
pub struct HonorClassification {
    pub category: HonorCategory,
    pub other_source_form: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures
        (result.category matches HonorCategory::Formalization) <==>
            (selection == portal::SourceFormSelection::One(portal::SourceForm::ProvedInSource)),
        (result.category matches HonorCategory::OpenResolution) <==>
            (selection == portal::SourceFormSelection::One(portal::SourceForm::Conjecture)
            || selection == portal::SourceFormSelection::One(portal::SourceForm::OpenQuestion)),
        result.other_source_form <==>
            (selection == portal::SourceFormSelection::One(portal::SourceForm::Definition)
            || selection == portal::SourceFormSelection::One(portal::SourceForm::Other)),
        (result.category matches HonorCategory::Uncategorized) <==>
            (result.other_source_form || selection == portal::SourceFormSelection::Missing
            || selection == portal::SourceFormSelection::Conflict),
))]
pub(crate) fn honor_category(selection: portal::SourceFormSelection) -> HonorClassification {
    use portal::{SourceForm::*, SourceFormSelection::One};
    let category = match selection {
        One(ProvedInSource) => HonorCategory::Formalization,
        One(Conjecture | OpenQuestion) => HonorCategory::OpenResolution,
        _ => HonorCategory::Uncategorized,
    };
    HonorClassification {
        category,
        other_source_form: matches!(selection, One(Other | Definition)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(consistent =>
    ensures consistent <==>
        formalizations as int + open_resolutions as int + uncategorized as int == accepted as int
        && other_source_forms <= uncategorized && proved as int + disproved as int == accepted as int,
))]
pub fn proof_honors_totals_consistent(
    accepted: u64,
    formalizations: u64,
    open_resolutions: u64,
    uncategorized: u64,
    other_source_forms: u64,
    proved: u64,
    disproved: u64,
) -> bool {
    let accepted = accepted as u128;
    formalizations as u128 + open_resolutions as u128 + uncategorized as u128 == accepted
        && other_source_forms <= uncategorized
        && proved as u128 + disproved as u128 == accepted
}

#[derive(Clone, Copy)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(PartialEq, Eq, Debug, serde::Serialize, utoipa::ToSchema)
)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
// Each variant names the first qualifying receipt in the API contract.
#[allow(clippy::enum_variant_names)]
pub enum MilestoneKind {
    FirstVerifiedProof,
    FirstAcceptedSolution,
    FirstOpenResolution,
    FirstFormalization,
    FirstAcceptedPaper,
    FirstCreditedCorrection,
    FirstIndependentReview,
    FirstConfirmedObjection,
}

#[derive(Clone, Copy)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(PartialEq, Eq, Debug, serde::Serialize, utoipa::ToSchema)
)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum MilestoneVisibility {
    PublicNamed,
    PublicPseudonymous,
    PrivateOnly,
}

#[cfg_attr(verus_keep_ghost, verus_spec(visibility =>
    ensures
        (visibility matches MilestoneVisibility::PrivateOnly) <==>
            (kind matches MilestoneKind::FirstIndependentReview || kind matches MilestoneKind::FirstConfirmedObjection),
        (visibility matches MilestoneVisibility::PublicPseudonymous) <==>
            (kind matches MilestoneKind::FirstAcceptedPaper || kind matches MilestoneKind::FirstCreditedCorrection),
        (visibility matches MilestoneVisibility::PublicNamed) <==>
            (kind matches MilestoneKind::FirstVerifiedProof || kind matches MilestoneKind::FirstAcceptedSolution
            || kind matches MilestoneKind::FirstOpenResolution || kind matches MilestoneKind::FirstFormalization),
))]
pub fn milestone_visibility(kind: MilestoneKind) -> MilestoneVisibility {
    match kind {
        MilestoneKind::FirstIndependentReview | MilestoneKind::FirstConfirmedObjection => {
            MilestoneVisibility::PrivateOnly
        }
        MilestoneKind::FirstAcceptedPaper | MilestoneKind::FirstCreditedCorrection => {
            MilestoneVisibility::PublicPseudonymous
        }
        _ => MilestoneVisibility::PublicNamed,
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(Debug, Eq, PartialEq, serde::Serialize, utoipa::ToSchema)
)]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum MilestoneTargetKind {
    Problem,
    PaperRound,
    PaperActivity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures
    (kind matches MilestoneKind::FirstIndependentReview || kind matches MilestoneKind::FirstConfirmedObjection)
        ==> evidence.0 matches MilestoneTargetKind::PaperActivity,
    (kind matches MilestoneKind::FirstVerifiedProof || kind matches MilestoneKind::FirstAcceptedSolution
        || kind matches MilestoneKind::FirstOpenResolution || kind matches MilestoneKind::FirstFormalization)
        ==> evidence.0 matches MilestoneTargetKind::Problem,
    (kind matches MilestoneKind::FirstAcceptedPaper || kind matches MilestoneKind::FirstCreditedCorrection)
        ==> (if round_public && has_context { evidence.0 matches MilestoneTargetKind::PaperRound }
             else { evidence.0 matches MilestoneTargetKind::PaperActivity }),
    !(evidence.0 matches MilestoneTargetKind::Problem) ==> evidence.1 == has_context,
))]
pub fn milestone_evidence_policy(
    kind: MilestoneKind,
    has_context: bool,
    round_public: bool,
) -> (MilestoneTargetKind, bool) {
    use MilestoneTargetKind::*;
    match milestone_visibility(kind) {
        MilestoneVisibility::PublicNamed => (Problem, true),
        MilestoneVisibility::PublicPseudonymous if round_public && has_context => {
            (PaperRound, true)
        }
        _ => (PaperActivity, has_context),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures
    key == if confirmed { confirmed_id } else { provisional_id },
))]
pub(crate) fn charted_work_id<T>(confirmed: bool, confirmed_id: T, provisional_id: T) -> T {
    if confirmed {
        confirmed_id
    } else {
        provisional_id
    }
}

#[cfg(verus_keep_ghost)]
verus! {
    fn catalog_witnesses() {
        let yes = vote(Some(false));
        let settled = vote(Some(true));
        assert(yes matches Vote::Cast);
        assert(settled matches Vote::Resolved);
        let ready = contribution_access(true, BindingObservation::AfterRead { same_account: true });
        let changed = contribution_access(true, BindingObservation::AfterRead { same_account: false });
        let still_unlinked = contribution_access(false, BindingObservation::AfterRead { same_account: true });
        let newly_linked = contribution_access(false, BindingObservation::AfterRead { same_account: false });
        assert(ready matches ContributionAccess::Publish);
        assert(changed matches ContributionAccess::Changed);
        assert(still_unlinked matches ContributionAccess::Publish);
        assert(newly_linked matches ContributionAccess::Changed);
        let visible = inscription_visible(true, true, true);
        let pending_merge = inscription_visible(true, false, true);
        let unproved = inscription_visible(false, true, true);
        let invalid_repository = inscription_visible(true, true, false);
        assert(visible && !pending_merge && !unproved && !invalid_repository);
        let empty = overview_totals_consistent(0, 0, 0, 0);
        let mixed = overview_totals_consistent(8, 1, 6, 1);
        let inconsistent = overview_totals_consistent(8, 1, 6, 0);
        let overflow = overview_totals_consistent(0, u64::MAX, 1, 0);
        assert(empty && mixed && !inconsistent && !overflow);
    }
}

/// A new Redis epoch begins a rebuilt view. Within one epoch only a newer publication can replace it.
#[cfg_attr(verus_keep_ghost, verus_spec(apply => ensures apply == (!same_epoch || revision > installed)))]
pub(crate) fn public_snapshot_fresh(same_epoch: bool, installed: u64, revision: u64) -> bool {
    !same_epoch || revision > installed
}

/// A failure belongs to the exact successful publication the source was refreshing.
#[cfg_attr(verus_keep_ghost, verus_spec(failed => ensures failed == (failed_revision == Some(revision))))]
pub(crate) fn public_snapshot_failed(failed_revision: Option<u64>, revision: u64) -> bool {
    failed_revision == Some(revision)
}
