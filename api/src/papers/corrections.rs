//! Public, version-bound corrections and competing reviews of one fixed edition.
use super::community::text_field;
use super::*;
use mongodb::bson::DateTime;

const OPEN_REVISION_STATES: [&str; 2] = ["changes-requested", "superseded"];

// verus-boundary 8726cb12f16416473bbff49197732424d11aca2d0972e684c66789819fde293b Builds the MongoDB query for public rounds and versioned open revisions.
pub(super) fn public_filter(revision_states: &[&str]) -> Document {
    doc! {"treeScope":{"$exists":false},"$or": [
        {"status": {"$in": PUBLIC_STATES.to_vec()}},
        {"decisionSlot": {"$type": "string"}, "status": {"$in": revision_states.to_vec()}}
    ]}
}

// Join by the comment's unique ID first. Each matching comment must still
// belong to the direct parent and that version must still allow public comments.
// verus-boundary cff72a077f844a4268bdf708da76fe896599bdea4850701c2c56816eafd94f69 Builds an indexed MongoDB join to the public parent and projects only referenced comment identifiers.
pub(super) fn public_corrections() -> Document {
    let mut visible = public_filter(&OPEN_REVISION_STATES);
    visible.insert("decisionSlot", doc! {"$type":"string"});
    doc! {"$lookup":{
        "from":"paper_comments","localField":"addressedComments","foreignField":"_id",
        "let":{"parent":{"$convert":{"input":"$supersedes","to":"objectId","onError":null,"onNull":null}}},
        "pipeline":[
            {"$match":{"$expr":{"$eq":["$paperId","$$parent"]}}},
            {"$lookup":{"from":"papers","localField":"paperId","foreignField":"_id",
                "pipeline":[{"$match":visible},{"$project":{"_id":1}}],"as":"visibleParent"}},
            {"$match":{"visibleParent.0":{"$exists":true}}},
            {"$project":{"_id":1}}
        ],
        "as":"publicCorrections"
    }}
}

// verus-boundary 3ca3b215d7a322ddba0ef1db551684eb275964a90183455fadcef3c0741c9037 Reads the current phase and source of the superseded milestone for the verified change-request history rule.
pub(super) fn revision_requested(row: &Document) -> bool {
    let status = row.get_str("status").ok();
    let superseded_from_changes = row
        .get_array("milestones")
        .ok()
        .and_then(|events| events.last())
        .and_then(|event| event.as_document())
        .is_some_and(|event| {
            event.get_str("status").ok() == Some("superseded")
                && event.get_str("from").ok() == Some("changes-requested")
        });
    workflow::retains_change_request(
        status == Some("changes-requested"),
        status == Some("superseded"),
        superseded_from_changes,
    )
}

// verus-boundary 1eaf39f7de0e0114d731db42059b0137beeff29ee6655162818f30d0168e0a0a Decodes the decision slot and stored phase into the versioned comments_public decision.
pub(super) fn comments_public(row: &Document) -> bool {
    let state = row.get_str("status").ok();
    !row.contains_key("treeScope")
        && workflow::comments_public(
            row.contains_key("decisionSlot"),
            state.is_some_and(|s| PUBLIC_STATES.contains(&s)),
            state.is_some_and(|s| OPEN_REVISION_STATES.contains(&s)),
        )
}

// verus-boundary 3524ea2a801e21c20a9002beb066f034df89e993755fd5151c7c48e81f7f2c66 Initializes MongoDB lookup indexes for revision history and comments.
pub(super) async fn indexes(a: &App, rounds: &Collection<Document>) -> Result<()> {
    rounds
        .create_index(
            IndexModel::builder()
                .keys(doc! {"sourceSha256":1, "_id":-1})
                .build(),
        )
        .await?;
    a.store
        .durable_collection("paper_comments")
        .create_index(
            IndexModel::builder()
                .keys(doc! {"paperId":1,"sequence":-1})
                .build(),
        )
        .await?;
    Ok(())
}

// Only publish the scientific findings of a returned version. Assignment IDs,
// ballots, reviewer identities, and moderation cases retain their existing access controls.
// verus-boundary b10309a03619eb214ff4edb9b466901b0e750f0631a9f0e027fd01891a6006a3 Serializes only the scientific fields and recorded outcome from a stored finding.
pub(super) fn finding_result(finding: &Document) -> Result<Value> {
    Ok(json!({
        "locator": text_field(finding, "locator")?,
        "claim": text_field(finding, "claim")?,
        "evidence": text_field(finding, "evidence")?,
        "status": text_field(finding, "status")?,
        "resolutionEvidence": finding.get_str("resolutionEvidence").ok(),
    }))
}

