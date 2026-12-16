use super::*;
use crate::{catalog_policy::HonorClassification, proofs::ProofHonorsTotals};
use axum::extract::{
    rejection::{PathRejection, QueryRejection},
    Path, Query,
};
use hashlink::LruCache;
use honors_projection::ProjectionStamp;
use mongodb::bson::{doc, Bson, DateTime, Document};
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::HashMap, sync::Weak, time::Instant};
use tokio::sync::{Mutex, OnceCell};
use utoipa::ToSchema;

const BAD_QUERY: ApiError = ApiError(StatusCode::BAD_REQUEST, "invalid_contributor_query");
const BAD_DATA: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "contributor_data_unavailable",
);
const NOT_FOUND: ApiError = ApiError(StatusCode::NOT_FOUND, "contributor_not_found");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ContributorQuery {
    before: Option<String>,
    limit: Option<String>,
    locale: Option<String>,
}

// verus-boundary 4ccadf4e722c23228739ccb323e36db4ceb502685d864fba8e49d83f70fcd086 Parse a URL cursor, validate its components with contributor_cursor and create a BSON date.
fn parse_before(cursor: &str) -> Result<(DateTime, &str)> {
    let (at, problem_id) = cursor.split_once(':').ok_or(BAD_QUERY)?;
    let millis = at.parse::<i64>().map_err(|_| BAD_QUERY)?;
    if !crate::catalog_policy::portal::contributor_cursor(
        millis,
        at == "0",
        proofs::decimal(at),
        crate::problem_ids::valid(problem_id),
    ) {
        return Err(BAD_QUERY);
    }
    Ok((DateTime::from_millis(millis), problem_id))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContributorWork {
    problem_id: String,
    title: String,
    status: proofs::ProofVerdict,
    #[serde(flatten)]
    classification: HonorClassification,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    literature: Option<problems::Literature>,
    inscription: proofs::ProofInscription,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublicContributorProfile {
    github_id: String,
    login: String,
    summary: ProofHonorsTotals,
    works: Vec<ContributorWork>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_before: Option<String>,
}

pub(crate) struct IndexedWork {
    pub(crate) problem_id: String,
    pub(crate) receipt: Arc<proofs::ProjectionReceipt>,
    pub(crate) classification: HonorClassification,
    decision: proofs::ProofVerdict,
    repository: url::Url,
}

impl IndexedWork {
    // verus-boundary 5f29b65285afda32902014d64a2f97e5886bb5a8e8844e0f50c3ba04fa54d09b Project an ObjectId timestamp and the public problem ID to the index ordering tuple.
    fn cursor(&self) -> (Reverse<DateTime>, &str) {
        (Reverse(self.receipt.id.timestamp()), &self.problem_id)
    }
}

pub(crate) struct ContributorIndex {
    login: Option<String>,
    pub(crate) summary: ProofHonorsTotals,
    pub(crate) works: Vec<IndexedWork>,
    pub(crate) receipts: Vec<Arc<proofs::ProjectionReceipt>>,
}

impl ContributorIndex {
    // verus-boundary 1a8d6b600e4d26a3e84da16696bf4040a2a15c28e316150d5e87cdf9196a43b5 Reads the author's receipt projection and builds ordered works and verified honors totals, returning the profile data error on overflow.
    async fn load(
        store: &store::Store,
        github_id: &str,
        stamp: Option<ProjectionStamp>,
    ) -> Result<Self> {
        let (receipts, rows) = proofs::author_catalog(store, github_id, stamp).await?;
        let mut works = Vec::new();
        let mut summary = ProofHonorsTotals::default();
        for row in rows {
            let (Some(decision), Some(receipt), Some(repository)) =
                (row.decision, row.accepted.as_ref(), row.repository())
            else {
                continue;
            };
            let classification = proofs::projected_category(&row.problem);
            summary = summary
                .with_receipt(classification, receipt.record.verdict)
                .ok_or(BAD_DATA)?;
            works.push(IndexedWork {
                problem_id: row.problem_id().to_owned(),
                receipt: receipt.clone(),
                classification,
                decision,
                repository,
            });
        }
        if !summary.consistent() {
            return Err(BAD_DATA);
        }
        works.sort_unstable_by(|a, b| a.cursor().cmp(&b.cursor()));
        let login = works
            .iter()
            .max_by(|a, b| a.receipt.login_order().cmp(&b.receipt.login_order()))
            .and_then(|work| work.receipt.author())
            .map(|author| author.login.clone());
        Ok(Self {
            login,
            summary,
            works,
            receipts,
        })
    }
}

const PROFILE_TTL: Duration = Duration::from_secs(30);

struct CachedProfile {
    stamp: ProjectionStamp,
    started: Instant,
    index: Arc<ContributorIndex>,
}

type ProfileLoad = OnceCell<Result<Arc<ContributorIndex>>>;

struct ProfileCache {
    entries: LruCache<String, CachedProfile>,
    pending: HashMap<(String, ProjectionStamp), Weak<ProfileLoad>>,
}

pub(crate) struct ContributorProfiles {
    store: Arc<store::Store>,
    profiles: Mutex<ProfileCache>,
}

impl ContributorProfiles {
    // verus-boundary f4564e5de5f77371528f3249a3877bfe6b72836d2c0d2043ed89bb586825ecd5 Initialize the bounded LRU and transient MongoDB load handles.
    pub(crate) fn new(store: Arc<store::Store>, capacity: usize) -> Self {
        Self {
            store,
            profiles: Mutex::new(ProfileCache {
                entries: LruCache::new(capacity),
                pending: HashMap::new(),
            }),
        }
    }

    // verus-boundary 30853dad4b06e3b28651d7fea3df15d2866ebe0dabaddc05da231387ed38eedd Read MongoDB projection metadata, apply profile_cache_hit and share concurrent queries through a Tokio OnceCell keyed by author and published stamp.
    async fn lookup(
        &self,
        github_id: &str,
        started: Instant,
    ) -> Result<(Arc<ContributorIndex>, bool)> {
        let Some(stamp) = honors_projection::stamp(&self.store).await.ok().flatten() else {
            let index = ContributorIndex::load(&self.store, github_id, None).await?;
            return Ok((Arc::new(index), false));
        };
        let load = {
            let mut profiles = self.profiles.lock().await;
            if let Some(entry) = profiles.entries.get(github_id) {
                if crate::catalog_policy::portal::profile_cache_hit(
                    stamp == entry.stamp,
                    entry.started.elapsed() < PROFILE_TTL,
                ) {
                    return Ok((entry.index.clone(), true));
                }
                if entry.started <= started {
                    profiles.entries.remove(github_id);
                }
            }
            // Only active requests own the result. Cancellation and failure leave
            // no persistent entry and never evict a different author's profile.
            profiles.pending.retain(|_, slot| slot.strong_count() != 0);
            let slot = profiles
                .pending
                .entry((github_id.to_owned(), stamp))
                .or_default();
            slot.upgrade().unwrap_or_else(|| {
                let load = Arc::new(OnceCell::new());
                *slot = Arc::downgrade(&load);
                load
            })
        };
        let index = load
            .get_or_init(|| self.load(github_id, stamp, started))
            .await;
        Ok((index.clone()?, false))
    }

    // verus-boundary 67c7d2e5846586c1761d552a3de4f1d55c2580b0fa6fa04801489be39188368a Recheck the MongoDB revision and apply profile_cache_admit before updating the process LRU.
    async fn load(
        &self,
        github_id: &str,
        version: ProjectionStamp,
        started: Instant,
    ) -> Result<Arc<ContributorIndex>> {
        let index = Arc::new(ContributorIndex::load(&self.store, github_id, Some(version)).await?);
        if index.login.is_some() {
            let observed = honors_projection::stamp(&self.store).await.ok().flatten();
            let mut profiles = self.profiles.lock().await;
            let existing = profiles.entries.peek(github_id);
            if crate::catalog_policy::portal::profile_cache_admit(
                observed == Some(version),
                existing.is_none_or(|entry| entry.started <= started),
                started.elapsed() < PROFILE_TTL,
            ) {
                profiles.entries.insert(
                    github_id.to_owned(),
                    CachedProfile {
                        stamp: version,
                        started,
                        index: index.clone(),
                    },
                );
            }
        }
        Ok(index)
    }

    // verus-boundary 90213badf28e9df2047d564d13d7d412a41d418a7657d66d9a134c8a5a45c855 Bound one profile request's database work and report the cache outcome to the existing timing log.
    pub(crate) async fn read(&self, github_id: &str) -> Result<Arc<ContributorIndex>> {
        let started = Instant::now();
        let result = tokio::time::timeout(Duration::from_secs(8), self.lookup(github_id, started))
            .await
            .unwrap_or(Err(BAD_DATA));
        let outcome = match &result {
            Ok((_, true)) => "hit",
            Ok((_, false)) => "miss",
            Err(_) => "error",
        };
        logging::operation_timing("contributor_profile_cache", outcome, started);
        result.map(|(index, _)| index)
    }
}

// verus-boundary 08bcd4c46d8991b7744cc56751bda040395d675d9aeed4a83225ee1dc514f01a Extract the contribution SHA and kind from a stored BSON literature reference.
fn contribution_reference(problem: &Document) -> Option<(&str, &str)> {
    let reference = problem
        .get_array("references")
        .ok()?
        .iter()
        .filter_map(Bson::as_document)
        .find(|reference| {
            reference.get_str("role").is_ok() && reference.get_document("contribution").is_ok()
        })?
        .get_document("contribution")
        .ok()?;
    Some((
        reference.get_str("proofSha").ok()?,
        reference.get_str("kind").ok()?,
    ))
}

// verus-boundary 88c0787477d43a8948515a6d6b3f597881b47f2875c80805439d3c24ecee32bd Join MongoDB records and use credited_contribution and public_literature to project the public page.
async fn page_works(
    store: &store::Store,
    locale: &str,
    works: &[IndexedWork],
) -> Result<Vec<ContributorWork>> {
    if works.is_empty() {
        return Ok(Vec::new());
    }
    let mut filter = problems::ready();
    filter.insert(
        "problemId",
        doc! {"$in": works.iter().map(|work| &work.problem_id).collect::<Vec<_>>(), "$type": "string"},
    );
    let mut projection = proofs::problem_projection(false);
    projection.extend(doc! {
        "title": 1, "translations.en.title": 1, "translations.zh.title": 1,
        "publishedAt": 1, "references": 1, "targetRegistration.authors": 1,
    });
    let rows = proofs::flat_find(&store.problems_with_decisions(), filter, projection).await?;
    let problems: HashMap<_, _> = rows
        .iter()
        .filter_map(|row| Some((row.get_str("problemId").ok()?, row)))
        .collect();

    // Literature annotations identify a closing receipt by proof SHA, which
    // may differ from the first accepted receipt.
    let mut additional = Vec::new();
    let mut claims = HashMap::new();
    for work in works {
        let problem = problems.get(work.problem_id.as_str()).ok_or(BAD_DATA)?;
        let pointer = problem
            .get_document("acceptedSolution")
            .map_err(|_| BAD_DATA)?;
        if !crate::catalog_policy::portal::profile_work_current(
            pointer.get_object_id("proofId").ok() == Some(work.receipt.id),
            pointer
                .get_str("mergeSha")
                .is_ok_and(|sha| sha.len() == 40 && proofs::sha(sha)),
            proofs::receipt_matches(problem, &work.receipt),
        ) {
            return Err(BAD_DATA);
        }
        let Some((sha, kind)) = contribution_reference(problem) else {
            continue;
        };
        if !matches!(kind, "open-resolution" | "special-case")
            && !(work.decision == proofs::ProofVerdict::Proved
                && matches!(kind, "formalized-proof" | "independent-proof"))
        {
            continue;
        }
        claims.insert(work.problem_id.as_str(), sha);
        if work.receipt.record.proof_sha != sha || work.receipt.record.verdict != work.decision {
            additional.push(doc! {"repositoryId": &work.receipt.repository_id, "proofSha": sha});
        }
    }
    let other_receipts = if additional.is_empty() {
        Vec::new()
    } else {
        proofs::flat_find(
            &store.durable_collection(store::PROOF_RECORDS),
            doc! {"$or": additional},
            proofs::receipt_projection(),
        )
        .await?
        .iter()
        .filter_map(proofs::ProjectionReceipt::read)
        .collect()
    };

    works
        .iter()
        .map(|work| {
            let problem = problems[work.problem_id.as_str()];
            let verified = claims.get(work.problem_id.as_str()).copied().filter(|sha| {
                let matches = |receipt: &proofs::ProjectionReceipt| {
                    crate::catalog_policy::portal::credited_contribution(
                        receipt.record.proof_sha == *sha,
                        receipt.record.verdict == work.decision,
                        proofs::receipt_matches(problem, receipt),
                    )
                };
                matches(&work.receipt) || other_receipts.iter().any(matches)
            });
            let title = display_locales(locale)
                .filter_map(|code| proofs::projected_title(problem, code))
                .find_map(crate::publishing::readable_plain)
                .or_else(|| {
                    problem
                        .get_str("title")
                        .ok()
                        .and_then(crate::publishing::readable_plain)
                })
                .unwrap_or(&work.problem_id)
                .to_owned();
            let literature = problems::projected_literature(problem, locale, verified)?;
            let has_literature = crate::catalog_policy::portal::public_literature(
                !literature.roles.is_empty(),
                literature.origin.is_some(),
                !literature.original_authors.is_empty(),
                literature.contribution.is_some(),
            );
            Ok(ContributorWork {
                problem_id: work.problem_id.clone(),
                title,
                status: work.receipt.record.verdict,
                classification: work.classification,
                published_at: problem.get_datetime("publishedAt").ok().and_then(|date| {
                    time::OffsetDateTime::from_unix_timestamp_nanos(
                        i128::from(date.timestamp_millis()) * 1_000_000,
                    )
                    .ok()
                    .map(|at| {
                        format!(
                            "{}T{:02}:{:02}:{:02}.{:03}Z",
                            at.date(),
                            at.hour(),
                            at.minute(),
                            at.second(),
                            at.millisecond()
                        )
                    })
                }),
                literature: has_literature.then_some(literature),
                inscription: work.receipt.inscription(&work.repository),
            })
        })
        .collect()
}

#[utoipa::path(get, path = "/api/v1/contributors/{githubId}", operation_id = "getPublicContributorProfile",
    params(
        ("githubId" = String, Path, description = "Canonical positive decimal GitHub user ID"),
        ("before" = Option<String>, Query, description = "Exclusive cursor from nextBefore"),
        ("limit" = Option<u8>, Query, description = "Page size from 1 to 50. Defaults to 20."),
        ("locale" = Option<String>, Query, description = "Registered site language for problem titles and literature. Defaults to English.")
    ),
    responses(
        (status = 200, description = "Current first accepted solutions attributed to the GitHub user", body = PublicContributorProfile),
        (status = 400, description = "Invalid contributor ID or query"),
        (status = 404, description = "No current first accepted solutions"),
        (status = 503, description = "Contributor data unavailable")
    ))]
