use super::*;
use crate::catalog_policy::{self as policy, portal::hot_limit};
use crate::snapshots::{PeriodicSnapshot, SnapshotSource};
use crate::{
    auth::{verified_browser_session, VerifiedBrowserSession},
    problems::{
        catalog_collation, problem_identifier_filter, public_problem_id, ready,
        translated_subjects, Literature, Subjects,
    },
};
use axum::extract::{Path, Query};
use futures_util::TryStreamExt;
use kameo::message::{Context, Message};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    options::{CollectionOptions, Hint, IndexOptions, WriteConcern},
    Collection, Database, IndexModel,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{watch, OnceCell};
use utoipa::ToSchema;

const COLLECTION: &str = "proofProblemVotes";
const VOTER_INDEX: &str = "one_vote_per_problem_and_account";
const COUNT_INDEX: &str = "one_count_per_problem";
const LEGACY_INDEX: &str = "unnumbered_ballots";
const MAX_CACHED_OPEN: i64 = 5_000;
const UNAVAILABLE: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "catalog_data_unavailable");
const RESOLVED: ApiError = ApiError(StatusCode::CONFLICT, "problem_resolved");

pub struct ProblemVotes {
    first_shared: watch::Sender<bool>,
    collection: OnceCell<Collection<Document>>,
}

impl Default for ProblemVotes {
    // verus-boundary c73523fcaab6765761779966e8db3c5555332996847ccc79235cec64661055f9 Create the Tokio startup watch and the MongoDB vote collection OnceCell.
    fn default() -> Self {
        Self {
            first_shared: watch::channel(false).0,
            collection: OnceCell::new(),
        }
    }
}

impl ProblemVotes {
    /// Wait for the startup computation that all cold requests already share.
    // verus-boundary 856f41a40952e496a0e2b661bf6403b666b171e4a0f7ad9bccacb8fb5db25b80 Await the first successful Kameo snapshot publication through a bounded Tokio watch subscription.
    async fn wait_first_shared(&self) -> Result<()> {
        if *self.first_shared.borrow() {
            return Ok(());
        }
        let mut ready = self.first_shared.subscribe();
        let delivered = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            ready.wait_for(|installed| *installed),
        )
        .await
        .map_err(|_| UNAVAILABLE)?;
        delivered.map(|_| ()).map_err(|_| UNAVAILABLE)
    }

    // verus-boundary 021d52bb96daa19be875a410b8ea94924c52483c03f91b56f0f4ea73d1817f86 Initialize the MongoDB ballot account, count and legacy migration indexes.
    async fn collection(&self, db: &Database) -> Result<&Collection<Document>> {
        self.collection
            .get_or_try_init(|| async {
                let votes = db.collection_with_options(
                    COLLECTION,
                    CollectionOptions::builder()
                        .write_concern(WriteConcern::majority())
                        .build(),
                );
                votes
                    .create_indexes([
                        IndexModel::builder()
                            .keys(doc! {"problemId": 1, "voter": 1})
                            .options(
                                IndexOptions::builder()
                                    .name(VOTER_INDEX.to_owned())
                                    .unique(true)
                                    .collation(catalog_collation())
                                    .build(),
                            )
                            .build(),
                        IndexModel::builder()
                            .keys(doc! {"problemId": 1, "voteCount": -1})
                            .options(
                                IndexOptions::builder()
                                    .name(COUNT_INDEX.to_owned())
                                    .unique(true)
                                    .partial_filter_expression(doc! {"voteCount": {"$gte": 1_i64}})
                                    .collation(catalog_collation())
                                    .build(),
                            )
                            .build(),
                        IndexModel::builder()
                            .keys(doc! {"problemId": 1})
                            .options(
                                IndexOptions::builder()
                                    .name(LEGACY_INDEX.to_owned())
                                    .partial_filter_expression(doc! {"voteCount": Bson::Null})
                                    .collation(catalog_collation())
                                    .build(),
                            )
                            .build(),
                    ])
                    .await?;
                Ok(votes)
            })
            .await
    }
}

// verus-boundary ef6b802154960453d13a0a454c3b90cd0bfb2bbcacd34830bb5109dad6c6b712 Serialize the signed account identifiers and hash the result for MongoDB.
fn voter_key(session: &VerifiedBrowserSession) -> String {
    auth::sha256(&json!([session.issuer, session.subject]).to_string())
}

