use super::*;
use crate::catalog_policy::HonorClassification;
use crate::snapshots::{PeriodicSnapshot, SnapshotSource};
use kameo::message::{Context, Message};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use utoipa::ToSchema;

const BAD_DATA: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "leaderboard_unavailable");

#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LeaderboardEntry {
    github_id: String,
    login: String,
    /// All first accepted solutions, including problems with missing or conflicting form tags.
    accepted_solutions: i64,
    /// First accepted solutions to problems tagged as proved in the original source.
    formalizations: i64,
    /// First accepted solutions to problems tagged as conjectures or open questions.
    open_resolutions: i64,
    other_source_forms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    representative: Option<RepresentativeSolution>,
}

#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct RepresentativeSolution {
    problem_id: String,
    verdict: proofs::ProofVerdict,
    #[serde(
        default,
        deserialize_with = "nonblank_title",
        skip_serializing_if = "Option::is_none"
    )]
    title_en: Option<String>,
    #[serde(
        default,
        deserialize_with = "nonblank_title",
        skip_serializing_if = "Option::is_none"
    )]
    title_zh: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    verified_at: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecentHighlight {
    problem_id: String,
    #[serde(
        default,
        deserialize_with = "nonblank_title",
        skip_serializing_if = "Option::is_none"
    )]
    title_en: Option<String>,
    #[serde(
        default,
        deserialize_with = "nonblank_title",
        skip_serializing_if = "Option::is_none"
    )]
    title_zh: Option<String>,
    verdict: proofs::ProofVerdict,
    #[serde(flatten)]
    classification: HonorClassification,
    #[schema(format = DateTime)]
    verified_at: String,
    proof_sha: String,
    pull_request_number: String,
    author: proofs::ProofAuthor,
}

// verus-boundary 648a5221f97b3ba706adbc04f25f5a76883d471515c60ac4f57bfb1c2ab3f219 Decode optional title text through serde's custom deserializer.
fn nonblank_title<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(input)?
        .filter(|title| crate::publishing::readable_plain(title).is_some()))
}

#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct LeaderboardTotals {
    discoverers: u64,
    accepted_solutions: u64,
    formalizations: u64,
    open_resolutions: u64,
    uncategorized: u64,
    other_source_forms: u64,
}

#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct CategoryEntry {
    github_id: String,
    login: String,
    /// Number of first accepted solutions in this category.
    count: i64,
    /// The most recently verified first solution in this category (ties use ascending problem ID).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    representative: Option<RepresentativeSolution>,
}

#[derive(Clone, Default, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct Rankings {
    /// Overall top 100 by accepted solution count.
    entries: Vec<LeaderboardEntry>,
    /// Top 100 with a positive count of solutions to results proved in the original source.
    formalizations: Vec<CategoryEntry>,
    /// Top 100 with a positive count of solutions to original conjectures or open questions.
    open_resolutions: Vec<CategoryEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recent_highlights: Option<Vec<RecentHighlight>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    totals: Option<LeaderboardTotals>,
}

#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct Leaderboard {
    /// UTC time at which this successful read began.
    #[schema(format = DateTime)]
    updated_at: String,
    #[serde(flatten)]
    rankings: Rankings,
}

pub(super) type ContributorBoard = PeriodicSnapshot<ContributorSource>;

pub(super) struct ContributorSource(
    pub(super) Arc<store::Store>,
    pub(super) live::Feed,
    pub(super) bool,
);

impl SnapshotSource for ContributorSource {
    type Snapshot = Arc<Leaderboard>;
    type Changes = ();
    const UNAVAILABLE: ApiError = BAD_DATA;
    const TIMING_OPERATION: &'static str = "snapshot_contributors";

    // verus-boundary 16a2ee8424b8aaabf5205acb895e03dbaef0bedae7b5d55aa314ae263d6461e5 Expose the configured snapshot scheduler mode to the Kameo startup adapter.
    fn shared(&self) -> bool {
        self.2
    }

    // verus-boundary ded01196440aaa7e741ca61aa6dc764252801a8f6af6ada019f659b1a6b4efce Load the MongoDB contributor snapshot and publish it to the live feed.
    async fn load(&self, at: DateTime) -> Result<Self::Snapshot> {
        let result = Self::compute(&self.0, at).await;
        match &result {
            Ok(snapshot) => self.1.publish(at.timestamp_millis(), snapshot.as_ref()),
            Err(_) => self.1.failed(),
        }
        result
    }
}

impl ContributorSource {
    // verus-boundary 406f9d2c46b1ee8122b1462986002727e52962617c89e4d212c117369a6ca28a Read the catalog from MongoDB under a deadline and construct the dated leaderboard snapshot.
    async fn compute(store: &store::Store, at: DateTime) -> Result<Arc<Leaderboard>> {
        let updated_at = at.try_to_rfc3339_string().map_err(|_| BAD_DATA)?;
        let rows = tokio::time::timeout(Duration::from_secs(8), async {
            let stamp = honors_projection::stamp(store).await.ok().flatten();
            match store.honors_projection.read(store, None, stamp).await {
                Some(rows) => Ok(rows),
                None => proofs::project_catalog(store, true).await,
            }
        })
        .await
        .map_err(|_| BAD_DATA)??;
        Ok(Arc::new(Leaderboard {
            updated_at,
            rankings: rank(rows)?,
        }))
    }
}