// verus-boundary 757bed4eeb0600f39476b31b6bb75012b32d05af0e2290cb0274a4ce4401d016 Projects stored objection reports into public coverage and locator evidence while omitting identifying fields.
pub(super) fn revision_findings(row: &Document) -> Result<Value> {
    let mut findings = Vec::new();
    for vote in row.get_array("votes").map_err(|_| DATA)? {
        let vote = vote.as_document().ok_or(DATA)?;
        if vote.get_bool("approved").map_err(|_| DATA)? {
            continue;
        }
        let report = vote.get_document("report").map_err(|_| DATA)?;
        let mut checks = Vec::new();
        for check in report.get_array("checks").map_err(|_| DATA)? {
            let check = check.as_document().ok_or(DATA)?;
            checks.push(json!({"locator":check.get_str("locator").map_err(|_|DATA)?,
                "evidence":check.get_str("evidence").map_err(|_|DATA)?}));
        }
        findings.push(
            json!({"coverage":report.get_str("coverage").map_err(|_|DATA)?,
            "checks":checks,"objectionResponse": report.get_str("objectionResponse").ok()}),
        );
    }
    Ok(json!(findings))
}

// verus-boundary f1b6bdc36b87ff2ae50a192970e035eca38bdb1f638f1d5da286858ebd03eefe Checks distinct comment IDs through addressable_comments and fetches their matching parent-version authors from MongoDB.
pub(super) async fn addressed_authors(a: &App, input: &Inventory) -> Result<Vec<String>> {
    let ids = &input.addressed_comments;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let unique = ids.iter().collect::<HashSet<_>>().len();
    if !workflow::addressable_comments(ids.len(), unique, input.supersedes.is_some()) {
        return Err(BAD);
    }
    let parent = parse_id(input.supersedes.as_deref().ok_or(BAD)?)?;
    let rows: Vec<Document> = a
        .store
        .durable_collection("paper_comments")
        .find(doc! {"paperId":parent,"_id":{"$in":ids}})
        .projection(doc! {"author":1})
        .await?
        .try_collect()
        .await?;
    if rows.len() != ids.len() {
        return Err(BAD);
    }
    rows.iter()
        .map(|r| r.get_str("author").map(str::to_owned).map_err(|_| DATA))
        .collect()
}

// verus-boundary 3187a55f81938f90248f37fba655bd607bcb74c079ddb826c307c238465c3340 Normalizes the stored phase and version marker into the verified may_revise decision.
pub(super) fn can_revise(row: &Document) -> bool {
    !row.contains_key("treeScope")
        && row.get_str("status").is_ok_and(|raw| {
            revisions::may_revise(
                Phase::from_stored(raw),
                row.contains_key("decisionSlot"),
                false,
            )
        })
}

// verus-boundary 2ce04528bdfcd0c75c479ee1b8af05a0ce1a8b05447bfac291fd0b8faad5cfe5 Retrieves the MongoDB round and applies comments_public before returning the commentable version.
async fn public_round(a: &App, raw: &str) -> Result<Document> {
    let r = collection(a)
        .await?
        .find_one(doc! {"_id":parse_id(raw)?})
        .await?
        .ok_or(MISSING)?;
    if comments_public(&r) {
        Ok(r)
    } else {
        Err(MISSING)
    }
}