// verus-boundary 1563e67af72c7e137dfad8b120850acd7a659e52a902a4ae43f261e082602ef0 Verify the browser headers and apply voter_view to decide which identity to pass to MongoDB.
fn read_voter(app: &App, headers: &HeaderMap) -> Result<Option<String>> {
    let session = verified_browser_session(app, headers);
    match policy::voter_view(
        headers.contains_key("x-chrono-expected-subject"),
        session.is_ok(),
    ) {
        policy::VoterView::Account | policy::VoterView::AuthenticationError => {
            Ok(Some(voter_key(&session?.1)))
        }
        policy::VoterView::Anonymous => Ok(None),
    }
}

#[derive(Default, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct VoteSummary {
    vote_count: u64,
    voted: bool,
}

// verus-boundary 16f1f49fb71564d50bf2f35779b435a4b037bac47f3ded064dd76200e8f48806 Read the last immutable ballot number through the per-problem count index.
async fn last_count(votes: &Collection<Document>, problem_id: &str) -> Result<i64> {
    let row = votes
        .find_one(doc! {"problemId": problem_id, "voteCount": {"$gte": 1_i64}})
        .sort(doc! {"voteCount": -1})
        .projection(doc! {"_id": 0, "voteCount": 1})
        .hint(Hint::Name(COUNT_INDEX.to_owned()))
        .collation(catalog_collation())
        .max_time(crate::problems::MAX_TIME)
        .await?;
    row.map(|row| row.get_i64("voteCount").map_err(|_| UNAVAILABLE))
        .transpose()
        .map(Option::unwrap_or_default)
}

