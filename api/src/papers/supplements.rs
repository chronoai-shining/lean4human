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

const SEARCH: &str = "paper_supplement_search_v1";
const UNAVAILABLE: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "paper_supplement_index_unavailable",
);

use mongodb::options::Hint;
use unicode_normalization::UnicodeNormalization;

// verus-boundary ecba19756d9ecb3c68308f2c6dcd4b3297b85f425b1a1288ac737814a028f1dc Normalizes Unicode NFC, whitespace and lowercase for both writes and search terms.
pub(super) fn folded(raw: &str) -> String {
    raw.nfc()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

// verus-boundary 0b145cfddca8cd40ad92a126b304a802e6efec55e1ffe8e3910d6112ea047f3f Declares the MongoDB compound index for readiness, field buckets and covered work IDs.
fn search_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! {"searchVersion":1,"search.keys":1,"_id":1})
        .options(IndexOptions::builder().name(SEARCH.to_owned()).build())
        .build()
}

// Six disjoint sets of 16,384 buckets stay below MongoDB's default
// 100,000 index keys per document. Hits are always rechecked by discovery.
#[derive(Clone, Copy)]
enum Field {
    Title,
    Author,
    Abstract,
    Other,
    Citation,
    Exact,
}

// verus-boundary 6869396cb3d8fc29eee4542e43e9be007a75d60168e5f1d1c34bea435c7b4585 Hashes a UTF-8 fragment with SHA-256 and applies the bounded bucket rule.
fn key(field: Field, text: &str) -> i32 {
    let hash = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    policy::bucket(
        field as u8,
        u16::from_be_bytes([hash.as_ref()[0], hash.as_ref()[1]]),
    )
}

// Unicode scalar windows preserve literal substrings, including one-letter
// searches. Only one indexed equality per field is needed for a candidate.
// verus-boundary 795a1f909ae03b5e716e2e09f63d0878bcc43c7700d89aee1d1dbc69a0f4e574 Encodes Unicode scalar windows in the verified per-field bucket range.
fn grams(field: Field, raw: &str, keys: &mut HashSet<i32>) {
    let s = folded(raw);
    for (offset, _) in s.char_indices() {
        let mut end = offset;
        for c in s[offset..].chars().take(3) {
            end += c.len_utf8();
            keys.insert(key(field, &s[offset..end]));
        }
    }
}

// verus-boundary b211bcdada965209543305b91a1518afe023f44d9ad963f705bc7f14501e560e Serializes each active source's searchable metadata and canonical identifiers as deduplicated MongoDB bucket keys.
fn postings(slot: &str, record: &Record) -> Document {
    use Field::*;
    let mut keys = HashSet::new();
    if let Some(m) = record
        .receipt
        .metadata
        .as_ref()
        .filter(|_| !record.receipt.withdrawn)
    {
        if let Some(s) = &m.title {
            grams(Title, s, &mut keys);
        }
        if let Some(s) = &m.summary {
            grams(Abstract, s, &mut keys);
        }
        for a in &m.authors {
            grams(Author, &a.name, &mut keys);
            if let Some(id) = &a.orcid {
                keys.insert(key(Exact, id));
            }
        }
        if let Some(s) = &m.journal {
            grams(Other, s, &mut keys);
        }
        for group in [&m.categories, &m.subjects, &m.objects, &m.methods, &m.msc] {
            for s in group {
                grams(Other, s, &mut keys);
            }
        }
        if let Some(s) = &m.doi {
            grams(Other, s, &mut keys);
            if let Some(id) = work_sources::search_key(s) {
                keys.insert(key(Exact, &id));
            }
        }
        for r in &m.references {
            grams(Citation, &r.citation, &mut keys);
            if let Some(url) = &r.url {
                grams(Other, url, &mut keys);
                if let Some(id) = work_sources::search_key(url) {
                    keys.insert(key(Exact, &id));
                }
            }
        }
    }
    let mut keys: Vec<_> = keys.into_iter().collect();
    keys.sort_unstable();
    doc! {"slot":slot,"keys":keys}
}

