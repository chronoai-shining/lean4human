//! An upload is authorized by a public, immutable tree revision. Only locally
//! enabled previews store PDF bytes in GridFS. Production objects live on CDN.
use super::community::text_field;
use super::*;
use crate::publication_policy::paper_tree as policy;
use axum::{
    body::{to_bytes, Body, Bytes},
    routing::{get, post, put},
};
use futures_util::io::{AsyncReadExt, AsyncWriteExt};
use mongodb::bson::{Bson, DateTime};
use tokio::sync::{OnceCell, Semaphore};

mod cdn;

// chrono-cd CHRONO_CD_OBJECT_STORAGE_MAX_OBJECT_BYTES, in decimal bytes.
const LIMIT: usize = 100_000_000;
const INVALID: ApiError = ApiError(StatusCode::BAD_REQUEST, "invalid_paper_pdf");
const CONFLICT: ApiError = ApiError(StatusCode::CONFLICT, "paper_pdf_conflict");
const TOO_BIG: ApiError = ApiError(StatusCode::PAYLOAD_TOO_LARGE, "paper_pdf_too_large");
const UNAVAILABLE: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "paper_pdf_unavailable");

pub(crate) struct Storage {
    pub(super) enabled: bool,
    pub(super) cdn: Option<cdn::Storage>,
    records: OnceCell<Collection<Document>>,
    transfers: Semaphore,
}

impl Storage {
    // verus-boundary fbe8a589ee0aad01acd94a8bda4053117c431cbdde2b7b333d4b899aad2ecc2e Wires the configured upload backend to the shared MongoDB client and bounded PDF parsing slots.
    pub(crate) fn new(env: &Settings) -> std::result::Result<Self, &'static str> {
        let (enabled, cdn) = match env.get("PAPER_PDF_STORAGE").map(String::as_str) {
            None | Some("") => (false, None),
            Some("local") => (true, None),
            Some("chrono-cd") => (true, Some(cdn::Storage::new(env)?)),
            _ => return Err("paper_pdf_storage"),
        };
        Ok(Self {
            enabled,
            cdn,
            records: OnceCell::new(),
            transfers: Semaphore::new(2),
        })
    }
}

// verus-boundary 1d0e898b504c3b9613fa91e048a88e189c466033b73d9b9cfa9082ef5aeb0d3b Registers Axum metadata and transfer handlers, keeping the withdrawal endpoint available during pauses.
pub(super) fn routes(paused: bool) -> Router<App> {
    let routes = Router::new()
        .route(
            "/api/v1/account/paper-trees/{id}/pdf/requests/{key}",
            get(receipt),
        )
        .route(
            "/api/v1/account/paper-trees/{id}/pdf/{upload}/withdraw",
            post(withdraw),
        );
    if paused {
        return routes;
    }
    routes
        .route("/api/v1/account/paper-trees/{id}/pdf", post(prepare))
        .route("/api/paper-files/{upload}", put(send_bytes).get(download))
}

// verus-boundary aafb183b213c54e09c7ba928225cd595cecf6fde07eee009814ab1c6c484074b Initializes MongoDB request and active-edition unique indexes for concurrent author requests.
async fn records(app: &App) -> Result<&Collection<Document>> {
    if !app.paper_files.enabled {
        return Err(UNAVAILABLE);
    }
    app.paper_files
        .records
        .get_or_try_init(|| async {
            let c = app.store.durable_collection("paperFiles");
            let unique = |keys, partial| {
                IndexModel::builder()
                    .keys(keys)
                    .options(
                        IndexOptions::builder()
                            .unique(true)
                            .partial_filter_expression(partial)
                            .build(),
                    )
                    .build()
            };
            c.create_indexes([
                unique(doc! {"owner":1,"requestId":1}, None),
                unique(
                    doc! {"owner":1,"treeId":1,"revision":1},
                    Some(doc! {"active":true}),
                ),
                IndexModel::builder()
                    .keys(doc! {"url":1,"active":1})
                    .build(),
            ])
            .await?;
            Ok(c)
        })
        .await
}

// verus-boundary 9a90ab8d8324fffb310dd9fdcb917ca9f827d3523db80b7dcf64c3f013754b21 Encodes the owner, tree and active revision as a BSON query.
fn edition(owner: &str, tree: &str, revision: i64) -> Document {
    doc! {"owner":owner,"treeId":tree,"revision":revision,"active":true}
}

