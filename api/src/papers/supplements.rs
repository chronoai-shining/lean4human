//! Owner-only bibliography, keyed by the immutable original. Nothing on the
//! submission path reads these collections or waits for their indexes.
use super::*;
use crate::publication_policy::paper_supplements as policy;
use mongodb::bson::deserialize_from_document;

const INVALID: ApiError = ApiError(StatusCode::BAD_REQUEST, "invalid_paper_supplement");
const CONFLICT: ApiError = ApiError(StatusCode::CONFLICT, "paper_supplement_conflict");
const TAKEN: ApiError = ApiError(StatusCode::CONFLICT, "doi_in_use");
const WORKS: &str = "paperWorkIdentities";
const HISTORY: &str = "paperSupplementReceipts";

// Read only keys from the primary index. Above the limit the caller uses its
// single full pass instead of issuing an unbounded second $in query.
// verus-boundary 475a2f93fe2616d0127f6060874af18141ddba0e865dbaff2b4440462b3892d7 Read a bounded set of supplement work keys without returning any private records.
pub(super) async fn search_keys(app: &App, limit: i64) -> Result<Vec<String>> {
    let mut cursor = app
        .store
        .durable_collection(WORKS)
        .find(doc! {})
        .projection(doc! {"_id":1})
        .sort(doc! {"_id":1})
        .limit(limit)
        .max_time(std::time::Duration::from_secs(15))
        .await?;
    let mut ids = Vec::new();
    while let Some(row) = cursor.try_next().await? {
        ids.push(row.get_str("_id").map_err(|_| DATA)?.to_owned());
    }
    Ok(ids)
}

