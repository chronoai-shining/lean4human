//! Ordered, owner-private Paper revisions.
use super::*;
use crate::publication_policy::paper_tree as policy;
pub(super) mod locations;
pub(super) mod points;
mod relations;
pub(super) mod review;

// verus-boundary 99481da6ea7312860fd28c21689406f028b147db4ad47de534bc529d1cfc2711 Encodes source and review hashes in the lowercase hex format used by the Paper review protocol.
fn material_digest(s: &str) -> String {
    use std::fmt::Write;
    let mut value = String::with_capacity(64);
    for byte in ring::digest::digest(&ring::digest::SHA256, s.as_bytes()).as_ref() {
        write!(value, "{byte:02x}").unwrap();
    }
    value
}

// verus-boundary 9becc9fb27161282f583d33921e37cc789dcfbf72f9c787504474000784a7433 Checks ASCII wire keys using the existing text limit and the node key alphabet.
fn valid_key(key: &str) -> bool {
    checked_text(key, 96)
        && key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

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
    /// Pin the complete PDF across all chapters. An external citation alone is not a PDF.
    #[serde(skip_serializing_if = "Option::is_none")]
    pdf_sha256: Option<String>,
    /// Explicitly discard inherited text pins in this new PDF revision only.
    #[serde(skip_serializing_if = "Option::is_none")]
    clear_content: Option<bool>,
    /// Full ordered outline. Nodes not in this version retain their historical revisions.
    nodes: Vec<TreeNode>,
    /// Replace one node's material. Other nodes retain their pinned content.
    edit: Option<TreeMaterial>,
    #[serde(default)]
    freeze: bool,
    content_license: Option<String>,
}

