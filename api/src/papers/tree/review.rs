//! Admit one immutable node to the existing Paper review pool.
use super::*;
use mongodb::bson::Bson;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(in crate::papers) struct Submission {
    revision: i64,
    node: String,
    /// Consent to display this root and its descendants on the public Works page.
    #[serde(default)]
    public: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::papers) struct Lookup {
    revision: i64,
    node: String,
}

const WAIT: ApiError = ApiError(StatusCode::CONFLICT, "paper_child_pending");
const DEPENDENCY: ApiError = ApiError(StatusCode::CONFLICT, "paper_dependency_pending");
const NOT_FROZEN: ApiError = ApiError(StatusCode::CONFLICT, "paper_tree_not_frozen");
const DUPLICATE_RANGE: ApiError = ApiError(StatusCode::CONFLICT, "paper_range_already_submitted");

// verus-boundary 947be89f7a6a6cf0a126cd31508cfbd26d0303d0fa95599fe695f19f78d4641c Joins inclusive page coordinates using the verified page_cursor and converts gaps back to JSON page pairs.
fn coverage([first, last]: [u32; 2], mut parts: Vec<[u32; 2]>) -> (Vec<[u64; 2]>, bool) {
    parts.sort_unstable();
    let mut cursor = u64::from(first);
    let mut overlap = false;
    let mut missing = vec![];
    for [a, b] in parts {
        let start = u64::from(a);
        if cursor < start {
            missing.push([cursor, start - 1]);
        }
        overlap |= start < cursor;
        cursor = workflow::page_cursor(cursor, b);
    }
    if cursor <= u64::from(last) {
        missing.push([cursor, u64::from(last)]);
    }
    (missing, overlap)
}

// verus-boundary ad6be3bcb135fb0458eea321fe4628fd1c56235ddff851aeeb8d5fb002b2d9a9 Decodes a node pin from the frozen root rather than reading the latest material.
fn digest<'a>(manifest: &'a Value, key: &str) -> Result<&'a str> {
    manifest["nodePins"][key]["reviewDigest"]
        .as_str()
        .filter(|s| sha256(s))
        .ok_or(DATA)
}

// verus-boundary f162c305edd716d534e5896591f283e1ff115e047e12fae005e51962ea62ff31 Decodes bilingual points and their per-kind evidence for the existing Paper disposition and display validators.
fn point(raw: &Value, index: usize) -> std::result::Result<Document, JsonError> {
    let path = format!("/points/{index}");
    let invalid = || inventory_error(&path, "Provide a complete, version-bound point.");
    let mut converted = raw.clone();
    let fields = converted.as_object_mut().ok_or_else(invalid)?;
    let original = fields.remove("statement").ok_or_else(invalid)?;
    let statement = original["en"].as_str().ok_or_else(invalid)?;
    fields.insert("statement".into(), json!(statement));
    if raw["quote"].is_null() {
        fields.insert("quote".into(), json!(statement));
    }
    fields.insert("statements".into(), original);
    let evidence = &raw["evidence"];
    let target = match raw["disposition"].as_str() {
        Some("local") => &raw["problemId"],
        Some("derived") => &raw["derive"][0],
        Some("external") => &evidence["target"],
        _ => &Value::Null,
    };
    let mut proposal = json!({"kind":raw["disposition"],"reason":raw["reason"],"target":target,
        "leanDeclaration":evidence["leanDeclaration"],"searchEvidence":evidence["searchEvidence"],
        "publication":fields.remove("publication"),"proposal":fields.remove("proposal")});
    // An uncertain point may describe the outstanding search directly in its reason.
    if proposal["kind"] == "uncertain" && proposal["searchEvidence"].is_null() {
        proposal["searchEvidence"] = raw["reason"].clone();
    }
    let disposition: Disposition = serde_json::from_value(proposal).map_err(|_| {
        inventory_error(
            &format!("{path}/evidence"),
            "Provide evidence for this disposition.",
        )
    })?;
    disposition
        .validate()
        .map_err(|(field, hint)| inventory_error(&format!("{path}/evidence/{field}"), hint))?;
    disposition.check_display(&format!("{path}/evidence"))?;
    fields.insert("disposition".into(), json!(disposition));
    serialize_to_document(&converted).map_err(|_| invalid())
}

// verus-boundary ba3d2cb23c0a4d01514642161908861135149ac60a8cb5dbef0590c5da9227a2 Keeps the approval threshold, review protocol and pinned mathematical dependencies in the durable idempotency key.
fn decision_key(tree: &str, key: &str, digest: &str, threshold: i32) -> String {
    auth::sha256(&json!(["tree-review-v1", tree, key, digest, threshold]).to_string())
}

