//! A point batch replaces one bounded leaf in the revision log. A successful
//! retry reads the exact same receipt even after the author edits another leaf.
use super::*;

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::papers) struct Batch {
    request_id: String,
    expected_revision: i64,
    node: String,
    content_license: String,
    /// Ordered upserts by stable key (letters, digits, hyphen, underscore).
    /// Supply key, locator, form, statement {zh,en}, origin, disposition and reason.
    /// Optional fields: quote, assumptions, derive and cite (point keys), problemId,
    /// evidence {target,leanDeclaration,searchEvidence}, publication and proposal.
    /// An edge is a local key or workId:treeId:revision:node:key in a public,
    /// immutable edition. A mathematical premise needs independent approval.
    /// 1–128 per request, 64 KiB each, 512 per leaf including previous batches.
    points: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::papers) struct Page {
    revision: i64,
    node: String,
    #[serde(default)]
    offset: usize,
}

// verus-boundary 261dd76005efb369b9476c41263df1605ff47b1cac25dc10938b69707d6852e7 Reads the single material version named by the owner's view rather than joining against the live head.
pub(super) async fn leaf(
    a: &App,
    owner: &str,
    tree: &str,
    v: &Value,
    key: &str,
) -> Result<Vec<Value>> {
    let Some(pin) = v["pointPins"][key]["revision"].as_i64() else {
        return Ok(Vec::new());
    };
    let row = revisions(a)
        .await?
        .find_one(doc! {"owner":owner,"treeId":tree,"revision":pin,"leaf":key})
        .projection(doc! {"points":1})
        .await?
        .ok_or(DATA)?;
    let points: Vec<Value> =
        bson::deserialize_from_bson(row.get("points").ok_or(DATA)?.clone()).map_err(|_| DATA)?;
    if json!(points.len()) != v["pointPins"][key]["count"]
        || auth::sha256(&json!(points).to_string()) != v["pointPins"][key]["digest"]
    {
        return Err(DATA);
    }
    Ok(points)
}

// verus-boundary 89aa0d37a21052e1134e80908781a4d1357d3d7cdf5ea146341da26a89a1d913 Parses each point and passes text, form, evidence and edge facts to the existing publication validators.
fn validate(point: &Value, path: &str) -> std::result::Result<(), JsonError> {
    let err = |field: &str, hint: &str| inventory_error(&format!("{path}/{field}"), hint);
    if !policy::point_size(point.to_string().len()) {
        return Err(inventory_error(path, "Split a Point larger than 64 KiB."));
    }
    let Some(fields) = point.as_object() else {
        return Err(inventory_error(path, "Submit a point object."));
    };
    for k in fields.keys() {
        if !matches!(
            k.as_str(),
            "key"
                | "locator"
                | "form"
                | "statement"
                | "origin"
                | "disposition"
                | "reason"
                | "quote"
                | "assumptions"
                | "derive"
                | "cite"
                | "problemId"
                | "evidence"
                | "publication"
                | "proposal"
        ) {
            return Err(inventory_error(path, "Unknown point field."));
        }
    }
    for (field, limit) in [
        ("key", 96),
        ("locator", 512),
        ("origin", 2048),
        ("reason", 4096),
        ("statement/zh", 16384),
        ("statement/en", 16384),
        ("quote", 8192),
        ("assumptions", 8192),
    ] {
        let value = point.pointer(&format!("/{field}"));
        if matches!(field, "quote" | "assumptions") && value.is_none() {
            continue;
        }
        let text = value
            .and_then(Value::as_str)
            .filter(|s| checked_text(s, limit))
            .ok_or_else(|| err(field, "Missing or invalid point text."))?;
        if matches!(field, "key" | "locator" | "origin" | "reason") {
            publishing::display_plain(text, &format!("{path}/{field}"))?;
        }
    }
    if !point["statement"].as_object().is_some_and(|s| s.len() == 2)
        || serde_json::from_value::<SourceForm>(point["form"].clone()).is_err()
    {
        return Err(err(
            "form",
            "Provide a source form and statements in zh and en.",
        ));
    }
    if !valid_key(point["key"].as_str().unwrap_or_default()) {
        return Err(err("key", "Invalid point key."));
    }
    for field in ["derive", "cite"] {
        if let Some(edges) = point.get(field) {
            let mut unique = HashSet::new();
            if !edges.as_array().is_some_and(|v| {
                v.len() <= 512
                    && v.iter().all(|k| {
                        k.as_str().is_some_and(|s| {
                            (valid_key(s) || external_target(s).is_some()) && unique.insert(s)
                        })
                    })
            }) {
                return Err(err(field, "Provide up to 512 distinct Point keys."));
            }
        }
    }
    relations::validate_evidence(point, path)
}