// Apply the same public grant and pinned-round checks used by the reader.
// verus-boundary d64259781ece50485a4df659d59c3a2786afa6acd2eb38e1dafe8b1ae0ca0c67 Checks MongoDB consent, pinned root and source metadata using pdf_edition.
async fn check_public(a: &App, row: &Document) -> Result<()> {
    if a.paper_trees_paused {
        return Err(MISSING);
    }
    let tree = text_field(row, "treeId")?;
    let revision = row.get_i64("revision").map_err(|_| DATA)?;
    let root = a
        .store
        .durable_collection("papers")
        .aggregate(works::tree::roots(None, Some((tree, revision)), "en"))
        .await?
        .try_next()
        .await?
        .ok_or(MISSING)?;
    let owner = text_field(row, "owner")?;
    if row.get_str("status").ok() == Some("ready")
        && row.get_str("url").ok() != Some(object_url(a, text_field(row, "sha256")?).as_str())
    {
        return Err(CONFLICT);
    }
    let pinned = a
        .store
        .durable_collection("paperTreeRevisions")
        .find_one(doc! {"owner":owner,"treeId":tree,"revision":revision,"manifest.frozen":true})
        .projection(doc! {"manifest.frozen":1,"manifest.source":1,"manifest.pins":1,"manifest.pdfSha256":1,"manifest.nodePins.root.reviewDigest":1})
        .await?
        .ok_or(MISSING)?;
    let v = json!(pinned);
    let manifest = &v["manifest"];
    let same = root
        .get_array("chapters")
        .map_err(|_| DATA)?
        .iter()
        .filter_map(|i| i.as_document())
        .any(|chapter| {
            chapter.get_str("node").ok() == Some("root")
                && chapter
                    .get_str("digest")
                    .ok()
                    .is_some_and(|s| manifest["nodePins"]["root"]["reviewDigest"] == s)
        });
    if original_sha(manifest) != Some(text_field(row, "sha256")?)
        || !policy::pdf_edition(
            same,
            text_field(&root, "owner")? == owner,
            manifest["source"].is_object(),
            manifest["source"]["sourceSha256"] == text_field(row, "sha256")?,
        )
    {
        return Err(CONFLICT);
    }
    Ok(())
}

// verus-boundary 24eaddc94430734a55b133dc664781139456e00419e912c7c67390d4fe748ae5 Reads the frozen original digest and rejects mixed or unpinned editions.
pub(super) fn original_sha(view: &Value) -> Option<&str> {
    let pins = view["pins"].as_object()?;
    let sha = view["pdfSha256"].as_str()?;
    (view["frozen"] == true && pins.is_empty() && sha256(sha)).then_some(sha)
}

// verus-boundary ea422dff99742df0a31b767d600587fc27a79194e003c61e9627519c5db680ea Encodes public URL, file identity, page count and SHA-256 for the reading response.
fn descriptor(row: &Document) -> Result<Value> {
    let id = row.get_object_id("_id").map_err(|_| DATA)?;
    let url = text_field(row, "url")?;
    Ok(
        json!({"uploadId":id.to_hex(),"url":url,"sha256":text_field(row,"sha256")?,"pageCount":row.get_i64("pageCount").map_err(|_|DATA)?}),
    )
}

// The caller has already authorized the exact root and checked its pins.
// verus-boundary 95e55aed06b3fcb98ade376ee86beca7778819243a9840279120f77f6ec250db Retrieves a ready file descriptor for the authorized root from MongoDB.
pub(in crate::papers) async fn reader(
    a: &App,
    owner: &str,
    tree: &str,
    revision: i64,
    view: &Value,
) -> Result<Option<Value>> {
    if !a.paper_files.enabled || a.paper_trees_paused {
        return Ok(None);
    }
    let Some(sha) = original_sha(view) else {
        return Ok(None);
    };
    let mut filter = edition(owner, tree, revision);
    filter.insert("url", object_url(a, sha));
    filter.insert("sha256", sha);
    filter.insert("status", "ready");
    let row = records(a).await?.find_one(filter).await?;
    row.as_ref().map(descriptor).transpose()
}

// verus-boundary 9168e197cfd895247f28f3cd8a8117a84429958f201e7e17bf0d0e9aa565eaa3 Converts a stored transfer record into the author's receipt while omitting credentials and bytes.
fn response(row: &Document) -> Result<Json<Value>> {
    let status = text_field(row, "status")?;
    let mut result = json!({"uploadId":row.get_object_id("_id").map_err(|_|DATA)?.to_hex(),
        "requestId":text_field(row,"requestId")?, "revision":row.get_i64("revision").map_err(|_|DATA)?,
        "status":status,"sha256":text_field(row,"sha256")?});
    if status == "ready" {
        result["pdf"] = descriptor(row)?;
    }
    Ok(Json(result))
}

