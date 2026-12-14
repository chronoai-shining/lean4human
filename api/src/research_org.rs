//! Public research organizations. The source only reads projected contributions.
//! The actor aggregates by consent term so withdrawals apply even to a warm snapshot.
use super::*;
use axum::extract::{Path, Query};
use futures_util::TryStreamExt;
use mongodb::bson::{doc, DateTime, Document};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use utoipa::ToSchema;

pub(crate) mod account;
mod policy;
pub(crate) mod projection;
#[cfg(test)]
mod tests;

const AFFILIATIONS: &str = "researchAffiliations";
const PROFILES: &str = "researchOrganizations";
const CONTRIBUTIONS: &str = "organizationContributions";
const UNAVAILABLE: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "organization_unavailable");
const LIMIT: u64 = 20;

// verus-boundary 1155d0fdb5472aa76282cb81371a640312d464322208b2df47a3b2248a9e4801 Register the research organization routes with Axum.
pub(crate) fn routes() -> Router<App> {
    account::routes()
        .route("/api/v1/research-organizations/leaderboard", get(board))
        .route("/api/v1/research-organizations/{id}", get(profile))
}

pub(super) type Board = snapshots::PeriodicSnapshot<Source>;
pub(super) struct Source(pub(super) Arc<store::Store>);
pub(super) struct Counts {
    at: String,
    terms: Vec<TermCount>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TermCount {
    public_id: String,
    term_id: String,
    github_id: String,
    category: String,
    count: u64,
}

// verus-boundary 8c38b0bc892d227ef18ccb6fb54ddda7a4c4907e1e8afcbff32ee0c10f5a5e3d Select a typed MongoDB collection from the shared store.
fn collection(store: &store::Store, name: &str) -> mongodb::Collection<Document> {
    store.db.collection(name)
}

// Ignore tombstones and require a current, published match for the accepted pointer.
// verus-boundary f6f1651075bb34754a0b231649ed512b019500d5c2f0e96092b783877400414d Encode the MongoDB lookup for ready problems and the accepted proof and author pointer.
fn active_rows(mut filter: Document) -> Vec<Document> {
    filter.insert("receiptId", doc! {"$type":"objectId"});
    vec![
        doc! {"$match": filter},
        doc! {"$lookup":{
            "from":"proofProblems","localField":"_id","foreignField":"problemId",
            "let":{"receipt":"$receiptId","author":"$githubId"},
            "pipeline":[{"$match":{"stage":"ready","$expr":{"$and":[
                {"$eq":["$acceptedSolution.proofId","$$receipt"]},
                {"$eq":["$publicEvidence.acceptedProof.author.githubId","$$author"]}
            ]}}},{"$project":{"_id":1}}],"as":"active"
        }},
        doc! {"$match":{"active.0":{"$exists":true}}},
    ]
}

impl snapshots::SnapshotSource for Source {
    type Snapshot = Arc<Counts>;
    type Changes = ();
    const UNAVAILABLE: ApiError = crate::research_org::UNAVAILABLE;
    const TIMING_OPERATION: &'static str = "research_organization_board";

    // verus-boundary 18e0f236052a6fee0ef3298fdf6ca14c973939de61c68877b985f32b23d40eb2 Select the local Kameo scheduler for this derived snapshot.
    fn shared(&self) -> bool {
        false
    }

