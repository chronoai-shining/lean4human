//! An upload is authorized by a public, immutable tree revision. Only locally
//! enabled previews store PDF bytes in MongoDB. Production objects live on CDN.
use super::community::text_field;
use super::*;
use crate::publication_policy::paper_tree as policy;
use axum::{
    body::{to_bytes, Body, Bytes},
    routing::{get, post, put},
};
use mongodb::bson::{spec::BinarySubtype, Binary};
use tokio::sync::{OnceCell, Semaphore};

mod cdn;

const LIMIT: usize = 12 * 1024 * 1024;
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

// verus-boundary 9c3c56faa234192922fcc7d1164ac08a64b47548d52da984f88fa97d6a962cfa Initializes MongoDB request and active-edition unique indexes for concurrent author requests.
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
// verus-boundary a93735f74d9cf1ccdfb6252644b2f5f4128568f9e2bd27a6588266d2074f5433 Checks MongoDB consent, pinned root and source metadata using pdf_edition.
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
    let pinned = a
        .store
        .durable_collection("paperTreeRevisions")
        .find_one(doc! {"owner":owner,"treeId":tree,"revision":revision,"manifest.frozen":true})
        .projection(doc! {"manifest.source":1,"manifest.pins":1,"manifest.pdfSha256":1,"manifest.nodePins.root.reviewDigest":1})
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
    if !policy::original(
        manifest["pins"]
            .as_object()
            .is_some_and(|pins| !pins.is_empty()),
        true,
        true,
    ) || manifest["pdfSha256"]
        .as_str()
        .is_some_and(|v| row.get_str("sha256").ok() != Some(v))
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

// verus-boundary 92c8d8e7fd34c705fd3c4c90c6961fc2c8a6580fca7c08878c7c96be74ea9e97 Encodes public URL, file identity, page count and SHA-256 for the reading response.
fn descriptor(row: &Document) -> Result<Value> {
    let id = row.get_object_id("_id").map_err(|_| DATA)?;
    let url = row
        .get_str("url")
        .map(String::from)
        .unwrap_or_else(|_| format!("/api/paper-files/{id}"));
    Ok(
        json!({"uploadId":id.to_hex(),"url":url,"sha256":text_field(row,"sha256")?,"pageCount":row.get_i64("pageCount").map_err(|_|DATA)?}),
    )
}

// The caller has already authorized the exact root and checked its pins.
// verus-boundary 828e962fbcb5677fb2e253ad5fc5510ccd56e9d5299ebe1a27747d5642dea255 Retrieves a ready file descriptor for the authorized root from MongoDB.
pub(in crate::papers) async fn reader(
    a: &App,
    owner: &str,
    tree: &str,
    revision: i64,
) -> Result<Option<Value>> {
    if !a.paper_files.enabled || a.paper_trees_paused {
        return Ok(None);
    }
    let mut filter = edition(owner, tree, revision);
    filter.insert("status", "ready");
    let row = records(a)
        .await?
        .find_one(filter)
        .projection(doc! {"bytes":0})
        .await?;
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
// verus-boundary 4c9f104d70c31eef17f76c00999fead54e7704d0322b3da3d898b4f2a890c373 Authenticates the owner, validates upload and edition facts with pdf_upload and pdf_edition, then inserts or replays a durable request.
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
            .projection(doc! {"bytes":0})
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
// verus-boundary 7831b89c66db7aeb74b57f29e5807b90677d476f5b1c135699786b84f39564c9 Retrieves the authenticated owner's transfer record and rechecks the published edition before returning a URL.
pub(crate) async fn receipt(
    State(a): State<App>,
    h: HeaderMap,
    Path((tree, key)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let (issuer, sub, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let row = records(&a)
        .await?
        .find_one(doc! {"owner":account_key(&issuer,&sub),"treeId":tree,"requestId":key})
        .projection(doc! {"bytes":0})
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
    responses((status=200,description="Author's verified PDF receipt."),(status=400,description="Unreadable PDF."),(status=413,description="PDF exceeds 12 MiB.")))]
// verus-boundary 76a3c4f97963abbd4924ef7adb4a629d9dd4f9a6bd94b91339e78b79c28e0a86 Accepts bounded browser bytes, runs the PDF parser and reconciles the conditional storage update with current authorization.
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
    let row = c
        .find_one(filter.clone())
        .projection(doc! {"bytes":0})
        .await?
        .ok_or(MISSING)?;
    check_public(&a, &row).await?;
    let size = row.get_i64("size").map_err(|_| DATA)?;
    let sha = text_field(&row, "sha256")?.to_owned();
    let bytes = to_bytes(body, LIMIT).await.map_err(|_| TOO_BIG)?;
    let raw = bytes.clone();
    let pages = tokio::task::spawn_blocking(move || inspect(&raw, size, &sha))
        .await
        .map_err(|_| INVALID)??;
    if text_field(&row, "status")? == "ready" {
        return response(&row);
    }
    let mut update = doc! {"status":"ready","pageCount":pages};
    if let Some(storage) = &a.paper_files.cdn {
        let mut claim = filter.clone();
        claim.insert("status", "pending");
        let first = c
            .update_one(claim, doc! {"$set":{"status":"transferring"}})
            .await?
            .matched_count
            == 1;
        check_public(&a, &row).await?;
        if c.find_one(filter.clone()).await?.is_none() {
            return Err(MISSING);
        }
        let url = storage.write(&a.http, id, bytes, first).await?;
        update.insert("url", url);
    } else {
        update.insert(
            "bytes",
            Binary {
                subtype: BinarySubtype::Generic,
                bytes: bytes.to_vec(),
            },
        );
    }
    let saved = c
        .find_one_and_update(filter, doc! {"$set":update})
        .projection(doc! {"bytes":0})
        .return_document(ReturnDocument::After)
        .await?;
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

#[utoipa::path(get,path="/api/paper-files/{upload}",operation_id="downloadPaperPdf",
    params(("upload"=String,Path)),responses((status=200,description="Readable fixed PDF."),(status=404,description="Not publicly available.")))]