#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Upload {
    request_id: String,
    revision: i64,
    size: u64,
    sha256: String,
    authorization: String,
}

#[utoipa::path(post,path="/api/v1/account/paper-trees/{id}/pdf",operation_id="preparePaperPdf",
    params(("id"=String,Path)),request_body=Upload,security(("BrowserSession"=[]),("NyxIDProxy"=[])),
    responses((status=200,description="Owner receipt for an explicitly public PDF. Send its bytes with the same owner's browser session."),(status=409,description="Edition, digest or request conflict.")))]
// verus-boundary dd6bc9c42b9f51874803074078980f6cd3d17701d3267befef5d145f10bad209 Authenticates the owner, validates upload and edition facts with pdf_upload and pdf_edition, then inserts or replays a durable request.
pub(crate) async fn prepare(
    State(a): State<App>,
    h: HeaderMap,
    Path(tree): Path<String>,
    Json(input): Json<Upload>,
) -> Result<Json<Value>> {
    let (issuer, sub, _) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let owner = account_key(&issuer, &sub);
    let tree = parse_id(&tree)?.to_hex();
    if input.size > LIMIT as u64 {
        return Err(TOO_BIG);
    }
    if !policy::pdf_upload(
        input.size,
        input.revision,
        checked_text(&input.authorization, 2048),
        sha256(&input.sha256),
    ) || uuid::Uuid::parse_str(&input.request_id).is_err()
    {
        return Err(INVALID);
    }
    let digest = auth::sha256(&json!([tree, input]).to_string());
    let c = records(&a).await?;
    let replay = || async {
        let row = c
            .find_one(doc! {"owner":&owner,"requestId":&input.request_id})
            .await?;
        if let Some(row) = row {
            if text_field(&row, "requestDigest")? != digest {
                return Err(CONFLICT);
            }
            if text_field(&row, "status")? == "ready" {
                check_public(&a, &row).await?;
            }
            return Ok(Some(response(&row)?));
        }
        Ok(None)
    };
    if let Some(saved) = replay().await? {
        return Ok(saved);
    }
    let mut row = edition(&owner, &tree, input.revision);
    row.extend(
        doc! {"_id":ObjectId::new(),"requestId":&input.request_id,"requestDigest":&digest,
        "authorization":&input.authorization,"sha256":&input.sha256,"size":input.size as i64,
        "status":"pending","cdn":a.paper_files.cdn.is_some()},
    );
    check_public(&a, &row).await?;
    match c.insert_one(&row).await {
        Ok(_) => response(&row),
        Err(e) if store::duplicate_key(&e) => replay().await?.ok_or(CONFLICT),
        Err(e) => Err(e.into()),
    }
}

#[utoipa::path(get,path="/api/v1/account/paper-trees/{id}/pdf/requests/{key}",operation_id="readPaperPdfReceipt",
    params(("id"=String,Path),("key"=String,Path)),security(("BrowserSession"=[]),("NyxIDProxy"=[])),
    responses((status=200,description="The signed-in owner's PDF transfer receipt.")))]