// verus-boundary acb0c83f5b18300d6aca62892ddf45fab7542410f0f74357d828b391958aa8c2 Converts wire keys, ordered child arrays and page coordinates to visit, in_range and complete decisions.
fn validate_outline(nodes: &[TreeNode]) -> std::result::Result<Vec<usize>, JsonError> {
    if !policy::complete(nodes.len(), nodes.len()) {
        return Err(inventory_error("/nodes", "Provide 1 to 2048 nodes."));
    }
    let mut positions = BTreeMap::new();
    for (i, node) in nodes.iter().enumerate() {
        if !valid_key(&node.key) || positions.insert(node.key.as_str(), i).is_some() {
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

// verus-boundary 800e7f24f73dbca255b5d31eca73c046a0aa5574eb888554a7da53c4ce62324d Looks up the subject's request and reads back the original write after a dropped response or duplicate-key failure.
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
    write_receipt(&row).map(Some)
}

// verus-boundary 96d2809c0178ca2ae47c2298f172cdc12fbd367d3b87c0d1fb64dd948c35e83b Selects a batch receipt or the original saved manifest for writes that replace an outline.
fn write_receipt(row: &Document) -> Result<Value> {
    if let Some(receipt) = row.get("receipt") {
        return Ok(json!(receipt));
    }
    manifest(row)
}

// verus-boundary 649182026e71f2aaa82e182b19262a8e96eb4dcb334082b5c88c908527e768fa Decodes revision references, preserves exact source bytes and applies has_material to the pinned outline.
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
    if input.clear_content == Some(true) {
        if input.pdf_sha256.is_none() {
            return Err(inventory_error(
                "/clearContent",
                "Choose a PDF before clearing the text.",
            ));
        }
        pins.clear();
    }
    let point_pins = previous
        .and_then(|v| v.get_document("pointPins").ok())
        .cloned()
        .unwrap_or_default();
    let point_pins: Document = point_pins
        .into_iter()
        .filter(|(k, _)| keys.contains(k.as_str()))
        .collect();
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
    if let Some(hash) = &input.pdf_sha256 {
        if !sha256(hash)
            || input
                .source
                .as_ref()
                .is_some_and(|s| s.source_sha256 != *hash)
        {
            return Err(inventory_error(
                "/pdfSha256",
                "Use the SHA-256 of the exact PDF edition.",
            ));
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
        if !node.children.is_empty() && point_pins.contains_key(&node.key) {
            return Err(inventory_error(
                &format!("/nodes/{i}/children"),
                "Move leaf Points before adding children.",
            ));
        }
        if input.freeze && node.title.is_empty() {
            return Err(inventory_error(
                &format!("/nodes/{i}/title"),
                "Give the section a title before freezing.",
            ));
        }
        if input.freeze
            && !policy::has_material(
                pins.contains_key(&node.key),
                input.pdf_sha256.is_some(),
                point_pins.contains_key(&node.key),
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
    if !policy::original(!pins.is_empty(), input.pdf_sha256.is_some(), input.freeze) {
        return Err(inventory_error(
            "/edit/text",
            "Choose exactly one original for this edition, either text or PDF.",
        ));
    }
    let mut node_pins = BTreeMap::<String, Pin>::new();
    let previous_pins = previous.and_then(|v| v.get_document("nodePins").ok());
    let (mut graph_count, mut graph_bytes) = (0_i64, 0_i64);
    for node in ordered.iter().rev() {
        let children: Vec<_> = node.children.iter().map(|k| &node_pins[k]).collect();
        let mut metadata = json!({"node":node,"source":input.source,"author":input.author,"origin":input.origin,
            "paperIdentity":input.paper_identity,"contentLicense":input.content_license,"children":children});
        if let Some(hash) = &input.pdf_sha256 {
            metadata["pdfSha256"] = json!(hash);
        }
        let point_pin = json!(point_pins.get(&node.key));
        graph_count += point_pin["count"].as_i64().unwrap_or_default();
        graph_bytes += point_pin["bytes"].as_i64().unwrap_or_default();
        if !policy::graph_fits(graph_count, graph_bytes) {
            return Err(inventory_error(
                &format!("/nodes/{}", node.key),
                "Split into volumes here (32,768 Points or 32 MiB of Point data per tree).",
            ));
        }
        let bytes = metadata.to_string().len() as i64
            + pins.get(&node.key).map_or(0, |p| p.bytes)
            + point_pin["bytes"].as_i64().unwrap_or_default();
        if !policy::leaf_fits(
            point_pin["count"].as_u64().unwrap_or_default() as usize,
            bytes as usize,
        ) {
            return Err(inventory_error(
                &format!("/nodes/{}", node.key),
                "Split this section at a paragraph before saving (1 MiB maximum).",
            ));
        }
        let digest = auth::sha256(&json!([metadata, pins.get(&node.key), point_pin]).to_string());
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
    let stored = json!({"nodes":ordered,"pins":pins,"nodePins":node_pins,"paperIdentity":input.paper_identity,"source":input.source,"pdfSha256":input.pdf_sha256,
        "frozen":input.freeze,"contentLicense":input.content_license,"author":input.author,"origin":input.origin,
        "pointPins":point_pins,"citationKey":citation_key});
    serialize_to_document(&stored).map_err(|_| inventory_error("/nodes", "Unencodable outline."))
}

#[utoipa::path(post,path="/api/v1/account/paper-trees",operation_id="savePaperTree",request_body=TreeWrite,
security(("NyxIDProxy"=[]),("BrowserSession"=[])),
responses((status=200,description="Owner-only immutable revision and material pins. Freeze records a snapshot without dispatching it."),(status=400,description="Invalid outline, range, edit, UUID or licence."),(status=409,description="Stale revision or conflicting request.")))]
// verus-boundary 12b3b023c2c224628b3a99d2ee0033bbf1dc91bd2d381739eb3a211fc59b75fc Authenticates the writer, reads the head and serializes one revision with its idempotent receipt in a single journaled insert.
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
    let mut snapshot = match build_manifest(&input, prior, next) {
        Ok(v) => v,
        Err(error) => return Ok(error.into_response()),
    };
    if input.freeze {
        let mut v = json!(snapshot);
        let mut items = all_points(&a, &owner, &tree, &v).await?;
        if !resolve_targets(&a, &mut items).await? {
            return Ok(inventory_error("/points","Use publicly readable, pinned targets and independently approved premises, at most 32 per edition.").into_response());
        }
        if let Err(e) = bind_reviews(&mut v, &items) {
            return Ok(e.into_response());
        }
        snapshot = serialize_to_document(&v).map_err(|_| DATA)?;
    }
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

// verus-boundary 045e70a991d2dca709dbaaa3d1542a93f5329dd88eb88836ef8b974a9f69d904 Opens the exact owner and version requested and checks membership before loading the pinned body.
async fn at_revision(a: &App, owner: &str, tree: &str, revision: i64, node: &str) -> Result<Value> {
    let c = revisions(a).await?;
    let row = c
        .find_one(doc! {"owner":owner,"treeId":tree,"revision":revision})
        .projection(doc! {"points":0,"material":0})
        .await?
        .ok_or(MISSING)?;
    let mut v = manifest(&row)?;
    if !v["nodes"]
        .as_array()
        .ok_or(DATA)?
        .iter()
        .any(|n| n["key"] == node)
    {
        return Err(MISSING);
    }
    if let Some(pin) = v["pins"][node]["revision"].as_i64() {
        let material = c
            .find_one(doc! {"treeId":tree,"owner":owner,"revision":pin,"material.node":node})
            .projection(doc! {"material":1})
            .await?
            .ok_or(DATA)?;
        v["material"] = json!(material.get_document("material").map_err(|_| DATA)?);
        if auth::sha256(v["material"]["text"].as_str().ok_or(DATA)?) != v["pins"][node]["digest"] {
            return Err(DATA);
        }
    }
    Ok(v)
}

// verus-boundary f4dcae9b5e22063a05fc2a292ff1f4cfdbff6b9c2ecdd1f272e1755566a5fe59 Joins only pinned nonempty leaf records from the same tree in the frozen outline's traversal order.
pub(super) async fn all_points(a: &App, owner: &str, tree: &str, v: &Value) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for node in v["nodes"].as_array().ok_or(DATA)? {
        let key = node["key"].as_str().ok_or(DATA)?;
        out.extend(points::leaf(a, owner, tree, v, key).await?);
    }
    Ok(out)
}

// verus-boundary 1e2c284ab985a36b2d6fd29698067afae763743e029718d5b479b0fc7b802709 Decodes a fixed Work URL's five coordinates using the same node and ObjectId wire formats.
fn external_target(target: &str) -> Option<(&str, &str, i64, &str, &str)> {
    let mut fields = target.split(':');
    let (work, tree, revision, node, key) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    let n = revision.parse::<i64>().ok()?;
    if fields.next().is_some()
        || !valid_key(work)
        || parse_id(tree).ok()?.to_hex() != tree
        || n < 1
        || n.to_string() != revision
        || !valid_key(node)
        || !valid_key(key)
    {
        return None;
    }
    Some((work, tree, n, node, key))
}

// verus-boundary 2d3287879d2acff55ec8c34483710d72006050d1318f7336c1e3dd6ca3e45cea Joins public Work grants to exact leaf revisions and calls approved for mathematical premises. Only the authorized coordinate and sealed digest enter the local graph.
async fn resolve_targets(a: &App, items: &mut Vec<Value>) -> Result<bool> {
    let mut targets = BTreeMap::<String, bool>::new();
    for p in items.iter() {
        for field in ["derive", "cite"] {
            for raw in p[field]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|s| s.contains(':'))
            {
                *targets.entry(raw.to_owned()).or_default() |= field == "derive";
                if targets.len() > 32 {
                    return Ok(false);
                }
            }
        }
    }
    if targets.is_empty() {
        return Ok(true);
    }
    let concern = work_sources::prepare(a).await?;
    let mut complete = true;
    for (target, required) in targets {
        let (work, tree, revision, node, key) = external_target(&target).ok_or(DATA)?;
        let Some(grant) = collection(a)
            .await?
            .aggregate(works::tree::roots(Some(work), Some((tree, revision)), "en"))
            .read_concern(concern.clone())
            .await?
            .try_next()
            .await?
        else {
            complete = false;
            continue;
        };
        let owner = grant.get_str("owner").map_err(|_| DATA)?;
        let Some(chapter) = grant
            .get_array("chapters")
            .map_err(|_| DATA)?
            .iter()
            .filter_map(bson::Bson::as_document)
            .find(|c| c.get_str("node").ok() == Some(node))
        else {
            complete = false;
            continue;
        };
        let status = chapter.get_str("status").map_err(|_| DATA)?;
        let seal = chapter.get_str("digest").map_err(|_| DATA)?;
        let pinned = at_revision(a, owner, tree, revision, node).await?;
        let same = pinned["nodePins"][node]["reviewDigest"] == seal;
        if !same
            || required
                && !crate::publication_policy::work_tree::approved(
                    same,
                    status == "verified",
                    status == "materializing",
                    status == "completed",
                )
        {
            complete = false;
            continue;
        }
        let points = points::leaf(a, owner, tree, &pinned, node).await?;
        let Some(p) = points.iter().find(|p| p["key"] == key) else {
            complete = false;
            continue;
        };
        items.push(json!({"key":target,"node":format!("{tree}:{node}"),"locator":p["locator"],"evidence":seal}));
    }
    Ok(complete)
}

// verus-boundary 2c45f6e144a7e4ecfc806adab70ba475a43c1e5d63a8c7aa0a92c917cd5f9208 Encodes the actual review inputs bottom-up and binds each premise digest supplied by relations::analyze.
fn bind_reviews(v: &mut Value, items: &[Value]) -> std::result::Result<(), JsonError> {
    let graph = relations::analyze(items)?;
    let mut points = BTreeMap::<&str, Vec<&Value>>::new();
    for p in items {
        let node = p["node"]
            .as_str()
            .ok_or_else(|| inventory_error("/points", "Missing leaf key."))?;
        let key = p["key"]
            .as_str()
            .ok_or_else(|| inventory_error("/points", "Missing point key."))?;
        points
            .entry(node)
            .or_default()
            .push(&graph["byKey"][key]["digest"]);
    }
    let mut reviews = BTreeMap::<&str, String>::new();
    for n in v["nodes"].as_array().unwrap().iter().rev() {
        let key = n["key"].as_str().unwrap();
        let children: Vec<_> = n["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| &reviews[k.as_str().unwrap()])
            .collect();
        let mut material = json!([
            v["source"],
            v["paperIdentity"],
            v["author"],
            v["origin"],
            v["contentLicense"],
            n["pages"],
            v["pins"][key]["digest"],
            points.get(key),
            children
        ]);
        if let Some(hash) = v["pdfSha256"].as_str() {
            material.as_array_mut().unwrap().push(json!(hash));
        }
        reviews.insert(key, material_digest(&material.to_string()));
    }
    let reviews: Vec<_> = reviews
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    for (node, hash) in reviews {
        v["nodePins"][node]["reviewDigest"] = json!(hash);
    }
    Ok(())
}

// verus-boundary 2f0f0bb05830fe7e3c8801ba55a43b99ec902c4b201142ab50fd5cba62ed31c9 Loads a pinned version after caller authorization, resolves its graph and selects the requested node's points.
pub(super) async fn review_material(
    a: &App,
    owner: &str,
    tree: &str,
    revision: i64,
    node: &str,
) -> Result<Value> {
    let mut v = at_revision(a, owner, tree, revision, node).await?;
    let mut points = all_points(a, owner, tree, &v).await?;
    resolve_targets(a, &mut points).await?;
    v["relations"] = relations::analyze(&points).map_err(|_| BAD)?;
    points.retain(|p| p["node"] == node);
    v["points"] = Value::Array(points);
    Ok(v)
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
// verus-boundary c41627be6bcf5f53f6ff2d67bd20ba22d82f37a90cfd823896b22dfff787002a Queries the caller's immutable revision and joins only its selected material by the stored revision reference.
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
    let v = manifest(&row)?;
    if let Some(key) = q.node {
        let revision = v["revision"].as_i64().ok_or(DATA)?;
        return at_revision(&a, &owner, &tree, revision, &key)
            .await
            .map(Json);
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
    fn original_is_exclusive_across_the_entire_edition() {
        let mut data = json!({"requestId":"test","expectedRevision":0,"nodes":[
            {"key":"root","title":"Book","children":["chapter"]},{"key":"chapter","title":"Notes"}],
            "edit":{"node":"chapter","text":"$x=y$"}});
        let decode = |v: &Value| serde_json::from_value::<TreeWrite>(v.clone()).unwrap();
        let first = build_manifest(&decode(&data), None, 1).unwrap();
        data["pdfSha256"] = json!("a".repeat(64));
        assert!(build_manifest(&decode(&data), Some(&first), 2).is_err());
        data["edit"] = Value::Null;
        assert!(build_manifest(&decode(&data), Some(&first), 2).is_err());
        data["clearContent"] = json!(true);
        data["freeze"] = json!(true);
        let pdf = build_manifest(&decode(&data), Some(&first), 2).unwrap();
        assert_eq!(json!(&pdf)["pins"], json!({}));
        assert_eq!(json!(&pdf)["pdfSha256"], data["pdfSha256"]);
        assert_eq!(json!(&first)["pins"]["chapter"]["revision"], 1);
        data["source"] =
            json!({"sourceUrl":"https://example.org/v1.pdf","sourceSha256":"b".repeat(64)});
        assert!(build_manifest(&decode(&data), Some(&first), 2).is_err());
        data["source"] = Value::Null;
        data["pdfSha256"] = json!("malformed");
        assert!(build_manifest(&decode(&data), Some(&first), 2).is_err());
        data["pdfSha256"] = Value::Null;
        assert!(build_manifest(&decode(&data), Some(&first), 2).is_err());
        data["clearContent"] = Value::Null;
        data["edit"] = json!({"node":"chapter","text":"$x=y$"});
        let content = build_manifest(&decode(&data), Some(&pdf), 3).unwrap();
        assert!(json!(&content)["pdfSha256"].is_null());
        assert_eq!(json!(&content)["pins"]["chapter"]["revision"], 3);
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
        data["pdfSha256"] = json!("a".repeat(64));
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