// verus-boundary 4c0006a87d16ddfdb5dd840e294f337a8ee24ff7bb00a0d56748ed78cfe19560 Load contributor ranks from the existing verified MongoDB projection and serialize the bounded public board.
pub(super) async fn build_shared(app: &App) -> Result<Vec<u8>> {
    let result = ContributorSource::compute(&app.store, DateTime::now()).await?;
    serde_json::to_vec(result.as_ref()).map_err(|_| BAD_DATA)
}

struct ApplyShared(Arc<Leaderboard>);

impl Message<ApplyShared> for ContributorBoard {
    type Reply = ();

    // verus-boundary 11f0551457209a55350c1165fe31e73ddc4cfff08a86248567284a27aec1dd0c Install the fenced board in the actor and publish it to the WebSocket feed.
    async fn handle(&mut self, shared: ApplyShared, _: &mut Context<Self, ()>) {
        self.source.1.replace_shared(shared.0.as_ref());
        self.replace(shared.0);
    }
}

// verus-boundary d22b30fa1b61e6203698034a5f745f81b189aa591f0cf607ff654d4b23ad22f6 Decode the shared contributor board and await the local Kameo consumer.
pub(super) async fn apply_shared(app: &App, bytes: &[u8]) -> Result<()> {
    let board = serde_json::from_slice(bytes).map_err(|_| BAD_DATA)?;
    app.leaderboard
        .ask(ApplyShared(Arc::new(board)))
        .await
        .map_err(|_| BAD_DATA)
}

pub(crate) struct HonorsChanged;

impl Message<HonorsChanged> for ContributorBoard {
    type Reply = ();

    // verus-boundary 8e849fc970d8f527b8161328e2a0a04fd7f4e2c6448a5fb1df711f71eb70b5d0 Refresh the Kameo snapshot after an honors notification and report source errors.
    async fn handle(&mut self, _: HonorsChanged, _: &mut Context<Self, ()>) {
        let at = DateTime::now();
        let mut job = crate::telemetry::job("contributors", "event");
        let result = self.source.load(at).await;
        job.finish(result.is_ok());
        match result {
            Ok(snapshot) => self.replace(snapshot),
            Err(error) => tracing::warn!(event = "honors_snapshot_refresh_failed", code = error.1),
        }
    }
}

impl RecentHighlight {
    // verus-boundary 3e1bef4888d78053dc25f76d6588696003af4ea2f9b496db2ad97dc72537384e Decode the receipt, title, account and date fields needed by the public highlight.
    fn from_row(row: &proofs::CatalogRow, receipt: &proofs::ProjectionReceipt) -> Result<Self> {
        let title = |locale| {
            proofs::projected_title(&row.problem, locale)
                .or_else(|| {
                    (locale == "en")
                        .then(|| row.problem.get_str("title").ok())
                        .flatten()
                })
                .and_then(crate::publishing::readable_plain)
                .map(str::to_owned)
        };
        Ok(Self {
            problem_id: row.problem_id().to_owned(),
            title_en: title("en"),
            title_zh: title("zh"),
            verdict: receipt.record.verdict,
            classification: proofs::projected_category(&row.problem),
            verified_at: proofs::verified_at(receipt.id),
            proof_sha: receipt.record.proof_sha.clone(),
            pull_request_number: receipt.pull_request_number().to_owned(),
            author: receipt.author().ok_or(BAD_DATA)?.clone(),
        })
    }

    // verus-boundary b7972cd307c03d2f7b635a5e037ed0f5e52b113cf17eb8acf149523e4e51a7e7 Copy the public problem fields from a highlight into the representative solution wire shape.
    fn representative(&self) -> RepresentativeSolution {
        RepresentativeSolution {
            problem_id: self.problem_id.clone(),
            verdict: self.verdict,
            title_en: self.title_en.clone(),
            title_zh: self.title_zh.clone(),
            verified_at: Some(self.verified_at.clone()),
        }
    }
}

#[derive(Default)]
struct AuthorRanking {
    totals: proofs::ProofHonorsTotals,
    login_receipt: Option<Arc<proofs::ProjectionReceipt>>,
    overall: Option<RepresentativeSolution>,
    formalization: Option<RepresentativeSolution>,
    open_resolution: Option<RepresentativeSolution>,
}