// verus-boundary 1dd96ad6796adcf51c383f9b0995de7f715687c3c5c53870738aa2139f840c75 Checks the live index definition and readiness and forces a named MongoDB index lookup projecting work IDs only.
async fn indexed(app: &App, keys: Vec<i32>) -> Result<Vec<String>> {
    let c = app.store.durable_collection(WORKS);
    let hint = Hint::Name(SEARCH.into());
    // A missing collection can silently return EOF even with a bad hint.
    let mut indexes = c.list_indexes().await.map_err(|_| UNAVAILABLE)?;
    let mut found = false;
    while let Some(idx) = indexes.try_next().await.map_err(|_| UNAVAILABLE)? {
        if idx.options.as_ref().and_then(|v| v.name.as_deref()) == Some(SEARCH)
            && idx.keys == search_index().keys
            && idx
                .options
                .as_ref()
                .is_some_and(|o| o.partial_filter_expression.is_none() && o.sparse != Some(true))
        {
            found = true;
            break;
        }
    }
    if !found
        || c.find_one(doc! {"searchVersion":null})
            .hint(hint.clone())
            .projection(doc! {"_id":1})
            .await
            .map_err(|_| UNAVAILABLE)?
            .is_some()
    {
        return Err(UNAVAILABLE);
    }
    let mut cursor = c
        .find(doc! {"searchVersion":1,"search.keys":{"$in":keys}})
        .hint(hint)
        .projection(doc! {"_id":1})
        .max_time(std::time::Duration::from_secs(15))
        .await
        .map_err(|_| UNAVAILABLE)?;
    let mut ids = Vec::new();
    while let Some(row) = cursor.try_next().await.map_err(|_| UNAVAILABLE)? {
        ids.push(row.get_str("_id").map_err(|_| DATA)?.to_owned());
    }
    Ok(ids)
}

// verus-boundary 81f4a6827f455f053c13f834bc97df2839f4105338ed0c94429807c2fd38605d Decodes a nonempty UTF-8 suffix of at most three Unicode scalars for the matching window index.
fn fragment(term: &str) -> Result<&str> {
    let start = term.char_indices().rev().nth(2).map_or(0, |(n, _)| n);
    if term.is_empty() {
        return Err(INVALID);
    }
    Ok(&term[start..])
}

// verus-boundary 535a55ef1819c64e0720ac48b7f610c369b3fb6293aa86941399fd029b7ce7e1 Translates discovery field names and the folded phrase into indexed MongoDB key probes.
pub(super) async fn text_candidates(app: &App, field: &str, term: &str) -> Result<Vec<String>> {
    use Field::*;
    let fields: &[Field] = match field {
        "q" => &[Title, Author, Abstract, Other, Citation],
        "title" => &[Title],
        "author" => &[Author],
        "abstract" => &[Abstract],
        "authorId" => &[Exact],
        _ => return Err(INVALID),
    };
    let needle = if field == "authorId" {
        term
    } else {
        fragment(term)?
    };
    indexed(app, fields.iter().map(|&f| key(f, needle)).collect()).await
}

// verus-boundary b7c0f17d1f3cd07e8291c0b84164cc37ae85a6267f88faa3313c87e92d88ce46 Encodes canonical identifiers and literal citation fragments for the indexed candidate query.
pub(super) async fn identifier_candidates(app: &App, raw: &str) -> Result<Vec<String>> {
    let mut keys = vec![key(Field::Citation, fragment(raw)?)];
    if let Some(id) = work_sources::search_key(raw) {
        keys.push(key(Field::Exact, &id));
    }
    indexed(app, keys).await
}