// Public attribution is local to the paper workflow. Never publish the raw NyxID subject.
// verus-boundary 92d99a9e4fbb8e94d228adab69db12266aea6bf73613202a1dfb15151f2f4220 Creates the paper workflow's pseudonymous attribution using a domain-specific SHA-256 input.
pub(super) fn contributor(account: &str) -> String {
    auth::sha256(&format!("paper-public-contributor/{account}"))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct CommentInput {
    /// With the rights holder's authorization, pass CC-BY-4.0 to license their own original explanations
    /// to everyone for attribution-based reuse and publication, including commercial use.
    /// Source quotations, third-party material and code retain their own terms.
    #[schema(required = true, value_type = String, pattern = "^CC-BY-4[.]0$")]
    content_license: Option<String>,
    locator: Option<String>,
    message: String,
}

// verus-boundary ba0ea41999b0af81780f1e83603a340780b0371a2874a53303a67c026e65f2ec Serializes one stored comment with public contributor attribution and timestamp.
fn public_comment(row: &Document) -> Result<Value> {
    Ok(json!({
        "id":row.get_str("_id").map_err(|_|DATA)?,
        "contributor":contributor(row.get_str("author").map_err(|_|DATA)?),
        "contentLicense":workflow::confirmed_content_license(row.get_str("contentLicense").ok()),
        "locator":row.get_str("locator").ok(),
        "message":row.get_str("message").map_err(|_|DATA)?,
        "createdAt":row.get_datetime("createdAt").map_err(|_|DATA)?.try_to_rfc3339_string().map_err(|_|DATA)?,
    }))
}

// verus-boundary f95f57e20712972a776c39efde99cae92ba6d664a8c2668edeb93fc8c2c2d6d5 Projects the stored correction with a display label and verified readable text.
fn reading_comment(row: &Document) -> Result<Value> {
    let mut data = public_comment(row)?;
    reading_locator(&mut data, "");
    reading_field(&mut data, "message", "");
    Ok(data)
}

#[utoipa::path(post,path="/api/v1/papers/{id}/comments",operation_id="commentOnPaperRevision",
    request_body=CommentInput,params(("id"=String,Path)),security(("BrowserSession"=[]),("NyxIDProxy"=[])),
    responses((status=200,description="A public correction with its original contentLicense, null if no grant was recorded."),(status=400,description="Missing or invalid contentLicense confirmation, locator or message.")))]
// verus-boundary 08b78a846cca5ad2e86ab8efd1c63b93325081b6ef2480b9172e4ed193f5a13c Authenticates the caller, verifies the target round, writes its comment and resolves duplicate MongoDB writes by the request key.
pub(super) async fn post_comment(
    State(a): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
    Json(input): Json<CommentInput>,
) -> Result<Response> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let key = account_key(&issuer, &subject);
    let paper = public_round(&a, &raw).await?;
    if community::submission_limit(&a, &key, 0).await? == 0 {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "paper_participation_restricted",
        ));
    }
    let license = workflow::confirmed_content_license(input.content_license.as_deref())
        .ok_or(LICENSE_REQUIRED)?;
    let message = input.message.trim();
    if !checked_text(message, 8192) {
        return Err(BAD);
    }
    let paper_id = paper.get_object_id("_id").map_err(|_| DATA)?;
    let link = auth::sha256(&json!([paper_id.to_hex(), key, input.locator, message]).to_string());
    let mut row = doc! {"_id":&link,"paperId":paper_id,"author":&key,"message":message,"contentLicense":license,"createdAt":DateTime::now(),"sequence":ObjectId::new()};
    if let Some(locator) = &input.locator {
        row.insert("locator", locator);
    }
    let comments = a.store.durable_collection("paper_comments");
    let display = publishing::display_plain(message, "/message").and_then(|_| {
        input
            .locator
            .as_deref()
            .map_or(Ok(()), |text| publishing::display_plain(text, "/locator"))
    });
    if let Err(error) = display {
        if let Some(saved) = comments.find_one(doc! {"_id":&link}).await? {
            return Ok(Json(public_comment(&saved)?).into_response());
        }
        return Ok(error.into_response());
    }
    if let Some(locator) = &input.locator {
        if !paper
            .get_array("points")
            .map_err(|_| DATA)?
            .iter()
            .any(|p| {
                p.as_document().and_then(|d| d.get_str("locator").ok()) == Some(locator.as_str())
            })
        {
            return Err(BAD);
        }
    }
    match comments.insert_one(&row).await {
        Ok(_) => Ok(Json(public_comment(&row)?).into_response()),
        Err(e) if store::duplicate_key(&e) => {
            let saved = comments.find_one(doc! {"_id":link}).await?.ok_or(DATA)?;
            Ok(Json(public_comment(&saved)?).into_response())
        }
        Err(e) => Err(e.into()),
    }
}

#[utoipa::path(get,path="/api/v1/papers/{id}/comments/{commentId}",operation_id="readPaperCorrection",
    params(("id"=String,Path),("commentId"=String,Path)),responses((status=200,description="One public correction on its original revision with its contributor and contentLicense (null without a recorded grant).")))]