    // verus-boundary 27acd0bdce160b1cda4997d9fe46cd5de76692c24a1221133147430716ec080f Read grouped eligible MongoDB contributions and timestamp the Kameo snapshot.
    async fn load(&self, at: DateTime) -> Result<Self::Snapshot> {
        let mut pipeline =
            active_rows(doc! {"category":{"$in":["formalizations","openResolutions"]}});
        pipeline.extend([
            doc! {"$group":{"_id":{"termId":"$termId","publicId":"$publicId","githubId":"$githubId",
            "category":"$category"},"count":{"$sum":1}}},
            doc! {"$replaceWith":{"$mergeObjects":["$_id",{"count":"$count"}]}},
        ]);
        let terms = collection(&self.0, CONTRIBUTIONS)
            .aggregate(pipeline)
            .max_time(problems::MAX_TIME)
            .with_type::<TermCount>()
            .await?
            .try_collect()
            .await?;
        Ok(Arc::new(Counts {
            at: at.try_to_rfc3339_string().map_err(|_| UNAVAILABLE)?,
            terms,
        }))
    }
}

#[derive(Deserialize)]
struct Published {
    #[serde(rename = "_id")]
    id: String,
    name: String,
    published: bool,
    listed: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct OrganizationRank {
    id: String,
    name: String,
    rank: usize,
    count: u64,
    contributors: usize,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizationBoard {
    updated_at: String,
    formalizations: Vec<OrganizationRank>,
    open_resolutions: Vec<OrganizationRank>,
}

#[derive(Deserialize, Hash, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Grant {
    public_id: String,
    id: String,
    github_id: String,
}

// verus-boundary 89f8e12c4338241aefeadab3d60dd47655a27dbdd0f7bb6f828ad4be895fa468 Load current term identifiers and disclosure flags from MongoDB for snapshot readers.
async fn grants(store: &store::Store, ids: Vec<&str>) -> Result<HashSet<Grant>> {
    Ok(collection(store,AFFILIATIONS).aggregate([
        doc!{"$match":{"terms.id":{"$in":&ids}}},
        doc!{"$unwind":"$terms"},
        doc!{"$match":{"terms.id":{"$in":&ids},"terms.shared":true,"terms.githubId":{"$type":"string"}}},
        doc!{"$replaceWith":"$terms"},
    ]).max_time(problems::MAX_TIME).with_type::<Grant>().await?.try_collect().await?)
}

// verus-boundary c182ba6bed2f81c5f487ed64e0a6120c1af2b09f864e2ecd4b94c7ee13df1bb4 Group MongoDB totals by public organization with visible and contributor_rank, retaining distinct authors.
fn ranks(
    terms: &[TermCount],
    category: &str,
    current: &HashSet<Grant>,
    profiles: &HashMap<String, Published>,
) -> Result<Vec<OrganizationRank>> {
    let mut totals = BTreeMap::new();
    for term in terms.iter().filter(|term| term.category == category) {
        let Some(org) = profiles.get(&term.public_id) else {
            continue;
        };
        let consent = current.contains(&Grant {
            public_id: term.public_id.clone(),
            id: term.term_id.clone(),
            github_id: term.github_id.clone(),
        });
        if !policy::visible(org.published, org.listed, consent) {
            continue;
        }
        let (sum, authors) = totals.entry(&org.id).or_insert((0u64, HashSet::new()));
        *sum = sum.checked_add(term.count).ok_or(UNAVAILABLE)?;
        authors.insert(&term.github_id);
    }
    let mut rows = totals
        .into_iter()
        .map(|(id, (count, authors))| OrganizationRank {
            id: id.clone(),
            name: profiles[id].name.clone(),
            rank: 0,
            count,
            contributors: authors.len(),
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|row| std::cmp::Reverse(row.count));
    let (mut last, mut rank) = (None, 0);
    for (i, row) in rows.iter_mut().enumerate() {
        rank =
            publication_policy::revisions::contributor_rank(i + 1, rank, last == Some(row.count));
        row.rank = rank;
        last = Some(row.count);
    }
    Ok(rows)
}

#[utoipa::path(get,path="/api/v1/research-organizations/leaderboard",
    responses((status=200,description="Published organizations by accepted solutions",body=OrganizationBoard),
    (status=503,description="Snapshot or visibility data unavailable")))]
// verus-boundary 0cb93a4639387709fcc396357a8021387cfdb4410a3f6c583e27aaa0585f4f2f Ask the snapshot actor for counts and join current MongoDB disclosure records before responding.
pub(crate) async fn board(State(app): State<App>) -> Result<Json<OrganizationBoard>> {
    let counts = app
        .research_board
        .ask(snapshots::GetSnapshot)
        .await
        .map_err(|_| UNAVAILABLE)?;
    let current = grants(
        &app.store,
        counts.terms.iter().map(|t| t.term_id.as_str()).collect(),
    )
    .await?;
    let profiles = app
        .store
        .db
        .collection::<Published>(PROFILES)
        .find(doc! {"published":true,"listed":true})
        .max_time(problems::MAX_TIME)
        .await?
        .map_ok(|p| (p.id.clone(), p))
        .try_collect::<HashMap<_, _>>()
        .await?;
    Ok(Json(OrganizationBoard {
        updated_at: counts.at.clone(),
        formalizations: ranks(&counts.terms, "formalizations", &current, &profiles)?,
        open_resolutions: ranks(&counts.terms, "openResolutions", &current, &profiles)?,
    }))
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizationWork {
    problem_id: String,
    login: String,
    github_id: String,
    verified_at: String,
    category: String,
    verdict: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title_zh: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title_en: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizationProfile {
    id: String,
    name: String,
    total: u64,
    formalizations: u64,
    open_resolutions: u64,
    contributors: u64,
    next_offset: Option<u64>,
    entries: Vec<OrganizationWork>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Summary {
    total: u64,
    formalizations: u64,
    open_resolutions: u64,
    contributors: u64,
}

#[derive(Deserialize)]
struct Page {
    summary: Vec<Summary>,
    entries: Vec<OrganizationWork>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OrgQuery {
    #[serde(default)]
    offset: u32,
}

#[utoipa::path(get,path="/api/v1/research-organizations/{id}",
    params(("id"=String,Path,description="Public organization ID"),("offset"=Option<u32>,Query,description="Number of contributions to skip")),
    responses((status=200,description="Public research organization and visible accepted solutions",body=OrganizationProfile),
        (status=404,description="No published organization"),(status=503,description="Organization unavailable")))]
// verus-boundary 455934e00361a488dd612e44a9dc568ae36a4cee6ef97b337bec1e2577609664 Load the published profile and paginated MongoDB facet, using next_page for its offset.
pub(crate) async fn profile(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(query): Query<OrgQuery>,
) -> Result<Json<OrganizationProfile>> {
    let store = &app.store;
    let org = store
        .db
        .collection::<Published>(PROFILES)
        .find_one(doc! {"_id": &id,"published":true})
        .await?
        .ok_or(MISSING)?;
    let mut pipeline = active_rows(doc! {"publicId": &id});
    pipeline.extend([
        doc!{"$lookup":{"from":AFFILIATIONS,"localField":"termId","foreignField":"terms.id",
            "let":{"term":"$termId","author":"$githubId"},
            "pipeline":[{"$unwind":"$terms"},{"$match":{"terms.shared":true,"terms.publicId":&id,
                "$expr":{"$and":[{"$eq":["$terms.id","$$term"]},{"$eq":["$terms.githubId","$$author"]}]}}},
                {"$project":{"_id":1}}],"as":"grant"}},
        doc!{"$match":{"grant.0":{"$exists":true}}},
        doc!{"$facet":{
            "summary":[{"$group":{"_id":"$githubId","total":{"$sum":1},
                "formalizations":{"$sum":{"$cond":[{"$eq":["$category","formalizations"]},1,0]}},
                "openResolutions":{"$sum":{"$cond":[{"$eq":["$category","openResolutions"]},1,0]}}
            }},{"$group":{"_id":null,"contributors":{"$sum":1},"total":{"$sum":"$total"},
                "formalizations":{"$sum":"$formalizations"},"openResolutions":{"$sum":"$openResolutions"}}}],
            "entries":[{"$sort":{"verifiedAt":-1,"_id":1}},{"$skip":i64::from(query.offset)},{"$limit":LIMIT as i64},
                {"$project":{"_id":0,"problemId":"$_id","githubId":1,"login":1,"title":1,"titleZh":1,"titleEn":1,
                    "verifiedAt":{"$dateToString":{"date":"$verifiedAt"}},"category":1,"verdict":1}}]
        }},
    ]);
    let page = collection(store, CONTRIBUTIONS)
        .aggregate(pipeline)
        .max_time(problems::MAX_TIME)
        .with_type::<Page>()
        .await?
        .try_next()
        .await?
        .ok_or(UNAVAILABLE)?;
    let s = page.summary.into_iter().next().unwrap_or_default();
    Ok(Json(OrganizationProfile {
        id,
        name: org.name,
        total: s.total,
        contributors: s.contributors,
        formalizations: s.formalizations,
        open_resolutions: s.open_resolutions,
        next_offset: policy::next_page(u64::from(query.offset), LIMIT, s.total),
        entries: page.entries,
    }))
}