// verus-boundary 09e3a70ea41089f0ca51ba3297a44e10726c42462954b637ac8166ef4ef3f4b2 Retrieves the authenticated owner's transfer record and rechecks the published edition before returning a URL.
pub(crate) async fn receipt(
    State(a): State<App>,
    h: HeaderMap,
    Path((tree, key)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let (issuer, sub, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let row = records(&a)
        .await?
        .find_one(doc! {"owner":account_key(&issuer,&sub),"treeId":tree,"requestId":key})
        .await?
        .ok_or(MISSING)?;
    if text_field(&row, "status")? == "ready" {
        check_public(&a, &row).await?;
    }
    response(&row)
}

// verus-boundary 53aefd4ddc8a5db7fb6b67b467654233ab7c2fcdcd7514fa7fc14676b4e31612 Checks the provided SHA-256 with ring and reads the page tree and encryption metadata through lopdf.
fn inspect(bytes: &[u8], size: i64, sha: &str) -> Result<i64> {
    if size != bytes.len() as i64 || !bytes.starts_with(b"%PDF-") {
        return Err(INVALID);
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    let actual: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if actual != sha {
        return Err(CONFLICT);
    }
    let file = lopdf::Document::load_mem(bytes).map_err(|_| INVALID)?;
    if file.is_encrypted() || file.trailer.has(b"Encrypt") {
        return Err(INVALID);
    }
    let count = file.page_iter().count();
    if count == 0 {
        return Err(INVALID);
    }
    Ok(count as i64)
}

#[utoipa::path(put,path="/api/paper-files/{upload}",operation_id="uploadPaperPdf",
    params(("upload"=String,Path)),request_body(content=String,content_type="application/pdf"),security(("BrowserSession"=[])),
    responses((status=200,description="Author's verified PDF receipt."),(status=400,description="Unreadable PDF."),(status=413,description="PDF exceeds the object storage limit.")))]
// verus-boundary 39d14352cd14d199741082f494c46ce96c1226ee2cad51a524e11ae91f5d401f Accepts bounded browser bytes, runs the PDF parser and reconciles the conditional storage update with current authorization.
pub(crate) async fn send_bytes(
    State(a): State<App>,
    h: HeaderMap,
    Path(upload): Path<String>,
    body: Body,
) -> Result<Json<Value>> {
    if auth::proxy_request(&h) {
        return Err(DENIED);
    }
    let (issuer, sub, _) = auth::paper_principal(&a, &h, &Method::PUT, false).await?;
    if h.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/pdf") {
        return Err(INVALID);
    }
    let _slot = a
        .paper_files
        .transfers
        .try_acquire()
        .map_err(|_| UNAVAILABLE)?;
    let c = records(&a).await?;
    let id = parse_id(&upload)?;
    let filter = doc! {"_id":id,"owner":account_key(&issuer,&sub),"active":true,"cdn":a.paper_files.cdn.is_some()};
    let row = c.find_one(filter.clone()).await?.ok_or(MISSING)?;
    check_public(&a, &row).await?;
    let size = row.get_i64("size").map_err(|_| DATA)?;
    let sha = text_field(&row, "sha256")?.to_owned();
    let bytes = to_bytes(body, LIMIT).await.map_err(|_| TOO_BIG)?;
    let raw = bytes.clone();
    let expected = sha.clone();
    let pages = tokio::task::spawn_blocking(move || inspect(&raw, size, &expected))
        .await
        .map_err(|_| INVALID)??;
    if text_field(&row, "status")? == "ready" {
        return response(&row);
    }
    let url = object_url(&a, &sha);
    let lease = claim(&a, &url).await?;
    let result = activate(&a, c, filter, &url, &sha, bytes, pages).await;
    release(&a, lease).await?;
    let saved = result?;
    if let Some(saved) = saved {
        if let Err(e) = check_public(&a, &saved).await {
            if e.0 == StatusCode::NOT_FOUND {
                let _ = remove(&a, &saved).await?;
            }
            return Err(e);
        }
        return response(&saved);
    }
    // The writer may have finished after a concurrent withdrawal.
    let _ = remove(&a, &row).await?;
    Err(MISSING)
}

// verus-boundary 2ad94bfc28de22edd13cdde8bd29b4e39bb3d2b6b3dc7a34eecd73df15371875 Constructs the sole content address for the current backend.
fn object_url(a: &App, sha: &str) -> String {
    match &a.paper_files.cdn {
        Some(cdn) => format!("{}papers/{sha}.pdf", cdn.base_url),
        None => format!("/api/paper-files/{sha}"),
    }
}

// The unique URL serializes attachment and final deletion across replicas.
// A cancelled request's lease expires after the entire ingress write deadline.
// verus-boundary fadc2428b059ef7aa49aa5f3f860d548a6db1c5109e3268fed5086e832511a1e Acquires a fenced MongoDB write lease on the selected storage URL.
async fn claim(a: &App, url: &str) -> Result<Document> {
    let id = ObjectId::new();
    let duration =
        crate::runtime_policy::origin_deadline_seconds(false, false, false, false, false);
    let end = DateTime::from_millis(DateTime::now().timestamp_millis() + duration as i64 * 1000);
    let result = a
        .store
        .durable_collection("paperFileObjects")
        .update_one(
            doc! {"_id":url,"$or":[{"until":{"$exists":false}},{"until":{"$lte":DateTime::now()}}]},
            doc! {"$set":{"lease":id,"until":end}},
        )
        .upsert(true)
        .await;
    match result {
        Ok(_) => Ok(doc! {"_id":url,"lease":id}),
        Err(e) if store::duplicate_key(&e) => Err(UNAVAILABLE),
        Err(e) => Err(e.into()),
    }
}

// verus-boundary ab0dc9d878750fe0e365d136eb80cef4072cdeafb7c8c508fcee33342f05890f Releases only this request's lease, including after a storage error.
async fn release(a: &App, lease: Document) -> Result<()> {
    a.store
        .durable_collection("paperFileObjects")
        .update_one(lease, doc! {"$unset":{"until":"","lease":""}})
        .await?;
    Ok(())
}

