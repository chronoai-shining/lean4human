//! Author-owned reading positions on an immutable chapter. Public titles and
//! proof outcomes are resolved at read time, never accepted from the writer.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::papers) struct Chapter {
    revision: i64,
    node: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::papers) struct LocationWrite {
    request_id: String,
    revision: i64,
    node: String,
    expected_location_revision: i64,
    locations: Vec<Location>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct Location {
    id: String,
    target: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<Span>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pdf: Option<Vec<Area>>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(untagged, rename_all_fields = "camelCase", deny_unknown_fields)]
enum Target {
    Point {
        point_key: String,
    },
    Reference {
        problem_id: String,
        ref_index: usize,
        ref_digest: String,
    },
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct Span {
    start: usize,
    end: usize,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct Area {
    page: u32,
    #[serde(default)]
    rects: Vec<[f64; 4]>,
}

// verus-boundary 5be051488e812c3e6757048d74f034d5f7ad09c2808f79bccd218858b2552140 Registers unique MongoDB indexes for versioned chapter locations and author request keys.
async fn collection(app: &App) -> Result<&Collection<Document>> {
    app.store
        .paper_locations
        .get_or_try_init(|| async {
            let c = app.store.durable_collection("paperLocations");
            let unique = |keys| {
                IndexModel::builder()
                    .keys(keys)
                    .options(IndexOptions::builder().unique(true).build())
                    .build()
            };
            c.create_indexes([
                unique(doc! {"owner":1,"treeId":1,"revision":1,"node":1,"locationRevision":-1}),
                unique(doc! {"owner":1,"requestId":1}),
            ])
            .await?;
            Ok(c)
        })
        .await
}

// verus-boundary 6b282a613f1105e606dc49965650b780969961e39679ac6da5d22b5a98bab3a5 Reads the owner's most recent location list pinned to the requested tree revision and chapter.
async fn latest(app: &App, owner: &str, tree: &str, revision: i64, node: &str) -> Result<Value> {
    let saved = collection(app)
        .await?
        .find_one(doc! {"owner":owner,"treeId":tree,"revision":revision,"node":node})
        .sort(doc! {"locationRevision":-1})
        .projection(doc! {"_id":0,"locationRevision":1,"locations":1,"pdfSha256":1,"textDigest":1})
        .await?;
    Ok(saved
        .map(|row| json!(row))
        .unwrap_or_else(|| json!({"locationRevision":0,"locations":[]})))
}

// Keep formula boundaries in UTF-8 byte offsets, before the browser renders KaTeX.
// verus-boundary c68cdc364ab5d0f06ca1a6c9deecc791db149d7f3be09f7d4fcea08b36412900 Decodes text and KaTeX delimiters into UTF-8 formula intervals consumed by location_span.
fn formula_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut opening: Option<(usize, &str)> = None;
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if let Some((start, end)) = opening {
            if text[i..].starts_with(end) {
                if end.len() == 2 {
                    it.next();
                }
                spans.push((start, i + end.len()));
                opening = None;
            } else if c == '\\' {
                it.next();
            }
        } else if c == '$' {
            let display = it.next_if(|(_, c)| *c == '$').is_some();
            opening = Some((i, if display { "$$" } else { "$" }));
        } else if c == '\\' {
            match it.next() {
                Some((_, '(')) => opening = Some((i, "\\)")),
                Some((_, '[')) => opening = Some((i, "\\]")),
                _ => {}
            }
        }
    }
    spans
}

// verus-boundary b89bd22522a23cd78c0285b8f0a545775a09207faf12613448294413e51dc0ad Resolves point keys and document bounds before applying location_span and PDF coordinate checks.
fn validate(
    input: &LocationWrite,
    view: &Value,
    points: &[Value],
    references: &[Value],
    previous: &[Value],
    pdf: Option<&Value>,
) -> std::result::Result<(), JsonError> {
    let mut ids = HashSet::new();
    let keys: HashSet<_> = points.iter().filter_map(|p| p["key"].as_str()).collect();
    let targets: BTreeMap<_, _> = previous
        .iter()
        .filter_map(|l| Some((l["id"].as_str()?, &l["target"])))
        .collect();
    let sources: HashSet<_> = references.iter().map(|r| r["target"].to_string()).collect();
    let text = view["material"]["text"].as_str().unwrap_or("");
    let formulas = formula_ranges(text);
    let boundary = |pos: usize| {
        let first = formulas.partition_point(|(_, end)| *end <= pos);
        formulas.get(first).is_none_or(|(start, _)| *start >= pos)
    };
    for (i, location) in input.locations.iter().enumerate() {
        let error =
            |field: &str, hint: &str| inventory_error(&format!("/locations/{i}/{field}"), hint);
        if !valid_key(&location.id) || !ids.insert(&location.id) {
            return Err(error("id", "Choose a unique position key in this chapter."));
        }
        if targets
            .get(location.id.as_str())
            .is_some_and(|t| **t != json!(location.target))
        {
            return Err(error(
                "target",
                "Choose a new position key when changing the target.",
            ));
        }
        let known = match &location.target {
            Target::Point { point_key } => keys.contains(point_key.as_str()),
            Target::Reference { .. } => sources.contains(&json!(location.target).to_string()),
        };
        if !known {
            return Err(error(
                "target",
                "Use a point in this chapter or its confirmed original reference.",
            ));
        }
        if let Some(Span { start, end }) = location.text {
            if !policy::location_span(
                start,
                end,
                text.len(),
                text.is_char_boundary(start) && text.is_char_boundary(end),
                boundary(start) && boundary(end),
            ) {
                return Err(error(
                    "text",
                    "Use a nonempty UTF-8 byte interval, including complete formulas.",
                ));
            }
        } else if location.pdf.is_none() {
            return Err(error("text", "Choose a passage or PDF page."));
        }
        if let Some(areas) = &location.pdf {
            let pages = pdf.and_then(|v| v["pageCount"].as_u64()).unwrap_or(0);
            if areas.is_empty()
                || areas.iter().any(|area| {
                    !policy::page_location(
                        u64::from(area.page),
                        pages,
                        area.rects.iter().all(|[x, y, u, v]| {
                            0.0 <= *x && x < u && *u <= 1.0 && 0.0 <= *y && y < v && *v <= 1.0
                        }),
                    )
                })
            {
                return Err(error(
                    "pdf",
                    "Use pages of the attached PDF and normalized nonempty rectangles.",
                ));
            }
        }
    }
    Ok(())
}

// Direct citations must name this exact edition. Bibliographic identity alone
// (e.g. the abstract of an unversioned preprint) cannot pin a sentence.
// verus-boundary 87d364cdd3153aafe38ce80126ca505691e58d4655e489c88af8114546edf9cc Parses the work identifier and the pinned edition coordinates from the submitted source URL.
fn fixed_source(view: &Value) -> Option<&str> {
    let src = view["source"]["sourceUrl"].as_str()?.split('#').next()?;
    let identity = work_sources::identity(src, false)?;
    let parsed = url::Url::parse(src).ok()?;
    let version = parsed
        .path()
        .trim_end_matches(".pdf")
        .rsplit_once('v')
        .and_then(|(_, v)| v.parse::<u32>().ok())
        .unwrap_or(0);
    policy::fixed_edition(
        identity.starts_with("rfc:"),
        identity.starts_with("arxiv:"),
        version,
    )
    .then_some(src)
}

// verus-boundary 897c0f48bd3e2be13db5f55d3e76fa09986d3825bd3e738dee9eb4929f41036d Reads eligible published references in MongoDB, preserving the original citation digest and localized display.
async fn references(
    app: &App,
    view: &Value,
    locale: &str,
    targets: Option<&[Value]>,
) -> Result<Vec<Value>> {
    let Some(url) = fixed_source(view) else {
        return Ok(vec![]);
    };
    let Some(id) = view["paperIdentity"]
        .as_str()
        .and_then(|s| work_sources::identity(s, true))
    else {
        return Ok(vec![]);
    };
    if Some(id.as_str()) != work_sources::identity(url, false).as_deref() {
        return Ok(vec![]);
    }
    let mut filter = problems::ready();
    if let Some(items) = targets {
        let ids: Vec<_> = items
            .iter()
            .filter_map(|l| l["target"]["problemId"].as_str())
            .collect();
        if ids.is_empty() {
            return Ok(vec![]);
        }
        filter.insert("problemId", doc! {"$in":ids});
    }
    let work = auth::sha256(&id);
    filter.insert("workSources.id", &work);
    let mut rows = app
        .store
        .durable_collection("proofProblems")
        .aggregate([
            doc! {"$match":filter},
            doc! {"$project":{"_id":0,"problemId":1,"references":1,"tags":1,
            "title":problems::translated(locale,"title","$title"),
            "status":{"$ifNull":["$publicEvidence.status","unknown"]}}},
        ])
        .await?;
    let mut records = Vec::new();
    while let Some(row) = rows.try_next().await? {
        let sources = work_sources::references(&row);
        let doc = json!(row);
        for source in sources {
            let index = source.get_i32("ref").map_err(|_| DATA)? as usize;
            let reference = &doc["references"][index];
            if source.get_str("id").ok() != Some(work.as_str())
                || reference["url"].as_str().and_then(|s| s.split('#').next()) != Some(url)
            {
                continue;
            }
            let Some(locator) = reference["locator"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
            else {
                continue;
            };
            let digest = auth::sha256(
                &json!([reference["url"], reference["citation"], locator]).to_string(),
            );
            records.push(
                json!({"target":{"problemId":doc["problemId"],"refIndex":index,"refDigest":digest},
                                "title":doc["title"],"locator":locator,"status":doc["status"]}),
            );
        }
    }
    Ok(records)
}

#[utoipa::path(get,path="/api/v1/account/paper-trees/{id}/locations",operation_id="readPaperLocations",
params(("id"=String,Path),("revision"=i64,Query),("node"=String,Query)),security(("NyxIDProxy"=[]),("BrowserSession"=[])),
responses((status=200,description="Own chapter positions, current location revision and authorized original references."),(status=404,description="Inaccessible revision.")))]
// verus-boundary 76cffeb1c33030ee091855922a9a6de0d5646470d98a223dc40b121d0e5b985d Authenticates the editor and returns one chapter's positions, file, configured upload availability and source data.
pub(in crate::papers) async fn read(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<Chapter>,
) -> Result<Json<Value>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let owner = account_key(&issuer, &subject);
    let tree = parse_id(&id)?.to_hex();
    let view = at_revision(&a, &owner, &tree, q.revision, &q.node).await?;
    let mut data = latest(&a, &owner, &tree, q.revision, &q.node).await?;
    data["treeId"] = json!(tree);
    data["revision"] = json!(q.revision);
    data["node"] = json!(q.node);
    data["pdfUploadEnabled"] = json!(
        a.paper_files.enabled
            && !a.paper_trees_paused
            && view["pins"].as_object().is_some_and(|p| p.is_empty())
    );
    data["references"] = json!(references(&a, &view, "en", None).await?);
    if let Some(pdf) = files::reader(&a, &owner, &tree, q.revision).await? {
        data["pdf"] = pdf;
    }
    Ok(Json(data))
}