// Non-text facets alone require a bounded page of all supplement IDs.
// verus-boundary 2facb5a83d164e6ef351f7d9565c29b0e261f8bec353f822693c6aab10f3c61c Walks a bounded page of MongoDB primary keys for non-text facets only.
pub(super) async fn search_keys(app: &App, limit: i64) -> Result<Vec<String>> {
    let mut cursor = app
        .store
        .durable_collection(WORKS)
        .find(doc! {})
        .hint(Hint::Name("_id_".into()))
        .sort(doc! {"_id":1})
        .projection(doc! {"_id":1})
        .limit(limit)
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

// Check *before* materializing an oversized intermediate BSON document.
// Reserve space for the slot path, request key, registration and array keys.
// verus-boundary 88a98aa9536b970c8201d268cd1f77b3e3b90a01446997680143215e33d63fc1 Builds the BSON size condition before constructing an oversized MongoDB intermediate document.
fn bounded_search(value: Document, bytes: usize) -> Document {
    doc! {"$cond":[{"$lte":[{"$bsonSize":"$$ROOT"},16_777_216_i64-4096-bytes as i64]},value,[]]}
}

// verus-boundary 6b848778a763a98403fdac371da7381bc1649eb0ae3c47e90d3e852fc0d060a9 Encodes index completeness against the number of stored source heads in the atomic MongoDB pipeline.
fn finish_search() -> Document {
    doc! {"$set":{"searchVersion":{"$cond":[
    {"$eq":[{"$size":"$search"},{"$size":{"$objectToArray":"$heads"}}]},1,"$$REMOVE"]}}}
}

// verus-boundary 85adccee60169580eda86c0ebf1e74448b23994c031a0fec344dd2af19b23611 Encodes one receipt and its derived metadata keys in the same MongoDB update, preserving unrelated slots.
fn save_head(slot: &str, record: &Record, mut set: Document) -> Result<Vec<Document>> {
    let head = serialize_to_document(record).map_err(|_| DATA)?;
    let index = postings(slot, record);
    let bytes = mongodb::bson::serialize_to_vec(&head)
        .map_err(|_| DATA)?
        .len()
        + mongodb::bson::serialize_to_vec(&index)
            .map_err(|_| DATA)?
            .len();
    set.insert(format!("heads.{slot}"), doc! {"$literal":head});
    set.insert(
        "requests",
        doc! {"$concatArrays":[{"$ifNull":["$requests",[]]},[&record.key]]},
    );
    set.insert("search",bounded_search(doc!{"$concatArrays":[
        {"$filter":{"input":{"$ifNull":["$search",[]]},"as":"s","cond":{"$ne":["$$s.slot",slot]}}},
        {"$literal":[index]}
    ]},bytes));
    Ok(vec![doc! {"$set":set}, finish_search()])
}

// Only the independent discovery initializer may backfill old records.
// The append-only requests array detects every intervening supplement write.
// verus-boundary f4dca4141cc25004d9ffeca3c5e94d3088db40af15f5db05b3ae9e6e78778090 Creates the discovery index and conditionally backfills missing MongoDB rows guarded by their immutable requests.
pub(super) async fn prepare_search(app: &App) -> Result<()> {
    let c = app.store.durable_collection(WORKS);
    c.create_index(search_index())
        .await
        .map_err(|_| UNAVAILABLE)?;
    let mut cursor = c
        .find(doc! {"searchVersion":null})
        .hint(Hint::Name(SEARCH.into()))
        .projection(doc! {"heads":1,"requests":1})
        .batch_size(32)
        .await?;
    while let Some(row) = cursor.try_next().await? {
        let mut search = Vec::new();
        let mut bytes = 0;
        for (slot, head) in row.get_document("heads").map_err(|_| DATA)? {
            let record: Record = deserialize_from_document(head.as_document().ok_or(DATA)?.clone())
                .map_err(|_| DATA)?;
            let entry = postings(slot, &record);
            bytes += mongodb::bson::serialize_to_vec(&entry)
                .map_err(|_| DATA)?
                .len()
                + 12;
            if bytes > 16_000_000 {
                return Err(UNAVAILABLE);
            }
            search.push(entry);
        }
        let id = row.get_str("_id").map_err(|_| DATA)?;
        let requests = row.get_array("requests").map_err(|_| DATA)?;
        c.update_one(
            doc! {"_id":id,"searchVersion":null,"requests":requests},
            vec![
                doc! {"$set":{"search":bounded_search(doc!{"$literal":search},bytes)}},
                finish_search(),
            ],
        )
        .await?;
    }
    if c.find_one(doc! {"searchVersion":null})
        .hint(Hint::Name(SEARCH.into()))
        .projection(doc! {"_id":1})
        .await?
        .is_some()
    {
        return Err(UNAVAILABLE);
    }
    Ok(())
}

// verus-boundary 36afc50835071776c208002c4ef660dab707e636d0835c0c669ac383d3bc4151 Creates MongoDB registration, request uniqueness and supplement search indexes on the write path.
async fn prepare(a: &App) -> Result<Collection<Document>> {
    let c = a.store.durable_collection(WORKS);
    c.create_indexes([
        search_index(),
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
// verus-boundary 5e912b1810a7533fd3621ef4bed9af73e4c19736f310c3405a3cfb16df0af9e7 Authenticates the writer and translates operation, next_version and registration into one conditional MongoDB head and search update.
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
    let mut set = Document::new();
    if live || clear {
        filter.insert("doi", existing);
        filter.insert("registrant", row.get_str("registrant").ok());
    }
    if clear {
        set.insert("doi", "$$REMOVE");
        set.insert("registrant", "$$REMOVE");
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
    let update = save_head(&target.slot, &record, set)?;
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
            let update = save_head(&target.slot, &record, Document::new())?;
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

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn paper_supplement_large_document_keeps_the_receipt_if_index_data_will_not_fit() {
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let c = prepare(&app).await.unwrap();
        let mut text: String = (0..21845)
            .map(|n| char::from_u32(0x4e00 + n).unwrap())
            .collect();
        text.push('x');
        assert_eq!(text.len(), 65536);
        let metadata: PaperMetadata = serde_json::from_value(json!({"abstract":text})).unwrap();
        let receipt = SupplementReceipt {
            request_id: uuid::Uuid::new_v4().to_string(),
            version: 1,
            work_id: "big".to_owned(),
            round_id: Some(ObjectId::new().to_hex()),
            source_sha256: Some("a".repeat(64)),
            tree_id: None,
            revision: None,
            metadata: Some(metadata),
            withdrawn: false,
            doi_registered: false,
        };
        let record = Record {
            owner: "writer".to_owned(),
            key: "test-request".to_owned(),
            digest: "original".to_owned(),
            receipt,
        };
        let keys = postings("slot", &record).get_array("keys").unwrap().len();
        assert!(keys > 0 && keys <= 16384);
        eprintln!("supplement max abstract 65536 bytes: {keys} distinct keys");
        c.insert_one(doc! {"_id":"big","payload":"x".repeat(16_777_216-80_000)})
            .await
            .unwrap();
        c.update_one(
            doc! {"_id":"big"},
            save_head("slot", &record, Document::new()).unwrap(),
        )
        .await
        .unwrap();
        let head = c
            .find_one(doc! {"_id":"big"})
            .projection(doc! {"heads.slot.key":1,"searchVersion":1})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            head.get_document("heads")
                .unwrap()
                .get_document("slot")
                .unwrap()
                .get_str("key")
                .unwrap(),
            "test-request"
        );
        assert!(!head.contains_key("searchVersion"));
        assert_eq!(
            text_candidates(&app, "abstract", "a").await.unwrap_err().1,
            UNAVAILABLE.1
        );
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn paper_supplement_search_uses_index_and_migrates_original_receipts() {
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let h = browser(&app, "writer", None);
        let owner = account_key("https://issuer.test", "writer");
        let round = ObjectId::new();
        let path = "/api/v1/account/paper-supplements";
        let sha = "a".repeat(64);
        let id = "selected";
        db.collection::<Document>("papers")
            .insert_one(doc! {"_id":round,"owner":&owner,
            "sourceSha256":&sha,"status":"pending","workSource":{"id":id}})
            .await
            .unwrap();
        let mut input = json!({"requestId":uuid::Uuid::new_v4().to_string(),"expectedVersion":0,
            "roundId":round.to_hex(),"sourceSha256":sha,"metadata":{"title":"$Éva  数论",
            "authors":[{"name":"Éva Kovač","orcid":"0000-0002-1825-0097"}],"abstract":"Open  problems",
            "doi":"10.1234/Novel","methods":["induction"],"references":[{"citation":"See 10.1234/Intro",
            "url":"https://arxiv.org/abs/2506.10796v2"}]}});
        let saved = expect(&app, Method::POST, path, &h, input.clone(), 200).await;
        let c = app.store.durable_collection(WORKS);
        let stored = c.find_one(doc! {"_id":id}).await.unwrap().unwrap();
        let keys = stored.get_array("search").unwrap()[0]
            .as_document()
            .unwrap()
            .get_array("keys")
            .unwrap()
            .len();
        assert!(keys > 0 && keys < 500);
        eprintln!("supplement mixed bibliography: {keys} distinct keys");
        assert_eq!(stored.get_i32("searchVersion").unwrap(), 1);
        c.update_one(
            doc! {"_id":id},
            doc! {"$unset":{"search":"","searchVersion":""}},
        )
        .await
        .unwrap();
        assert_eq!(
            text_candidates(&app, "title", "数论").await.unwrap_err().1,
            UNAVAILABLE.1
        );
        prepare_search(&app).await.unwrap();
        assert_eq!(
            saved,
            expect(&app, Method::POST, path, &h, input.clone(), 200).await
        );
        let updated = c.find_one(doc! {"_id":id}).await.unwrap().unwrap();
        for field in ["heads", "requests", "doi", "registrant"] {
            assert_eq!(stored.get(field), updated.get(field));
        }
        c.insert_many((0..150).map(|i| {
            doc! {"_id":format!("other-{i}"),"requests":[format!("r-{i}")],
            "searchVersion":1,"search":[{"slot":"other","keys":[key(Field::Title,"zzz")]}]}
        }))
        .await
        .unwrap();
        for (field, raw) in [
            ("title", "Éva  数论"),
            ("title", "数"),
            ("author", "Kovač"),
            ("abstract", "EN Prob"),
            ("q", "INDUCTION"),
            ("q", "10.1234/Intro"),
            ("authorId", "0000-0002-1825-0097"),
        ] {
            assert_eq!(
                text_candidates(&app, field, &folded(raw)).await.unwrap(),
                [id],
                "{field}"
            );
        }
        for needle in ["10.1234/novel", "10.1234/intro", "2506.10796"] {
            assert_eq!(identifier_candidates(&app, needle).await.unwrap(), [id]);
        }
        let plan = db
            .run_command(doc! {"explain":{"find":WORKS,"filter":{"searchVersion":1,
            "search.keys":{"$in":[key(Field::Title,"数论")]}},"projection":{"_id":1},"hint":SEARCH},
            "verbosity":"executionStats"})
            .await
            .unwrap();
        let stats = plan.get_document("executionStats").unwrap();
        assert!(stats.to_string().contains("IXSCAN"), "{stats}");
        assert_eq!(stats.get_i32("nReturned").unwrap(), 1);
        assert_eq!(stats.get_i32("totalKeysExamined").unwrap(), 1);
        assert_eq!(stats.get_i32("totalDocsExamined").unwrap(), 0);
        input["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        input["expectedVersion"] = json!(1);
        input["metadata"] = json!({"title":"Fresh"});
        expect(&app, Method::POST, path, &h, input.clone(), 200).await;
        assert!(text_candidates(&app, "title", "数论")
            .await
            .unwrap()
            .is_empty());
        assert_eq!(text_candidates(&app, "title", "fresh").await.unwrap(), [id]);
        input["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        input["expectedVersion"] = json!(2);
        input["metadata"] = Value::Null;
        input["withdraw"] = json!(true);
        expect(&app, Method::POST, path, &h, input, 200).await;
        assert!(text_candidates(&app, "title", "fresh")
            .await
            .unwrap()
            .is_empty());
        c.drop_index(SEARCH).await.unwrap();
        assert_eq!(
            text_candidates(&app, "title", "fresh").await.unwrap_err().1,
            UNAVAILABLE.1
        );
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn paper_supplement_search_rejects_an_unindexed_collection() {
        let (env, db) = mongo_fixture().await;
        let a = Application::new(defaults(), &env).await.unwrap();
        db.create_collection(WORKS).await.unwrap();
        let error = identifier_candidates(&a, "10.1234/missing")
            .await
            .unwrap_err();
        assert_eq!(error.0, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error.1, "paper_supplement_index_unavailable");
        db.drop().await.unwrap();
    }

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