// verus-boundary 2479ad24c8c57de3ad32e1c4bc986f1efd2a0cacfd3730908156334c492437cf Writes one new object or reuses existing bytes and then binds the independent edition receipt.
async fn activate(
    a: &App,
    c: &Collection<Document>,
    filter: Document,
    url: &str,
    sha: &str,
    bytes: Bytes,
    pages: i64,
) -> Result<Option<Document>> {
    let row = c.find_one(filter.clone()).await?.ok_or(MISSING)?;
    if text_field(&row, "status")? == "ready" {
        return Ok(Some(row));
    }
    check_public(a, &row).await?;
    let objects = a.store.durable_collection("paperFileObjects");
    // Reuse a published reference without signing a second PUT.
    if c.find_one(doc! {"url":url,"active":true}).await?.is_none() {
        if let Some(storage) = &a.paper_files.cdn {
            let mut pending = filter.clone();
            pending.insert("status", "pending");
            let first = c
                .update_one(pending, doc! {"$set":{"status":"transferring"}})
                .await?
                .matched_count
                == 1;
            storage.write(&a.http, sha, bytes, first, &objects).await?;
        } else {
            let bucket = a.store.db.gridfs_bucket(None);
            if bucket.find_one(doc! {"_id":sha}).await?.is_none() {
                let mut writer = bucket
                    .open_upload_stream(format!("{sha}.pdf"))
                    .id(Bson::String(sha.into()))
                    .await?;
                writer.write_all(&bytes).await.map_err(|_| UNAVAILABLE)?;
                writer.close().await.map_err(|_| UNAVAILABLE)?;
            }
            objects
                .update_one(doc! {"_id":url}, doc! {"$set":{"owned":true}})
                .await?;
        }
    }
    Ok(c.find_one_and_update(
        filter,
        doc! {"$set":{"status":"ready","pageCount":pages,"url":url}},
    )
    .return_document(ReturnDocument::After)
    .await?)
}

#[utoipa::path(get,path="/api/paper-files/{upload}",operation_id="downloadPaperPdf",
    params(("upload"=String,Path)),responses((status=200,description="Readable fixed PDF."),(status=404,description="Not publicly available.")))]
// verus-boundary 9605e8052aad569a7fb8f05336e4ff53823653234815a422dce15433ed3cd435 Confirms an active edition grant and emits the GridFS object as a noncacheable PDF response.
pub(crate) async fn download(State(a): State<App>, Path(upload): Path<String>) -> Result<Response> {
    if !sha256(&upload) || a.paper_files.cdn.is_some() {
        return Err(MISSING);
    }
    let c = records(&a).await?;
    let mut rows = c
        .find(doc! {"url":object_url(&a,&upload),"active":true,"status":"ready","cdn":false})
        .await?;
    loop {
        let row = rows.try_next().await?.ok_or(MISSING)?;
        match check_public(&a, &row).await {
            Ok(()) => break,
            Err(e) if e.0 == StatusCode::NOT_FOUND => continue,
            Err(e) => return Err(e),
        }
    }
    let mut reader = a
        .store
        .db
        .gridfs_bucket(None)
        .open_download_stream(Bson::String(upload))
        .await?;
    let mut data = Vec::new();
    reader
        .read_to_end(&mut data)
        .await
        .map_err(|_| UNAVAILABLE)?;
    Ok((
        [
            ("content-type", "application/pdf"),
            ("cache-control", "private, no-store"),
            ("x-content-type-options", "nosniff"),
            ("content-disposition", "inline; filename=paper.pdf"),
        ],
        data,
    )
        .into_response())
}

// verus-boundary e50d220821661e386c9e180f52b03c7986e393210fb0b78ae6a6c333ae71509f Serializes the last-reference check with activation and deletes only a site-owned object.
async fn cleanup(
    a: &App,
    c: &Collection<Document>,
    url: &str,
    sha: &str,
    lease: &Document,
) -> Result<()> {
    let objects = a.store.durable_collection("paperFileObjects");
    if objects
        .find_one(lease.clone())
        .await?
        .is_some_and(|r| r.get_bool("owned").unwrap_or(false))
        && c.find_one(doc! {"url":url,"active":true}).await?.is_none()
    {
        if let Some(storage) = &a.paper_files.cdn {
            storage.delete(&a.http, sha).await?;
        } else {
            let bucket = a.store.db.gridfs_bucket(None);
            if bucket.find_one(doc! {"_id":sha}).await?.is_some() {
                bucket.delete(Bson::String(sha.into())).await?;
            }
        }
        objects.delete_one(lease.clone()).await?;
    }
    Ok(())
}