#[utoipa::path(post,path="/api/v1/account/paper-trees/{id}/locations",operation_id="savePaperLocations",
request_body=LocationWrite,params(("id"=String,Path)),security(("NyxIDProxy"=[]),("BrowserSession"=[])),
responses((status=200,description="Durable receipt of the entire position list."),(status=400,description="Invalid anchor or target."),(status=409,description="Stale location revision or conflicting request ID.")))]
// verus-boundary e80909daccde77465482d2366f8f4760c2bc37630e9a2d7f3a586a084b330ae7 Validates authored positions and uses unique MongoDB keys to persist or replay the versioned location receipt.
pub(in crate::papers) async fn save(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<LocationWrite>,
) -> Result<Response> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let owner = account_key(&issuer, &subject);
    let tree = parse_id(&id)?.to_hex();
    let key = &input.request_id;
    if !uuid::Uuid::parse_str(key).is_ok_and(|id| id.to_string() == *key) {
        return Err(BAD);
    }
    let digest = auth::sha256(&serde_json::to_string(&(&tree, &input)).map_err(|_| BAD)?);
    let c = collection(&a).await?;
    if let Some(old) = replay(c, &owner, key, &digest).await? {
        return Ok(Json(old).into_response());
    }
    let revision = input.revision;
    let node = &input.node;
    let view = at_revision(&a, &owner, &tree, revision, node).await?;
    let current = latest(&a, &owner, &tree, revision, node).await?;
    let version = current["locationRevision"].as_i64().ok_or(DATA)?;
    let Some(next) = policy::next_revision(input.expected_location_revision, version) else {
        return Ok(Json(replay(c, &owner, key, &digest).await?.ok_or(CONFLICT)?).into_response());
    };
    let points = points::leaf(&a, &owner, &tree, &view, node).await?;
    let locations = json!(&input.locations);
    let refs = references(&a, &view, "en", locations.as_array().map(Vec::as_slice)).await?;
    let pdf = if input.locations.iter().any(|l| l.pdf.is_some())
        && view["pins"].as_object().is_some_and(|p| p.is_empty())
    {
        files::reader(&a, &owner, &tree, revision).await?
    } else {
        None
    };
    if let Err(e) = validate(
        &input,
        &view,
        &points,
        &refs,
        current["locations"].as_array().ok_or(DATA)?,
        pdf.as_ref(),
    ) {
        return Ok(e.into_response());
    }
    let receipt = json!({"treeId":tree,"requestId":key,"node":node,"revision":revision,"locationRevision":next,"count":input.locations.len()});
    let row = doc! {"owner":&owner,"treeId":&tree,"revision":revision,"node":node,"locationRevision":next,"requestId":key,"requestDigest":&digest,
    "receipt":serialize_to_document(&receipt).map_err(|_|DATA)?,"locations":bson::serialize_to_bson(&locations).map_err(|_|BAD)?,
    "pdfSha256":pdf.as_ref().and_then(|v|v["sha256"].as_str()),"textDigest":view["pins"][node]["digest"].as_str()};
    match c.insert_one(row).await {
        Ok(_) => Ok(Json(receipt).into_response()),
        Err(e) if store::duplicate_key(&e) => {
            Ok(Json(replay(c, &owner, key, &digest).await?.ok_or(CONFLICT)?).into_response())
        }
        Err(e) => Err(e.into()),
    }
}