// verus-boundary 0da432c5de158be129f39453d8b0582b561fd17ebbf56c824f1e5ee7fa20b6e7 Formats per-item outcomes and delegates accumulated count and byte decisions to leaf_fits.
fn apply_batch(node: &str, current: &mut Vec<Value>, batch: Vec<Value>, base: usize) -> Vec<Value> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    let mut bytes = serde_json::to_vec(current).expect("JSON array").len();
    for (i, mut p) in batch.into_iter().enumerate() {
        let key = p["key"].as_str().unwrap_or_default().to_owned();
        let mut receipt = json!({"index":i,"status":"rejected"});
        if valid_key(&key) {
            receipt["key"] = json!(key);
        }
        if let Err((_, Json(error))) = validate(&p, &format!("/points/{i}")) {
            receipt["error"] = error["diagnostic"].clone();
            receipt["path"] = error["path"].clone();
        } else {
            let previous = current.iter().position(|item| item["key"] == key);
            if !seen.insert(key.clone())
                || current
                    .iter()
                    .any(|item| item["locator"] == p["locator"] && item["key"] != key)
            {
                receipt["status"] = json!("conflict");
                receipt["error"] =
                    json!("Duplicate key or locator. Include the subquestion in the locator.");
            } else {
                p["node"] = json!(node);
                let removed = previous.map_or(0, |i| current[i].to_string().len());
                let comma = usize::from(previous.is_none() && !current.is_empty());
                let proposed = bytes - removed + p.to_string().len() + comma;
                if policy::leaf_fits(
                    current.len() + usize::from(previous.is_none()),
                    base.saturating_add(proposed),
                ) {
                    if let Some(index) = previous {
                        current[index] = p;
                    } else {
                        current.push(p);
                    }
                    bytes = proposed;
                    receipt["status"] = json!("saved");
                } else {
                    receipt["error"] = json!("Split the leaf here (512 Points or 1 MiB maximum).");
                }
            }
        }
        results.push(receipt);
    }
    results
}