// verus-boundary a70d6a8a413587af906a4c3ee51d3e34ea4a648d5f22d4296cc2059411249d15 Disables an attachment in MongoDB and records deletion status for remote objects.
async fn remove(a: &App, row: &Document) -> Result<Json<Value>> {
    let c = records(a).await?;
    let id = row.get_object_id("_id").map_err(|_| DATA)?;
    let cdn = row.get_bool("cdn").map_err(|_| DATA)?;
    if cdn != a.paper_files.cdn.is_some() {
        return Err(UNAVAILABLE);
    }
    let sha = text_field(row, "sha256")?;
    let url = object_url(a, sha);
    if row.get_str("url").is_ok_and(|v| v != url) {
        return Err(UNAVAILABLE);
    }
    let withdrawn = c
        .find_one_and_update(
            doc! {"_id":id},
            doc! {"$set":{"active":false,"status":"withdrawn","deletePending":true}},
        )
        .return_document(ReturnDocument::After)
        .await?
        .ok_or(MISSING)?;
    let lease = claim(a, &url).await?;
    let result = cleanup(a, c, &url, sha, &lease).await;
    release(a, lease).await?;
    result?;
    c.update_one(doc! {"_id":id}, doc! {"$set":{"deletePending":false}})
        .await?;
    response(&withdrawn)
}

#[utoipa::path(post,path="/api/v1/account/paper-trees/{id}/pdf/{upload}/withdraw",operation_id="withdrawPaperPdf",
    params(("id"=String,Path),("upload"=String,Path)),security(("BrowserSession"=[]),("NyxIDProxy"=[])),
    responses((status=200,description="Unlinked PDF. Already downloaded copies may persist.")))]