#[utoipa::path(get,path="/api/v1/account/paper-trees/{id}/locations/requests/{key}",operation_id="getPaperLocationReceipt",params(("id"=String,Path),("key"=String,Path)),
security(("NyxIDProxy"=[]),("BrowserSession"=[])),responses((status=200,description="Original owner receipt."),(status=404,description="No confirmed position receipt in this tree.")))]
// verus-boundary 49d3c2122f27fee4f238f2bc826cb1b397cfb286b2036fb7abfe1b4ca4ee412e Looks up the author's original location write receipt using request and tree identifiers.
pub(in crate::papers) async fn receipt(
    State(a): State<App>,
    h: HeaderMap,
    Path((id, key)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let row=collection(&a).await?.find_one(doc!{"treeId":parse_id(&id)?.to_hex(),"owner":account_key(&issuer,&subject),"requestId":key})
        .projection(doc!{"receipt":1}).await?.ok_or(MISSING)?;
    Ok(Json(write_receipt(&row)?))
}

// verus-boundary bab2c94aae82376329b61bab8fc21bc1f6cbe1505dd218a9a4d980d47e158931 Assembles chapter locations, citation data and the public file record before projecting visible problems.
pub(in crate::papers) async fn reading(
    app: &App,
    owner: &str,
    view: &Value,
    root: &Value,
    node: &str,
    locale: &str,
) -> Result<Value> {
    let revision = view["revision"].as_i64().ok_or(DATA)?;
    let tree = view["treeId"].as_str().ok_or(DATA)?;
    let saved = latest(app, owner, tree, revision, node).await?;
    let refs = references(
        app,
        view,
        locale,
        saved["locations"].as_array().map(Vec::as_slice),
    )
    .await?;
    let pdf = if view["pins"].as_object().is_some_and(|p| p.is_empty()) {
        files::reader(app, owner, tree, revision).await?
    } else {
        None
    };
    project(view, root, node, &saved, &refs, pdf)
}

// verus-boundary 872413bdb8843e349bb01587dad9c8dc4cadd3a136d868c32c31d48244df8287 Joins chapter receipt and source records via show_location and serializes the visible problem set independently of pagination.
fn project(
    view: &Value,
    root: &Value,
    node: &str,
    saved: &Value,
    refs: &[Value],
    pdf: Option<Value>,
) -> Result<Value> {
    let points: BTreeMap<_, _> = view["points"]
        .as_array()
        .ok_or(DATA)?
        .iter()
        .filter_map(|p| Some((p["key"].as_str()?, p["locator"].as_str()?)))
        .collect();
    let chapter = root["chapters"]
        .as_array()
        .ok_or(DATA)?
        .iter()
        .find(|c| c["node"] == node)
        .ok_or(DATA)?;
    let mut receipts = BTreeMap::new();
    for row in chapter["receipts"].as_array().ok_or(DATA)? {
        let Some(locator) = row["locator"].as_str() else {
            continue;
        };
        receipts
            .entry(locator)
            .and_modify(|id| *id = None)
            .or_insert(row["problemId"].as_str());
    }
    let ready: BTreeMap<_, _> = root["ready"]
        .as_array()
        .ok_or(DATA)?
        .iter()
        .filter_map(|p| Some((p["problemId"].as_str()?, p)))
        .collect();
    let references: BTreeMap<_, _> = refs
        .iter()
        .filter_map(|r| {
            Some((
                (
                    r["target"]["problemId"].as_str()?,
                    r["target"]["refIndex"].as_u64()?,
                    r["target"]["refDigest"].as_str()?,
                ),
                r,
            ))
        })
        .collect();
    let same_text =
        saved["textDigest"].is_string() && saved["textDigest"] == view["pins"][node]["digest"];
    let same_pdf = saved["pdfSha256"].is_string()
        && pdf
            .as_ref()
            .is_some_and(|p| p["sha256"] == saved["pdfSha256"]);
    let mut visible = Vec::new();
    let mut problems = BTreeMap::new();
    let mut seen = HashSet::new();
    // If an original citation and the receipt occupy the same position, keep
    // the receipt first so its point key is available to the correction link.
    let locations = saved["locations"].as_array().ok_or(DATA)?;
    let points_first = locations
        .iter()
        .filter(|l| l["target"]["pointKey"].is_string());
    let sources_after = locations
        .iter()
        .filter(|l| !l["target"]["pointKey"].is_string());
    for location in points_first.chain(sources_after) {
        let target = &location["target"];
        let point = target["pointKey"].as_str();
        let (id, locator, problem, receipt, source) = if let Some(key) = point {
            let Some(&locator) = points.get(key) else {
                continue;
            };
            let Some(Some(id)) = receipts.get(locator) else {
                continue;
            };
            (
                *id,
                locator,
                ready.get(id).copied(),
                receipts.contains_key(locator),
                false,
            )
        } else {
            let (Some(id), Some(index), Some(digest)) = (
                target["problemId"].as_str(),
                target["refIndex"].as_u64(),
                target["refDigest"].as_str(),
            ) else {
                continue;
            };
            let Some(r) = references.get(&(id, index, digest)) else {
                continue;
            };
            (
                id,
                r["locator"].as_str().ok_or(DATA)?,
                Some(*r),
                false,
                r["target"] == *target,
            )
        };
        let text = same_text && location["text"].is_object();
        let area = same_pdf && location["pdf"].is_array();
        let unique = seen.insert((
            id,
            if text {
                location["text"].to_string()
            } else {
                String::new()
            },
            if area {
                location["pdf"].to_string()
            } else {
                String::new()
            },
        ));
        if !policy::show_location(unique, problem.is_some(), receipt, source, text, area) {
            continue;
        }
        let problem = problem.ok_or(DATA)?;
        let status = problem["status"]
            .as_str()
            .filter(|s| matches!(*s, "proved" | "disproved" | "unproved"))
            .unwrap_or("unknown");
        problems
            .entry(id)
            .or_insert_with(|| json!({"problemId":id,"title":problem["title"],"status":status}));
        let mut public = json!({"id":location["id"],"problemId":id,"locator":locator});
        if let Some(key) = point {
            public["pointKey"] = json!(key)
        }
        if text {
            public["text"] = location["text"].clone()
        }
        if area {
            public["pdf"] = location["pdf"].clone()
        }
        visible.push(public);
    }
    visible.sort_by_key(|l| {
        (
            l["text"]["start"].as_u64().unwrap_or(u64::MAX),
            l["pdf"][0]["page"].as_u64(),
        )
    });
    let mut result = json!({"locationRevision":saved["locationRevision"],"locations":visible,
                         "problems":problems.into_values().collect::<Vec<_>>()});
    if let Some(pdf) = pdf {
        result["pdf"] = pdf;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spans_use_exact_utf8_formula_and_document_boundaries() {
        let body = "问$f(n) ≥ n²$是否成立？";
        let view = json!({"material":{"text":body}});
        let points = [json!({"key":"q"})];
        let pdf = json!({"pageCount":2});
        let valid = |span: Value, pdf: Option<&Value>| {
            let mut location = json!({"id":"a","target":{"pointKey":"q"}});
            location
                .as_object_mut()
                .unwrap()
                .extend(span.as_object().unwrap().clone());
            let input=serde_json::from_value(json!({"node":"root","requestId":"k","revision":1,"expectedLocationRevision":0,"locations":[location]})).unwrap();
            validate(&input, &view, &points, &[], &[], pdf).is_ok()
        };
        assert!(valid(json!({"text":{"start":3,"end":17}}), None));
        for (a, b) in [(1, 3), (3, 16), (0, 100), (3, 3), (4, 17)] {
            assert!(!valid(json!({"text":{"start":a,"end":b}}), None));
        }
        assert_eq!(formula_ranges("$$x$$ and \\(y\\)"), vec![(0, 5), (10, 15)]);
        assert!(!valid(json!({"pdf":[{"page":2}]}), None));
        assert!(valid(
            json!({"pdf":[{"page":1,"rects":[[0.0,0.2,1.0,0.9]]},{"page":2}]}),
            Some(&pdf)
        ));
        for area in [
            json!({"page":3}),
            json!({"page":0}),
            json!({"page":2,"rects":[[0.5,0.1,0.3,0.8]]}),
        ] {
            assert!(!valid(json!({"pdf":[area]}), Some(&pdf)));
        }
    }

    #[test]
    fn all_points_are_resolved_against_current_receipts_and_ready_problems_only() {
        let mut view = json!({"points":[],"pins":{"root":{"digest":"body"}}});
        for i in 0..21 {
            view["points"]
                .as_array_mut()
                .unwrap()
                .push(json!({"key":i.to_string(),"locator":format!("Q{i}")}));
        }
        let mut root = json!({"chapters":[{"node":"root","receipts":[
            {"problemId":"draft","locator":"Q0"},{"problemId":"work","locator":"Q20"}]}],
            "ready":[{"problemId":"work","title":"Question","status":"unproved"}]});
        let mut saved = json!({"textDigest":"body","locationRevision":1,"pdfSha256":"v1","locations":[
            {"id":"hidden","target":{"pointKey":"0"},"text":{"start":0,"end":1}},
            {"id":"shown","target":{"pointKey":"20"},"text":{"start":2,"end":3},"pdf":[{"page":1}]},
            {"id":"again","target":{"pointKey":"20"},"text":{"start":5,"end":6}}
        ]});
        let check =
            |root: &Value, saved: &Value| project(&view, root, "root", saved, &[], None).unwrap();
        let page = check(&root, &saved);
        assert_eq!(page["locations"].as_array().unwrap().len(), 2);
        assert_eq!(page["locations"][0]["id"], "shown");
        assert_eq!(page["problems"].as_array().unwrap().len(), 1);
        assert_eq!(page["problems"][0]["status"], "unproved");
        assert!(!page.to_string().contains("draft"));
        assert!(page["locations"][0].get("pdf").is_none());
        root["ready"][0]["status"] = json!("proved");
        assert_eq!(check(&root, &saved)["problems"][0]["status"], "proved");
        saved["textDigest"] = json!("changed");
        assert_eq!(check(&root, &saved)["locations"], json!([]));
        let pdf = project(
            &view,
            &root,
            "root",
            &saved,
            &[],
            Some(json!({"sha256":"v1"})),
        )
        .unwrap();
        assert_eq!(pdf["locations"][0]["pdf"][0]["page"], 1);
        assert!(pdf["locations"][0].get("text").is_none());
        root["ready"] = json!([]);
        assert_eq!(check(&root, &saved)["problems"], json!([]));
    }

    #[test]
    fn direct_citations_revalidate_the_original_and_defer_to_a_matching_receipt() {
        let view = json!({"points":[{"key":"q","locator":"Q"}],"pins":{"root":{"digest":"body"}}});
        let mut root = json!({"chapters":[{"node":"root","receipts":[]}],"ready":[]});
        let reference = json!({"target":{"problemId":"p","refIndex":1,"refDigest":"original"},"title":"Current problem","locator":"Q","status":"proved"});
        let mut saved = json!({"textDigest":"body","locationRevision":1,"locations":[
            {"id":"ref","target":reference["target"],"text":{"start":0,"end":1}},
            {"id":"record","target":{"pointKey":"q"},"text":{"start":0,"end":1}}
        ]});
        let check = |root: &Value, saved: &Value| {
            project(
                &view,
                root,
                "root",
                saved,
                std::slice::from_ref(&reference),
                None,
            )
            .unwrap()
        };
        assert_eq!(check(&root, &saved)["locations"][0]["id"], "ref");
        saved["locations"][0]["target"]["refDigest"] = json!("replaced");
        assert_eq!(check(&root, &saved)["locations"], json!([]));
        saved["locations"][0]["target"] = reference["target"].clone();
        root["chapters"][0]["receipts"] = json!([{"locator":"Q","problemId":"p"}]);
        root["ready"] = json!([{"problemId":"p","title":"Current problem","status":"proved"}]);
        let visible = check(&root, &saved);
        assert_eq!(visible["locations"].as_array().unwrap().len(), 1);
        assert_eq!(visible["locations"][0]["pointKey"], "q");
    }

    #[test]
    fn edition_match_does_not_guess_from_a_doi_or_a_floating_version() {
        for source in [
            "https://doi.org/10.1000/xyz",
            "https://arxiv.org/pdf/2611.37813",
        ] {
            assert_eq!(fixed_source(&json!({"source":{"sourceUrl":source}})), None);
        }
        let url = "https://arxiv.org/pdf/2611.37813v3.pdf";
        assert_eq!(
            fixed_source(&json!({"source":{"sourceUrl":url}})),
            Some(url)
        );
    }
}