// verus-boundary c3458e15b2f703063026c2aa288f6fc86408a053c7169afb622eb7db74d25c37 Inserts one point batch and all per-item receipts atomically, reusing the revision and request indexes across replicas.
#[utoipa::path(post,path="/api/v1/account/paper-trees/{id}/points",operation_id="savePaperPoints",
params(("id"=String,Path)),request_body=Batch,
security(("NyxIDProxy"=[]),("BrowserSession"=[])),
responses((status=200,description="Results by input index. Retry rejected or conflicting points in a new request using the returned revision. For lost responses read the original request first."),(status=400,description="Empty batch, more than 128 items or not a leaf."),(status=409,description="Stale version or reused request key."),(status=413,description="Raw request exceeds 1 MiB.")))]
pub(in crate::papers) async fn save(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(batch): Json<Batch>,
) -> Result<Response> {
    let (issuer, subject, channel) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let owner = account_key(&issuer, &subject);
    let tree = parse_id(&id)?.to_hex();
    if !policy::batch_size(batch.points.len()) {
        return Ok(inventory_error("/points", "Submit 1 to 128 Points per batch.").into_response());
    }
    if !uuid::Uuid::parse_str(&batch.request_id).is_ok_and(|id| id.to_string() == batch.request_id)
    {
        return Ok(inventory_error("/requestId", "Use a lowercase UUID.").into_response());
    }
    if workflow::confirmed_content_license(Some(&batch.content_license)).is_none() {
        return Err(LICENSE_REQUIRED);
    }
    let request = auth::sha256(&json!([tree, batch]).to_string());
    let c = revisions(&a).await?;
    if let Some(v) = replay(c, &owner, &batch.request_id, &request).await? {
        return Ok(Json(v).into_response());
    }
    let old = c
        .find_one(doc! {"owner":&owner,"treeId":&tree})
        .sort(doc! {"revision":-1})
        .await?
        .ok_or(MISSING)?;
    let current = old.get_i64("revision").map_err(|_| DATA)?;
    let Some(next) = policy::next_revision(batch.expected_revision, current) else {
        return Ok(Json(
            replay(c, &owner, &batch.request_id, &request)
                .await?
                .ok_or(CONFLICT)?,
        )
        .into_response());
    };
    let mut v = manifest(&old)?;
    let node = &batch.node;
    if !v["nodes"]
        .as_array()
        .ok_or(DATA)?
        .iter()
        .any(|n| n["key"] == *node && n["children"] == json!([]))
    {
        return Ok(inventory_error("/node", "Select a leaf in this version.").into_response());
    }
    let mut items = leaf(&a, &owner, &tree, &v, node).await?;
    let base = v["nodePins"][node]["bytes"]
        .as_u64()
        .ok_or(DATA)?
        .checked_sub(v["pointPins"][node]["bytes"].as_u64().unwrap_or_default())
        .ok_or(DATA)? as usize;
    let results = apply_batch(node, &mut items, batch.points, base);
    if !items.is_empty() {
        let text = json!(items).to_string();
        v["pointPins"][node] = json!({"revision":next,"digest":auth::sha256(&text),"count":items.len(),"bytes":text.len()});
    }
    let mut write:TreeWrite=serde_json::from_value(json!({"requestId":batch.request_id,"treeId":tree,"expectedRevision":current,
        "author":v["author"],"origin":v["origin"],"paperIdentity":v["paperIdentity"],"source":v["source"],"nodes":v["nodes"],
        "pdfSha256":v["pdfSha256"],"contentLicense":batch.content_license})).map_err(|_|DATA)?;
    write.freeze = false;
    let mut previous = old.get_document("manifest").map_err(|_| DATA)?.clone();
    previous.insert(
        "pointPins",
        serialize_to_document(&v["pointPins"]).map_err(|_| DATA)?,
    );
    let snapshot = match build_manifest(&write, Some(&previous), next) {
        Ok(value) => value,
        Err(e) => return Ok(e.into_response()),
    };
    let hash = auth::sha256(&json!(&snapshot).to_string());
    let receipt =
        json!({"requestId":batch.request_id,"treeId":tree,"revision":next,"results":results});
    let row = doc! {"_id":ObjectId::new(),"owner":&owner,"treeId":tree,"requestId":&batch.request_id,"requestDigest":&request,
    "submissionChannel":channel,"revision":next,"manifest":snapshot,"digest":hash,"leaf":node,
    "points":bson::serialize_to_bson(&items).map_err(|_|BAD)?,"receipt":serialize_to_document(&receipt).map_err(|_|DATA)?};
    match c.insert_one(row).await {
        Ok(_) => Ok(Json(receipt).into_response()),
        Err(e) if store::duplicate_key(&e) => Ok(Json(
            replay(c, &owner, &batch.request_id, &request)
                .await?
                .ok_or(CONFLICT)?,
        )
        .into_response()),
        Err(e) => Err(e.into()),
    }
}

#[utoipa::path(get,path="/api/v1/account/paper-trees/requests/{key}",operation_id="getPaperTreeReceipt",params(("key"=String,Path)),
security(("NyxIDProxy"=[]),("BrowserSession"=[])),
responses((status=200,description="Original author receipt retained with the immutable revision."),(status=404,description="No confirmed write for this account. Resend with the same key and input only.")))]
// verus-boundary 0afa7da2f83411658f27decfc4399ea8a97c89c7678b2ed67be341759e281f2d Returns only the original authenticated author's durable receipt.
pub(in crate::papers) async fn receipt(
    State(a): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
) -> Result<Json<Value>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let row = revisions(&a)
        .await?
        .find_one(doc! {"owner":account_key(&issuer,&subject),"requestId":key})
        .await?
        .ok_or(MISSING)?;
    write_receipt(&row).map(Json)
}