// Return only possible work keys. The caller must re-read visible() for
// current grants and exact citation evidence before displaying a result.
// verus-boundary 1b1f6a4369b46383cd00b54fdda5106bbc28d8c22f9563e92dde641911728858 Read possible work keys from current supplement heads and DOI fields before the public grant check.
pub(super) async fn identifier_candidates(app: &App, raw: &str) -> Result<Vec<String>> {
    let mut filter = doc! {"items.v.receipt.metadata.references.0":{"$exists":true}};
    if let Some(value) = doi(raw) {
        filter = doc! {"$or":[{"doi":value},filter]};
    }
    let mut cursor = app
        .store
        .durable_collection(WORKS)
        .aggregate([
            doc! {"$project":{"doi":1,"items":{"$objectToArray":"$heads"}}},
            doc! {"$match":filter},
            doc! {"$project":{"_id":1}},
        ])
        .max_time(std::time::Duration::from_secs(15))
        .await?;
    let mut ids = Vec::new();
    while let Some(row) = cursor.try_next().await? {
        ids.push(row.get_str("_id").map_err(|_| DATA)?.to_owned());
    }
    Ok(ids)
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PaperAuthor {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    orcid: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PaperReference {
    citation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct PaperMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(rename = "abstract", skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// Optional primary DOI. A URL, bare number or doi: prefix is accepted.
    #[serde(skip_serializing_if = "Option::is_none")]
    doi: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    submitted_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    revised_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    journal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    genre: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    evidence_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    authors: Vec<PaperAuthor>,
    /// Original arXiv codes in order, primary category first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    categories: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    subjects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    objects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    methods: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    msc: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    references: Vec<PaperReference>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct SupplementWrite {
    /// A lowercase UUID. Replay only with the same payload.
    request_id: String,
    /// Zero for the first receipt of this original, then its last version.
    expected_version: i64,
    round_id: Option<String>,
    source_sha256: Option<String>,
    tree_id: Option<String>,
    revision: Option<i64>,
    /// Required unless withdrawing. Omitting DOI preserves it.
    metadata: Option<PaperMetadata>,
    #[serde(default)]
    withdraw: bool,
    #[serde(default)]
    clear_doi: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Lookup {
    request_id: Option<String>,
    round_id: Option<String>,
    source_sha256: Option<String>,
    tree_id: Option<String>,
    revision: Option<i64>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct SupplementReceipt {
    request_id: String,
    version: i64,
    work_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    round_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tree_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<i64>,
    metadata: Option<PaperMetadata>,
    withdrawn: bool,
    doi_registered: bool,
}

#[derive(Serialize, Deserialize)]
struct Record {
    key: String,
    owner: String,
    digest: String,
    receipt: SupplementReceipt,
}

// verus-boundary e661bdc9a7db364aabd8c06ff1f989fa89bbd1057a06137cb6fa5f8cd894f821 Parses DOI spellings and passes the resolver URL to work_sources::identity and verified doi_identifier.
fn doi(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !checked_text(raw, 2048) || raw.contains(char::is_control) {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    let number = lower.strip_prefix("doi:").map(str::trim).unwrap_or(&lower);
    let url = if number.starts_with("10.") {
        if number.contains(char::is_whitespace) || number.contains(['?', '#', '\\']) {
            return None;
        }
        format!("https://doi.org/{number}")
    } else {
        lower
    };
    work_sources::identity(&url, false)?
        .strip_prefix("doi:")
        .map(str::to_owned)
}

// verus-boundary cf319f2f95a8c0772b291e2293c667f53b13acdc3018da7013f54326f855f377 Decodes ORCID characters and applies orcid_step and orcid_check before rendering the canonical identifier.
pub(super) fn orcid(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let id = raw.strip_prefix("https://orcid.org/").unwrap_or(raw);
    let compact = id.replace('-', "").to_ascii_uppercase();
    if compact.len() != 16 || !compact.is_ascii() {
        return None;
    }
    let mut state = 0;
    for digit in &compact.as_bytes()[..15] {
        state = policy::orcid_step(state, digit.checked_sub(b'0')?)?;
    }
    let check = match compact.as_bytes()[15] {
        b'X' => 10,
        c @ b'0'..=b'9' => c - b'0',
        _ => return None,
    };
    let formatted = format!(
        "{}-{}-{}-{}",
        &compact[..4],
        &compact[4..8],
        &compact[8..12],
        &compact[12..]
    );
    (policy::orcid_check(state, check) && (id.len() == 16 || formatted.eq_ignore_ascii_case(id)))
        .then_some(formatted)
}

// verus-boundary f50f8abf2853f2b6c09ff9f5758be30035482bd38b4c4fbb431a356a9e78b41c Maps metadata, date parser results, tag keys and URL evidence to text, term, date, chronology and ORCID rules with JSON pointers.
fn validate(data: &mut PaperMetadata) -> std::result::Result<(), &'static str> {
    data.doi = data
        .doi
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| doi(s).ok_or("/metadata/doi"))
        .transpose()?;
    for (path, field, limit) in [
        ("/metadata/title", &data.title, 2048),
        ("/metadata/abstract", &data.summary, 65536),
        ("/metadata/journal", &data.journal, 1024),
        ("/metadata/genre", &data.genre, 128),
        ("/metadata/language", &data.language, 64),
    ] {
        if field.as_deref().is_some_and(|s| !checked_text(s, limit)) {
            return Err(path);
        }
    }
    for (path, field) in [
        ("/metadata/submittedDate", &data.submitted_date),
        ("/metadata/revisedDate", &data.revised_date),
    ] {
        if let Some(s) = field {
            if !policy::date(
                s.len(),
                s.as_bytes().get(4) == Some(&b'-') && s.as_bytes().get(7) == Some(&b'-'),
                time::Date::parse(s, &time::format_description::well_known::Iso8601::DEFAULT)
                    .is_ok(),
                s.starts_with("0000"),
            ) {
                return Err(path);
            }
        }
    }
    if !policy::chronology(
        data.submitted_date.is_some() && data.revised_date.is_some(),
        data.submitted_date > data.revised_date,
    ) {
        return Err("/metadata/revisedDate");
    }
    if data
        .evidence_url
        .as_deref()
        .is_some_and(|url| source_url(url).is_err())
    {
        return Err("/metadata/evidenceUrl");
    }
    for a in &mut data.authors {
        if !checked_text(&a.name, 512) {
            return Err("/metadata/authors");
        }
        if let Some(raw) = &mut a.orcid {
            *raw = orcid(raw).ok_or("/metadata/authors")?;
        }
    }
    for r in &data.references {
        if !checked_text(&r.citation, 8192)
            || r.url.as_deref().is_some_and(|url| source_url(url).is_err())
        {
            return Err("/metadata/references");
        }
    }
    for (path, terms) in [
        ("/metadata/categories", &data.categories),
        ("/metadata/subjects", &data.subjects),
        ("/metadata/objects", &data.objects),
        ("/metadata/methods", &data.methods),
        ("/metadata/msc", &data.msc),
    ] {
        let mut unique = HashSet::new();
        for s in terms {
            let allowed = match path {
                "/metadata/categories" => {
                    s.starts_with(|c: char| c.is_ascii_alphabetic())
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                }
                "/metadata/subjects" => crate::tags::english_key(s).as_ref() == Some(s),
                _ => true,
            };
            if !policy::term(checked_text(s, 256), unique.insert(s), allowed) {
                return Err(path);
            }
        }
    }
    Ok(())
}

struct Target {
    work: String,
    slot: String,
}

// verus-boundary af105f3542d952ae284cd0a50ff024d5ad2060d165fdc738dbd7b6adbf1b30e5 Hashes the owner and exact original coordinates as one serialized JSON tuple.
fn source_key(
    owner: &str,
    round: Option<&str>,
    sha: Option<&str>,
    tree: Option<&str>,
    revision: Option<i64>,
) -> String {
    auth::sha256(&json!([owner, round, sha, tree, revision]).to_string())
}

// verus-boundary 0cd1aaf1fabfcd1b36d816f8501b49b01224187a9950bbd4eccf471c19e003ab Applies target, then reads the owner's exact MongoDB original and stored work identity.
async fn resolve(
    a: &App,
    owner: &str,
    round: Option<&str>,
    sha: Option<&str>,
    tree: Option<&str>,
    revision: Option<i64>,
) -> Result<Target> {
    if !policy::target(
        round.is_some(),
        sha.is_some(),
        tree.is_some(),
        revision.is_some(),
        revision.is_some_and(|n| n > 0),
    ) {
        return Err(INVALID);
    }
    let work = if let Some(raw) = round {
        let id = parse_id(raw)?;
        let row = a
            .store
            .durable_collection("papers")
            .find_one(doc! {"_id":id,"owner":owner,"treeScope":{"$exists":false}})
            .projection(doc! {"workSource.id":1,"sourceSha256":1})
            .await?
            .ok_or(MISSING)?;
        if id.to_hex() != raw
            || row.get_str("sourceSha256").map_err(|_| DATA)? != sha.ok_or(INVALID)?
        {
            return Err(INVALID);
        }
        row.get_document("workSource")
            .and_then(|w| w.get_str("id"))
            .map_err(|_| DATA)?
            .to_owned()
    } else {
        let tree = tree.ok_or(INVALID)?;
        let row = a
            .store
            .durable_collection("paperTreeRevisions")
            .find_one(doc! {"owner":owner,"treeId":tree,"revision":revision})
            .projection(doc! {"manifest.paperIdentity":1})
            .await?
            .ok_or(MISSING)?;
        let manifest = row.get_document("manifest").map_err(|_| DATA)?;
        // A non-URL citation (for example a bare DOI) uses the review row's
        // local id. Never infer a shared identity from a missing ObjectId.
        let root = a.store.durable_collection("papers")
            .find_one(doc!{"owner":owner,"treeScope.treeId":tree,"treeScope.revision":revision,"treeScope.node":"root"})
            .projection(doc!{"workSource.id":1}).await?;
        if let Some(root) = root {
            root.get_document("workSource")
                .and_then(|w| w.get_str("id"))
                .map_err(|_| DATA)?
                .to_owned()
        } else {
            manifest
                .get_str("paperIdentity")
                .ok()
                .and_then(|s| work_sources::identity(s, true))
                .map(|id| auth::sha256(&id))
                .unwrap_or_else(|| auth::sha256(&format!("paper-tree/{tree}")))
        }
    };
    Ok(Target {
        work,
        slot: source_key(owner, round, sha, tree, revision),
    })
}

// Keys include the owner and the exact file or revision. A second public
// source of the same work must never keep a withdrawn source visible.
// verus-boundary 79f208680145d4ef2cb46b9359136b8c882b60b00551cc37ad0735dd875cd84a Reads MongoDB public rounds and live pinned root grants using the directory's shared filters.
async fn grants(
    a: &App,
    works: &[String],
    rounds: &[ObjectId],
    trees: &[String],
) -> Result<HashSet<(String, String)>> {
    let c = a.store.durable_collection("papers");
    let mut allowed = HashSet::new();
    if !rounds.is_empty() {
        let mut filter = corrections::public_filter(&["changes-requested"]);
        filter.insert("_id", doc! {"$in":rounds});
        let mut cursor = c
            .find(filter)
            .projection(doc! {"workSource.id":1,"sourceSha256":1,"owner":1})
            .await?;
        while let Some(row) = cursor.try_next().await? {
            let work = row
                .get_document("workSource")
                .and_then(|w| w.get_str("id"))
                .map_err(|_| DATA)?;
            let slot = source_key(
                row.get_str("owner").map_err(|_| DATA)?,
                Some(&id(&row)?),
                Some(row.get_str("sourceSha256").map_err(|_| DATA)?),
                None,
                None,
            );
            allowed.insert((work.to_owned(), slot));
        }
    }
    if publication_policy::paper_tree::tree_access(a.paper_trees_paused, !trees.is_empty()) {
        let mut stages = works::tree::roots(None, None, "en");
        stages.insert(
            0,
            doc! {"$match":{"workSource.id":{"$in":works},"treeScope.treeId":{"$in":trees}}},
        );
        stages.push(doc! {"$project":{"workSource.id":1,"owner":1,"treeId":1,"revision":1}});
        let mut cursor = c.aggregate(stages).await?;
        while let Some(row) = cursor.try_next().await? {
            let work = row
                .get_document("workSource")
                .and_then(|w| w.get_str("id"))
                .map_err(|_| DATA)?;
            let slot = source_key(
                row.get_str("owner").map_err(|_| DATA)?,
                None,
                None,
                Some(row.get_str("treeId").map_err(|_| DATA)?),
                Some(row.get_i64("revision").map_err(|_| DATA)?),
            );
            allowed.insert((work.to_owned(), slot));
        }
    }
    Ok(allowed)
}

// verus-boundary 5637688726fd82e4e9ce48c83bce3ac96decc20ded8b874ced31c593005ad362 Joins immutable coordinates against grants, projects only publish-approved metadata and applies display_doi.
pub(super) async fn visible(app: &App, work_ids: &[String]) -> Result<Vec<Value>> {
    if work_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut cursor = app
        .store
        .durable_collection(WORKS)
        .find(doc! {"_id":{"$in":work_ids}})
        .projection(doc! {"heads":1,"doi":1})
        .sort(doc! {"_id":1})
        .await?;
    let mut records = Vec::new();
    let mut rounds = Vec::new();
    let mut trees = Vec::new();
    while let Some(row) = cursor.try_next().await? {
        let work = row.get_str("_id").map_err(|_| DATA)?;
        for (slot, head) in row.get_document("heads").map_err(|_| DATA)? {
            let record: Record = deserialize_from_document(head.as_document().ok_or(DATA)?.clone())
                .map_err(|_| DATA)?;
            let mut r = record.receipt;
            if let Some(round) = &r.round_id {
                rounds.push(parse_id(round)?);
            }
            if let Some(tree) = &r.tree_id {
                trees.push(tree.clone());
            }
            if let Some(m) = &mut r.metadata {
                if !policy::display_doi(
                    r.doi_registered,
                    m.doi.as_deref() == row.get_str("doi").ok(),
                ) {
                    m.doi = None;
                }
            }
            let expected = source_key(
                &record.owner,
                r.round_id.as_deref(),
                r.source_sha256.as_deref(),
                r.tree_id.as_deref(),
                r.revision,
            );
            records.push(((work.to_owned(), slot.clone()), expected, r));
        }
    }
    let allowed = grants(app, work_ids, &rounds, &trees).await?;
    let mut output = Vec::new();
    for (key, expected, r) in records {
        if policy::publish(
            allowed.contains(&key),
            key.1 == expected,
            key.0 == r.work_id,
            r.metadata.is_some(),
            r.withdrawn,
        ) {
            let mut view = json!({"workId":r.work_id,"metadata":r.metadata});
            if let Some(round) = r.round_id {
                view["roundId"] = json!(round);
            } else {
                view["treeId"] = json!(r.tree_id);
                view["revision"] = json!(r.revision);
            }
            output.push(view);
        }
    }
    Ok(output)
}

// verus-boundary 56c1924d07bc1e7f13093120fa14acc2edc3cd58c312893400ec254216ecc046 Decodes the canonical UUID and hashes the authenticated owner and request as one JSON tuple.
fn request_key(owner: &str, raw: &str) -> Result<String> {
    let uuid = uuid::Uuid::parse_str(raw).map_err(|_| INVALID)?;
    if uuid.to_string() != raw {
        return Err(INVALID);
    }
    Ok(auth::sha256(&json!([owner, raw]).to_string()))
}

// verus-boundary 26eaf776a49dc640fcc6d086ae8d7101b9fc75d5f56a79a62236be245988147c Creates MongoDB partial DOI and request-key uniqueness indexes only on the supplement write path.
async fn prepare(a: &App) -> Result<Collection<Document>> {
    let c = a.store.durable_collection(WORKS);
    c.create_indexes([
        IndexModel::builder()
            .keys(doc! {"doi":1})
            .options(
                IndexOptions::builder()
                    .unique(true)
                    .partial_filter_expression(doc! {"doi":{"$type":"string"}})
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {"requests":1})
            .options(IndexOptions::builder().unique(true).build())
            .build(),
    ])
    .await?;
    Ok(c)
}

// verus-boundary 045fdee2344bc1aa20267e2f92a9a52101dff5a7aa370eb40ac39df4cd76066c Reads committed or archived MongoDB receipts and applies replay to the authenticated account and content digest.
async fn recover(
    a: &App,
    owner: &str,
    key: &str,
    digest: Option<&str>,
) -> Result<Option<SupplementReceipt>> {
    let Some(row) = a
        .store
        .durable_collection(WORKS)
        .find_one(doc! {"requests":key})
        .projection(doc! {"heads":1})
        .await?
    else {
        return Ok(None);
    };
    let current = row
        .get_document("heads")
        .map_err(|_| DATA)?
        .values()
        .filter_map(|h| h.as_document())
        .find(|h| h.get_str("key").ok() == Some(key));
    let stored = match current {
        Some(doc) => doc.clone(),
        None => a
            .store
            .durable_collection(HISTORY)
            .find_one(doc! {"_id":key,"owner":owner})
            .await?
            .ok_or(DATA)?,
    };
    let record: Record = deserialize_from_document(stored).map_err(|_| DATA)?;
    if !policy::replay(
        record.owner == owner,
        digest.is_none_or(|d| d == record.digest),
    ) {
        return Err(CONFLICT);
    }
    Ok(Some(record.receipt))
}

// verus-boundary b51e9a015b630622ba7d5c62acae7666468cf7027c936d80235d779dfc27fdba Projects the selected original's latest BSON receipt and the work registration for a conditional write.
async fn current(c: &Collection<Document>, target: &Target) -> Result<(Document, Option<Record>)> {
    let path = format!("heads.{}", target.slot);
    let row = c
        .find_one(doc! {"_id":&target.work})
        .projection(doc! {path:1,"doi":1,"registrant":1})
        .await?
        .unwrap_or_default();
    let head = row
        .get_document("heads")
        .ok()
        .and_then(|d| d.get_document(&target.slot).ok())
        .map(|h| deserialize_from_document(h.clone()).map_err(|_| DATA))
        .transpose()?;
    Ok((row, head))
}

#[utoipa::path(get,path="/api/v1/account/paper-supplements",operation_id="readPaperSupplement",
    params(("requestId"=Option<String>,Query,description="Recover this request alone, or specify a fixed original instead."),
        ("roundId"=Option<String>,Query),("sourceSha256"=Option<String>,Query),
        ("treeId"=Option<String>,Query),("revision"=Option<i64>,Query)),
    security(("NyxIDProxy"=[]),("BrowserSession"=[])),
    responses((status=200,description="Owner's latest supplement or original request receipt",body=SupplementReceipt),
        (status=400,description="Invalid or ambiguous original"),(status=404,description="Unknown or inaccessible receipt")))]
// verus-boundary 308e26ae8db200af2a68669c2896c46c793b967ace5106b6ee628105c515ed01 Authenticates the HTTP reader, decodes the selected request or original and returns only its owner's receipt.
pub(super) async fn read(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<Lookup>,
) -> Result<Json<SupplementReceipt>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let owner = account_key(&issuer, &subject);
    if let Some(raw) = q.request_id {
        if q.round_id.is_some()
            || q.source_sha256.is_some()
            || q.tree_id.is_some()
            || q.revision.is_some()
        {
            return Err(INVALID);
        }
        let key = request_key(&owner, &raw)?;
        return recover(&a, &owner, &key, None)
            .await?
            .map(Json)
            .ok_or(MISSING);
    }
    let target = resolve(
        &a,
        &owner,
        q.round_id.as_deref(),
        q.source_sha256.as_deref(),
        q.tree_id.as_deref(),
        q.revision,
    )
    .await?;
    let (_, record) = current(&a.store.durable_collection(WORKS), &target).await?;
    Ok(Json(
        record.filter(|r| r.owner == owner).ok_or(MISSING)?.receipt,
    ))
}

#[utoipa::path(post,path="/api/v1/account/paper-supplements",operation_id="savePaperSupplement",
    request_body=SupplementWrite,security(("NyxIDProxy"=[]),("BrowserSession"=[])),
    responses((status=200,description="Supplement saved, withdrawn or replayed. Recover by requestId after disconnection.",body=SupplementReceipt),
        (status=400,description="Invalid metadata or fixed source"),(status=404,description="Unknown or inaccessible original"),
        (status=409,description="doi_in_use or paper_supplement_conflict")))]