// verus-boundary 457bfa85b87715b2624427754a156bacdd8d5793b14cd1c1443e5997e85bda3d Authenticates the writer, resolves the owned file row and dispatches deletion.
pub(crate) async fn withdraw(
    State(a): State<App>,
    h: HeaderMap,
    Path((tree, upload)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let (issuer, sub, _) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let row = records(&a)
        .await?
        .find_one(doc! {"_id":parse_id(&upload)?,"owner":account_key(&issuer,&sub),"treeId":tree})
        .await?
        .ok_or(MISSING)?;
    remove(&a, &row).await
}

// verus-boundary f0e23242ba7c803973f5c8b404b8121a108a60922b3c5321ab013394f399abb9 Enumerates active or unfinished attachments for one withdrawn root in MongoDB and completes deletion.
pub(in crate::papers) async fn revoke(
    a: &App,
    owner: &str,
    tree: &str,
    revision: i64,
) -> Result<()> {
    if !a.paper_files.enabled {
        return Ok(());
    }
    let mut rows = records(a)
        .await?
        .find(doc! {"owner":owner,"treeId":tree,"revision":revision,
        "$or":[{"active":true},{"deletePending":true}]})
        .await?;
    while let Some(row) = rows.try_next().await? {
        let _ = remove(a, &row).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_page() -> Vec<u8> {
        use lopdf::{dictionary, Object};
        let mut file = lopdf::Document::with_version("1.5");
        let pages = file.new_object_id();
        let page = file.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,
        "MediaBox"=>vec![0.into(),0.into(),200.into(),300.into()]});
        file.objects.insert(
            pages,
            Object::Dictionary(dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}),
        );
        let root = file.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
        file.trailer.set("Root", root);
        let mut bytes = Vec::new();
        file.save_to(&mut bytes).unwrap();
        bytes
    }
    fn hash(bytes: &[u8]) -> String {
        ring::digest::digest(&ring::digest::SHA256, bytes)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
    #[test]
    fn checks_file_and_edition_before_activation() {
        let bytes = one_page();
        let len = bytes.len() as i64;
        assert_eq!(inspect(&bytes, len, &hash(&bytes)).unwrap(), 1);
        assert_eq!(
            inspect(&bytes, len, &"a".repeat(64)).unwrap_err().0,
            StatusCode::CONFLICT
        );
        assert!(inspect(&bytes, len + 1, &hash(&bytes)).is_err());
        for bad in [b"%PDF-1.7\nfailed".as_slice(), b"<html/>"] {
            assert!(inspect(bad, bad.len() as i64, &hash(bad)).is_err());
        }
        assert!(policy::pdf_upload(100_000_000, 1, true, true));
        assert!(!policy::pdf_upload(100_000_001, 1, true, true));
        assert!(!policy::pdf_upload(0, 1, true, true));
        assert!(!policy::pdf_upload(1234, 1, false, true));
        assert!(!policy::pdf_edition(true, true, true, false));
        assert!(!policy::pdf_edition(false, true, true, true));
        assert!(!policy::pdf_edition(true, false, true, true));
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn distinct_authors_share_one_object_but_never_own_a_catalog_copy() {
        use crate::auth::tests::{browser, defaults, mongo_fixture};
        let (mut env, db) = mongo_fixture().await;
        env.insert("PAPER_PDF_STORAGE".into(), "local".into());
        let a = Application::new(defaults(), &env).await.unwrap();
        let b = Application::new(defaults(), &env).await.unwrap();
        let bytes = one_page();
        let sha = hash(&bytes);
        let request_id = uuid::Uuid::new_v4().to_string();
        let mut receipts = vec![];
        for (app, subject) in [(&a, "first"), (&b, "second")] {
            let owner = account_key("https://issuer.test", subject);
            let tree = ObjectId::new().to_hex();
            db.collection::<Document>("papers")
                .insert_one(
                    doc! {"owner":&owner,"status":"verified","contentLicense":"CC-BY-4.0",
                    "treeScope":{"treeId":&tree,"revision":1_i64,"node":"root","public":true,
                    "pinnedRoundIds":[],"reviewDigest":"fixed"}},
                )
                .await
                .unwrap();
            db.collection::<Document>("paperTreeRevisions")
                .insert_one(doc! {"owner":&owner,"treeId":&tree,
                "revision":1_i64,"manifest":{"frozen":true,"pins":{},"pdfSha256":&sha,
                "nodePins":{"root":{"reviewDigest":"fixed"}}}})
                .await
                .unwrap();
            let metadata = Upload {
                request_id: request_id.clone(),
                revision: 1,
                size: bytes.len() as u64,
                sha256: sha.clone(),
                authorization: "CC BY 4.0".into(),
            };
            let applied = prepare(
                State(app.clone()),
                browser(app, subject, None),
                Path(tree.clone()),
                Json(metadata),
            )
            .await
            .unwrap()
            .0;
            let upload = applied["uploadId"].as_str().unwrap().to_string();
            let mut headers = browser(app, subject, None);
            headers.insert("content-type", "application/pdf".parse().unwrap());
            let ready = send_bytes(
                State(app.clone()),
                headers,
                Path(upload.clone()),
                Body::from(bytes.clone()),
            )
            .await
            .unwrap()
            .0;
            assert_eq!(ready["pdf"]["url"], object_url(app, &sha));
            receipts.push((tree, upload));
        }
        assert_ne!(receipts[0].1, receipts[1].1);
        assert_eq!(
            db.collection::<Document>("fs.files")
                .count_documents(doc! {})
                .await
                .unwrap(),
            1
        );
        let unlink = |who, index: usize| {
            withdraw(
                State(b.clone()),
                browser(&b, who, None),
                Path(receipts[index].clone()),
            )
        };
        assert_eq!(
            unlink("second", 0).await.unwrap_err().0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(unlink("first", 0).await.unwrap().0["status"], "withdrawn");
        assert_eq!(
            download(State(b.clone()), Path(sha.clone()))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        // Simulate a catalog copy without this service's creation receipt.
        db.collection::<Document>("paperFileObjects")
            .update_one(
                doc! {"_id":object_url(&a,&sha)},
                doc! {"$unset":{"owned":""}},
            )
            .await
            .unwrap();
        assert_eq!(unlink("second", 1).await.unwrap().0["status"], "withdrawn");
        assert!(db
            .gridfs_bucket(None)
            .find_one(doc! {"_id":&sha})
            .await
            .unwrap()
            .is_some());
        assert_eq!(
            download(State(a), Path(sha)).await.unwrap_err().0,
            StatusCode::NOT_FOUND
        );
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn owner_retries_recover_the_same_file_and_withdrawal_hides_old_links() {
        use crate::auth::tests::{browser, defaults, mongo_fixture};
        let (mut env, db) = mongo_fixture().await;
        env.insert("PAPER_PDF_STORAGE".into(), "local".into());
        let a = Application::new(defaults(), &env).await.unwrap();
        let tree = ObjectId::new().to_hex();
        let owner = account_key("https://issuer.test", "author");
        let mut bytes = one_page();
        // Keep the file structure intact, with a long comment before EOF.
        let offset = bytes.windows(9).position(|w| w == b"startxref").unwrap();
        let tail = bytes.split_off(offset);
        bytes.push(b'%');
        bytes.resize(17 * 1024 * 1024, b' ');
        bytes.push(b'\n');
        bytes.extend(tail);
        let sha = hash(&bytes);
        let req = uuid::Uuid::new_v4().to_string();
        let args = || {
            Json(Upload {
                request_id: req.clone(),
                revision: 1,
                size: bytes.len() as u64,
                sha256: sha.clone(),
                authorization: "Original text and public redistribution".into(),
            })
        };
        let h = || browser(&a, "author", None);
        let papers = db.collection::<Document>("papers");
        papers
            .insert_one(
                doc! {"owner":&owner,"status":"verified","contentLicense":"CC-BY-4.0",
                "treeScope":{"treeId":&tree,"revision":1_i64,"node":"root","public":false,
                "pinnedRoundIds":[],"reviewDigest":"same"}},
            )
            .await
            .unwrap();
        db.collection::<Document>("paperTreeRevisions").insert_one(doc!{"owner":&owner,"treeId":&tree,
            "revision":1_i64,"manifest":{"frozen":true,"source":{"sourceSha256":&sha},"nodePins":{"root":{"reviewDigest":"same"}}}}).await.unwrap();
        let register = || prepare(State(a.clone()), h(), Path(tree.clone()), args());
        assert_eq!(register().await.unwrap_err().0, StatusCode::NOT_FOUND);
        papers
            .update_one(
                doc! {"owner":&owner},
                doc! {"$set":{"treeScope.public":true}},
            )
            .await
            .unwrap();
        assert_eq!(register().await.unwrap_err().0, StatusCode::CONFLICT);
        let revisions = db.collection::<Document>("paperTreeRevisions");
        revisions
            .update_one(
                doc! {"owner":&owner},
                doc! {"$set":{"manifest.pdfSha256":&sha,"manifest.pins.root":{"digest":"text"}}},
            )
            .await
            .unwrap();
        assert_eq!(register().await.unwrap_err().0, StatusCode::CONFLICT);
        revisions
            .update_one(doc! {"owner":&owner}, doc! {"$set":{"manifest.pins":{}}})
            .await
            .unwrap();
        let applied = register().await.unwrap().0;
        assert_eq!(register().await.unwrap().0, applied);
        let upload = applied["uploadId"].as_str().unwrap().to_owned();
        let send = |subject, bytes: Vec<u8>| {
            let mut headers = browser(&a, subject, None);
            headers.insert("content-type", "application/pdf".parse().unwrap());
            send_bytes(
                State(a.clone()),
                headers,
                Path(upload.clone()),
                Body::from(bytes),
            )
        };
        assert_eq!(
            send("other", bytes.clone()).await.unwrap_err().0,
            StatusCode::NOT_FOUND
        );
        let mut wrong = bytes.clone();
        wrong[9] ^= 1;
        assert_eq!(
            send("author", wrong).await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        let url = object_url(&a, &sha);
        let lease = claim(&a, &url).await.unwrap();
        assert_eq!(
            claim(&a, &url).await.unwrap_err().0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        release(&a, lease).await.unwrap();
        let ready = send("author", bytes.clone()).await.unwrap().0;
        assert_eq!(ready["pdf"]["url"], format!("/api/paper-files/{sha}"));
        assert_eq!(ready["pdf"]["pageCount"], 1);
        assert_eq!(register().await.unwrap().0, ready);
        let result = receipt(State(a.clone()), h(), Path((tree.clone(), req.clone())))
            .await
            .unwrap()
            .0;
        assert_eq!(result, ready);
        let read = || download(State(a.clone()), Path(sha.clone()));
        assert_eq!(
            to_bytes(read().await.unwrap().into_body(), LIMIT)
                .await
                .unwrap()
                .as_ref(),
            bytes
        );
        papers
            .update_one(
                doc! {"owner":&owner},
                doc! {"$set":{"treeScope.public":false}},
            )
            .await
            .unwrap();
        assert_eq!(read().await.unwrap_err().0, StatusCode::NOT_FOUND);
        revoke(&a, &owner, &tree, 1).await.unwrap();
        revoke(&a, &owner, &tree, 1).await.unwrap();
        assert!(a
            .store
            .db
            .gridfs_bucket(None)
            .find_one(doc! {"_id":&sha})
            .await
            .unwrap()
            .is_none());
        assert_eq!(register().await.unwrap().0["status"], "withdrawn");
        assert!(reader(
            &a,
            &owner,
            &tree,
            1,
            &json!({"frozen":true,"pins":{},"pdfSha256":sha})
        )
        .await
        .unwrap()
        .is_none());
        db.drop().await.unwrap();
    }
}
