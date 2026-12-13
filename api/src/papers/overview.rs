//! Administrator's read-only view of every submitted round in this deployment.
use super::*;
use mongodb::bson::{Bson, DateTime};
use std::time::Duration;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Filters {
    status: Option<String>,
    before: Option<String>,
}

#[derive(Deserialize)]
struct Facet {
    papers: Vec<Document>,
    counts: Vec<StatusCount>,
    works: Vec<Count>,
}

#[derive(Deserialize)]
struct Count {
    count: i64,
}

// verus-boundary 83fe53569820fe22a8f5508aea2ae87c44c8bf80e5a16f86eb3b640ea5b459fb Converts the allow-listed MongoDB fields to reading text, a verified receipt count and the original detail route's visibility decision.
fn round(row: &Document) -> Result<Value> {
    let mut result = reading_summary(row)?;
    let points = row.get_i32("pointCount").map_err(|_| DATA)?;
    let receipts = match row.get("receiptCount") {
        Some(Bson::Int32(value)) => Some(*value),
        Some(Bson::Null) => None,
        _ => return Err(DATA),
    };
    result["receiptCount"] = json!(workflow::overview_receipts(points, receipts).ok_or(DATA)?);
    result["submittedAt"] = json!(submitted_at(row)?);
    let status = row.get_str("status").map_err(|_| DATA)?;
    result["publicDetail"] = json!(workflow::round_readable(
        false,
        !row.contains_key("treeScope") && PUBLIC_STATES.contains(&status),
        corrections::comments_public(row),
    ));
    result["blockedReason"] = json!(row.get_str("blockedReason").ok());
    result["blockedLocator"] = json!(row.get_str("blockedLocator").ok());
    Ok(result)
}

#[utoipa::path(get,path="/api/v1/admin/papers/overview",operation_id="readAdminPaperOverview",
    params(("status"=Option<String>,Query,description="Exact stored round status."),("before"=Option<String>,Query,description="The last round ID from the previous page.")),
    security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[])),
    responses((status=200,description="Administrator subject, observedAt, totalRounds, submittedWorks and global statusCounts. Up to 20 newest matching papers carry their status, submission time, point count, recorded receipt count or null, whether the original detail is public, and any execution block. nextCursor continues the same filter."),
    (status=400,description="Invalid query"),(status=401,description="Login required"),(status=403,description="Current deployment administrator required"),(status=409,description="Browser account changed")))]
// verus-boundary f41fecd5c8114f922285b9d7c6e68de22f14c3fc02d9326706e4b9ab984df6b2 Checks the current deployment administrator and runs one bounded MongoDB facet over submitted rounds with their existing bibliographic identities.
pub(super) async fn read(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<Filters>,
) -> Result<Json<Value>> {
    let subject = permissions::read_administrator(&a, &h).await?;
    let mut selected = before_filter(q.before.as_deref()).map_err(|_| BAD)?;
    if let Some(status) = q.status {
        if !checked_text(&status, 80) {
            return Err(BAD);
        }
        selected.insert("status", status);
    }
    let concern = work_sources::prepare(&a).await?;
    let projection = doc! {
        "title":1,"status":1,"pointCount":1,"paperIdentity":1,"sourceUrl":1,"decisionSlot":1,"treeScope.node":1,
        "receiptCount":{"$cond":[{"$isArray":"$planResults"},{"$size":"$planResults"},Bson::Null]},
        "blockedReason":{"$cond":[{"$eq":["$status","blocked"]},"$blockedReason","$$REMOVE"]},
        "blockedLocator":{"$cond":[{"$eq":["$status","blocked"]},"$blockedLocator","$$REMOVE"]},
    };
    let facet = collection(&a)
        .await?
        .aggregate([
            doc! {"$sort":{"_id":-1}},
            doc! {"$facet":{
                "counts":[{"$group":{"_id":"$status","count":{"$sum":1_i64}}}],
                "works":[{"$group":{"_id":"$workSource.id"}},{"$count":"count"}],
                "papers":[{"$match":selected},{"$limit":(PAGE+1) as i64},{"$project":projection}]
            }},
        ])
        .read_concern(concern)
        .max_time(Duration::from_secs(15))
        .with_type::<Facet>()
        .await?
        .try_next()
        .await?
        .ok_or(DATA)?;
    let mut papers = facet.papers;
    let next = pagination::retain_page(&mut papers, PAGE)
        .map(|index| id(&papers[index]))
        .transpose()?;
    let counts: BTreeMap<_, _> = facet
        .counts
        .into_iter()
        .map(|bin| (bin.status, bin.count))
        .collect();
    let observed_at = DateTime::now().try_to_rfc3339_string().map_err(|_| DATA)?;
    Ok(Json(json!({
        "subject":subject,"observedAt":observed_at,
        "totalRounds":counts.values().sum::<i64>(),
        "submittedWorks":facet.works.first().map_or(0, |n| n.count),
        "statusCounts":counts,"papers":papers.iter().map(round).collect::<Result<Vec<_>>>()?,
        "nextCursor":next,
    })))
}