// verus-boundary 3b3f42e0a8c8fa850cf7cd1da13aeb462f3f52511538903c6ec1d443961177ed Authenticates the HTTP caller and translates operation, next_version and registration into a journaled MongoDB compare-and-set and recovery lookup.
pub(super) async fn write(
    State(a): State<App>,
    h: HeaderMap,
    Json(mut input): Json<SupplementWrite>,
) -> Result<Response> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let owner = account_key(&issuer, &subject);
    let key = request_key(&owner, &input.request_id)?;
    if let Some(m) = &mut input.metadata {
        if let Err(path) = validate(m) {
            return Ok((INVALID.0, Json(json!({"error":INVALID.1,"path":path}))).into_response());
        }
    }
    if !policy::operation(
        input.withdraw,
        input.metadata.is_some(),
        input.clear_doi,
        input.metadata.as_ref().is_some_and(|m| m.doi.is_some()),
    ) {
        return Err(INVALID);
    }
    let digest = auth::sha256(&serde_json::to_string(&input).map_err(|_| INVALID)?);
    if let Some(saved) = recover(&a, &owner, &key, Some(&digest)).await? {
        return Ok(Json(saved).into_response());
    }
    let target = resolve(
        &a,
        &owner,
        input.round_id.as_deref(),
        input.source_sha256.as_deref(),
        input.tree_id.as_deref(),
        input.revision,
    )
    .await?;
    let c = prepare(&a).await?;
    let (row, previous) = current(&c, &target).await?;
    let prior = previous.as_ref().map(|r| &r.receipt);
    let Some(version) = policy::next_version(
        input.expected_version,
        prior.map_or(0, |r| r.version),
        input.withdraw,
        prior.is_some_and(|r| !r.withdrawn),
    ) else {
        return recover(&a, &owner, &key, Some(&digest))
            .await?
            .map(|r| Json(r).into_response())
            .ok_or(CONFLICT);
    };
    let existing = row.get_str("doi").ok();
    let registrant = row.get_str("registrant").ok() == Some(&target.slot);
    if let Some(m) = &mut input.metadata {
        if m.doi.is_none() && !input.clear_doi {
            m.doi = prior
                .and_then(|r| r.metadata.as_ref())
                .and_then(|m| m.doi.clone())
                .or_else(|| registrant.then(|| existing.map(str::to_owned)).flatten());
        }
    }
    let proposed = input.metadata.as_ref().and_then(|m| m.doi.as_deref());
    let live = if proposed.is_some() {
        let rounds = input
            .round_id
            .as_deref()
            .map(parse_id)
            .transpose()?
            .into_iter()
            .collect::<Vec<_>>();
        grants(
            &a,
            std::slice::from_ref(&target.work),
            &rounds,
            input.tree_id.as_slice(),
        )
        .await?
        .contains(&(target.work.clone(), target.slot.clone()))
    } else {
        false
    };
    let (clear, assign, conflict) = policy::registration(
        live,
        proposed.is_some(),
        input.clear_doi,
        existing.is_some(),
        existing == proposed,
        registrant,
    );
    if conflict {
        return Err(TAKEN);
    }
    let mut filter = doc! {"_id":&target.work,"requests":{"$ne":&key}};
    let path = format!("heads.{}", target.slot);
    if let Some(old) = &previous {
        // Only copy already-committed receipts. Repeating an interrupted
        // archive is safe, and cannot turn a failed proposal into a receipt.
        let archive = serialize_to_document(old).map_err(|_| DATA)?;
        a.store
            .durable_collection(HISTORY)
            .update_one(doc! {"_id":&old.key}, doc! {"$setOnInsert":archive})
            .upsert(true)
            .await?;
        filter.insert(format!("{path}.key"), &old.key);
    } else {
        filter.insert(&path, doc! {"$exists":false});
    }
    let mut update = doc! {"$push":{"requests":&key}};
    let mut set = Document::new();
    if live || clear {
        filter.insert("doi", existing);
        filter.insert("registrant", row.get_str("registrant").ok());
    }
    if clear {
        update.insert("$unset", doc! {"doi":"","registrant":""});
    }
    if assign {
        set.insert("doi", proposed.ok_or(INVALID)?);
        set.insert("registrant", &target.slot);
    }
    let receipt = SupplementReceipt {
        request_id: input.request_id,
        version,
        work_id: target.work.clone(),
        round_id: input.round_id,
        source_sha256: input.source_sha256,
        tree_id: input.tree_id,
        revision: input.revision,
        metadata: input.metadata,
        withdrawn: input.withdraw,
        doi_registered: live,
    };
    let record = Record {
        key,
        owner,
        digest,
        receipt,
    };
    set.insert(path, serialize_to_document(&record).map_err(|_| DATA)?);
    update.insert("$set", set);
    match c
        .update_one(filter.clone(), update)
        .upsert(previous.is_none())
        .await
    {
        Ok(r) if r.modified_count == 1 || r.upserted_id.is_some() => {
            return Ok(Json(record.receipt).into_response())
        }
        Err(e) if !store::duplicate_key(&e) => return Err(e.into()),
        _ => {}
    }
    if let Some(saved) = recover(&a, &record.owner, &record.key, Some(&record.digest)).await? {
        return Ok(Json(saved).into_response());
    }
    if assign {
        let doi = record
            .receipt
            .metadata
            .as_ref()
            .and_then(|m| m.doi.as_ref())
            .ok_or(DATA)?;
        if let Some(winner) = c
            .find_one(doc! {"doi":doi})
            .projection(doc! {"_id":1})
            .await?
        {
            if winner.get_str("_id").map_err(|_| DATA)? != target.work {
                return Err(TAKEN);
            }
            // A different original on this same work registered our number
            // first. Keep that registrant, still comparing this original's
            // last receipt and the per-owner request key atomically.
            filter.remove("registrant");
            filter.insert("doi", doi);
            let update = doc! {"$set":{format!("heads.{}",target.slot):serialize_to_document(&record).map_err(|_|DATA)?},
            "$push":{"requests":&record.key}};
            match c.update_one(filter, update).await {
                Ok(r) if r.modified_count == 1 => return Ok(Json(record.receipt).into_response()),
                Err(e) if !store::duplicate_key(&e) => return Err(e.into()),
                _ => {
                    return recover(&a, &record.owner, &record.key, Some(&record.digest))
                        .await?
                        .map(|r| Json(r).into_response())
                        .ok_or(CONFLICT)
                }
            }
        }
    }
    Err(CONFLICT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::tests::{browser, defaults, mongo_fixture};
    use crate::test_http::expect;

    #[test]
    fn paper_supplement_rejects_unusable_identifiers_dates_and_links() {
        assert_eq!(
            orcid("0000000218250097").as_deref(),
            Some("0000-0002-1825-0097")
        );
        assert_eq!(
            orcid("0000-0002-1694-233x").as_deref(),
            Some("0000-0002-1694-233X")
        );
        for (value, path) in [
            (json!({"doi":"10.123/short"}), "/metadata/doi"),
            (
                json!({"doi":"https://example.org/10.1234/name"}),
                "/metadata/doi",
            ),
            (json!({"doi":"10.1234/white space"}), "/metadata/doi"),
            (
                json!({"authors":[{"name":"A","orcid":"0000-0002-1825-0098"}]}),
                "/metadata/authors",
            ),
            (
                json!({"submittedDate":"2025-02-29"}),
                "/metadata/submittedDate",
            ),
            (
                json!({"revisedDate":"2025-03-01","submittedDate":"2025-03-02"}),
                "/metadata/revisedDate",
            ),
            (
                json!({"references":[{"citation":"Preprint","url":"http://example.org"}]}),
                "/metadata/references",
            ),
            (
                json!({"evidenceUrl":"https://a:b@example.org"}),
                "/metadata/evidenceUrl",
            ),
            (
                json!({"categories":["math.NT","math.NT"]}),
                "/metadata/categories",
            ),
            (json!({"subjects":["not a key"]}), "/metadata/subjects"),
        ] {
            let mut m = serde_json::from_value(value).unwrap();
            assert_eq!(validate(&mut m), Err(path));
        }
        let mut m: PaperMetadata = serde_json::from_value(json!({"doi":"  "})).unwrap();
        assert!(validate(&mut m).is_ok() && m.doi.is_none());
        assert!(policy::next_version(i64::MAX, i64::MAX, false, true).is_none());
        assert!(!policy::target(true, true, true, true, true));
        assert!(!policy::operation(true, true, false, false));
        assert!(!policy::operation(false, true, true, true));
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn paper_supplement_visible_rechecks_each_grant_and_excludes_private_fields() {
        let (env, db) = mongo_fixture().await;
        let a = Application::new(defaults(), &env).await.unwrap();
        let h = browser(&a, "author", None);
        let owner = account_key("https://issuer.test", "author");
        let tree = ObjectId::new().to_hex();
        let work = auth::sha256(&format!("paper-tree/{tree}"));
        let ids = std::slice::from_ref(&work);
        let round = ObjectId::new();
        let root = ObjectId::new();
        let child = ObjectId::new();
        let sha = "f".repeat(64);
        let c = db.collection::<Document>("papers");
        c.insert_many([
            doc!{"_id":round,"owner":&owner,"sourceSha256":&sha,"status":"pending","workSource":{"id":&work}},
            doc!{"_id":root,"owner":&owner,"submissionChannel":"proxy","workSource":{"id":&work},
                "status":"pending","contentLicense":"CC-BY-4.0","treeScope":{"node":"root","public":true,
                    "pinnedRoundIds":[child],"treeId":&tree,"revision":2_i64}},
            doc!{"_id":child,"status":"verified","contentLicense":"CC-BY-4.0","treeScope":{"node":"chapter","revision":1_i64}}
        ]).await.unwrap();
        let path = "/api/v1/account/paper-supplements";
        for revision in [1_i64, 2] {
            db.collection::<Document>("paperTreeRevisions")
                .insert_one(doc! {"owner":&owner,"treeId":&tree,
                "revision":revision,"manifest":{"paperIdentity":null}})
                .await
                .unwrap();
            let request = json!({"requestId":uuid::Uuid::new_v4().to_string(),"expectedVersion":0,
                "treeId":tree,"revision":revision,"metadata":{"title":format!("Edition {revision}")}});
            expect(&a, Method::POST, path, &h, request, 200).await;
        }
        let request = json!({"requestId":uuid::Uuid::new_v4().to_string(),"expectedVersion":0,"roundId":round.to_hex(),
            "sourceSha256":sha,"metadata":{"title":"Round"}});
        expect(&a, Method::POST, path, &h, request, 200).await;
        let both = visible(&a, ids).await.unwrap();
        let article = json!({"workId":work,"roundId":round.to_hex(),"metadata":{"title":"Round"}});
        assert_eq!(both.len(), 2);
        assert!(both.contains(&article));
        assert!(both.contains(
            &json!({"workId":work,"treeId":tree,"revision":2,"metadata":{"title":"Edition 2"}})
        ));
        c.update_one(doc! {"_id":root}, doc! {"$set":{"treeScope.public":false}})
            .await
            .unwrap();
        assert_eq!(visible(&a, ids).await.unwrap(), vec![article.clone()]);
        c.update_one(doc! {"_id":child}, doc! {"$set":{"status":"withdrawn"}})
            .await
            .unwrap();
        c.update_one(doc! {"_id":root}, doc! {"$set":{"treeScope.public":true}})
            .await
            .unwrap();
        assert_eq!(visible(&a, ids).await.unwrap(), vec![article]);
        c.update_one(doc! {"_id":round}, doc! {"$set":{"status":"withdrawn"}})
            .await
            .unwrap();
        assert!(visible(&a, ids).await.unwrap().is_empty());
        assert!(visible(&a, &[]).await.unwrap().is_empty());
        db.drop().await.unwrap();
    }
}