// verus-boundary 81dcfd08399631e5f7b63ae0d6a2b6f2e7dfe957b08c42242a0114982dd9f5d3 Encodes immutable external leaf evidence and resolved premise digests independently of the author's local tree and node names.
fn external_range(snapshot: &Value, node: &TreeNode, threshold: i32) -> Result<Option<String>> {
    let source = &snapshot["source"]["sourceSha256"];
    if !policy::external_leaf(source.is_string(), node.children.len()) {
        return Ok(None);
    }
    let mut evidence = Vec::new();
    for point in snapshot["points"].as_array().ok_or(DATA)? {
        let mut item = point.as_object().ok_or(DATA)?.clone();
        item.remove("node");
        item.remove("key");
        item.remove("cite");
        let mut premises = Vec::new();
        if let Some(edges) = item.remove("derive") {
            for target in edges.as_array().ok_or(DATA)? {
                let key = target.as_str().ok_or(DATA)?;
                premises.push(
                    snapshot["relations"]["byKey"][key]["digest"]
                        .as_str()
                        .ok_or(DATA)?,
                );
            }
        }
        evidence.push(material_digest(&json!([item, premises]).to_string()));
    }
    let material = json!([
        "external-leaf-v1",
        source,
        node.pages,
        snapshot["pins"][&node.key]["digest"],
        snapshot["contentLicense"],
        evidence,
        threshold
    ]);
    Ok(Some(material_digest(&material.to_string())))
}

// verus-boundary 13db62fb80225101d333d35a4b8a431bdcc59dce4ccbbeb2bb57554fab003e27 Loads only the required child pins and their approved, dispute-free decisions using the owner inventory index.
async fn approved_children(
    c: &Collection<Document>,
    owner: &str,
    tree: &str,
    children: &[String],
    snapshot: &Value,
    threshold: i32,
) -> Result<(Vec<Document>, Vec<ObjectId>)> {
    if children.is_empty() {
        return Ok((vec![], vec![]));
    }
    let keys = children
        .iter()
        .map(|key| Ok(decision_key(tree, key, digest(snapshot, key)?, threshold)))
        .collect::<Result<Vec<_>>>()?;
    let mut rows=c.find(doc!{"owner":owner,"inventoryKey":{"$in":&keys},"status":{"$in":["verified","materializing","completed"]},
        "decisionWork":{"$ne":"select"},"findings.status":{"$ne":"pending"},"approvalThreshold":threshold,"approvals":{"$gte":threshold}})
        .projection(doc!{"inventoryKey":1,"treeScope.node":1,"treeScope.pages":1,"treeScope.reviewDigest":1,
                       "treeScope.pinnedRoundIds":1,"treeScope.revision":1}).await?;
    let mut found = BTreeMap::new();
    while let Some(row) = rows.try_next().await? {
        found.insert(
            row.get_str("inventoryKey").map_err(|_| DATA)?.to_owned(),
            row,
        );
    }
    let mut pinned = vec![];
    let mut refs = vec![];
    for (key, request) in children.iter().zip(keys) {
        let row = found.remove(&request).ok_or(WAIT)?;
        let scope = row.get_document("treeScope").map_err(|_| DATA)?;
        let hash = digest(snapshot, key)?;
        if scope.get_str("reviewDigest").ok() != Some(hash)
            || scope.get_str("node").ok() != Some(key.as_str())
        {
            return Err(WAIT);
        }
        let id = row.get_object_id("_id").map_err(|_| DATA)?;
        pinned.push(id);
        for descendant in scope.get_array("pinnedRoundIds").map_err(|_| DATA)? {
            pinned.push(descendant.as_object_id().ok_or(DATA)?);
        }
        refs.push(doc!{"roundId":id.to_hex(),"node":key,"reviewDigest":hash,"pages":scope.get("pages").ok_or(DATA)?.clone(),
            "revision":scope.get_i64("revision").map_err(|_|DATA)?});
    }
    Ok((refs, pinned))
}

// verus-boundary dcde27a1986e93763e84733948eaf87ae391cf432973f1bd79a67f2055676020 Reconciles the persistent election in the same manner as single-paper submissions and returns the original private receipt.
async fn reply(a: &App, row: &Document) -> Result<Response> {
    Ok(submission_receipt(a, row).await?.into_response())
}