// verus-boundary 9316ae2d537ceefb5f87976ef6331c8e95ffd3e7775c2f0d230fbb52b07b9374 Fetches the public round and its associated comment by their stored identifiers.
pub(super) async fn read_comment(
    State(a): State<App>,
    Path((raw, comment_id)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let paper = public_round(&a, &raw).await?;
    let row = a
        .store
        .durable_collection("paper_comments")
        .find_one(doc! {
            "_id": comment_id, "paperId":paper.get_object_id("_id").map_err(|_|DATA)?
        })
        .await?
        .ok_or(MISSING)?;
    Ok(Json(public_comment(&row)?))
}

#[utoipa::path(get,path="/api/v1/papers/{id}/comments",operation_id="readPaperCorrections",
    params(("id"=String,Path),("before"=Option<String>,Query,description="Pass the previous response’s nextCursor to read the next page. A null nextCursor ends pagination.")),responses((status=200,description="Public comments on one exact revision, newest first, each with its own contentLicense (null without a recorded grant).")))]
// verus-boundary 7965f5ac14d861c342fed06f159f8986f027648d15ee6b5b01f737d417ad3b7c Queries a version's public comments using the sequence cursor and serializes the result.
pub(super) async fn list(
    State(a): State<App>,
    Path(raw): Path<String>,
    Query(q): Query<Page>,
) -> Result<Json<Value>> {
    let paper = public_round(&a, &raw).await?;
    let mut filter = doc! {"paperId":paper.get_object_id("_id").map_err(|_|DATA)?};
    if let Some(before) = q.before {
        filter.insert("sequence", doc! {"$lt":parse_id(&before)?});
    }
    let mut rows: Vec<Document> = a
        .store
        .durable_collection("paper_comments")
        .find(filter)
        .sort(doc! {"sequence":-1})
        .limit(PAGE as i64 + 1)
        .await?
        .try_collect()
        .await?;
    let next = pagination::retain_page(&mut rows, PAGE)
        .map(|index| {
            rows[index]
                .get_object_id("sequence")
                .map(|id| id.to_hex())
                .map_err(|_| DATA)
        })
        .transpose()?;
    Ok(Json(
        json!({"comments":rows.iter().map(reading_comment).collect::<Result<Vec<_>>>()?,"nextCursor":next}),
    ))
}

#[utoipa::path(get,path="/api/v1/papers/{id}/versions",operation_id="readPaperVersions",
    params(("id"=String,Path),("before"=Option<String>,Query,description="Pass the previous response’s nextCursor to read the next page. A null nextCursor ends pagination.")),responses((status=200,description="Public competing versions for the same fixed paper edition, newest first, each with its submittedAt timestamp.")))]
// verus-boundary 1f9855ee2901c55e16ef6648bce832ff71ae470977fb6964b79edffbf6702f69 Queries the public versions by paper identity and encodes their summaries and cursors.
pub(super) async fn versions(
    State(a): State<App>,
    Path(raw): Path<String>,
    Query(q): Query<Page>,
) -> Result<Json<Value>> {
    let paper = public_round(&a, &raw).await?;
    let mut filter = public_filter(&OPEN_REVISION_STATES);
    filter.insert(
        "sourceSha256",
        paper.get_str("sourceSha256").map_err(|_| DATA)?,
    );
    filter.insert("decisionSlot", doc! {"$type":"string"});
    if let Some(before) = q.before {
        filter.insert("_id", doc! {"$lt":parse_id(&before)?});
    }
    let mut rows: Vec<Document> = collection(&a)
        .await?
        .find(filter)
        .projection(doc! {"title":1,"status":1,"pointCount":1,"owner":1,"supersedes":1,"paperIdentity":1,"sourceUrl":1})
        .sort(doc! {"_id":-1})
        .limit(PAGE as i64 + 1)
        .await?
        .try_collect()
        .await?;
    let next = pagination::retain_page(&mut rows, PAGE)
        .map(|index| id(&rows[index]))
        .transpose()?;
    let versions = rows
        .iter()
        .map(|row| {
            let mut value = reading_summary(row)?;
            value["submittedAt"] = json!(submitted_at(row)?);
            value["contributor"] = json!(contributor(row.get_str("owner").map_err(|_| DATA)?));
            if let Ok(prior) = row.get_str("supersedes") {
                value["supersedes"] = json!(prior);
            }
            Ok(value)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Json(json!({"papers":versions,"nextCursor":next})))
}
