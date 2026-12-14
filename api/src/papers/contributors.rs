//! On-demand public attribution. Both views read the same winner and receipt records.
//! Never join the vote, credit, binding or assignment projections.
use super::*;
use crate::catalog_policy::portal::page_end;

#[derive(Default, Clone, Copy, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum PaperBoardSort {
    #[default]
    Accepted,
    Edges,
    Corrections,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct BoardQuery {
    sort: PaperBoardSort,
    offset: usize,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct ProfileQuery {
    offset: usize,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct PaperEvidence {
    round_id: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    edge_counts: Option<PaperEdgeCounts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_round_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comment_id: Option<String>,
}

#[derive(Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct PaperContributor {
    contributor: String,
    accepted_rounds: u64,
    edge_counts: PaperEdgeCounts,
    adopted_corrections: u64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct PaperBoardEntry {
    rank: usize,
    #[serde(flatten)]
    summary: PaperContributor,
    representative: PaperEvidence,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct PaperBoard {
    sort: PaperBoardSort,
    total_contributors: usize,
    entries: Vec<PaperBoardEntry>,
    next_offset: Option<usize>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct PaperProfile {
    #[serde(flatten)]
    summary: PaperContributor,
    contributions: Vec<PaperEvidence>,
    next_offset: Option<usize>,
}

#[derive(Default)]
struct Totals {
    accepted: u64,
    edges: PaperEdgeCounts,
    adopted: u64,
    evidence: Vec<PaperEvidence>,
}

// verus-boundary b30950b1cf559403ae863d26c514d920ba8217cd21c2368f926ed84f69afac45 Builds an allowlisted BSON pipeline over post-election rounds and joins only ready targets, the direct parent and referenced public comment records.
fn projection() -> Vec<Document> {
    let mut filter = corrections::public_filter(&[]);
    filter.extend(doc! {
        "status":{"$in":["verified","materializing","completed","blocked"]},
        "decisionSlot":{"$type":"string","$ne":""},
        "owner":{"$type":"string","$ne":""}
    });
    vec![
        doc! {"$match":filter},
        doc! {"$sort":{"_id":-1}},
        doc! {"$project":{"status":1,"decisionSlot":1,"owner":1,"title":1,"paperIdentity":1,"sourceUrl":1,
        "planResults.kind":1,"planResults.problemId":1,
        "parentId":{"$convert":{"input":"$supersedes","to":"objectId","onError":null,"onNull":null}},
        "addressedComments":1}},
        doc! {"$lookup":{"from":"proofProblems","localField":"planResults.problemId","foreignField":"problemId",
        "pipeline":[{"$match":problems::ready()},{"$project":{"_id":0,"problemId":1}}],"as":"ready"}},
        doc! {"$lookup":{"from":"papers","localField":"parentId","foreignField":"_id",
        "pipeline":[{"$project":{"status":1,"treeScope.node":1,"decisionSlot":1}}],"as":"parents"}},
        doc! {"$lookup":{"from":"paper_comments","localField":"addressedComments","foreignField":"_id",
        "pipeline":[{"$project":{"paperId":1,"author":1}},{"$sort":{"_id":1}}],"as":"comments"}},
        doc! {"$set":{"planResults":{"$cond":[{"$isArray":"$planResults"},
        {"$filter":{"input":"$planResults","as":"r","cond":{"$or":[
            {"$in":["$$r.kind",["external","derived"]]},
            {"$in":["$$r.problemId","$ready.problemId"]}
        ]}}},"$$REMOVE"]}}},
        doc! {"$project":{"owner":1,"status":1,"decisionSlot":1,"title":1,"paperIdentity":1,"sourceUrl":1,
        "edgeCounts":edge_counts_projection(),"parent":{"$first":"$parents"},"comments":1}},
    ]
}

// verus-boundary 63a6e78166f816e1e941ff59582f63df42777c3cb6894ee9eac066f91ef6e344 Decodes a projected public round, uses the shared readable-title fallback and formats the adopting version and its evidence.
fn evidence(row: &Document, correction: Option<(String, String)>) -> Result<PaperEvidence> {
    let round_id = id(row)?;
    let mut data = json!({"title":row.get_str("title").map_err(|_|DATA)?});
    reading_title(row, &mut data)?;
    let edge_counts = if correction.is_none() {
        projected_edge_counts(row)?
    } else {
        None
    };
    let (previous_round_id, comment_id) = correction.unzip();
    Ok(PaperEvidence {
        round_id,
        title: data["title"].as_str().ok_or(DATA)?.to_owned(),
        edge_counts,
        previous_round_id,
        comment_id,
    })
}

// verus-boundary 302107980a716477df433172a0e359f8efe498e6d262b72ef729c104e872de3a Streams the ordered MongoDB join, checking visibility and attribution with contributor_round, comments_public and contributor_correction. An inconsistent double winner fails the read.
async fn aggregate(app: &App) -> Result<BTreeMap<String, Totals>> {
    let mut rows = collection(app).await?.aggregate(projection()).await?;
    let mut result = BTreeMap::<String, Totals>::new();
    let mut slots = HashSet::new();
    let mut adopted = HashSet::new();
    while let Some(row) = rows.try_next().await? {
        let alias = round_contributor(&row);
        let phase = Phase::from_stored(row.get_str("status").map_err(|_| DATA)?);
        if !revisions::contributor_round(phase, alias.is_some()) {
            continue;
        }
        let slot = row.get_str("decisionSlot").map_err(|_| DATA)?;
        if !slots.insert(slot.to_owned()) {
            return Err(DATA);
        }
        let total = result.entry(alias.ok_or(DATA)?).or_default();
        total.accepted = total.accepted.checked_add(1).ok_or(DATA)?;
        let record = evidence(&row, None)?;
        if let Some(edges) = record.edge_counts {
            activity::accumulate_edges(&mut total.edges, edges)?;
        }
        total.evidence.push(record);
        let Ok(parent) = row.get_document("parent") else {
            continue;
        };
        let parent_id = parent.get_object_id("_id").map_err(|_| DATA)?;
        let public = corrections::comments_public(parent);
        for item in row.get_array("comments").map_err(|_| DATA)? {
            let comment = item.as_document().ok_or(DATA)?;
            let key = comment.get_str("_id").map_err(|_| DATA)?;
            let linked = comment.get_object_id("paperId").ok() == Some(parent_id);
            if !revisions::contributor_correction(public, linked, !adopted.contains(key)) {
                continue;
            }
            let author = comment.get_str("author").map_err(|_| DATA)?;
            adopted.insert(key.to_owned());
            let total = result.entry(corrections::contributor(author)).or_default();
            total.adopted = total.adopted.checked_add(1).ok_or(DATA)?;
            total
                .evidence
                .push(evidence(&row, Some((parent_id.to_hex(), key.to_owned())))?);
        }
    }
    Ok(result)
}

impl Totals {
    // verus-boundary b3765f3d45d9e043f8c032a826798d490beed4dc1fc0a50ecb931a8cdc642b7b Serializes only the public alias and checked counters, keeping evidence separate for paging.
    fn summary(&self, contributor: String) -> PaperContributor {
        PaperContributor {
            contributor,
            accepted_rounds: self.accepted,
            edge_counts: self.edges,
            adopted_corrections: self.adopted,
        }
    }
}

// verus-boundary ab34191b53de8b16f60575ae6292827a600f21b72245fc1d6b15c2d5c4169817 Maps the anonymous sort option and receipt to the verified contributor score and checked edge sum.
fn score(
    sort: PaperBoardSort,
    accepted: u64,
    counts: PaperEdgeCounts,
    adopted: u64,
) -> Result<u64> {
    let relations = publication_policy::edge_counts_summary(
        counts.create,
        counts.local,
        counts.external,
        counts.derived,
    )
    .ok_or(DATA)?;
    Ok(revisions::contributor_score(
        matches!(sort, PaperBoardSort::Edges),
        matches!(sort, PaperBoardSort::Corrections),
        accepted,
        relations,
        adopted,
    ))
}

#[utoipa::path(get,path="/api/v1/paper-contributors",operation_id="listPaperContributors",
    params(("sort"=Option<String>,Query,description="accepted (default), edges, or corrections. Only positive scores are ranked. Ties share a rank."),
        ("offset"=Option<usize>,Query,description="Start at zero. Use nextOffset for the next 20 results.")),
    responses((status=200,description="Public contributions by paper alias in descending order, with a representative source.",body=PaperBoard)))]
// verus-boundary b70d9fad05b0ed1984711b56b0ffab092ce2930f3622d18dfce1ac069d5a4e64 Adapts sorted positive scores to the HTTP page using contributor_rank for ties and the verified page_end.
pub(super) async fn list(
    State(app): State<App>,
    Query(q): Query<BoardQuery>,
) -> Result<Json<PaperBoard>> {
    let mut ranked = Vec::new();
    for (alias, total) in aggregate(&app).await? {
        let value = score(q.sort, total.accepted, total.edges, total.adopted)?;
        if value > 0 {
            ranked.push((value, alias, total));
        }
    }
    ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let total_contributors = ranked.len();
    let end = page_end(q.offset, PAGE, total_contributors);
    let mut entries = Vec::new();
    let mut rank = 0;
    let mut prior = None;
    for (index, (value, alias, total)) in ranked.into_iter().take(end).enumerate() {
        rank = revisions::contributor_rank(index + 1, rank, prior == Some(value));
        prior = Some(value);
        if index < q.offset {
            continue;
        }
        let summary = total.summary(alias);
        let mut representative = None;
        for item in total.evidence {
            let correction = item.comment_id.is_some();
            if score(
                q.sort,
                u64::from(!correction),
                item.edge_counts.unwrap_or_default(),
                u64::from(correction),
            )? > 0
            {
                representative = Some(item);
                break;
            }
        }
        entries.push(PaperBoardEntry {
            rank,
            summary,
            representative: representative.ok_or(DATA)?,
        });
    }
    Ok(Json(PaperBoard {
        sort: q.sort,
        total_contributors,
        entries,
        next_offset: (end < total_contributors).then_some(end),
    }))
}

#[utoipa::path(get,path="/api/v1/paper-contributors/{alias}",operation_id="readPaperContributor",
    params(("alias"=String,Path,description="The full case-sensitive public alias."),("offset"=Option<usize>,Query)),
    responses((status=200,description="Public accepted inventories and citations of adopted public comments, newest rounds first.",body=PaperProfile),
        (status=404,description="No public contributions for this alias.")))]
// verus-boundary b86f57f1f364d14b69beb1a2bc326e1f3999437e225620ebe64ec6514791248f Resolves an exact public alias from the live aggregation and serializes the verified page of public evidence.
pub(super) async fn read(
    State(app): State<App>,
    Path(alias): Path<String>,
    Query(q): Query<ProfileQuery>,
) -> Result<Json<PaperProfile>> {
    let total = aggregate(&app).await?.remove(&alias).ok_or(MISSING)?;
    let summary = total.summary(alias);
    let len = total.evidence.len();
    let end = page_end(q.offset, PAGE, len);
    Ok(Json(PaperProfile {
        summary,
        contributions: total
            .evidence
            .into_iter()
            .skip(q.offset)
            .take(PAGE)
            .collect(),
        next_offset: (end < len).then_some(end),
    }))
}