// verus-boundary 8f3088d490c0cfbf18e21d2be70e483b5f03a8a211d94a5fc85ddc0c0260db11 Projects BSON receipts into rankings using verified ordering, representative selection and checked author and global totals, returning the leaderboard data error on overflow.
fn rank(mut rows: Vec<proofs::CatalogRow>) -> Result<Rankings> {
    rows.retain(|row| row.accepted.is_some());
    rows.sort_unstable_by(|a, b| {
        let date =
            |row: &proofs::CatalogRow| row.accepted.as_ref().map(|receipt| receipt.id.timestamp());
        crate::catalog_policy::portal::highlight_order(
            date(a).cmp(&date(b)),
            a.problem_id().cmp(b.problem_id()),
        )
    });

    let mut authors: HashMap<u64, AuthorRanking> = HashMap::new();
    let mut recent = Vec::with_capacity(3);
    let mut total = proofs::ProofHonorsTotals::default();
    for row in rows {
        let receipt = row.accepted.as_ref().ok_or(BAD_DATA)?;
        let highlight = RecentHighlight::from_row(&row, receipt)?;
        let id = highlight.author.github_id.parse().map_err(|_| BAD_DATA)?;
        let author = authors.entry(id).or_default();
        (author.totals, total) = (
            author
                .totals
                .with_receipt(highlight.classification, highlight.verdict)
                .ok_or(BAD_DATA)?,
            total
                .with_receipt(highlight.classification, highlight.verdict)
                .ok_or(BAD_DATA)?,
        );
        if author
            .login_receipt
            .as_ref()
            .is_none_or(|last| last.login_order() < receipt.login_order())
        {
            author.login_receipt = Some(receipt.clone());
        }
        let selected = crate::catalog_policy::portal::representatives(
            highlight.classification.category,
            author.overall.is_some(),
            author.formalization.is_some(),
            author.open_resolution.is_some(),
        );
        if selected.overall {
            author.overall = Some(highlight.representative());
        }
        if selected.formalization {
            author.formalization = Some(highlight.representative());
        }
        if selected.open_resolution {
            author.open_resolution = Some(highlight.representative());
        }
        if crate::catalog_policy::portal::include_highlight(recent.len()) {
            recent.push(highlight);
        }
    }
    if !total.consistent() {
        return Err(BAD_DATA);
    }
    let mut rankings = Rankings {
        totals: Some(LeaderboardTotals {
            discoverers: authors.len() as u64,
            accepted_solutions: total.accepted_solutions,
            formalizations: total.formalizations,
            open_resolutions: total.open_resolutions,
            uncategorized: total.uncategorized,
            other_source_forms: total.other_source_forms,
        }),
        recent_highlights: Some(recent),
        ..Default::default()
    };
    for (id, author) in authors {
        let github_id = id.to_string();
        let login = author
            .login_receipt
            .as_deref()
            .and_then(proofs::ProjectionReceipt::author)
            .ok_or(BAD_DATA)?
            .login
            .clone();
        let formalizations = author.totals.formalizations as i64;
        let open_resolutions = author.totals.open_resolutions as i64;
        if let Some(representative) = author.formalization {
            rankings.formalizations.push(CategoryEntry {
                github_id: github_id.clone(),
                login: login.clone(),
                count: formalizations,
                representative: Some(representative),
            });
        }
        if let Some(representative) = author.open_resolution {
            rankings.open_resolutions.push(CategoryEntry {
                github_id: github_id.clone(),
                login: login.clone(),
                count: open_resolutions,
                representative: Some(representative),
            });
        }
        rankings.entries.push(LeaderboardEntry {
            github_id,
            login,
            accepted_solutions: author.totals.accepted_solutions as i64,
            formalizations,
            open_resolutions,
            other_source_forms: author.totals.other_source_forms,
            representative: author.overall,
        });
    }
    let compare = |a: i64, a_id: &str, b: i64, b_id: &str| {
        crate::catalog_policy::portal::contributor_order(
            a,
            b,
            a_id.len(),
            b_id.len(),
            a_id.cmp(b_id),
        )
    };
    rankings.entries.sort_unstable_by(|a, b| {
        compare(
            a.accepted_solutions,
            &a.github_id,
            b.accepted_solutions,
            &b.github_id,
        )
    });
    crate::catalog_policy::portal::top_contributors(&mut rankings.entries);
    for entries in [&mut rankings.formalizations, &mut rankings.open_resolutions] {
        entries.sort_unstable_by(|a, b| compare(a.count, &a.github_id, b.count, &b.github_id));
        crate::catalog_policy::portal::top_contributors(entries);
    }
    Ok(rankings)
}

/// Rank public proof contributors by first accepted solutions, refreshed in ten-minute UTC windows.
#[utoipa::path(get, path = "/api/v1/leaderboard", operation_id = "getContributorLeaderboard",
    responses((status = 200, description = "Independent top 100 contributors per category by positive count, plus the overall top 100. Ties are ordered by ascending numeric GitHub ID.", body = Leaderboard),
        (status = 503, description = "The first successful snapshot is not yet available")))]
// verus-boundary da8df7aa9bc2bbbd1546792a68e3de9f3dd8579fcf12ed5f951b7d7b8bffef74 Serve the latest serialized leaderboard with its JSON content type.
pub(super) async fn read(State(app): State<App>) -> Result<impl IntoResponse> {
    let snapshot = app.leaderboard_feed.snapshot().ok_or(BAD_DATA)?;
    Ok((
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        snapshot,
    ))
}