/// The unique account and count indexes commit the next gapless count and its voter
/// in a single document on standalone MongoDB. The guarded update can also number
/// an unnumbered ballot left by a pre-upgrade writer.
// verus-boundary af63385a719e265b684803b37ac37562ff936f9bb96cd542882a5ec18cae77a5 Read the indexed head and conditionally append or backfill a MongoDB ballot, retrying a competing unique-index insert.
async fn number_ballot(
    votes: &Collection<Document>,
    problem_id: &str,
    voter: &str,
    insert: bool,
) -> Result<Option<u64>> {
    let key = doc! {"problemId": problem_id, "voter": voter};
    let mut unnumbered = key.clone();
    unnumbered.insert("voteCount", Bson::Null);
    let attempt = async {
        loop {
            let next = policy::portal::next_ballot_count(last_count(votes, problem_id).await?)
                .ok_or(UNAVAILABLE)?;
            let updated = votes
                .update_one(unnumbered.clone(), doc! {"$set": {"voteCount": next}})
                .upsert(insert)
                .collation(catalog_collation())
                .await;
            match updated {
                Ok(update) => {
                    return Ok((update.modified_count != 0 || update.upserted_id.is_some())
                        .then_some(next as u64))
                }
                Err(e) if store::duplicate_key(&e) => {
                    // A replay collides with its own account key. A different writer
                    // taking our count leaves this account absent (or still unnumbered).
                    let existing = votes
                        .find_one(key.clone())
                        .projection(doc! {"_id":0, "voteCount":1})
                        .collation(catalog_collation())
                        .await?;
                    if existing.is_some_and(|r| r.get_i64("voteCount").is_ok()) {
                        return Ok(None);
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    };
    tokio::time::timeout(crate::problems::MAX_TIME, attempt)
        .await
        .map_err(|_| UNAVAILABLE)?
}

/// Only outstanding historical rows occupy this index. Scoping each read to its
/// candidate IDs also picks up late writes during a rolling upgrade.
// verus-boundary 4f73d0574502602da1078fb578403c65432861607d17227254d049289fd8a589 Search the legacy partial index for the requested problems and feed outstanding MongoDB ballots through number_ballot.
async fn number_legacy(votes: &Collection<Document>, ids: Option<&[String]>) -> Result<()> {
    let mut filter = doc! {"voteCount": Bson::Null};
    if let Some(ids) = ids {
        filter.insert("problemId", doc! {"$in": ids});
    }
    let mut legacy = votes
        .find(filter)
        .projection(doc! {"_id":0, "problemId":1, "voter":1})
        .hint(Hint::Name(LEGACY_INDEX.to_owned()))
        .collation(catalog_collation())
        .max_time(crate::problems::MAX_TIME)
        .await?;
    while let Some(row) = legacy.try_next().await? {
        number_ballot(
            votes,
            row.get_str("problemId").map_err(|_| UNAVAILABLE)?,
            row.get_str("voter").map_err(|_| UNAVAILABLE)?,
            false,
        )
        .await?;
    }
    Ok(())
}

// verus-boundary 10185a0f654ba4674d4071e4b674b6a3a37ae638f98b16a10df1020599f719d8 Encode an indexed single-result lookup of each problem's committed ballot count.
fn count_lookup() -> Document {
    doc! {"$lookup": {
        "from": COLLECTION, "localField": "problemId", "foreignField": "problemId",
        "pipeline": [{"$match": {"voteCount": {"$gte": 1_i64}}}, {"$sort": {"voteCount": -1}},
                     {"$limit": 1}, {"$project": {"_id": 0, "voteCount": 1}}],
        "as": "votes"
    }}
}

// verus-boundary bee3a2d42896630528a82e1a25644bd041699d947e65213930c5a1839e3d0af7 Read the committed count and the authenticated account ballot for bounded MongoDB problem IDs.
async fn ballot_summaries(
    app: &App,
    ids: &[String],
    voter: Option<String>,
) -> Result<HashMap<String, VoteSummary>> {
    let votes = app.problem_votes.collection(&app.store.db).await?;
    number_legacy(votes, Some(ids)).await?;
    let documents: Vec<_> = ids.iter().map(|id| doc! {"problemId": id}).collect();
    let mut pipeline = vec![doc! {"$documents": documents}];
    let voted = if let Some(voter) = voter {
        pipeline.push(doc! {"$lookup": {
            "from": COLLECTION, "localField": "problemId", "foreignField": "problemId",
            // An old writer can insert after number_legacy scanned. A new read
            // will adopt that ballot. This response counts only numbered voters.
            "pipeline": [{"$match": {"voter": voter, "voteCount": {"$gte": 1_i64}}},
                         {"$limit": 1}, {"$project": {"_id":0,"voter":1}}],
            "as": "own"
        }});
        Bson::Document(doc! {"$gt":[{"$size":"$own"},0]})
    } else {
        Bson::Document(doc! {"$literal": false})
    };
    pipeline.push(count_lookup());
    pipeline.push(doc! {"$project": {"_id":"$problemId", "voted":voted,
    "voteCount":{"$ifNull":[{"$arrayElemAt":["$votes.voteCount",0]},0]}}});
    app.store
        .db
        .aggregate(pipeline)
        .with_type::<ProblemBallot>()
        .collation(catalog_collation())
        .max_time(crate::problems::MAX_TIME)
        .await?
        .map_ok(|row| (row.problem_id, row.summary))
        .try_collect()
        .await
        .map_err(Into::into)
}

#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct HotProblem {
    problem_id: String,
    #[serde(skip)]
    published_at: Option<DateTime>,
    title: String,
    #[serde(flatten)]
    subjects: Subjects,
    tags: Vec<crate::tags::Tag>,
    vote_count: u64,
    voted: bool,
    literature: Literature,
}

#[derive(Serialize, ToSchema)]
struct HotProblems {
    problems: Vec<HotProblem>,
}

// verus-boundary 8f081f2f38935b008f523710147ebcbdbf92638720ddd3d83c17d4767143c737 Read the actor snapshot and merge the current voter's MongoDB ballots using hot_order.
async fn hot(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<LocaleQuery>,
) -> Result<Json<HotProblems>> {
    let voter = read_voter(&app, &headers)?;
    let locale = query.resolve()?;
    if app.public_stats.enabled() {
        app.problem_votes.wait_first_shared().await?;
    }
    let mut problems = app
        .hot_problems
        .ask(GetHot(locale))
        .await
        .map_err(|_| UNAVAILABLE)?;
    if let Some(voter) = voter.filter(|_| !problems.is_empty()) {
        let ids: Vec<_> = problems
            .iter()
            .map(|problem| problem.problem_id.clone())
            .collect();
        let mut votes = ballot_summaries(&app, &ids, Some(voter)).await?;
        for problem in &mut problems {
            let summary = votes.remove(&problem.problem_id).ok_or(UNAVAILABLE)?;
            problem.vote_count = summary.vote_count;
            problem.voted = summary.voted;
        }
        problems.sort_unstable_by(|a, b| {
            crate::catalog_policy::portal::hot_order(
                a.vote_count,
                b.vote_count,
                a.published_at.cmp(&b.published_at),
                a.problem_id.cmp(&b.problem_id),
            )
        });
    }
    Ok(Json(HotProblems { problems }))
}

#[derive(Deserialize)]
struct ProblemBallot {
    #[serde(rename = "_id")]
    problem_id: String,
    #[serde(flatten)]
    summary: VoteSummary,
}

pub(super) type HotProblemsBoard = PeriodicSnapshot<HotProblemsSource>;

#[derive(Clone)]
pub(super) struct HotFeed(Arc<HashMap<String, live::Feed>>);

impl Default for HotFeed {
    // verus-boundary d53838eab0569ae9d1e6ef7a14dd4c4d5a56ca8af5a66008b481b342f14e736e Create a Tokio watch channel for each registered locale.
    fn default() -> Self {
        Self(Arc::new(
            LOCALES
                .locales
                .iter()
                .map(|locale| (locale.code.clone(), live::Feed::default()))
                .collect(),
        ))
    }
}

impl HotFeed {
    // verus-boundary 6f743bdc4b0b4ea25c6edbf89678dab5ab8560e140af031e548ec8419ddb01b6 Resolve a registered locale to its shared watch channel.
    pub(super) fn locale(&self, code: &str) -> Result<&live::Feed> {
        self.0.get(code).ok_or(UNAVAILABLE)
    }

    // verus-boundary 100313fa0b1444f6fc229c0cd2d69b215eef1d81b5e49ab9dc9f09b2edb2a572 Serialize the bounded public projection into each locale's watch channel.
    fn publish(&self, rows: &[RankedProblem]) {
        for (code, feed) in self.0.iter() {
            match localized_hot(rows, code) {
                Ok(problems) => feed.publish_distinct(&HotProblems { problems }),
                Err(_) => feed.failed(),
            }
        }
    }
}

pub(super) struct HotProblemsSource {
    pub(super) shared: bool,
    pub(super) feed: HotFeed,
    pub(super) store: Arc<store::Store>,
    pub(super) catalog: Arc<problems::PublicProblems>,
    pub(super) votes: Arc<ProblemVotes>,
}

pub(super) struct HotSnapshot {
    problems: Vec<RankedProblem>,
}

#[derive(Deserialize, Serialize)]
struct RankedProblem {
    problem_id: String,
    published_at: Option<DateTime>,
    vote_count: u64,
    localized: HashMap<String, HotProblem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HotRow {
    problem_id: String,
    published_at: Option<DateTime>,
    vote_count: u64,
    tags: Vec<crate::tags::Tag>,
    #[serde(default)]
    references: Vec<crate::publishing::Reference>,
    localized: HashMap<String, HotDisplay>,
}

#[derive(Deserialize)]
struct HotDisplay {
    title: Vec<Option<String>>,
    #[serde(flatten)]
    subjects: Subjects,
}

impl SnapshotSource for HotProblemsSource {
    type Snapshot = HotSnapshot;
    type Changes = HashMap<String, Option<u64>>;
    const UNAVAILABLE: ApiError = UNAVAILABLE;
    const TIMING_OPERATION: &'static str = "snapshot_hot_problems";

    // verus-boundary 1b9f5cc9ad00d28e5492847669de83b0759ae7ca81a8440927ecb950ec026e65 Expose the configured snapshot scheduler mode to the Kameo startup adapter.
    fn shared(&self) -> bool {
        self.shared
    }

    // verus-boundary 0231f6e3f72eb066536498ee6e69c5af44cef7ccac2e0d85d616cabbdab5e421 Prepare ballots and the verified catalog and load ranked MongoDB rows for atomic installation.
    async fn load(&self, _: DateTime) -> Result<HotSnapshot> {
        let votes = self.votes.collection(&self.store.db).await?;
        number_legacy(votes, None).await?;
        let catalog = self.catalog.evidence_collection(&self.store).await?;
        let problems = ranked_problems(catalog, None, MAX_CACHED_OPEN).await?;
        Ok(HotSnapshot { problems })
    }

    // verus-boundary 1da7d9a58964bc248811c4705bd270af766da3d4d0f657ad08e602cc690b30e9 Reconcile actor updates with MongoDB rows using hot_count_after_refresh and publish the committed view.
    fn installed(&self, next: &mut HotSnapshot, changes: Self::Changes) {
        if !changes.is_empty() {
            next.problems.retain_mut(|row| {
                match policy::portal::hot_count_after_refresh(
                    row.vote_count,
                    changes.get(&row.problem_id).copied(),
                ) {
                    Some(count) => {
                        row.vote_count = count;
                        true
                    }
                    None => false,
                }
            });
            next.problems.sort_unstable_by(RankedProblem::compare);
        }
        self.feed.publish(&next.problems);
    }
}

// verus-boundary 95f87ba79db2f23d020ca78ca7bbfaa5fd01e5bc5a1b3a9c365f9f77d54d39dd Merge recent verified catalog rows and indexed MongoDB ballots for hot_order and decode the bounded display cursor.
async fn ranked_problems(
    catalog: &Collection<Document>,
    touched: Option<&[String]>,
    limit: i64,
) -> Result<Vec<RankedProblem>> {
    let localized: Document = LOCALES
        .locales
        .iter()
        .map(|locale| {
            let code = &locale.code;
            (
                code.clone(),
                doc! {
                    "title": problems::plain_candidates(code, "title", "$title"),
                    "subjectKeys": {"$ifNull": ["$subjects", []]},
                    "subjects": translated_subjects(code)
                }
                .into(),
            )
        })
        .collect();
    let mut candidates = ready();
    candidates.extend(problems::published_evidence());
    candidates.insert("publicEvidence.status", "unproved");
    let mut numbered = doc! {"voteCount": {"$gte": 1_i64}};
    if let Some(ids) = touched {
        let by_id = doc! {"$in": ids.to_vec()};
        candidates.insert("problemId", by_id.clone());
        numbered.insert("problemId", by_id);
    }
    // Any zero-vote row beyond the first K open topics already trails K
    // eligible rows. Older topics can still enter through the ballot stream.
    let rows: Vec<HotRow> = catalog
        .aggregate([
            doc! {"$match": &candidates},
            doc! {"$sort": {"publishedAt": -1, "problemId": -1}},
            doc! {"$limit": limit},
            doc! {"$project": {
                "_id": "$problemId", "candidate": {"source": "$_id", "publishedAt": "$publishedAt"}
            }},
            doc! {"$unionWith": {"coll": COLLECTION, "pipeline": [
                {"$match": numbered},
                {"$sort": {"problemId": 1, "voteCount": -1}},
                {"$group": {"_id": "$problemId", "voteCount": {"$first": "$voteCount"}}},
                {"$lookup": {"from": catalog.name(), "localField": "_id", "foreignField": "problemId",
                    "pipeline": [
                        {"$match": candidates},
                        {"$project": {"_id": 0, "source": "$_id", "publishedAt": 1}}
                    ], "as": "candidate"}},
                {"$unwind": "$candidate"}
            ]}},
            doc! {"$group": {
                "_id": "$_id", "candidate": {"$max": "$candidate"},
                "voteCount": {"$max": {"$ifNull": ["$voteCount", 0]}}
            }},
            doc! {"$sort": {"voteCount": -1, "candidate.publishedAt": -1, "_id": -1}},
            doc! {"$limit": limit},
            // Pull display fields only for the selected rows, checking that
            // the catalog document is still visible under the ranked ID.
            doc! {"$lookup": {"from": catalog.name(), "localField": "candidate.source",
                "foreignField": "_id", "as": "display"}},
            doc! {"$unwind": "$display"},
            doc! {"$match": {"display.stage": "ready", "display.publicEvidence.status": "unproved",
                "display.publicEvidence.version": {"$gt": 0}, "$expr": {"$eq": ["$display.problemId", "$_id"]}}},
            doc! {"$replaceWith": {"$mergeObjects": ["$display", {"voteCount": "$voteCount"}]}},
            problems::display_tag_fields(),
            doc! {"$project": {
                "problemId": 1, "publishedAt": 1, "voteCount": 1, "references": 1,
                "targetRegistration.authors": 1,
                "tags": {"$ifNull": ["$tags", []]}, "localized": localized
            }},
        ])
        .with_type()
        .collation(catalog_collation())
        .max_time(crate::problems::MAX_TIME)
        .await
        .map_err(|error| hot_query_error("aggregate", error))?
        .try_collect()
        .await
        .map_err(|error| hot_query_error("cursor", error))?;
    rows.into_iter().map(RankedProblem::from_row).collect()
}

// verus-boundary bdbe83140c010861e579a161f94b630e4bffc45ea1f0d63add7fadc61d541541 Trace only MongoDB error metadata and forward the original API failure.
fn hot_query_error(stage: &'static str, error: mongodb::error::Error) -> ApiError {
    let failure = problems::CatalogFailure::mongo(stage, error);
    summer::tracing::warn!(
        event = "hot_query_failed",
        stage,
        kind = failure.kind,
        code = failure.code
    );
    failure.into()
}

impl RankedProblem {
    // verus-boundary d19c5bdfbe8e7dbdb006ccc80d38298fcfbc4691178434a234f1aaca08f66337 Forward MongoDB sort keys to the verified hot_order comparator.
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        policy::portal::hot_order(
            self.vote_count,
            other.vote_count,
            self.published_at.cmp(&other.published_at),
            self.problem_id.cmp(&other.problem_id),
        )
    }

    // verus-boundary cd9a491af3add772f95c67fcb6b6984a0a97b8491d150d0b037e22c574199f21 Translate a MongoDB row into per-locale hot-problem response values.
    fn from_row(row: HotRow) -> Result<Self> {
        let problem_id = public_problem_id(row.problem_id)?;
        let mut localized = HashMap::new();
        let mut displays = row.localized;
        for locale in &LOCALES.locales {
            let code = locale.code.as_str();
            let display = displays.remove(code).ok_or(UNAVAILABLE)?;
            let literature = crate::publishing::literature(&row.references, code, None);
            let mut tags = row.tags.clone();
            literature.append_tags(&mut tags, crate::problems::ProofStatus::Unproved);
            localized.insert(
                code.to_owned(),
                HotProblem {
                    problem_id: problem_id.clone(),
                    published_at: row.published_at,
                    title: problems::plain_label(&display.title, &problem_id),
                    subjects: display.subjects,
                    tags,
                    vote_count: row.vote_count,
                    voted: false,
                    literature,
                },
            );
        }
        Ok(Self {
            problem_id,
            published_at: row.published_at,
            vote_count: row.vote_count,
            localized,
        })
    }
}

/// The baseline covers every unchanged candidate that could still be in the top 20.
/// Changed ballots are absolute per-problem counts from MongoDB, including off-board IDs.
// verus-boundary 99238c483694644a663c1d77bdebec13c5e449dac2e2b75a3f7ebac66fd34347 Read verified MongoDB rows, check vote_refresh_complete, and encode the ordered top_hot prefix for the shared snapshot.
pub(super) async fn build_shared(app: &App, change: Option<(&[u8], &[String])>) -> Result<Vec<u8>> {
    let votes = app.problem_votes.collection(&app.store.db).await?;
    let catalog = app.public_problems.evidence_collection(&app.store).await?;
    if let Some((bytes, ids)) = change {
        if let Ok(mut rows) = serde_json::from_slice::<Vec<RankedProblem>>(bytes) {
            number_legacy(votes, Some(ids)).await?;
            let changed = ranked_problems(catalog, Some(ids), ids.len().max(1) as i64).await?;
            let complete = ids.iter().all(|id| {
                let count = |row: &RankedProblem| &row.problem_id == id;
                crate::catalog_policy::portal::vote_refresh_complete(
                    rows.iter().find(|r| count(r)).map(|r| r.vote_count),
                    changed.iter().find(|r| count(r)).map(|r| r.vote_count),
                )
            });
            if complete {
                rows.retain(|r| !ids.contains(&r.problem_id));
                rows.extend(changed);
                rows.sort_unstable_by(|a, b| {
                    crate::catalog_policy::portal::hot_order(
                        a.vote_count,
                        b.vote_count,
                        a.published_at.cmp(&b.published_at),
                        a.problem_id.cmp(&b.problem_id),
                    )
                });
                crate::catalog_policy::portal::top_hot(&mut rows);
                return serde_json::to_vec(&rows).map_err(|_| UNAVAILABLE);
            }
        }
    }
    number_legacy(votes, None).await?;
    let rows = ranked_problems(catalog, None, hot_limit() as i64).await?;
    serde_json::to_vec(&rows).map_err(|_| UNAVAILABLE)
}

impl HotProblemsBoard {
    // verus-boundary e1ce733f507f8d0445108d0eab583ebfa6109c4765e6c9d3fb4ea739c151a8a7 Borrow the actor's installed rows to update the localized public watch channels.
    fn publish_hot(&self) {
        if let Some(snapshot) = self.latest() {
            self.source.feed.publish(&snapshot.problems);
        }
    }
}

struct ApplyShared(Vec<RankedProblem>);

impl Message<ApplyShared> for HotProblemsBoard {
    type Reply = ();

    // verus-boundary 5f88be295cdad0864fdb8c86a694c74c4ac5d3cd60f59dd59e7fcb5af08c35b5 Replace the actor snapshot from the fenced shared publication and wake local WebSocket readers.
    async fn handle(&mut self, shared: ApplyShared, _: &mut Context<Self, ()>) {
        self.replace(HotSnapshot { problems: shared.0 });
        self.source.votes.first_shared.send_if_modified(|ready| {
            let first = !*ready;
            *ready = true;
            first
        });
        self.publish_hot();
    }
}

// verus-boundary 3ab653b11b5f2e4667190ae3681d73e859417159306d305456c5023ecbf458fd Decode the shared public rows and install them through the Kameo mailbox.
pub(super) async fn apply_shared(app: &App, bytes: &[u8]) -> Result<()> {
    let rows = serde_json::from_slice(bytes).map_err(|_| UNAVAILABLE)?;
    app.hot_problems
        .ask(ApplyShared(rows))
        .await
        .map_err(|_| UNAVAILABLE)
}

struct GetHot(&'static str);

impl Message<GetHot> for HotProblemsBoard {
    type Reply = Result<Vec<HotProblem>>;

    // verus-boundary 6eeae6a3f3a52040a9b5dc87d12917fdbd6472d3bf128bd979504a0281c0d577 Copy the requested locale from the current actor snapshot to its bounded response.
    async fn handle(&mut self, locale: GetHot, _: &mut Context<Self, Self::Reply>) -> Self::Reply {
        let snapshot = self.latest().ok_or(UNAVAILABLE)?;
        localized_hot(&snapshot.problems, locale.0)
    }
}

// verus-boundary f9f55c81bbef77b38c10d74b448ee284a0df244d53f3c5a222c3b9db88b31f93 Copy the verified hot_limit prefix into the requested locale, preserving MongoDB ordering fields for the account overlay.
fn localized_hot(rows: &[RankedProblem], locale: &str) -> Result<Vec<HotProblem>> {
    rows.iter()
        .take(hot_limit())
        .map(|row| {
            let mut problem = row.localized.get(locale).ok_or(UNAVAILABLE)?.clone();
            // Shared snapshots may predate display-field validation.
            if crate::publishing::readable_plain(&problem.title).is_none() {
                problem.title = display_locales(locale)
                    .filter_map(|code| row.localized.get(code))
                    .find_map(|entry| crate::publishing::readable_plain(&entry.title))
                    .unwrap_or(&row.problem_id)
                    .to_owned();
            }
            problem.subjects = problem.subjects.public();
            problem.tags.retain_mut(problems::public_tag);
            problem.literature.public_text();
            problem.vote_count = row.vote_count;
            problem.published_at = row.published_at;
            Ok(problem)
        })
        .collect()
}

struct RecordVote {
    problem_id: String,
    vote_count: u64,
}

impl Message<RecordVote> for HotProblemsBoard {
    type Reply = ();

    // verus-boundary 29f500ffae633b50354d7819c533631ec49f14eb925b7fe39478dc80024403ad Merge the absolute committed ballot number and reorder the affected MongoDB row by hot_order.
    async fn handle(&mut self, vote: RecordVote, _: &mut Context<Self, ()>) {
        if let Some(changes) = &mut self.during_refresh {
            let pending = changes
                .entry(vote.problem_id.clone())
                .or_insert(Some(vote.vote_count));
            *pending = policy::portal::hot_count_after_refresh(vote.vote_count, Some(*pending));
        }
        let Some(snapshot) = self.latest_mut() else {
            return;
        };
        let Some(index) = snapshot
            .problems
            .iter()
            .position(|row| row.problem_id == vote.problem_id)
        else {
            return;
        };
        if !policy::portal::new_hot_count(snapshot.problems[index].vote_count, vote.vote_count) {
            return;
        }
        let mut row = snapshot.problems.remove(index);
        row.vote_count = vote.vote_count;
        let slot = snapshot
            .problems
            .partition_point(|other| other.compare(&row).is_lt());
        snapshot.problems.insert(slot, row);
        if policy::portal::visible_hot_slot(slot) {
            self.publish_hot();
        }
    }
}

pub(super) struct MarkResolved {
    pub(super) problem_id: String,
}

impl Message<MarkResolved> for HotProblemsBoard {
    type Reply = ();

    // verus-boundary f45d77da7751c57c6b6c653f99531d68a519f4848c2932437170727da88495ba Remove the resolved ID from the held Kameo snapshot and notify its live readers.
    async fn handle(&mut self, resolved: MarkResolved, _: &mut Context<Self, ()>) {
        if let Some(changes) = &mut self.during_refresh {
            changes.insert(resolved.problem_id.clone(), None);
        }
        let Some(snapshot) = self.latest_mut() else {
            return;
        };
        if let Some(slot) = snapshot
            .problems
            .iter()
            .position(|row| row.problem_id == resolved.problem_id)
        {
            snapshot.problems.remove(slot);
            if policy::portal::visible_hot_slot(slot) {
                self.publish_hot();
            }
        }
    }
}

// verus-boundary 964f6eb59e6d9702884ee6d82843a2bc3e3b90b73e610b7d71c27da024cb0e16 Query the MongoDB decision, apply the verified vote policy and invalidate resolved problems.
async fn require_open_problem(app: &App, problem_id: &str) -> Result<()> {
    let mut filter = problems::published_evidence();
    filter.extend(problem_identifier_filter(problem_id).ok_or(MISSING)?);
    let catalog = app.public_problems.evidence_collection(&app.store).await?;
    let problem = catalog
        .find_one(filter)
        .projection(doc! {"_id":0,"resolved":{"$ne":["$publicEvidence.status","unproved"]}})
        .collation(catalog_collation())
        .max_time(crate::problems::MAX_TIME)
        .await?;
    let resolved = problem
        .map(|row| row.get_bool("resolved").map_err(|_| UNAVAILABLE))
        .transpose()?;
    match policy::vote(resolved) {
        policy::Vote::Missing => Err(MISSING),
        policy::Vote::Resolved => {
            let _ = app
                .hot_problems
                .tell(MarkResolved {
                    problem_id: problem_id.to_owned(),
                })
                .await;
            Err(RESOLVED)
        }
        policy::Vote::Cast => Ok(()),
    }
}

/// Read the ballot for one unresolved published problem.
#[utoipa::path(get, path = "/api/v1/problems/{problemId}/vote", operation_id = "getProblemVote",
    security((), ("BrowserSession" = [])),
    params(
        ("problemId" = String, Path, description = "Exact-case canonical proposition identifier"),
        ("X-Chrono-Expected-Subject" = Option<String>, Header, description = "When supplied, require the browser session to match this encoded NyxID subject")
    ),
    responses((status = 200, description = "Total votes and whether this browser account voted", body = VoteSummary), (status = 401, description = "Expected browser session is missing"), (status = 404, description = "No published problem for this identifier"), (status = 409, description = "Problem resolved or browser account changed"), (status = 503, description = "Catalog unavailable"))
)]
// verus-boundary 1576794c5b18a76b37d5c2e3c9b867e3fff30581d1e485e31531272ced6557db Read the authenticated viewer's vote summary from MongoDB and return the HTTP response.
async fn read(
    State(app): State<App>,
    Path(problem_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<VoteSummary>> {
    let voter = read_voter(&app, &headers)?;
    require_open_problem(&app, &problem_id).await?;
    let mut summaries = ballot_summaries(&app, std::slice::from_ref(&problem_id), voter).await?;
    let summary = summaries.remove(&problem_id).ok_or(UNAVAILABLE)?;
    Ok(Json(summary))
}

/// Cast the current browser account's one vote for an unresolved published problem.
#[utoipa::path(put, path = "/api/v1/problems/{problemId}/vote", operation_id = "castProblemVote",
    security(("BrowserSession" = [])),
    params(
        ("problemId" = String, Path, description = "Exact-case canonical proposition identifier"),
        ("Origin" = String, Header, description = "The portal origin"),
        ("X-Chrono-Expected-Subject" = Option<String>, Header, description = "The encoded NyxID subject shown to the voter")
    ),
    responses((status = 204, description = "Vote recorded or already present"), (status = 401, description = "Sign in required"), (status = 403, description = "Origin does not match"), (status = 404, description = "No published problem for this identifier"), (status = 409, description = "Problem resolved or browser account changed"), (status = 503, description = "Catalog unavailable"))
)]
// verus-boundary 889258ecb21835937be6036cb767363eb6ea0f12e0a3a16a1b04e543affd3897 Authenticate the browser, number any legacy ballots and notify the board of the committed MongoDB count.
async fn cast(
    State(app): State<App>,
    Path(problem_id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode> {
    let (browser, session) = verified_browser_session(&app, &headers)?;
    browser.origin(&headers)?;
    require_open_problem(&app, &problem_id).await?;
    let votes = app.problem_votes.collection(&app.store.db).await?;
    number_legacy(votes, Some(std::slice::from_ref(&problem_id))).await?;
    if let Some(vote_count) = number_ballot(votes, &problem_id, &voter_key(&session), true).await? {
        if app.public_stats.enabled() {
            app.public_stats.voted(&problem_id).await;
        } else {
            let _ = app
                .hot_problems
                .ask(RecordVote {
                    problem_id,
                    vote_count,
                })
                .await;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(read, cast),
    components(schemas(HotProblems, HotProblem, VoteSummary))
)]
pub struct VoteCatalog;

// verus-boundary f9c215d3f449e4036dca6c527b10dd3cc3106bee32440681cf3b4c60b73364e0 Register the Axum problem voting and hot-problem endpoints.
pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/problems/hot", get(hot))
        .route("/api/v1/problems/{problemId}/vote", get(read).put(cast))
}
