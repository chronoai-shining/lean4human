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

// verus-boundary 03a49a469d9c15debafde9b1d5b1eac84d22ea14dc1a03781f60911ce215f78e Register the research organization routes with Axum.
pub(crate) fn routes() -> Router<App> {
    account::routes()
        .route("/api/v1/research-organizations", get(directory))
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
// verus-boundary 0f5fae0417383f979e1eb85b2c835605a974146c53f70e818c544c33bde5b960 Encode the MongoDB lookup for ready problems and the accepted proof and author pointer.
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
            ]}}},{"$project":{"_id":1,"subjects":1,"tags":1}}],"as":"active"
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
    #[serde(default)]
    description: String,
    #[serde(default)]
    website: String,
    #[serde(default, rename = "avatarUrl")]
    avatar_url: String,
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
// verus-boundary e208aae7104591435a544d92712f146c6385c8dfa56c6ffe8e96e615f4d3d98c Ask the snapshot actor for counts and join current MongoDB disclosure records before responding.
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
        .projection(doc! {"name":1,"published":1,"listed":1})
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

#[derive(Deserialize, Serialize, ToSchema)]
pub(crate) struct ResearchSubject {
    key: String,
    count: u64,
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizationAuthor {
    github_id: String,
    login: String,
    count: u64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizationProfile {
    id: String,
    name: String,
    description: String,
    website: String,
    avatar_url: String,
    total: u64,
    formalizations: u64,
    open_resolutions: u64,
    contributors: u64,
    subjects: Vec<ResearchSubject>,
    matched: u64,
    next_offset: Option<u64>,
    entries: Vec<OrganizationWork>,
    authors: Vec<OrganizationAuthor>,
    next_contributor_offset: Option<u64>,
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
struct Size {
    count: u64,
}

#[derive(Deserialize)]
struct Page {
    summary: Vec<Summary>,
    subjects: Vec<ResearchSubject>,
    matched: Vec<Size>,
    entries: Vec<OrganizationWork>,
    authors: Vec<OrganizationAuthor>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct OrgQuery {
    offset: u32,
    contributor_offset: u32,
    subject: String,
    category: Option<WorkCategory>,
    verdict: Option<Verdict>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum WorkCategory {
    Formalizations,
    OpenResolutions,
    Other,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Verdict {
    Proved,
    Disproved,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
enum Sort {
    #[default]
    Recent,
    Total,
    Name,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct DirectoryQuery {
    offset: u32,
    q: String,
    subject: String,
    sort: Sort,
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DirectoryEntry {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    website: String,
    #[serde(default)]
    avatar_url: String,
    total: u64,
    contributors: u64,
    subjects: Vec<ResearchSubject>,
    latest: Option<OrganizationWork>,
    #[serde(skip_serializing)]
    #[schema(ignore)]
    published: bool,
    #[serde(skip_serializing)]
    #[schema(ignore)]
    discoverable: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizationDirectory {
    total: u64,
    next_offset: Option<u64>,
    subjects: Vec<ResearchSubject>,
    entries: Vec<DirectoryEntry>,
}

#[derive(Deserialize)]
struct DirectoryPage {
    totals: Vec<Size>,
    subjects: Vec<ResearchSubject>,
    entries: Vec<DirectoryEntry>,
}

// verus-boundary a0dd98c6ece887f3038de36dfe54baf6bb5809deed1c35bd81f39101f19daf88 Pass raw query byte lengths and control character classification to valid_filters.
fn validate_filters(name: &str, subject: &str) -> Result<()> {
    if !policy::valid_filters(
        name.len(),
        subject.len(),
        name.chars().chain(subject.chars()).any(char::is_control),
    ) {
        return Err(invalid("invalid_research_filters"));
    }
    Ok(())
}

// Never count a term without matching the same organization and GitHub author.
// verus-boundary 47cb31340af1c50114baa125e0bfc56578a0635f92baea5d84094df1f4538a41 Encode the BSON join from current first solutions to matching published consent intervals and subject tags.
fn visible_works(filter: Document) -> Vec<Document> {
    let mut stages = active_rows(filter);
    stages.extend([
        doc! {"$lookup":{"from":AFFILIATIONS,"localField":"termId","foreignField":"terms.id",
        "let":{"term":"$termId","author":"$githubId","org":"$publicId"},
        "pipeline":[{"$unwind":"$terms"},{"$match":{"terms.shared":true,
            "$expr":{"$and":[{"$eq":["$terms.id","$$term"]},{"$eq":["$terms.githubId","$$author"]},
                {"$eq":["$terms.publicId","$$org"]}]}}},
            {"$project":{"_id":1}}],"as":"grant"}},
        doc! {"$match":{"grant.0":{"$exists":true}}},
        doc! {"$set":{"problem":{"$first":"$active"}}},
        doc! {"$set":{"subjects":{"$setUnion":[{"$ifNull":["$problem.subjects",
        {"$map":{"input":{"$filter":{"input":{"$ifNull":["$problem.tags",[]]},"as":"tag",
            "cond":{"$eq":["$$tag.category","subject"]}}},"as":"item","in":"$$item.key"}}]},[]]}}},
        doc! {"$unset":["problem","grant","active"]},
    ]);
    stages
}

// verus-boundary ed2adaeaa216c6f3b9446a98fdb220cd47b84a04a9960466d6540c6ebde93aef Build BSON group and sort stages for distinct subject keys.
fn subject_counts(field: &str) -> Vec<Document> {
    vec![
        doc! {"$unwind":"$subjects"},
        doc! {"$group":{"_id":field,"count":{"$sum":1}}},
        doc! {"$match":{"_id":{"$type":"string","$ne":""}}},
        doc! {"$sort":{"count":-1,"_id":1}},
        doc! {"$project":{"_id":0,"key":"$_id","count":1}},
    ]
}

// verus-boundary e1b266ec0814d65eebe7ce57a56047d61f549043b3642c8e97774d0175ce3da3 Encode MongoDB aggregation by GitHub author with latest verified login and category sums.
fn author_counts() -> Document {
    doc! {"$group":{"_id":"$githubId","total":{"$sum":1},
        "latest":{"$top":{"sortBy":{"verifiedAt":-1,"_id":1},"output":"$login"}},
        "formalizations":{"$sum":{"$cond":[{"$eq":["$category","formalizations"]},1,0]}},
        "openResolutions":{"$sum":{"$cond":[{"$eq":["$category","openResolutions"]},1,0]}}
    }}
}

// verus-boundary 26192167deb5b3c289c71099bdf627e96db9de6cba8a7bdd6e58068a6b905342 Construct BSON contributor and solution totals from grouped authors.
fn totals() -> Vec<Document> {
    vec![
        author_counts(),
        doc! {"$group":{"_id":null,"contributors":{"$sum":1},"total":{"$sum":"$total"},
        "formalizations":{"$sum":"$formalizations"},"openResolutions":{"$sum":"$openResolutions"}}},
    ]
}

// verus-boundary 9cf4cc555b7efea7e84c67b9f13e207387ac0780683b0a060771799b46904d94 Encode MongoDB sorting, pagination and projection of public receipt fields.
fn works_page(filter: &Document, offset: u32, limit: u64) -> Vec<Document> {
    vec![
        doc! {"$match":filter},
        doc! {"$sort":{"verifiedAt":-1,"_id":1}},
        doc! {"$skip":i64::from(offset)},
        doc! {"$limit":limit as i64},
        doc! {"$project":{"_id":0,"problemId":"$_id","githubId":1,"login":1,"title":1,"titleZh":1,"titleEn":1,
        "verifiedAt":{"$dateToString":{"date":"$verifiedAt"}},"category":1,"verdict":1}},
    ]
}

// verus-boundary b802d758878870f06ccf3dc68a130ebc52d3a44f4307b858d830863397c7e7d5 Render only URLs accepted by the same validated HTTPS parser as the profile writer.
fn safe_link(url: String) -> String {
    account::safe_https(&url).unwrap_or_default().to_owned()
}

// verus-boundary 355eaac08d72df866f474321fea3ff3d4fe41712a6b6a609321453adec70af0b Read the optional MongoDB facet count, where no group represents an empty result.
fn count(rows: &[Size]) -> u64 {
    rows.first().map_or(0, |s| s.count)
}

#[utoipa::path(get,path="/api/v1/research-organizations/{id}",
    params(("id"=String,Path,description="Public organization ID"),("offset"=Option<u32>,Query,description="Number of contributions to skip"),
        ("contributorOffset"=Option<u32>,Query,description="Number of contributors to skip"),
        ("subject"=Option<String>,Query,description="Exact subject key"),
        ("verdict"=Option<String>,Query,description="proved or disproved"),
        ("category"=Option<String>,Query,description="formalizations, openResolutions or other")),
    responses((status=200,description="Public organization, its contributors and accepted solutions",body=OrganizationProfile),
        (status=400,description="Invalid selection"),(status=404,description="No published organization"),(status=503,description="Organization unavailable")))]
// verus-boundary c7d0f2945bea18127b48df725c4fbdc04bb9f92d4ca06d4da27fce24897fdf6e Load the published profile and paginated MongoDB facet, using next_page for its offset.
pub(crate) async fn profile(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(query): Query<OrgQuery>,
) -> Result<Json<OrganizationProfile>> {
    validate_filters("", &query.subject)?;
    let store = &app.store;
    let org = store
        .db
        .collection::<Published>(PROFILES)
        .find_one(doc! {"_id": &id,"published":true})
        .await
        .map_err(|_| UNAVAILABLE)?
        .ok_or(MISSING)?;
    let mut filter = doc! {};
    if !query.subject.is_empty() {
        filter.insert("subjects", query.subject);
    }
    if let Some(category) = query.category {
        filter.insert(
            "category",
            mongodb::bson::serialize_to_bson(&category).map_err(|_| UNAVAILABLE)?,
        );
    }
    if let Some(verdict) = query.verdict {
        filter.insert(
            "verdict",
            mongodb::bson::serialize_to_bson(&verdict).map_err(|_| UNAVAILABLE)?,
        );
    }
    let mut pipeline = visible_works(doc! {"publicId": &id});
    pipeline.push(doc!{"$facet":{
        "summary":totals(),
        "subjects":subject_counts("$subjects"),
        "matched":[{"$match":&filter},{"$count":"count"}],
        "entries":works_page(&filter,query.offset,LIMIT),
        "authors":[author_counts(),{"$sort":{"total":-1,"_id":1}},{"$skip":i64::from(query.contributor_offset)},{"$limit":LIMIT as i64},
            {"$project":{"_id":0,"githubId":"$_id","login":"$latest","count":"$total"}}]
    }});
    let page = collection(store, CONTRIBUTIONS)
        .aggregate(pipeline)
        .max_time(problems::MAX_TIME)
        .with_type::<Page>()
        .await?
        .try_next()
        .await
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNAVAILABLE)?;
    let s = page.summary.into_iter().next().unwrap_or_default();
    let matched = count(&page.matched);
    Ok(Json(OrganizationProfile {
        id,
        name: org.name,
        description: org.description,
        website: safe_link(org.website),
        avatar_url: safe_link(org.avatar_url),
        total: s.total,
        contributors: s.contributors,
        formalizations: s.formalizations,
        open_resolutions: s.open_resolutions,
        subjects: page.subjects,
        matched,
        next_offset: policy::next_page(u64::from(query.offset), LIMIT, matched),
        entries: page.entries,
        authors: page.authors,
        next_contributor_offset: policy::next_page(
            u64::from(query.contributor_offset),
            LIMIT,
            s.contributors,
        ),
    }))
}

// verus-boundary a11c1c4dc6aabe2d6d11251ce6c334a3f0953860098b3d74387a660dbe1700dc Encode organization opt-in, literal name search, subject selection and pagination in a MongoDB pipeline.
fn catalog_pipeline(query: DirectoryQuery) -> Vec<Document> {
    let mut filter = doc! {"published":true,"discoverable":true};
    if !query.q.trim().is_empty() {
        filter.insert("$expr",doc!{"$gte":[{"$indexOfCP":[{"$toLower":"$name"},{"$toLower":{"$literal":query.q.trim()}}]},0]});
    }
    let mut joined = visible_works(doc! {});
    joined.push(doc! {"$facet":{
        "summary":totals(),
        "subjects":subject_counts("$subjects"),
        "latest":works_page(&doc!{},0,1)
    }});
    let subject = if query.subject.is_empty() {
        doc! {}
    } else {
        doc! {"subjects.key":query.subject}
    };
    let order = match query.sort {
        Sort::Recent => doc! {"latest.verifiedAt":-1,"name":1,"id":1},
        Sort::Total => doc! {"total":-1,"name":1,"id":1},
        Sort::Name => doc! {"name":1,"id":1},
    };
    vec![
        doc! {"$match":filter},
        doc! {"$lookup":{"from":CONTRIBUTIONS,"localField":"_id","foreignField":"publicId","pipeline":joined,"as":"works"}},
        doc! {"$set":{"works":{"$first":"$works"}}},
        doc! {"$project":{"_id":0,"id":"$_id","name":1,"website":1,"description":1,"avatarUrl":1,"published":1,"discoverable":1,
        "subjects":{"$ifNull":["$works.subjects",[]]},
        "latest":{"$first":"$works.latest"},
        "total":{"$ifNull":[{"$first":"$works.summary.total"},0]},
        "contributors":{"$ifNull":[{"$first":"$works.summary.contributors"},0]}}},
        doc! {"$facet":{
            "subjects":subject_counts("$subjects.key"),
            "totals":[{"$match":&subject},{"$count":"count"}],
            "entries":[{"$match":subject},{"$sort":order},{"$skip":i64::from(query.offset)},{"$limit":LIMIT as i64}]
        }},
    ]
}

#[utoipa::path(get,path="/api/v1/research-organizations",
    params(("q"=Option<String>,Query,description="Organization name fragment"),
        ("subject"=Option<String>,Query,description="Exact subject key"),("sort"=Option<String>,Query,description="recent, name or total"),
        ("offset"=Option<u32>,Query,description="Number of organizations to skip")),
    responses((status=200,description="Public organizations that opted into discovery",body=OrganizationDirectory),
        (status=400,description="Invalid query"),(status=503,description="Directory unavailable")))]
// verus-boundary 3c81f71b6fa0e2ad8eccc528f7c0d286b920b4ae03b807490eb8e57dd2e5bf7b Query the public MongoDB directory and use discoverable and next_page to validate entries and pagination.
pub(crate) async fn directory(
    State(app): State<App>,
    Query(query): Query<DirectoryQuery>,
) -> Result<Json<OrganizationDirectory>> {
    validate_filters(&query.q, &query.subject)?;
    let offset = query.offset;
    let mut page = collection(&app.store, PROFILES)
        .aggregate(catalog_pipeline(query))
        .max_time(problems::MAX_TIME)
        .with_type::<DirectoryPage>()
        .await?
        .try_next()
        .await
        .map_err(|_| UNAVAILABLE)?
        .ok_or(UNAVAILABLE)?;
    for team in &mut page.entries {
        if !policy::discoverable(team.published, team.discoverable) {
            return Err(UNAVAILABLE);
        }
        team.website = safe_link(std::mem::take(&mut team.website));
        team.avatar_url = safe_link(std::mem::take(&mut team.avatar_url));
    }
    let total = count(&page.totals);
    Ok(Json(OrganizationDirectory {
        total,
        next_offset: policy::next_page(u64::from(offset), LIMIT, total),
        subjects: page.subjects,
        entries: page.entries,
    }))
}