// verus-boundary b5716976fa70711955a04a89d3441c26dbe6c7ec2a52af365234a32fd6166eda Confirms the active grant and emits the saved BSON binary as a noncacheable PDF response.
pub(crate) async fn download(State(a): State<App>, Path(upload): Path<String>) -> Result<Response> {
    let c = records(&a).await?;
    let filter = doc! {"_id":parse_id(&upload)?,"active":true,"status":"ready","cdn":false};
    let row = c
        .find_one(filter.clone())
        .projection(doc! {"bytes":0})
        .await?
        .ok_or(MISSING)?;
    check_public(&a, &row).await?;
    let mut file = c
        .find_one(filter)
        .projection(doc! {"bytes":1})
        .await?
        .ok_or(MISSING)?;
    let Some(mongodb::bson::Bson::Binary(data)) = file.remove("bytes") else {
        return Err(DATA);
    };
    Ok((
        [
            ("content-type", "application/pdf"),
            ("cache-control", "private, no-store"),
            ("x-content-type-options", "nosniff"),
            ("content-disposition", "inline; filename=paper.pdf"),
        ],
        data.bytes,
    )
        .into_response())
}

// verus-boundary 62b2efea8d5c49332c0197a5053a7b60a47bc281b0e4a2dab72a99bf4cd0ebde Disables an attachment in MongoDB and records deletion status for remote objects.
async fn remove(a: &App, row: &Document) -> Result<Json<Value>> {
    let c = records(a).await?;
    let id = row.get_object_id("_id").map_err(|_| DATA)?;
    let cdn = row.get_bool("cdn").map_err(|_| DATA)?;
    let withdrawn=c.find_one_and_update(doc!{"_id":id},
        doc!{"$set":{"active":false,"status":"withdrawn","deletePending":cdn},"$unset":{"bytes":"","url":""}})
        .return_document(ReturnDocument::After).await?.ok_or(MISSING)?;
    if cdn {
        a.paper_files
            .cdn
            .as_ref()
            .ok_or(UNAVAILABLE)?
            .delete(&a.http, id)
            .await?;
        c.update_one(doc! {"_id":id}, doc! {"$set":{"deletePending":false}})
            .await?;
    }
    response(&withdrawn)
}

#[utoipa::path(post,path="/api/v1/account/paper-trees/{id}/pdf/{upload}/withdraw",operation_id="withdrawPaperPdf",
    params(("id"=String,Path),("upload"=String,Path)),security(("BrowserSession"=[]),("NyxIDProxy"=[])),
    responses((status=200,description="Unlinked PDF. Already downloaded copies may persist.")))]
// verus-boundary 2d421846916dc26722ac5a5733552b0e0b0710c5abf1e277e10f83454432c814 Authenticates the writer, resolves the owned file row and dispatches deletion.
pub(crate) async fn withdraw(
    State(a): State<App>,
    h: HeaderMap,
    Path((tree, upload)): Path<(String, String)>,
) -> Result<Json<Value>> {
    let (issuer, sub, _) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let row = records(&a)
        .await?
        .find_one(doc! {"_id":parse_id(&upload)?,"owner":account_key(&issuer,&sub),"treeId":tree})
        .projection(doc! {"bytes":0})
        .await?
        .ok_or(MISSING)?;
    remove(&a, &row).await
}

// verus-boundary 0764394c59773ab7a83f8347a82ff679963915d94e27811afc9fcdb13459b6fe Enumerates active or unfinished attachments for one withdrawn root in MongoDB and completes deletion.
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
        .projection(doc! {"bytes":0})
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
        assert!(policy::pdf_upload(LIMIT as u64, 1, true, true));
        assert!(!policy::pdf_upload(LIMIT as u64 + 1, 1, true, true));
        assert!(!policy::pdf_upload(0, 1, true, true));
        assert!(!policy::pdf_upload(1234, 1, false, true));
        assert!(!policy::pdf_edition(true, true, true, false));
        assert!(!policy::pdf_edition(false, true, true, true));
        assert!(!policy::pdf_edition(true, false, true, true));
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
        let bytes = one_page();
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
        let ready = send("author", bytes.clone()).await.unwrap().0;
        assert_eq!(ready["pdf"]["pageCount"], 1);
        assert_eq!(register().await.unwrap().0, ready);
        let result = receipt(State(a.clone()), h(), Path((tree.clone(), req.clone())))
            .await
            .unwrap()
            .0;
        assert_eq!(result, ready);
        let read = || download(State(a.clone()), Path(upload.clone()));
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
        assert_eq!(register().await.unwrap().0["status"], "withdrawn");
        assert!(reader(&a, &owner, &tree, 1).await.unwrap().is_none());
        db.drop().await.unwrap();
    }
}