#[utoipa::path(get,path="/api/v1/account/paper-trees/{id}/points",operation_id="readPaperPoints",
params(("id"=String,Path),("revision"=i64,Query),("node"=String,Query),("offset"=Option<usize>,Query)),
security(("NyxIDProxy"=[]),("BrowserSession"=[])),responses((status=200,description="Ordered Points in this immutable leaf. Advance offset with nextOffset."),(status=404,description="Unknown version or node.")))]
// verus-boundary 67e79c25e5c34cb451961944bb6efefd1181403e9489bcc703031751a5816b12 Uses retain_page with the explicit pinned revision and leaf in the authenticated author's workspace.
pub(in crate::papers) async fn read(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<Page>,
) -> Result<Json<Value>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let owner = account_key(&issuer, &subject);
    let tree = parse_id(&id)?.to_hex();
    let v = at_revision(&a, &owner, &tree, q.revision, &q.node).await?;
    let mut points: Vec<_> = leaf(&a, &owner, &tree, &v, &q.node)
        .await?
        .into_iter()
        .skip(q.offset)
        .take(PAGE + 1)
        .collect();
    let next = crate::pagination::retain_page(&mut points, PAGE).map(|i| q.offset + i + 1);
    Ok(Json(
        json!({"points":points,"nextOffset":next,"revision":q.revision}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(key: usize) -> Value {
        let v: Value =
            serde_json::from_str(include_str!("../../../../spec/paper-tree-cases.json")).unwrap();
        let mut p = v["point"].clone();
        p["key"] = json!(format!("p{key}"));
        p["locator"] = json!(format!("Q1({key})"));
        p
    }

    #[test]
    fn mixed_batch_keeps_good_items_and_rejects_point_513() {
        let mut rows = Vec::new();
        let mut invalid = sample(1);
        invalid["statement"]["zh"] = json!("  ");
        let r = apply_batch(
            "root",
            &mut rows,
            vec![sample(0), invalid, sample(2), sample(2)],
            0,
        );
        assert_eq!(r[0]["status"], "saved");
        assert_eq!(r[1]["path"], "/points/1/statement/zh");
        assert_eq!(r[1]["key"], "p1");
        assert_eq!(r[2]["status"], "saved");
        assert_eq!(r[3]["status"], "conflict");
        for i in (3..513).step_by(128) {
            let batch = (i..(i + 128).min(513)).map(sample).collect();
            assert!(apply_batch("root", &mut rows, batch, 0)
                .iter()
                .all(|r| r["status"] == "saved"));
        }
        assert_eq!(rows.len(), 512);
        assert_eq!(
            apply_batch("root", &mut rows, vec![sample(513)], 0)[0]["status"],
            "rejected"
        );
        let mut changed = sample(0);
        changed["assumptions"] = json!(r"\(n>0\)");
        assert_eq!(
            apply_batch("root", &mut rows, vec![changed], 0)[0]["status"],
            "saved"
        );
        assert_eq!(rows.len(), 512);
    }

    #[test]
    fn utf8_and_json_escapes_count_towards_each_leaf() {
        for n in [0, 1, 127, 128, 129] {
            assert_eq!(policy::batch_size(n), (1..=128).contains(&n));
        }
        for n in [65535, 65536, 65537] {
            assert_eq!(policy::point_size(n), n <= 65536);
        }
        let mut p = sample(1);
        p["quote"] = json!("中文\n\\alpha \"quoted\"");
        let mut saved = p.clone();
        saved["node"] = json!("root");
        let bytes = json!([saved]).to_string().len();
        for size in [1048575, 1048576, 1048577] {
            let mut rows = Vec::new();
            let results = apply_batch("root", &mut rows, vec![p.clone()], size - bytes);
            assert_eq!(results[0]["status"] == "saved", size <= 1048576);
            assert_eq!(rows.len(), usize::from(size <= 1048576));
        }
    }
}