#[utoipa::path(post,path="/api/v1/account/paper-trees/{id}/reviews",operation_id="submitPaperTreeReview",request_body=Submission,
    params(("id"=String,Path)),security(("NyxIDProxy"=[]),("BrowserSession"=[])),
    responses((status=200,description="Private Paper review round, or the existing receipt for an unchanged node."),
    (status=400,description="Missing review evidence."),(status=409,description="Freeze first. Resolve missing premises, child votes or missing page ranges. For paper_range_already_submitted, keep the original node key for that material and range."),
    (status=429,description="The ordinary pending Paper limit also applies to tree nodes.")))]
// verus-boundary 5d3773913adf7bdfb1564d6810e8e3e328a62c8a1fe0f9430bc9401c3bb40f62 Authenticates the owner, decodes the pinned material and admits a valid node using node_submission, approval_threshold, existing Paper slots and decision receipts.
pub(in crate::papers) async fn submit_node(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(q): Json<Submission>,
) -> Result<Response> {
    let (issuer, subject, attribution) =
        auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let owner = account_key(&issuer, &subject);
    let tree = parse_id(&id)?.to_hex();
    let snapshot = review_material(&a, &owner, &tree, q.revision, &q.node).await?;
    let nodes: Vec<TreeNode> =
        serde_json::from_value(snapshot["nodes"].clone()).map_err(|_| DATA)?;
    let node = nodes.iter().find(|n| n.key == q.node).ok_or(MISSING)?;
    let raw = snapshot["points"].as_array().ok_or(DATA)?;
    let root = node.key == "root";
    if !workflow::node_submission(
        snapshot["frozen"] == true,
        q.public,
        root,
        node.children.is_empty(),
        !raw.is_empty(),
    ) {
        return Err(NOT_FROZEN);
    }
    let license = workflow::confirmed_content_license(snapshot["contentLicense"].as_str())
        .ok_or(LICENSE_REQUIRED)?;
    let external = &snapshot["source"];
    let text = snapshot["material"]["text"].as_str();
    if !policy::has_material(
        text.is_some_and(|s| checked_text(s, 1024 * 1024)),
        external.is_object(),
        !raw.is_empty(),
        !node.children.is_empty(),
    ) {
        return Ok(
            inventory_error("/node", "No reviewable material in this node.").into_response(),
        );
    }
    let review = digest(&snapshot, &q.node)?;
    let initial = revisions::new_review(settings::approval_threshold(&a).await?).ok_or(DATA)?;
    let key = decision_key(&tree, &q.node, review, initial.threshold);
    let c = collection(&a).await?;
    let lookup = doc! {"owner":&owner,"inventoryKey":&key};
    if let Some(old) = c.find_one(lookup.clone()).await? {
        return reply(&a, &old).await;
    }
    let mut points = vec![];
    for (i, p) in raw.iter().enumerate() {
        let k = p["key"].as_str().ok_or(DATA)?;
        if snapshot["relations"]["byKey"][k]["pending"] != false {
            return Err(DEPENDENCY);
        }
        match point(p, i) {
            Ok(converted) => points.push(converted),
            Err(e) => return Ok(e.into_response()),
        }
    }
    let (refs, pinned) = approved_children(
        c,
        &owner,
        &tree,
        &node.children,
        &snapshot,
        initial.threshold,
    )
    .await?;
    let range = external_range(&snapshot, node, initial.threshold)?;
    if let Some(hash) = &range {
        // Existing receipts predate treeRange. They remain readable under the original key.
        let prior = doc! {"owner":&owner,"inventoryKey":{"$ne":&key},"$or":[
            {"treeRange":hash},
            {"treeRange":{"$exists":false},"treeScope.reviewDigest":review,
             "treeScope.children":{"$size":0},"approvalThreshold":initial.threshold}
        ]};
        if c.find_one(prior)
            .projection(doc! {"_id":1})
            .await?
            .is_some()
        {
            return Err(DUPLICATE_RANGE);
        }
    }
    let mut overlap = false;
    if let Some(span) = node.pages.filter(|_| !node.children.is_empty()) {
        let ranges = nodes
            .iter()
            .filter(|n| node.children.contains(&n.key))
            .filter_map(|n| n.pages)
            .collect();
        let (missing, duplicate) = coverage(span, ranges);
        if !missing.is_empty() {
            return Ok((
                StatusCode::CONFLICT,
                Json(json!({"error":"paper_coverage_gap","missing":missing})),
            )
                .into_response());
        }
        overlap = duplicate;
    }
    let mut scope=serialize_to_document(&json!({"treeId":tree,"node":q.node,"revision":q.revision,
        "reviewDigest":review,"pages":node.pages,"public":q.public,"author":snapshot["author"],"origin":snapshot["origin"],
        "source":external,"overlap":overlap})).map_err(|_|DATA)?;
    if let Some(text) = text {
        scope.insert("text", text);
    }
    scope.insert("children", refs);
    scope.insert("pinnedRoundIds", pinned);
    let body_digest = text.map(material_digest);
    let source_digest = external["sourceSha256"]
        .as_str()
        .or(body_digest.as_deref())
        .unwrap_or(review);
    let mut row = doc! {"_id":ObjectId::new(),"owner":&owner,"submissionChannel":attribution,"inventoryKey":&key,
    "decisionSlot":&key,"decisionWork":"admit","approvalThreshold":initial.threshold,"reviewProtocol":FINDINGS_PROTOCOL,
    "status":"pending","active":false,"pointCount":points.len() as i32,"points":points,"contentLicense":license,
    "votes":[],"credits":[],"findings":[],"reviewAuthors":[&owner],"approvals":initial.approvals,
    "objections":initial.objections,"treeScope":scope,"sourceSha256":source_digest,"title":&node.title};
    if let Some(hash) = &range {
        row.insert("treeRange", hash);
    }
    if let Some(url) = external["sourceUrl"].as_str() {
        row.insert("sourceUrl", url);
    }
    if let Some(identity) = snapshot["paperIdentity"].as_str() {
        row.insert("paperIdentity", identity);
    }
    let mut work = work_sources::round(&row);
    if !row.contains_key("paperIdentity") {
        work.insert("id", auth::sha256(&format!("paper-tree/{tree}")));
        work.insert("confirmed", false);
        work.insert("citationKey", Bson::Null);
    }
    row.insert("workSource", work);
    inventory_view(&row, MaterialUse::Submit)?;
    let limit =
        community::submission_limit(&a, &owner, community::credits(c, &owner).await?).await?;
    if limit == 0 {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "paper_participation_restricted",
        ));
    }
    if decision::winner(&a, &key).await?.is_some() {
        let existing = c.find_one(lookup).await?.ok_or(STALE)?;
        return reply(&a, &existing).await;
    }
    for slot in 0..limit {
        row.insert("slot", slot);
        match c.insert_one(&row).await {
            Ok(_) => return reply(&a, &row).await,
            Err(e) if store::duplicate_key(&e) => {
                if let Some(old) = c.find_one(lookup.clone()).await? {
                    return reply(&a, &old).await;
                }
                if let Some(hash) = &range {
                    if let Some(existing) =
                        c.find_one(doc! {"owner":&owner,"treeRange":hash}).await?
                    {
                        if existing.get_str("inventoryKey").ok() == Some(key.as_str()) {
                            return reply(&a, &existing).await;
                        }
                        return Err(DUPLICATE_RANGE);
                    }
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(ApiError(
        StatusCode::TOO_MANY_REQUESTS,
        "paper_pending_limit",
    ))
}

#[utoipa::path(get,path="/api/v1/account/paper-trees/{id}/reviews",operation_id="readPaperTreeReview",
    params(("id"=String,Path),("revision"=i64,Query),("node"=String,Query)),security(("NyxIDProxy"=[]),("BrowserSession"=[])),
    responses((status=200,description="Owner-only round for these pinned materials."),(status=404,description="Not submitted or not accessible.")))]
// verus-boundary a42903048da05e10be976c740dd0c9da75594277455ccda53f0b6513b8b6455a Resolves the author's frozen content key and reads that exact node receipt, including an unchanged node shared with a prior root version.
pub(in crate::papers) async fn receipt(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<Lookup>,
) -> Result<Response> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let owner = account_key(&issuer, &subject);
    let tree = parse_id(&id)?.to_hex();
    let snapshot = review_material(&a, &owner, &tree, q.revision, &q.node).await?;
    let review = digest(&snapshot, &q.node)?;
    let row = collection(&a)
        .await?
        .find_one(
            doc! {"owner":owner,"treeScope.treeId":tree,"treeScope.node":q.node,
            "treeScope.reviewDigest":review,"treeScope.revision":{"$lte":q.revision}},
        )
        .sort(doc! {"_id":-1})
        .await?
        .ok_or(MISSING)?;
    Ok(Json(view(&row)?).into_response())
}

