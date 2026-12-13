//! Ordered, owner-private Paper revisions.
use super::*;
use crate::publication_policy::paper_tree as policy;

#[derive(Serialize, Deserialize, ToSchema, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct TreeNode {
    /// Stable within this tree. The root key is "root".
    key: String,
    title: String,
    #[serde(default)]
    children: Vec<String>,
    /// Inclusive pages, contained within the nearest specified ancestor range.
    pages: Option<[u32; 2]>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct TreeSource {
    source_url: String,
    source_sha256: String,
    edition: Option<String>,
    authorization: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct TreeMaterial {
    node: String,
    /// Exact text including formula delimiters. Omit to clear a previous body.
    text: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct TreeWrite {
    /// A new UUID per logical change. Retries must preserve this key and the payload.
    request_id: String,
    /// Omit only when creating the first revision.
    tree_id: Option<String>,
    expected_revision: i64,
    author: Option<String>,
    origin: Option<String>,
    paper_identity: Option<String>,
    source: Option<TreeSource>,
    /// Full ordered outline. Nodes not in this version retain their historical revisions.
    nodes: Vec<TreeNode>,
    /// Replace one node's material. Other nodes retain their pinned content.
    edit: Option<TreeMaterial>,
    #[serde(default)]
    freeze: bool,
    content_license: Option<String>,
}

// verus-boundary 05604cdada59a9da5b865a7e6439cb167cdbf4947b411550b21cf6b4c30bdf45 Converts wire keys, ordered child arrays and page coordinates to visit, in_range and complete decisions.
fn validate_outline(nodes: &[TreeNode]) -> std::result::Result<Vec<usize>, JsonError> {
    if !policy::complete(nodes.len(), nodes.len()) {
        return Err(inventory_error("/nodes", "Provide 1 to 2048 nodes."));
    }
    let mut positions = BTreeMap::new();
    for (i, node) in nodes.iter().enumerate() {
        if !checked_text(&node.key, 96)
            || !node
                .key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || positions.insert(node.key.as_str(), i).is_some()
        {
            return Err(inventory_error(
                &format!("/nodes/{i}/key"),
                "Use a unique ASCII letter, digit, hyphen or underscore key.",
            ));
        }
        let path = format!("/nodes/{i}/title");
        if !node.title.is_empty() && !checked_text(&node.title, 512) {
            return Err(inventory_error(
                &path,
                "Provide a title of up to 512 UTF-8 bytes.",
            ));
        }
        if !node.title.is_empty() {
            publishing::display_plain(&node.title, &path)?;
        }
    }
    let root = *positions
        .get("root")
        .ok_or_else(|| inventory_error("/nodes", "Missing root."))?;
    let mut stack = vec![(root, 0usize, [1, u32::MAX])];
    let mut seen = HashSet::new();
    let mut order = Vec::with_capacity(nodes.len());
    while let Some((i, depth, span)) = stack.pop() {
        let node = &nodes[i];
        if !policy::visit(seen.insert(i), depth, node.children.len()) {
            return Err(inventory_error(
                &format!("/nodes/{i}"),
                "Repeated node, cycle, depth over 32 or more than 256 children.",
            ));
        }
        let pages = node.pages.unwrap_or(span);
        if !policy::in_range(pages[0], pages[1], span[0], span[1]) {
            return Err(inventory_error(
                &format!("/nodes/{i}/pages"),
                "Use positive ordered pages within the parent range.",
            ));
        }
        order.push(i);
        for (j, key) in node.children.iter().enumerate().rev() {
            let child = positions.get(key.as_str()).ok_or_else(|| {
                inventory_error(&format!("/nodes/{i}/children/{j}"), "Unknown child key.")
            })?;
            stack.push((*child, depth + 1, pages));
        }
    }
    if !policy::complete(nodes.len(), order.len()) {
        let i = (0..nodes.len()).find(|i| !seen.contains(i)).unwrap_or(0);
        return Err(inventory_error(
            &format!("/nodes/{i}"),
            "Unreachable from root.",
        ));
    }
    Ok(order)
}

const CONFLICT: ApiError = ApiError(StatusCode::CONFLICT, "paper_tree_revision_conflict");

#[derive(Deserialize, Serialize, Clone)]
struct Pin {
    revision: i64,
    digest: String,
    bytes: i64,
}

// verus-boundary 0fcfb770fc369d4c2db53c11ccb4c60819e30d4ee2c5eceee1f3d740c503050b Opens the majority collection and installs unique revision and request indexes.
async fn revisions(app: &App) -> Result<&Collection<Document>> {
    app.store
        .paper_trees
        .get_or_try_init(|| async {
            let c = app.store.durable_collection("paperTreeRevisions");
            let unique = |keys| {
                IndexModel::builder()
                    .keys(keys)
                    .options(IndexOptions::builder().unique(true).build())
                    .build()
            };
            c.create_indexes([
                unique(doc! {"owner":1,"treeId":1,"revision":-1}),
                unique(doc! {"owner":1,"requestId":1}),
            ])
            .await?;
            Ok(c)
        })
        .await
}

// verus-boundary a89b969228f2b5b2be31404e081b8f6401440c504396533cb8177fea05a647cf Filters a stored private document down to the version manifest returned to the submitting subject.
fn manifest(row: &Document) -> Result<Value> {
    let mut public = row.get_document("manifest").map_err(|_| DATA)?.clone();
    for field in ["treeId", "revision", "requestId", "digest"] {
        public.insert(field, row.get(field).ok_or(DATA)?.clone());
    }
    Ok(json!(public))
}

// verus-boundary 9e0bf082ba7df387ed1060ddb17f6b96a130c7960dd7b931959a923deecc124f Looks up the subject's request and reads back the original write after a dropped response or duplicate-key failure.
async fn replay(
    c: &Collection<Document>,
    owner: &str,
    key: &str,
    digest: &str,
) -> Result<Option<Value>> {
    let row = c.find_one(doc! {"owner":owner,"requestId":key}).await?;
    let Some(row) = row else { return Ok(None) };
    if row.get_str("requestDigest").map_err(|_| DATA)? != digest {
        return Err(ApiError(StatusCode::CONFLICT, "idempotency_conflict"));
    }
    manifest(&row).map(Some)
}

// verus-boundary fadae1a666b2ed4929627ccdd60de82eae6b3f66577076bd35a72ca8f3ea3f43 Decodes revision references, preserves exact source bytes and applies has_material to the pinned outline.
fn build_manifest(
    input: &TreeWrite,
    previous: Option<&Document>,
    revision: i64,
) -> std::result::Result<Document, JsonError> {
    let order = validate_outline(&input.nodes)?;
    let mut pins: BTreeMap<String, Pin> = match previous {
        Some(row) => bson::deserialize_from_document(
            row.get_document("pins")
                .map_err(|_| inventory_error("/nodes", "Missing material references."))?
                .clone(),
        )
        .map_err(|_| inventory_error("/nodes", "Invalid material references."))?,
        None => BTreeMap::new(),
    };
    let keys: HashSet<_> = input.nodes.iter().map(|n| n.key.as_str()).collect();
    pins.retain(|k, _| keys.contains(k.as_str()));
    if let Some(edit) = &input.edit {
        if !keys.contains(edit.node.as_str()) {
            return Err(inventory_error("/edit/node", "Unknown node."));
        }
        if let Some(value) = &edit.text {
            if !checked_text(value, 1024 * 1024) {
                return Err(inventory_error(
                    "/edit/text",
                    "Provide nonblank text without invalid controls, or omit to clear.",
                ));
            }
            let digest = auth::sha256(value);
            if pins.get(&edit.node).is_none_or(|pin| pin.digest != digest) {
                pins.insert(
                    edit.node.clone(),
                    Pin {
                        revision,
                        digest,
                        bytes: json!(value).to_string().len() as i64,
                    },
                );
            }
        } else {
            pins.remove(&edit.node);
        }
    }
    if let Some(s) = &input.source {
        source_url(&s.source_url).map_err(|_| inventory_error("/source/sourceUrl", SOURCE_HINT))?;
        if !sha256(&s.source_sha256) {
            return Err(inventory_error(
                "/source/sourceSha256",
                "Use the lowercase hexadecimal file SHA-256.",
            ));
        }
    }
    let citation_key = input
        .paper_identity
        .as_deref()
        .and_then(work_sources::search_key);
    if let Some(identity) = &input.paper_identity {
        if citation_key.is_none() {
            source_url(identity).map_err(|_| inventory_error("/paperIdentity", SOURCE_HINT))?;
        }
    }
    for (path, field) in [
        ("/author", input.author.as_ref()),
        ("/origin", input.origin.as_ref()),
        (
            "/source/edition",
            input.source.as_ref().and_then(|s| s.edition.as_ref()),
        ),
        (
            "/source/authorization",
            input.source.as_ref().and_then(|s| s.authorization.as_ref()),
        ),
    ] {
        if let Some(text) = field {
            if !checked_text(text, 2048) {
                return Err(inventory_error(path, "Provide up to 2048 UTF-8 bytes."));
            }
            publishing::display_plain(text, path)?;
        }
    }
    let mut ordered = Vec::with_capacity(order.len());
    for i in order {
        let node = &input.nodes[i];
        if input.freeze && node.title.is_empty() {
            return Err(inventory_error(
                &format!("/nodes/{i}/title"),
                "Give the section a title before freezing.",
            ));
        }
        if input.freeze
            && !policy::has_material(
                pins.contains_key(&node.key),
                input.source.is_some(),
                false,
                !node.children.is_empty(),
            )
        {
            return Err(inventory_error(
                &format!("/nodes/{i}"),
                "This leaf has no reviewable material.",
            ));
        }
        ordered.push(node);
    }
    let mut node_pins = BTreeMap::<String, Pin>::new();
    let previous_pins = previous.and_then(|v| v.get_document("nodePins").ok());
    for node in ordered.iter().rev() {
        let children: Vec<_> = node.children.iter().map(|k| &node_pins[k]).collect();
        let metadata = json!({"node":node,"source":input.source,"author":input.author,"origin":input.origin,
            "paperIdentity":input.paper_identity,"contentLicense":input.content_license,"children":children});
        let bytes = metadata.to_string().len() as i64 + pins.get(&node.key).map_or(0, |p| p.bytes);
        if bytes > 1024 * 1024 {
            return Err(inventory_error(
                &format!("/nodes/{}", node.key),
                "Split this section at a paragraph before saving (1 MiB maximum).",
            ));
        }
        let digest = auth::sha256(&json!([metadata, pins.get(&node.key)]).to_string());
        let version = previous_pins
            .and_then(|v| v.get_document(&node.key).ok())
            .filter(|v| v.get_str("digest").ok() == Some(digest.as_str()))
            .and_then(|v| v.get_i64("revision").ok())
            .unwrap_or(revision);
        node_pins.insert(
            node.key.clone(),
            Pin {
                revision: version,
                digest,
                bytes,
            },
        );
    }
    let stored = json!({"nodes":ordered,"pins":pins,"nodePins":node_pins,"paperIdentity":input.paper_identity,"source":input.source,
        "frozen":input.freeze,"contentLicense":input.content_license,"author":input.author,"origin":input.origin,
        "citationKey":citation_key});
    serialize_to_document(&stored).map_err(|_| inventory_error("/nodes", "Unencodable outline."))
}

#[utoipa::path(post,path="/api/v1/account/paper-trees",operation_id="savePaperTree",request_body=TreeWrite,
security(("NyxIDProxy"=[]),("BrowserSession"=[])),
responses((status=200,description="Owner-only immutable revision and material pins. Freeze records a snapshot without dispatching it."),(status=400,description="Invalid outline, range, edit, UUID or licence."),(status=409,description="Stale revision or conflicting request.")))]
// verus-boundary 487c2957dc0bba067d0cc4dd02d6964379f69ceaa16944f1707cc02300c2efd6 Authenticates the writer, reads the head and serializes one revision with its idempotent receipt in a single journaled insert.
pub(super) async fn save(
    State(a): State<App>,
    h: HeaderMap,
    Json(input): Json<TreeWrite>,
) -> Result<Response> {
    let (issuer, subject, channel) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let owner = account_key(&issuer, &subject);
    if !uuid::Uuid::parse_str(&input.request_id).is_ok_and(|id| id.to_string() == input.request_id)
    {
        return Ok(inventory_error("/requestId", "Use a lowercase UUID.").into_response());
    }
    let digest = auth::sha256(&serde_json::to_string(&input).map_err(|_| BAD)?);
    let c = revisions(&a).await?;
    if let Some(v) = replay(c, &owner, &input.request_id, &digest).await? {
        return Ok(Json(v).into_response());
    }
    if (input.freeze || input.content_license.is_some())
        && workflow::confirmed_content_license(input.content_license.as_deref()).is_none()
    {
        return Err(LICENSE_REQUIRED);
    }
    let (tree, old) = if let Some(id) = input.tree_id.as_deref() {
        let id = parse_id(id)?.to_hex();
        let prior = c
            .find_one(doc! {"treeId":&id,"owner":&owner})
            .sort(doc! {"revision":-1})
            .await?
            .ok_or(MISSING)?;
        (id, Some(prior))
    } else {
        (ObjectId::new().to_hex(), None)
    };
    let current = old
        .as_ref()
        .map(|r| r.get_i64("revision"))
        .transpose()
        .map_err(|_| DATA)?
        .unwrap_or(0);
    let Some(next) = policy::next_revision(input.expected_revision, current) else {
        return Ok(Json(
            replay(c, &owner, &input.request_id, &digest)
                .await?
                .ok_or(CONFLICT)?,
        )
        .into_response());
    };
    let prior = old
        .as_ref()
        .map(|r| r.get_document("manifest"))
        .transpose()
        .map_err(|_| DATA)?;
    let snapshot = match build_manifest(&input, prior, next) {
        Ok(v) => v,
        Err(error) => return Ok(error.into_response()),
    };
    let hash = auth::sha256(&serde_json::to_string(&snapshot).map_err(|_| DATA)?);
    let mut row = doc! {"_id":ObjectId::new(),"treeId":tree,"revision":next,"owner":&owner,"submissionChannel":channel,
    "manifest":snapshot,"requestId":&input.request_id,"requestDigest":&digest,"digest":hash};
    if let Some(edit) = input.edit {
        row.insert("material", serialize_to_document(&edit).map_err(|_| BAD)?);
    }
    let receipt = match c.insert_one(&row).await {
        Ok(_) => manifest(&row)?,
        Err(err) if store::duplicate_key(&err) => replay(c, &owner, &input.request_id, &digest)
            .await?
            .ok_or(CONFLICT)?,
        Err(err) => return Err(err.into()),
    };
    Ok(Json(receipt).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    revision: Option<i64>,
    node: Option<String>,
}

#[utoipa::path(get,path="/api/v1/account/paper-trees/{id}",operation_id="readPaperTree",
params(("id"=String,Path),("revision"=Option<i64>,Query),("node"=Option<String>,Query)),
security(("NyxIDProxy"=[]),("BrowserSession"=[])),
responses((status=200,description="Latest or pinned owner manifest, plus a requested node material if available."),(status=404,description="Unknown or inaccessible version.")))]
// verus-boundary 3a67d26410e15199905e8e861e3b645a6e822e2e5d1f4fe0b10e05c72905d654 Queries the caller's immutable revision and joins only its selected material by the stored revision reference.
pub(super) async fn read(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<Selection>,
) -> Result<Json<Value>> {
    let (issuer, sub, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let owner = account_key(&issuer, &sub);
    let tree = parse_id(&id)?.to_hex();
    let c = revisions(&a).await?;
    let mut filter = doc! {"treeId":&tree,"owner":&owner};
    if let Some(version) = q.revision {
        filter.insert("revision", version);
    }
    let row = c
        .find_one(filter)
        .sort(doc! {"revision":-1})
        .await?
        .ok_or(MISSING)?;
    let mut v = manifest(&row)?;
    if let Some(key) = q.node {
        if !v["nodes"]
            .as_array()
            .ok_or(DATA)?
            .iter()
            .any(|n| n["key"] == key)
        {
            return Err(MISSING);
        }
        if let Some(r) = v["pins"][&key]["revision"].as_i64() {
            let material = c
                .find_one(doc! {"treeId":tree,"owner":owner,"revision":r,"material.node":key})
                .projection(doc! {"material":1})
                .await?
                .ok_or(DATA)?;
            v["material"] = json!(material.get_document("material").map_err(|_| DATA)?);
        }
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cursor {
    after: Option<String>,
}

#[utoipa::path(get,path="/api/v1/account/paper-trees",operation_id="myPaperTrees",
params(("after"=Option<String>,Query)),security(("NyxIDProxy"=[]),("BrowserSession"=[])),
responses((status=200,description="Private tree heads in treeId order. Use nextCursor as after.")))]
// verus-boundary bdbebac95e67e919e3e10c267575dbcc440fe99cee46e3f5ebba3f67cb65d5ee Pages the authenticated author's newest revision for each tree using its compound index.
pub(super) async fn mine(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<Cursor>,
) -> Result<Json<Value>> {
    let (issuer, sub, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let mut filter = doc! {"owner":account_key(&issuer,&sub)};
    if let Some(cursor) = q.after {
        filter.insert("treeId", doc! {"$gt":parse_id(&cursor)?.to_hex()});
    }
    let mut heads:Vec<Document>=revisions(&a).await?.aggregate([
        doc!{"$match":filter},
        doc!{"$sort":{"treeId":1,"revision":-1}},
        doc!{"$group":{"_id":"$treeId","revision":{"$first":"$revision"},"title":{"$first":{"$arrayElemAt":["$manifest.nodes.title",0]}},"frozen":{"$first":"$manifest.frozen"}}},
        doc!{"$sort":{"_id":1}},doc!{"$limit":(PAGE+1) as i64},
        doc!{"$project":{"_id":0,"treeId":"$_id","revision":1,"title":1,"frozen":1}},
    ]).await?.try_collect().await?;
    let cursor = crate::pagination::retain_page(&mut heads, PAGE)
        .map(|i| heads[i].get_str("treeId").map_err(|_| DATA))
        .transpose()?;
    Ok(Json(json!({"trees":heads,"nextCursor":cursor})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cases() -> Value {
        serde_json::from_str(include_str!("../../../spec/paper-tree-cases.json")).unwrap()
    }

    #[test]
    fn optional_text_and_sources_are_bound_to_the_selected_revision() {
        let mut data = json!({"requestId":"test","expectedRevision":0,"nodes":[
            {"key":"root","title":"","children":["chapter"]},{"key":"chapter","title":"Chapter"}]});
        let decode = |v: &Value| serde_json::from_value::<TreeWrite>(v.clone()).unwrap();
        let empty = build_manifest(&decode(&data), None, 1).unwrap();
        data["freeze"] = json!(true);
        data["nodes"][0]["title"] = json!("Main");
        data["paperIdentity"] = json!("10.1216/RMJ-1985-15-2-353");
        assert_eq!(
            build_manifest(&decode(&data), Some(&empty), 2)
                .unwrap_err()
                .1
                 .0["path"],
            "/nodes/1"
        );
        data["paperIdentity"] = Value::Null;
        let original = cases()["nativeText"]["zh"].clone();
        data["edit"] = json!({"node":"chapter","text":original});
        let native = build_manifest(&decode(&data), Some(&empty), 2).unwrap();
        assert!(json!(&native)["pins"]["root"].is_null());
        assert_eq!(
            json!(&native)["pins"]["chapter"]["digest"],
            auth::sha256(original.as_str().unwrap())
        );
        data["edit"] = json!({"node":"root","text":"intro"});
        let intro = build_manifest(&decode(&data), Some(&native), 3).unwrap();
        assert_eq!(
            json!(&intro)["nodePins"]["chapter"],
            json!(&native)["nodePins"]["chapter"]
        );
        data["edit"] = json!({"node":"root"});
        let cleared = build_manifest(&decode(&data), Some(&intro), 4).unwrap();
        assert!(json!(&cleared)["pins"]["root"].is_null());
        assert_eq!(json!(&intro)["pins"]["root"]["revision"], 3);
        data["edit"] = json!({"node":"chapter"});
        data["source"] =
            json!({"sourceUrl":"https://example.org/v1.pdf","sourceSha256":"a".repeat(64)});
        data["paperIdentity"] = json!("https://doi.org/10.1216/rmj-1985-15-2-353");
        let external = build_manifest(&decode(&data), Some(&cleared), 5).unwrap();
        assert_eq!(
            json!(&external)["citationKey"],
            work_sources::search_key("10.1216/RMJ-1985-15-2-353").unwrap()
        );
        assert!(json!(&native)["citationKey"].is_null());
        assert_eq!(json!(&external)["pins"], json!({}));
    }

    #[test]
    fn fixed_trees_have_exactly_one_ordered_path_to_every_node() {
        for case in cases()["structure"].as_array().unwrap() {
            let raw = &case["children"];
            let nodes: Vec<TreeNode> = raw
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, children)| {
                    serde_json::from_value(json!({"key":key,"title":key,"children":children}))
                        .unwrap()
                })
                .collect();
            let result = validate_outline(&nodes);
            assert_eq!(result.is_ok(), case["expected"] == "valid", "{case}");
            if let Some(order) = case.get("leafOrder") {
                let leaves: Vec<_> = result
                    .unwrap()
                    .into_iter()
                    .filter(|&i| nodes[i].children.is_empty())
                    .map(|i| &nodes[i].key)
                    .collect();
                assert_eq!(json!(leaves), *order);
            }
        }
    }

    #[test]
    fn page_ranges_and_depth_are_bounded_even_for_valid_trees() {
        let chain = |depth: usize| {
            (0..=depth)
                .map(|i| TreeNode {
                    key: if i == 0 {
                        "root".to_owned()
                    } else {
                        i.to_string()
                    },
                    title: "Section".to_owned(),
                    children: if i == depth {
                        vec![]
                    } else {
                        vec![(i + 1).to_string()]
                    },
                    pages: Some([1, 10]),
                })
                .collect::<Vec<_>>()
        };
        assert!(validate_outline(&chain(32)).is_ok());
        assert!(validate_outline(&chain(33)).is_err());
        let mut nodes = chain(2);
        for pages in [[0, 1], [2, 1], [1, 11]] {
            nodes[1].pages = Some(pages);
            assert!(validate_outline(&nodes).is_err());
        }
        nodes[1].pages = Some([2, 9]);
        nodes[2].pages = Some([3, 5]);
        assert!(validate_outline(&nodes).is_ok());
        nodes[1].key = "root".to_owned();
        assert!(validate_outline(&nodes).is_err());
    }
}
