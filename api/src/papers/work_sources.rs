//! Bibliographic identities derived from the source writers' own documents.
use super::*;
use crate::publication_policy::paper_workflow::{
    arxiv_identifier, doi_identifier, rfc_identifier, work_identity, work_reference,
    work_source_tag, WorkSourceTag,
};
use bson::Bson;
use serde::de::value::{Error, StrDeserializer};

pub(crate) const WORK_SOURCES_RULE: i32 = 3;

// Boundary: parse a bibliographic URL before deriving any grouping key. Preserve
// ordinary article URLs exactly apart from fragment locators and URL serialization.
// verus-boundary 1f40736ca3fe9954e8920acfb1ebad445bafa0b221a33e7eb4a38da2129ffeb5 Parses source URLs and validates DOI, arXiv and RFC identifier components with their respective verified predicates.
pub(crate) fn identity(raw: &str, declared_work: bool) -> Option<String> {
    let mut url = url::Url::parse(raw.trim()).ok()?;
    safe_url(Some(raw.trim()))?;
    let host = url.host_str()?;
    let path = url.path().trim_start_matches('/');
    if matches!(host, "doi.org" | "dx.doi.org") {
        let (registry, suffix) = path.split_once('/')?;
        let digits = registry.strip_prefix("10.")?;
        if doi_identifier(
            digits.len(),
            digits.bytes().all(|b| b.is_ascii_digit()),
            !suffix.is_empty(),
        ) {
            return Some(format!("doi:{}", path.to_ascii_lowercase()));
        }
        return None;
    }
    if matches!(host, "arxiv.org" | "www.arxiv.org" | "export.arxiv.org") {
        let (format, raw_id) = path.split_once('/')?;
        if !matches!(format, "abs" | "pdf" | "html") {
            return None;
        }
        let id = raw_id.strip_suffix(".pdf").unwrap_or(raw_id);
        let base = id
            .rsplit_once('v')
            .filter(|(_, v)| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            .map_or(id, |(base, _)| base);
        let valid = if let Some((archive, number)) = base.split_once('/') {
            arxiv_identifier(
                true,
                archive.len(),
                number.len(),
                archive
                    .bytes()
                    .all(|b| b.is_ascii_alphabetic() || matches!(b, b'.' | b'-'))
                    && number.bytes().all(|b| b.is_ascii_digit()),
            )
        } else {
            base.split_once('.').is_some_and(|(date, n)| {
                arxiv_identifier(
                    false,
                    date.len(),
                    n.len(),
                    date.bytes().chain(n.bytes()).all(|b| b.is_ascii_digit()),
                )
            })
        };
        return valid.then(|| format!("arxiv:{}", base.to_ascii_lowercase()));
    }
    if matches!(
        host,
        "www.rfc-editor.org" | "rfc-editor.org" | "datatracker.ietf.org"
    ) {
        let path = url.path();
        let name = if let Some(name) = path.strip_prefix("/rfc/") {
            let stem = [".txt", ".html", ".pdf", ".json"]
                .into_iter()
                .find_map(|suffix| name.strip_suffix(suffix))
                .unwrap_or(name);
            Some(stem)
        } else {
            path.strip_prefix("/info/")
                .or_else(|| path.strip_prefix("/doc/html/"))
                .or_else(|| path.strip_prefix("/doc/"))
                .map(|name| name.strip_suffix('/').unwrap_or(name))
        };
        if let Some(name) = name.filter(|name| {
            name.get(..3)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("rfc"))
        }) {
            let digits = &name[3..];
            return rfc_identifier(
                digits.len(),
                digits.bytes().all(|b| b.is_ascii_digit()),
                !digits.starts_with('0'),
            )
            .then(|| format!("rfc:{digits}"));
        }
    }
    if !declared_work || path.is_empty() {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

/// Parse a pasted work identifier using the same grammar as publication writes.
// verus-boundary 9cce334490a06f13c7421a8aaf11a9c92e29f45e1ec4b380e11b0bdf10d701c4 Encodes a pasted DOI, arXiv or RFC citation as a URL and applies the source writers' identity parser and SHA-256 encoder.
pub(super) fn search_key(query: &str) -> Option<String> {
    let folded = query.to_ascii_lowercase();
    let url = if let Some(doi) = folded.strip_prefix("doi:") {
        format!("https://doi.org/{}", doi.trim())
    } else if folded.starts_with("10.") && folded.contains('/') {
        format!("https://doi.org/{folded}")
    } else if let Some(arxiv) = folded.strip_prefix("arxiv:") {
        format!("https://arxiv.org/abs/{}", arxiv.trim())
    } else if let Some(rfc) = folded.strip_prefix("rfc") {
        let digits = rfc.strip_prefix(':').unwrap_or(rfc).trim();
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        format!("https://www.rfc-editor.org/rfc/rfc{digits}")
    } else if query.starts_with("https://") || query.starts_with("http://") {
        query.to_owned()
    } else {
        format!("https://arxiv.org/abs/{folded}")
    };
    identity(&url, false).map(|key| auth::sha256(&key))
}

// verus-boundary d6e4f9bd5d4ad704a3fa71ffcb3672810863426f3436a7288970b3a109203c0e Parses an optional hyperlink and applies external_url to the URL parser’s scheme, host and credential fields.
fn safe_url(value: Option<&str>) -> Option<&str> {
    value.filter(|raw| {
        url::Url::parse(raw).is_ok_and(|url| {
            crate::catalog_policy::external_url(
                matches!(url.scheme(), "http" | "https"),
                url.host_str().is_some(),
                !url.username().is_empty(),
                url.password().is_some(),
            )
        })
    })
}

// A reference with an uncertain identity stays local to its public problem. The
// BSON projection adds the problem ID to these provisional keys when querying.
// verus-boundary d9bf1ea3f7d6741c93833ca053c2793f7f2579e1bab6cce4226ed2a296f7de1e Encodes the result of work_identity as a SHA-256 public lookup key and serializes the evidence URL.
fn key(raw: Option<&str>, declared: bool, fallback: &str) -> Document {
    let url = safe_url(raw);
    let stable = url.and_then(|s| identity(s, declared));
    let id = auth::sha256(work_identity(stable.as_deref(), fallback));
    doc! {"id":id, "confirmed":stable.is_some(), "citationKey":stable, "url":url}
}

// verus-boundary 0db70bf21863e1811fe596ec15279458be9f8c9110d2636a0f3aaa9625ae1c0d Extracts a stored round identity and formats a public title with the existing publication display policy.
pub(crate) fn round(row: &Document) -> Document {
    let identity = row
        .get_str("paperIdentity")
        .ok()
        .or_else(|| row.get_str("sourceUrl").ok());
    let id = row
        .get_object_id("_id")
        .ok()
        .map(|v| v.to_hex())
        .unwrap_or_default();
    let mut source = key(identity, true, &id);
    let title = row
        .get_str("title")
        .ok()
        .and_then(publishing::readable_plain)
        .or(identity.and_then(|raw| safe_url(Some(raw))))
        .unwrap_or(&id);
    source.insert("title", title);
    source
}

// verus-boundary 2f792641bd6e392b0a70c346c74db0218c0cf51fffc71001cbfd5db3a1543621 Decodes source tags, origin and role fields from MongoDB and serializes only references eligible under work_reference.
pub(crate) fn references(row: &Document) -> Vec<Document> {
    let has_work_tag = row
        .get_array("tags")
        .into_iter()
        .flatten()
        .filter_map(Bson::as_document)
        .any(|tag| {
            work_source_tag(
                tag.get_str("category").ok() == Some("source"),
                tag.get_str("key").ok().and_then(|key| {
                    WorkSourceTag::deserialize(StrDeserializer::<Error>::new(key)).ok()
                }),
            )
        });
    row.get_array("references")
        .into_iter()
        .flatten()
        .filter_map(Bson::as_document)
        .enumerate()
        .filter_map(|(index, reference)| {
            let role = reference.get_str("role").unwrap_or("");
            let raw = reference.get_str("url").ok();
            let known_work = raw.and_then(|v| identity(v, false)).is_some();
            if !work_reference(
                has_work_tag || known_work,
                reference.get_document("origin").is_ok(),
                matches!(role, "original-conjecture" | "open-as-of"),
                matches!(role, "prior-solution" | "written-proof"),
            ) {
                return None;
            }
            let citation = reference.get_str("citation").unwrap_or("");
            let mut source = key(raw, false, &json!([citation, raw]).to_string());
            source.insert("ref", index as i32);
            Some(source)
        })
        .collect()
}

// verus-boundary b403da05ff96ca90170136e554350389dbeaf7384d48bfbf799b8f35ad7eacea Stores the derived references and their projection rule together in the publication document.
pub(crate) fn write_problem_sources(row: &mut Document) {
    row.insert("workSources", references(row));
    row.insert("workSourcesRule", WORK_SOURCES_RULE);
}

// Raw update batches also work on MongoDB 7 (client bulk_write requires 8).
// A successful command may contain writeErrors or a writeConcernError.
// verus-boundary a434087d90a502636c482b329aeff8d3a67525193f72ee7b7781512f16f8baee Executes a journaled majority MongoDB bulk update and checks every write and acknowledgement diagnostic.
async fn commit_batch(
    db: &mongodb::Database,
    collection: &str,
    writes: Vec<Document>,
) -> Result<bool> {
    let expected = writes.len();
    let reply = db
        .run_command(doc! {"update":collection,"updates":writes,"ordered":false,
        "writeConcern":{"w":"majority","j":true}})
        .await?;
    if reply
        .get_array("writeErrors")
        .is_ok_and(|errors| !errors.is_empty())
        || reply.contains_key("writeConcernError")
    {
        return Err(DATA);
    }
    Ok(reply.get_i32("n").map_err(|_| DATA)? as usize == expected)
}

/// Used by first reads to fill missing keys and by the existing repair CLI to
/// re-evaluate every source after older writers leave during a rolling release.
// verus-boundary aa0cc04e419aeb6aeaafce68c21fb2d907b9acbe2f8f8a2d6748fea89f92999e Scans the two MongoDB source collections and rewrites derived identities in bounded BSON batches under observed input guards.
pub(crate) async fn reconcile(
    store: &store::Store,
    all: bool,
    problem_id: Option<&str>,
) -> Result<()> {
    for (name, field, inputs) in [
        (
            "papers",
            "workSource",
            &["paperIdentity", "sourceUrl", "title"][..],
        ),
        ("proofProblems", "workSources", &["references", "tags"][..]),
    ] {
        if problem_id.is_some() && name == "papers" {
            continue;
        }
        let rows = store.durable_collection(name);
        let problem = name == "proofProblems";
        let mut projection = doc! {"_id":1,"revision":1,field:1};
        if problem {
            projection.insert("workSourcesRule", 1);
        }
        for input in inputs {
            projection.insert(*input, 1);
        }
        let mut selection = if all {
            doc! {}
        } else if problem {
            doc! {"$or":[{field:{"$exists":false}}, {"workSourcesRule":{"$ne":WORK_SOURCES_RULE}}]}
        } else {
            doc! {field:{"$exists":false}}
        };
        if let Some(id) = problem_id {
            selection.insert("problemId", id);
        }
        for attempt in 0..2 {
            let mut clean = true;
            let mut writes = Vec::new();
            let mut batch_bytes = 0;
            let mut cursor = rows
                .find(selection.clone())
                .projection(projection.clone())
                .sort(doc! {"_id":1})
                .await?;
            while let Some(row) = cursor.try_next().await? {
                let derived = if name == "papers" {
                    Bson::Document(round(&row))
                } else {
                    Bson::from(references(&row))
                };
                if row.get(field) == Some(&derived)
                    && (!problem || row.get_i32("workSourcesRule").ok() == Some(WORK_SOURCES_RULE))
                {
                    continue;
                }
                let mut guard = doc! {"_id":row.get("_id").ok_or(DATA)?};
                // New publication writers advance revision for bibliographic edits.
                // Older imported rows without a revision bind the actual inputs.
                if let Some(revision) = row.get("revision") {
                    guard.insert("revision", revision);
                } else {
                    for key in inputs {
                        guard.insert(
                            *key,
                            row.get(*key)
                                .map_or_else(|| doc! {"$exists":false}, |v| doc! {"$eq":v}),
                        );
                    }
                }
                let mut fields = doc! {field:derived};
                if problem {
                    fields.insert("workSourcesRule", WORK_SOURCES_RULE);
                }
                let update = doc! {"q":guard,"u":{"$set":fields}};
                let bytes = bson::serialize_to_vec(&update).map_err(|_| DATA)?.len();
                if !writes.is_empty()
                    && (writes.len() >= 128 || batch_bytes + bytes > 8 * 1024 * 1024)
                {
                    clean &= commit_batch(&store.db, name, std::mem::take(&mut writes)).await?;
                    batch_bytes = 0;
                }
                batch_bytes += bytes;
                writes.push(update);
            }
            if !writes.is_empty() {
                clean &= commit_batch(&store.db, name, writes).await?;
            }
            if clean {
                break;
            }
            if attempt == 1 {
                return Err(DATA);
            }
        }
    }
    Ok(())
}

// verus-boundary 44c02eafe6f575bd35753e724b1023d39ef52f906ddb69d79be3769329530812 Creates MongoDB query indexes, reconciles missing and outdated sources and selects a read concern supported by the server topology.
pub(crate) async fn prepare(app: &App) -> Result<mongodb::options::ReadConcern> {
    let concern = app
        .store
        .work_sources_prepared
        .get_or_try_init(|| async {
            let problems = app.public_problems.evidence_collection(&app.store).await?;
            let papers = collection(app).await?;
            for (rows, field) in [(problems, "workSources.id"), (papers, "workSource.id")] {
                rows.create_index(IndexModel::builder().keys(doc! {field:1}).build())
                    .await?;
            }
            reconcile(&app.store, false, None).await?;
            let hello = app.store.db.run_command(doc! {"hello":1}).await?;
            let snapshot =
                hello.contains_key("setName") || hello.get_str("msg").ok() == Some("isdbgrid");
            Ok::<_, ApiError>(if snapshot {
                mongodb::options::ReadConcern::snapshot()
            } else {
                mongodb::options::ReadConcern::majority()
            })
        })
        .await?;
    Ok(concern.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_resolvers_and_shorthand_share_a_canonical_work_key() {
        let key = "oK2TXl_y4PifhbfQgTjCeB1wpyyluWF13HBZpWI6Iv4";
        for url in [
            "https://rfc-editor.org/rfc/rfc9000.txt",
            "https://www.rfc-editor.org/rfc/RfC9000.html#section-1",
            "https://www.rfc-editor.org/rfc/rfc9000.pdf",
            "https://www.rfc-editor.org/rfc/rfc9000.json",
            "https://www.rfc-editor.org/info/RFC9000/",
            "https://datatracker.ietf.org/doc/html/rfc9000",
            "https://datatracker.ietf.org/doc/rfc9000/",
        ] {
            assert_eq!(identity(url, false).as_deref(), Some("rfc:9000"), "{url}");
            assert_eq!(search_key(url).as_deref(), Some(key), "{url}");
        }
        for query in ["RFC 9000", "rfc:9000", "rFc9000", "rfc: 9000"] {
            assert_eq!(search_key(query).as_deref(), Some(key), "{query}");
        }
        assert!(search_key("RFC 1").is_some());
        assert!(search_key("RFC 999999").is_some());
        for number in [
            "",
            "0",
            "09000",
            "1234567",
            "9abc",
            "９０００",
            "9000/1",
            "9000.txt.txt",
        ] {
            let url = format!("https://rfc-editor.org/rfc/rfc{number}");
            assert_eq!(identity(&url, true), None, "{url}");
            assert_eq!(search_key(&format!("RFC {number}")), None, "{number}");
        }
        for query in ["rfc9000.txt", "rfc9000?x=1", "rfc9000#section-1"] {
            assert_eq!(search_key(query), None, "{query}");
        }
        for url in [
            "https://rfc-editor.org.example/rfc/rfc9000",
            "https://example.org/rfc/rfc9000",
            "https://user@rfc-editor.org/rfc/rfc9000",
            "https://datatracker.ietf.org/doc/draft-ietf-quic-transport/",
            "https://datatracker.ietf.org/doc/HTML/rfc9000",
        ] {
            assert_eq!(identity(url, false), None, "{url}");
        }
        let draft = "https://datatracker.ietf.org/doc/draft-ietf-quic-transport/";
        assert_eq!(identity(draft, true).as_deref(), Some(draft));
    }

    #[test]
    fn doi_and_arxiv_keep_their_published_sha256_work_keys() {
        for (canonical, digest, queries) in [
            (
                "doi:10.1234/mixed.case",
                "FrTCGBdM7N5O0buuV9TzSNjeExY6rt8VwGTmICelk1w",
                [
                    "https://dx.doi.org/10.1234/Mixed.Case#section",
                    "doi:10.1234/Mixed.Case",
                    "10.1234/MIXED.CASE",
                ],
            ),
            (
                "arxiv:2611.37813",
                "cFUo5HBxxfPVGUu0VgVuCzDN0qu6GCOHejbWy4_2NCU",
                [
                    "https://export.arxiv.org/pdf/2611.37813v3.pdf#page=16",
                    "arXiv:2611.37813v1",
                    "2611.37813",
                ],
            ),
            (
                "arxiv:math.gt/0309136",
                "xeB7Ws2OcdRzj-YquxZzhiIy9m1u8Tp9LK6s7Hilsh8",
                [
                    "https://arxiv.org/abs/math.GT/0309136v2",
                    "arxiv:math.GT/0309136",
                    "math.GT/0309136",
                ],
            ),
        ] {
            assert_eq!(identity(queries[0], false).as_deref(), Some(canonical));
            for query in queries {
                assert_eq!(search_key(query).as_deref(), Some(digest), "{query}");
            }
        }
    }

    #[test]
    fn work_sources_require_an_origin_or_source_role_and_exclude_solutions() {
        let mut row = doc! {"references":[
            {"citation":"Specification", "url":"https://example.org/spec", "origin":{}},
            {"url":"https://doi.org/10.1234/Example", "role":"open-as-of"},
            {"url":"https://arxiv.org/abs/2611.37813", "role":"original-conjecture"},
            {"url":"https://www.rfc-editor.org/rfc/rfc9000", "origin":{}},
            {"url":"https://www.rfc-editor.org/rfc/rfc793", "role":"prior-solution", "origin":{}},
            {"url":"https://www.rfc-editor.org/rfc/rfc8446", "role":"written-proof", "origin":{}},
            {"url":"https://www.rfc-editor.org/rfc/rfc9110"},
        ]};
        let indices = |row: &Document| -> Vec<_> {
            references(row)
                .iter()
                .map(|r| r.get_i32("ref").unwrap())
                .collect()
        };
        assert_eq!(indices(&row), [1, 2, 3]);
        for key in [
            "research-paper",
            "arxiv",
            "arxiv-preprint",
            "research-note",
            "doctoral-dissertation",
            "doctoral-thesis",
            "journal-problem",
            "research-dossier",
            "research-preregistration",
            "protocol-specification",
            "system-specification",
            "standard",
            "technical-report",
            "monograph",
            "axiom-system",
        ] {
            row.insert("tags", [doc! {"category":"source","key":key}]);
            assert_eq!(indices(&row), [0, 1, 2, 3], "{key}");
            assert!(!references(&row)[0].get_bool("confirmed").unwrap());
        }
        row.insert(
            "tags",
            [
                doc! {"category":"subject","key":"standard"},
                doc! {"category":"source","key":"unspecified"},
            ],
        );
        assert_eq!(indices(&row), [1, 2, 3]);
    }
}