#[utoipa::path(post,path="/api/v1/account/paper-trees/{id}/reviews/{paper_id}/unpublish",operation_id="unpublishPaperTreeReview",
    params(("id"=String,Path),("paper_id"=String,Path)),security(("NyxIDProxy"=[]),("BrowserSession"=[])),
    responses((status=200,description="Public consent revoked. Replaying a submission never restores consent."),(status=404,description="Unknown or inaccessible root.")))]
// verus-boundary 8d670f6f902a866566b31218522859300335ddde28882ca3ddc1f4d006ac6a73 Revokes root consent in MongoDB and reconciles files tied to that exact root version.
pub(in crate::papers) async fn unpublish(
    State(a): State<App>,
    h: HeaderMap,
    Path((id, round)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let row = collection(&a)
        .await?
        .find_one_and_update(
            doc! {"owner":account_key(&issuer,&subject),"_id":parse_id(&round)?,
            "treeScope.treeId":parse_id(&id)?.to_hex(),"treeScope.node":"root"},
            doc! {"$set":{"treeScope.public":false}},
        )
        .return_document(ReturnDocument::After)
        .await?
        .ok_or(MISSING)?;
    let revision = row
        .get_document("treeScope")
        .and_then(|scope| scope.get_i64("revision"))
        .map_err(|_| DATA)?;
    crate::papers::files::revoke(&a, &account_key(&issuer, &subject), &id, revision).await?;
    Ok(Json(view(&row)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_scope_ignores_aliases_but_preserves_evidence_and_approval_rules() {
        let mut node = TreeNode {
            key: "leaf".into(),
            title: "Section".into(),
            children: vec![],
            pages: Some([2, 6]),
        };
        let mut snapshot = json!({
            "source":{"sourceSha256":"a".repeat(64)},
            "pins":{"leaf":{"digest":"text"}},
            "points":[{"node":"leaf","key":"result","locator":"Theorem 1","derive":["premise"]}],
            "relations":{"byKey":{"premise":{"digest":"original"}}}
        });
        let key = external_range(&snapshot, &node, 3).unwrap();
        assert!(key.is_some());
        snapshot["points"][0]["node"] = json!("other");
        snapshot["points"][0]["key"] = json!("renamed");
        snapshot["points"][0]["cite"] = json!(["bibliography"]);
        assert_eq!(external_range(&snapshot, &node, 3).unwrap(), key);
        assert_ne!(external_range(&snapshot, &node, 4).unwrap(), key);
        snapshot["relations"]["byKey"]["premise"]["digest"] = json!("revised");
        assert_ne!(external_range(&snapshot, &node, 3).unwrap(), key);
        snapshot["relations"]["byKey"]["premise"]["digest"] = json!("original");
        snapshot["pins"]["leaf"]["digest"] = json!("amended");
        assert_ne!(external_range(&snapshot, &node, 3).unwrap(), key);
        node.children.push("child".into());
        assert_eq!(external_range(&snapshot, &node, 3).unwrap(), None);
        node.children.clear();
        snapshot["source"] = Value::Null;
        assert_eq!(external_range(&snapshot, &node, 3).unwrap(), None);
    }

    #[test]
    fn child_votes_cannot_fill_gaps_or_hide_overlaps() {
        assert_eq!(
            coverage([1, 100], vec![[51, 100], [1, 40]]),
            (vec![[41, 50]], false)
        );
        assert_eq!(
            coverage([1, 100], vec![[1, 100], [1, 1], [50, 80]]),
            (vec![], true)
        );
        assert_eq!(
            coverage([1, 100], vec![[4, 10], [11, 95]]),
            (vec![[1, 3], [96, 100]], false)
        );
        assert_eq!(
            coverage([1, u32::MAX], vec![[1, u32::MAX]]),
            (vec![], false)
        );
        assert_eq!(coverage([1, 2], vec![]), (vec![[1, 2]], false));
    }
    #[test]
    fn freeze_and_explicit_overlap_evidence_gate_independent_votes() {
        assert!(!workflow::node_submission(false, false, true, true, false));
        assert!(!workflow::node_submission(true, true, false, true, true));
        assert!(!workflow::node_submission(true, false, true, false, true));
        assert!(workflow::node_submission(true, false, false, true, true));
        assert!(workflow::node_submission(true, true, true, false, false));
        assert!(!workflow::node_report(false, true, false, true));
        assert!(!workflow::node_report(true, true, true, false));
        assert!(workflow::node_report(true, true, true, true));
        assert!(workflow::node_report(true, false, true, false));
    }
}