// verus-boundary c76851af3ab1183a379d35cf52e67f1e6c5d4cf59d34c86b1beeef1e048333c4 Decode the HTTP query and apply page_limit and page_end to the shared author index.
pub(crate) async fn read(
    State(app): State<App>,
    path: std::result::Result<Path<String>, PathRejection>,
    query: std::result::Result<Query<ContributorQuery>, QueryRejection>,
) -> Result<Json<PublicContributorProfile>> {
    let Path(github_id) = path.map_err(|_| invalid("invalid_contributor_id"))?;
    if !proofs::decimal(&github_id) {
        return Err(invalid("invalid_contributor_id"));
    }
    let Query(query) = query.map_err(|_| BAD_QUERY)?;
    let locale = LocaleQuery {
        locale: query.locale,
    }
    .resolve()
    .map_err(|_| BAD_QUERY)?;
    let limit = match query.limit.as_deref() {
        None => 20,
        Some(value) if proofs::decimal(value) => value.parse::<usize>().map_err(|_| BAD_QUERY)?,
        _ => return Err(BAD_QUERY),
    };
    if !crate::catalog_policy::portal::page_limit(limit) {
        return Err(BAD_QUERY);
    }
    let before = query.before.as_deref().map(parse_before).transpose()?;
    let index = app
        .contributor_profiles
        .read(&github_id)
        .await
        .map_err(|_| BAD_DATA)?;
    let login = index.login.clone().ok_or(NOT_FOUND)?;
    let start = before.map_or(0, |(at, id)| {
        index
            .works
            .partition_point(|work| work.cursor() <= (Reverse(at), id))
    });
    let end = crate::catalog_policy::portal::page_end(start, limit, index.works.len());
    let next_before = (end < index.works.len()).then(|| {
        let last = &index.works[end - 1];
        format!(
            "{}:{}",
            last.receipt.id.timestamp().timestamp_millis(),
            last.problem_id
        )
    });
    let works = page_works(&app.store, locale, &index.works[start..end]).await?;
    Ok(Json(PublicContributorProfile {
        github_id,
        login,
        summary: index.summary.clone(),
        works,
        next_before,
    }))
}
