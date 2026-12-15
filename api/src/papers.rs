//! Immutable paper inventory rounds and the evidence used to choose each point’s disposition.
use crate::catalog_policy::portal::SourceForm;
use crate::publication_policy::paper_workflow::{self as workflow, FindingVerdict, MaterialUse};
use crate::publishing::reading_field;
pub(crate) mod activity;
pub(crate) mod assignment_io;
mod community;
mod contributors;
mod corrections;
pub(crate) mod decision;
mod dispatch_monitor;
pub(crate) mod files;
mod follows;
pub(crate) mod governance_policy;
mod overview;
mod settings;
mod supplements;
mod tree;
pub(crate) mod work_sources;
mod works;
pub(crate) use community::{threshold as review_threshold, HonorRestriction};
pub(crate) use works::discovery;
pub(crate) mod execution;
use super::*;
use publication_policy::revisions::{self, Phase};

impl Phase {
    // verus-boundary 09b784acd3ce4fbdf99ac9ffd97a5a9796204b5dd8f5903ec3efcdae2489f212 Decodes stored MongoDB phase strings into the enum used by the verified revisions rules.
    fn from_stored(raw: &str) -> Self {
        match raw {
            "pending" => Self::Pending,
            "adjudicating" => Self::Adjudicating,
            "changes-requested" => Self::ChangesRequested,
            "blocked" => Self::Blocked,
            "returned" => Self::Returned,
            "withdrawn" => Self::Withdrawn,
            "verified" => Self::Verified,
            "materializing" => Self::Materializing,
            "completed" => Self::Completed,
            _ => Self::Other,
        }
    }
}
use axum::{
    extract::{DefaultBodyLimit, Path, Query},
    http::Method,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, oid::ObjectId, serialize_to_document, Document},
    options::{IndexOptions, ReturnDocument},
    Collection, IndexModel,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use utoipa::{OpenApi, ToSchema};

const LICENSE_REQUIRED: ApiError = ApiError(StatusCode::BAD_REQUEST, "content_license_required");
const BAD: ApiError = ApiError(StatusCode::BAD_REQUEST, "invalid_paper_inventory");
const FINDINGS_PROTOCOL: &str = "findings-v1";
const STALE: ApiError = ApiError(StatusCode::CONFLICT, "paper_review_changed");
const DATA: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "invalid_paper_record");
const PAGE: usize = 20;
pub(crate) const PUBLIC_STATES: [&str; 6] = [
    "pending",
    "adjudicating",
    "verified",
    "materializing",
    "completed",
    "blocked",
];

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct PaperPoint {
    locator: String,
    quote: String,
    statement: String,
    form: SourceForm,
    disposition: Disposition,
}
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Inventory {
    /// Persistent citation URL shared by versions of a work, such as a DOI, arXiv abstract, or official RFC URL.
    paper_identity: String,
    /// Immutable earlier round being corrected, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    supersedes: Option<String>,
    /// Public comments on the parent that this version addresses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    addressed_comments: Vec<String>,
    title: String,
    /// HTTPS link to the specific edition used for extraction.
    source_url: String,
    /// Lowercase hexadecimal SHA-256 of the source file.
    source_sha256: String,
    /// With the rights holder's authorization, pass CC-BY-4.0 to license their own original explanations
    /// to everyone for attribution-based reuse and publication, including commercial use.
    /// Source quotations, third-party material and code retain their own terms.
    #[schema(required = true, value_type = String, pattern = "^CC-BY-4[.]0$")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content_license: Option<String>,
    points: Vec<PaperPoint>,
}

// verus-boundary e95e0653c4b88d616d532402b89e1f098f68e2225ff443c2a6b28310bea47aa0 Extracts Unicode whitespace and control facts from Rust strings for workflow::text.
fn checked_text(value: &str, limit: usize) -> bool {
    workflow::text(
        value.len(),
        limit,
        !value.trim().is_empty(),
        value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r')),
    )
}
// verus-boundary b8e5a6918b252a9aa53ec9854246fd0d43486e59be1575c9276c0b446e35514e Converts the submitted digest to its UTF-8 bytes for workflow::sha256.
fn sha256(value: &str) -> bool {
    workflow::sha256(value.as_bytes())
}
#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum DispositionKind {
    Create,
    Local,
    External,
    Derived,
    Uncertain,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Disposition {
    kind: DispositionKind,
    /// Independent value, coverage comparison, direct derivation or the open question.
    reason: String,
    /// Catalogues, source editions and theorem identifiers searched, with the observed findings.
    /// In a review, cite each exact Lean name in the HTTPS search URL you used.
    /// Describe what you found in the surrounding prose, including searches with no matches.
    #[schema(examples("This search returned no matches in mathlib4 at review time. https://github.com/search?q=repo%3Aleanprover-community%2Fmathlib4%20grid_4d_partition&type=code"))]
    search_evidence: String,
    /// A public problem ID, parent locator, or (external only) a GitHub source permalink
    /// https://github.com/OWNER/REPO/blob/COMMIT/PATH.lean#Lstart[-Lend] at a full lowercase SHA.
    /// Bibliographic references belong in searchEvidence. Compare hypotheses and coverage in reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    /// Required only for external, both on submission and independent review.
    /// Fully qualified Lean declaration read at target, for example Nat.add_zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lean_declaration: Option<String>,
    /// Publication material for this new target. The reviewed point form is inherited
    /// when absent from tags. A different primary form is rejected at submission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    publication: Option<Value>,
    /// Clause correspondence in the existing ProblemReviewInput proposal format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proposal: Option<Value>,
}

// verus-boundary 57998c09db787e8c56a32e5603cec276c64e9bd9dd568f5fea3f74fa2833f397 Uses the URL parser and applies source_link to its parsed authority, credentials, scheme and text.
fn source_url(raw: &str) -> Result<url::Url> {
    let u = url::Url::parse(raw).map_err(|_| BAD)?;
    if !workflow::source_link(
        checked_text(raw, 2048),
        raw.chars().any(char::is_control),
        u.scheme() == "https",
        u.host_str().is_some(),
        !u.username().is_empty() || u.password().is_some(),
    ) {
        return Err(BAD);
    }
    Ok(u)
}
// Decode the original permalink without accepting a path normalized by the URL parser.
// verus-boundary 2e58febf839c2555c0ba68a7d758f6d0f3e07bb2f58820f6b32caed3a4e36249 Parses a canonical GitHub blob URL with url::Url and repository identifier_field and decodes its line fragment for workflow::external_evidence.
fn lean_lines(target: &str) -> Option<(u32, u32)> {
    use crate::repository_policy::{identifier_field, IdentifierField};
    let url = source_url(target).ok()?;
    if url.as_str() != target || url.query().is_some() || !target.starts_with("https://github.com/")
    {
        return None;
    }
    let mut path = url.path_segments()?;
    for _ in 0..2 {
        let component = path.next()?;
        if component.is_empty()
            || !identifier_field(component.as_bytes(), IdentifierField::Component)
        {
            return None;
        }
    }
    if path.next()? != "blob" {
        return None;
    }
    let commit = path.next()?;
    if commit.len() != 40 || !identifier_field(commit.as_bytes(), IdentifierField::LowerHex) {
        return None;
    }
    let stem = path.next_back()?.strip_suffix(".lean")?;
    if path
        .chain([stem])
        .any(|part| part.is_empty() || part.to_ascii_lowercase().contains("%2f"))
    {
        return None;
    }
    let line = |s: &str| {
        let number = s.strip_prefix('L')?;
        let value = number.parse::<u32>().ok()?;
        (value.to_string() == number).then_some(value)
    };
    let fragment = url.fragment()?;
    let (first, last) = fragment.split_once('-').unwrap_or((fragment, fragment));
    Some((line(first)?, line(last)?))
}

// verus-boundary 547eb6ad0096854441309c841cfcb60511e444904ed71e2a181a0bedb207fc57 Decodes the Unicode name components and passes the permalink and name facts to workflow::external_evidence.
fn external_evidence(target: &str, declaration: Option<&str>) -> workflow::ExternalEvidence {
    let lines = lean_lines(target);
    let (first, last) = lines.unwrap_or_default();
    let named = declaration.is_some_and(|name| {
        checked_text(name, 512)
            && name.split('.').all(|part| {
                let mut chars = part.chars();
                chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
                    && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '\'' | '₀'..='₉'))
            })
    });
    workflow::external_evidence(lines.is_some(), first, last, named)
}

// verus-boundary 5d74a8b9179fd3dac209cb8b6b54c35c4226015c54fb7af0aff598bae3f066ac Maps the verified external evidence classification to response JSON without modifying the stored disposition.
fn describe_external(data: &mut Value) {
    if data["kind"] != "external" {
        return;
    }
    let evidence = external_evidence(
        data["target"].as_str().unwrap_or_default(),
        data["leanDeclaration"].as_str(),
    );
    data["externalEvidence"] = json!(match evidence {
        workflow::ExternalEvidence::Lean => "lean",
        workflow::ExternalEvidence::LegacyLean => "legacy-lean",
        workflow::ExternalEvidence::Reference => "reference",
    });
}

impl Disposition {
    // A derived target is a displayed parent locator. Local IDs and external URLs have their own parsers.
    // verus-boundary aceb0cca52e1ad060f89be0fffe7851cf3b1341660665c81d0c58ad04fb7aa1d Decodes the disposal kind and routes the displayed locator and localized reading fields to their display validators.
    fn check_display(&self, prefix: &str) -> std::result::Result<(), JsonError> {
        let Self {
            kind,
            target,
            proposal,
            reason: _,
            search_evidence: _,
            lean_declaration: _,
            publication: _,
        } = self;
        if let Some(proposal) = proposal {
            publishing::display_review_reading(proposal, &format!("{prefix}/proposal"))?;
        }
        if let (DispositionKind::Derived, Some(locator)) = (kind, target.as_deref()) {
            publishing::display_plain(locator, &format!("{prefix}/target"))?;
        }
        Ok(())
    }

    // verus-boundary 5d24bf91508438618e780ef8902c5acd522e80e34663cd609fc1c563f3631586 Decodes the chosen disposition, validates its target with the relevant parser and applies the disposition contract.
    fn validate(&self) -> std::result::Result<(), (&'static str, &'static str)> {
        let target = self.target.as_deref();
        let external = if self.kind == DispositionKind::External {
            target.map(|t| external_evidence(t, self.lean_declaration.as_deref()))
        } else {
            None
        };
        let (required, valid_target) = match self.kind {
            DispositionKind::Local => (true, target.map(problem_ids::valid)),
            DispositionKind::External => (
                true,
                external.map(|e| e == workflow::ExternalEvidence::Lean),
            ),
            DispositionKind::Derived => (true, target.map(|t| checked_text(t, 512))),
            DispositionKind::Create | DispositionKind::Uncertain => (false, target.map(|_| false)),
        };
        let reason = checked_text(&self.reason, 4096);
        let evidence = checked_text(&self.search_evidence, 4096);
        if !workflow::disposition(reason, evidence, required, valid_target) {
            if !reason || !evidence {
                return Err((
                    if !reason { "reason" } else { "searchEvidence" },
                    "Provide nonblank text up to 4096 UTF-8 bytes without invalid controls.",
                ));
            }
            return Err(match self.kind {
                DispositionKind::External if external == Some(workflow::ExternalEvidence::LegacyLean) => ("leanDeclaration", "Provide the fully qualified Lean declaration name."),
                DispositionKind::External => ("target", "Provide a GitHub .lean permalink at a full commit SHA with a valid line range."),
                DispositionKind::Local => ("target", "Provide a Lean4Human problem ID."),
                DispositionKind::Derived => ("target", "Provide the exact parent locator from this inventory."),
                DispositionKind::Create | DispositionKind::Uncertain => ("target", "Omit target for create and uncertain points."),
            });
        }
        if self.kind != DispositionKind::External && self.lean_declaration.is_some() {
            return Err((
                "leanDeclaration",
                "Only external points use a Lean declaration.",
            ));
        }
        Ok(())
    }
}

// verus-boundary da37059630eaff73301f5cf3f6b67577e13e1f3c4cb54b7194ea6d73f1dd3039 Encodes the inventory rejection, JSON Pointer and repair hint as an HTTP JSON error without submitted values.
fn inventory_error(path: &str, diagnostic: &str) -> JsonError {
    (
        BAD.0,
        Json(json!({"error":BAD.1, "path":path, "diagnostic":diagnostic})),
    )
}

const SOURCE_HINT: &str =
    "Use an HTTPS URL without credentials or control characters, up to 2048 UTF-8 bytes.";

impl Inventory {
    // verus-boundary f5c7ba9197d00ab3d30b485f85783930b1d0a047adb7ead7132f85cba95b411a Maps the decoded inventory and its located entries to the verified plain-text validator with JSON pointers.
    fn check_display(&self) -> std::result::Result<(), JsonError> {
        let Self {
            title,
            points,
            paper_identity: _,
            source_url: _,
            source_sha256: _,
            supersedes: _,
            addressed_comments: _,
            content_license: _,
        } = self;
        publishing::display_plain(title, "/title")?;
        for (index, point) in points.iter().enumerate() {
            let PaperPoint {
                locator,
                quote: _,
                statement: _,
                form: _,
                disposition,
            } = point;
            let path = format!("/points/{index}");
            publishing::display_plain(locator, &format!("{path}/locator"))?;
            disposition.check_display(&format!("{path}/disposition"))?;
        }
        Ok(())
    }

    // verus-boundary 4d4abcd6d5c4329de2522abac457fc325a3e428f051d91724dbfbc659b35de44 Reads inventory JSON fields, normalizes locator strings, applies inventory and creation_material, and checks the indexed dependency graph with paper_execution::resolves.
    fn validate(&self) -> std::result::Result<(), JsonError> {
        source_url(&self.paper_identity)
            .map_err(|_| inventory_error("/paperIdentity", SOURCE_HINT))?;
        source_url(&self.source_url).map_err(|_| inventory_error("/sourceUrl", SOURCE_HINT))?;
        let mut locators = HashSet::new();
        let title = checked_text(&self.title, 512);
        let hash = sha256(&self.source_sha256);
        if !workflow::inventory(title, hash, self.points.len()) {
            return Err(if !title {
                inventory_error(
                    "/title",
                    "Provide a nonblank title up to 512 UTF-8 bytes without invalid controls.",
                )
            } else if !hash {
                inventory_error(
                    "/sourceSha256",
                    "Use the SHA-256 of the source file as 64 lowercase hexadecimal digits.",
                )
            } else {
                inventory_error("/points", "Include 1 to 512 points.")
            });
        }
        for (index, point) in self.points.iter().enumerate() {
            for (name, value, limit) in [
                ("locator", &point.locator, 512),
                ("quote", &point.quote, 8192),
                ("statement", &point.statement, 8192),
            ] {
                if !checked_text(value, limit) {
                    return Err(inventory_error(&format!("/points/{index}/{name}"), &format!("Provide nonblank text up to {limit} UTF-8 bytes without invalid controls.")));
                }
            }
            if !locators.insert(point.locator.trim().to_lowercase()) {
                return Err(inventory_error(
                    &format!("/points/{index}/locator"),
                    "Use a unique locator after trimming whitespace and lowercasing.",
                ));
            }
        }
        let by_locator: HashMap<_, _> = self
            .points
            .iter()
            .enumerate()
            .map(|(index, point)| (point.locator.as_str(), index))
            .collect();
        let mut parents = Vec::new();
        for (index, point) in self.points.iter().enumerate() {
            let error = |field: &str, hint: &str| {
                inventory_error(&format!("/points/{index}/disposition/{field}"), hint)
            };
            point
                .disposition
                .validate()
                .map_err(|(field, hint)| error(field, hint))?;
            let create = point.disposition.kind == DispositionKind::Create;
            let publication = point.disposition.publication.is_some();
            if !workflow::creation_material(
                create,
                publication,
                point.disposition.proposal.is_some(),
            ) {
                return Err(error(
                    if create != publication {
                        "publication"
                    } else {
                        "proposal"
                    },
                    "Include both publication and proposal for create points only.",
                ));
            }
            parents.push(if point.disposition.kind == DispositionKind::Derived {
                Some(
                    *point
                        .disposition
                        .target
                        .as_deref()
                        .and_then(|target| by_locator.get(target))
                        .ok_or_else(|| {
                            error(
                                "target",
                                "Use the exact parent locator from this inventory.",
                            )
                        })?,
                )
            } else {
                None
            });
        }
        if let Some(index) = (0..parents.len())
            .find(|&index| !publication_policy::paper_execution::resolves(&parents, index))
        {
            return Err(inventory_error(
                &format!("/points/{index}/disposition/target"),
                "The derivation chain reaches a cycle. Link it to a non-derived point.",
            ));
        }
        Ok(())
    }
}

// verus-boundary fd8ee22fab07c504c26e9374fa37a8b7c7f4bed5f230aecb67b0badae9341ad4 Opens the durable papers collection and initializes the partial unique and paging indexes with MongoDB.
pub(crate) async fn collection(a: &App) -> Result<&Collection<Document>> {
    a.store
        .papers
        .get_or_try_init(|| async {
            let c = a.store.durable_collection("papers");
            let unique = |keys, condition| {
                IndexModel::builder()
                    .keys(keys)
                    .options(
                        IndexOptions::builder()
                            .unique(true)
                            .partial_filter_expression(condition)
                            .build(),
                    )
                    .build()
            };
            c.create_indexes([
                unique(doc! {"sourceSha256":1}, doc! {"active":true}),
                unique(
                    doc! {"owner":1,"slot":1},
                    doc! {"status":{"$in":["pending","adjudicating"]}},
                ),
                unique(
                    doc! {"owner":1,"inventoryKey":1},
                    doc! {"inventoryKey":{"$type":"string"}},
                ),
                unique(
                    doc! {"owner":1,"treeRange":1},
                    doc! {"treeRange":{"$type":"string"}},
                ),
                IndexModel::builder()
                    .keys(doc! {"status":1,"_id":1})
                    .build(),
                IndexModel::builder().keys(doc! {"credits":1}).build(),
                IndexModel::builder().keys(doc! {"treeScope.public":1,"treeScope.node":1,"workSource.id":1,"treeScope.treeId":1,"treeScope.revision":1})
                    .options(IndexOptions::builder().partial_filter_expression(doc!{"treeScope.public":true}).build()).build(),
                IndexModel::builder()
                    .keys(doc! {"owner":1,"_id":-1})
                    .build(),
                IndexModel::builder()
                    .keys(doc! {"votes.account":1,"_id":-1})
                    .build(),
            ])
            .await?;
            corrections::indexes(a, &c).await?;
            community::indexes(a, &c).await?;
            Ok(c)
        })
        .await
}

use auth::account_key;
// verus-boundary 2aea58a841fefdac00227428f59014cabf5e2226510de65935db5b915b77187e Reads the BSON object ID and formats its public hexadecimal spelling.
fn id(row: &Document) -> Result<String> {
    Ok(row.get_object_id("_id").map_err(|_| DATA)?.to_hex())
}
// verus-boundary 5c6b201b2c5524f1570360cf8df2afef1abd692c96899235b92c4811cf0c700f Decodes a request path into a MongoDB ObjectId and maps invalid input to an HTTP error.
fn parse_id(raw: &str) -> Result<ObjectId> {
    ObjectId::parse_str(raw).map_err(|_| MISSING)
}

// verus-boundary e2311eb511eca8ee426b78409c6c66d77026204620b43da9a9e2d1152ae04b75 Encodes the paper ID, title, status and point count from a MongoDB document for JSON output.
fn summary(row: &Document) -> Result<Value> {
    Ok(
        json!({"id":id(row)?, "title":row.get_str("title").map_err(|_|DATA)?,
        "status":row.get_str("status").map_err(|_|DATA)?, "pointCount":row.get_i32("pointCount").map_err(|_|DATA)?}),
    )
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, ToSchema)]
pub(crate) struct PaperEdgeCounts {
    create: u64,
    local: u64,
    external: u64,
    derived: u64,
}

// verus-boundary 713557ab8c713af62b3e467b8b96b19b5e7804fddc7ffeb788c51d9aa1a49e3d Builds MongoDB counters over the stored disposition kinds; missing receipts stay absent.
fn edge_counts_projection() -> Document {
    let counts: Document = ["create", "local", "external", "derived"]
        .into_iter()
        .map(|kind| {
            (
                kind.to_owned(),
                bson::Bson::Document(doc! {"$size":{"$filter":{
                    "input":"$planResults","as":"receipt","cond":{"$eq":["$$receipt.kind",kind]}
                }}}),
            )
        })
        .collect();
    doc! {"$cond":[{"$isArray":"$planResults"},counts,"$$REMOVE"]}
}

// verus-boundary 15ea204322f607415c61706a1355d0d6d8442c81281a815176ced54639e46cae Counts MongoDB's public_corrections matches without returning their identifiers.
fn addressed_count_projection() -> Document {
    doc! {"$size":"$publicCorrections"}
}

// verus-boundary 4d2401f12e4b1cb971c6bb113562013c0dfed6de7d351e2a5e5493e5b02e00b6 Decodes the four MongoDB counters and checks their verified sum before exposing them.
fn projected_edge_counts(row: &Document) -> Result<Option<PaperEdgeCounts>> {
    let Ok(counts) = row.get_document("edgeCounts") else {
        return Ok(None);
    };
    let counts: PaperEdgeCounts =
        bson::deserialize_from_document(counts.clone()).map_err(|_| DATA)?;
    let PaperEdgeCounts {
        create,
        local,
        external,
        derived,
    } = counts;
    if publication_policy::has_charted_knowledge_edges(create, local, external, derived) {
        publication_policy::edge_counts_summary(create, local, external, derived).ok_or(DATA)?;
    }
    Ok(Some(counts))
}

// verus-boundary fa54fac0161fe8430047d1da20f41d60a5b5afe48ea832bbdaeced9748724b2b Decodes the verified decision-slot fact and returns only the round's pseudonym.
fn round_contributor(row: &Document) -> Option<String> {
    publication_policy::round_pseudonym_visible(row.contains_key("decisionSlot"))
        .then(|| row.get_str("owner").ok().map(corrections::contributor))
        .flatten()
}

// verus-boundary 94e964a9ac091afef15baa56a78d8bd062e4222278082e509b46a66daa6e7e17 Decodes the correction count emitted by the MongoDB size expression.
fn addressed_comment_count(row: &Document) -> u64 {
    row.get_i32("addressedCommentCount").unwrap_or(0) as u64
}

// verus-boundary a2f6a70cbf8745b5e7b0310c5728e39152712e2ee93f7f18a5b671932ea81eb5 Writes only public graph summary fields to the response JSON.
fn add_round_graph(data: &mut Value, row: &Document) -> Result<()> {
    if let Some(counts) = projected_edge_counts(row)? {
        data["edgeCounts"] = json!(counts);
    }
    if let Some(contributor) = round_contributor(row) {
        data["contributor"] = json!(contributor);
    }
    let addressed = addressed_comment_count(row);
    if addressed > 0 {
        data["addressedCommentCount"] = json!(addressed);
    }
    Ok(())
}
// verus-boundary 32ac40b35eb8450079aace143e2c6265328bc89ecd2ebbe74427f2285627154d Supplies the stored source URL or round identifier to the common reading_field prose filter.
fn reading_title(row: &Document, data: &mut Value) -> Result<()> {
    let fallback = row
        .get_str("paperIdentity")
        .or_else(|_| row.get_str("sourceUrl"))
        .ok()
        .and_then(|raw| source_url(raw).ok())
        .map(|url| url.to_string())
        .unwrap_or(id(row)?);
    reading_field(data, "title", &fallback);
    Ok(())
}

// verus-boundary 67f8e18da431eff0c62c8f6dd82d6c5e0060300d46e32bb75c19520b3d690cf8 Reads the BSON title and existing paper identifier or URL for the public summary.
fn reading_summary(row: &Document) -> Result<Value> {
    let mut data = summary(row)?;
    reading_title(row, &mut data)?;
    add_round_graph(&mut data, row)?;
    Ok(data)
}

// Locators are foreign keys for comments, results and derived targets. Keep them exact
// and attach a separate display label only where a historical locator contains notation.
// verus-boundary a3f8b11468ec865b3c4ed42280c5cb22e5ed11633d0ee2a21d5f46138839e366 Attaches a fallback JSON label to a locator rejected by the verified readable prose predicate.
fn reading_locator(row: &mut Value, fallback: &str) {
    if row["locator"]
        .as_str()
        .is_some_and(|s| publishing::readable_plain(s).is_none())
    {
        row["locatorLabel"] = json!(fallback);
    }
}

// verus-boundary 35009363e1551f0aa210dc89bd64ebb5e4950b65e7b54f05bdf330c7bc7811f9 Builds the public JSON reading copy by applying the verified prose predicate to paper metadata and review labels, preserving the raw locator keys.
fn reading_inventory(data: &mut Value) {
    let fallback = data["paperIdentity"]
        .as_str()
        .or_else(|| data["sourceUrl"].as_str())
        .and_then(|raw| source_url(raw).ok())
        .map(|url| url.to_string())
        .unwrap_or_else(|| data["id"].as_str().unwrap_or_default().to_owned());
    reading_field(data, "title", &fallback);
    if let Some(points) = data.get_mut("points").and_then(Value::as_array_mut) {
        for (index, point) in points.iter_mut().enumerate() {
            reading_locator(point, &format!("#{}", index + 1));
            if let Some(publication) = point.pointer("/disposition/publication") {
                // The original publication JSON is also the reviewer's evidence. Mark only
                // the display titles so the raw JSON disclosure remains byte-equivalent.
                let mut titles = Vec::new();
                if let Some(title) = publication["title"].as_str() {
                    if publishing::readable_plain(title).is_none() {
                        titles.push("default".to_owned());
                    }
                }
                if let Some(translations) = publication["translations"].as_object() {
                    for (locale, text) in translations {
                        if text["title"].as_str().is_some_and(|t| {
                            !t.is_empty() && publishing::readable_plain(t).is_none()
                        }) {
                            titles.push(locale.clone());
                        }
                    }
                }
                if !titles.is_empty() {
                    point["unavailableTitles"] = json!(titles);
                }
            }
        }
    }
    if let Some(findings) = data.get_mut("findingResults").and_then(Value::as_array_mut) {
        for finding in findings {
            reading_locator(finding, &fallback);
            reading_field(finding, "claim", "");
        }
    }
    for group in ["revisionFindings", "feedback"] {
        if let Some(reports) = data.get_mut(group).and_then(Value::as_array_mut) {
            for report in reports {
                reading_field(report, "coverage", "");
                reading_field(report, "objectionResponse", "");
                if let Some(checks) = report.get_mut("checks").and_then(Value::as_array_mut) {
                    for check in checks {
                        reading_locator(check, &fallback);
                        reading_field(check, "evidence", "");
                        if let Some(disposition) = check.get_mut("disposition") {
                            reading_field(disposition, "reason", "");
                            reading_field(disposition, "searchEvidence", "");
                        }
                    }
                }
            }
        }
    }
    reading_field(data, "moderationReason", "");
}

// Appended inside the conditional state update. A losing writer or replay cannot add an event.
// verus-boundary 2bbdb8545958a34780ccf6218e4faaced68fb2051302d1194d341a4da695dee1 Builds the BSON state-transition event at the database driver's current time.
fn milestone(status: &str) -> Document {
    doc! {"status":status, "at":mongodb::bson::DateTime::now()}
}

// verus-boundary 840e825ed221286095d03cc927ec9ac0ebae5ee5bda72e9ea240599c7b30ecbe Decodes ballot outcomes and UTC dates, groups totals by date and applies historical_tally before using legacy counters.
fn review_history(row: &Document) -> Result<Value> {
    let Some(stored) = row.get("votes") else {
        return Ok(Value::Null);
    };
    let votes = stored.as_array().ok_or(DATA)?;
    let (mut supports, mut objections) = (0_i64, 0_i64);
    let mut days = BTreeMap::<String, (i64, i64)>::new();
    let mut count = 0_i64;
    for vote in votes {
        let vote = vote.as_document().ok_or(DATA)?;
        if vote.get_bool("materialOnly").ok() == Some(true) {
            continue;
        }
        count += 1;
        let Some(approved) = vote.get("approved") else {
            continue;
        };
        let approved = approved.as_bool().ok_or(DATA)?;
        supports += i64::from(approved);
        objections += i64::from(!approved);
        if let Some(recorded) = vote.get("recordedAt") {
            let at = recorded
                .as_datetime()
                .ok_or(DATA)?
                .try_to_rfc3339_string()
                .map_err(|_| DATA)?;
            let (date, _) = at.split_once('T').ok_or(DATA)?;
            let day = days.entry(date.to_owned()).or_default();
            day.0 += i64::from(approved);
            day.1 += i64::from(!approved);
        }
    }

    // The first ballot format stored its outcome only in these two atomic round counters.
    if supports + objections < count {
        let (Ok(yes), Ok(no)) = (row.get_i32("approvals"), row.get_i32("objections")) else {
            return Ok(Value::Null);
        };
        if !workflow::historical_tally(supports, objections, count, yes, no) {
            return Ok(Value::Null);
        }
        (supports, objections) = (i64::from(yes), i64::from(no));
    }
    let days: Vec<_> = days.into_iter().map(|(date, (supports, objections))|
        json!({"date":date,"supports":supports,"objections":objections})).collect();
    Ok(json!({"supports":supports,"objections":objections,"days":days}))
}

// verus-boundary a3a30b18012ae7b11c068a0c565e2326ef7328b6d40c0403bdbf72e7ae76b526 Derives the stored submission time from the MongoDB ObjectId and renders RFC 3339.
fn submitted_at(row: &Document) -> Result<String> {
    row.get_object_id("_id")
        .map_err(|_| DATA)?
        .timestamp()
        .try_to_rfc3339_string()
        .map_err(|_| DATA)
}

// verus-boundary 3357b93f1e9b42eb1d01b6fa6d317d44400a044ebb3c4440e3561a8516ee240f Serializes recorded transition timestamps and review_history into the portal history response.
pub(crate) fn history(row: &Document) -> Result<Value> {
    let mut milestones = Vec::new();
    if let Some(stored) = row.get("milestones") {
        for event in stored.as_array().ok_or(DATA)? {
            let event = event.as_document().ok_or(DATA)?;
            let status = event.get_str("status").map_err(|_| DATA)?;
            let at = event
                .get_datetime("at")
                .map_err(|_| DATA)?
                .try_to_rfc3339_string()
                .map_err(|_| DATA)?;
            milestones.push(json!({"status":status,"at":at}));
        }
    }
    Ok(
        json!({"submittedAt":submitted_at(row)?,"review":review_history(row)?,"milestones":milestones}),
    )
}

// verus-boundary 54bdc220ae381b0b5041a6466c32a502ce63c77bae710d28c2dd54c59bc285c8 Builds the public JSON from the stored inventory, review material, disposition and verified review threshold.
fn view(row: &Document) -> Result<Value> {
    inventory_view(row, MaterialUse::Review)
}

// verus-boundary 716ea06b8305509d9fe7a249ecbfae5b2486a543d7f36f7b51dc46af86b3639c Projects frozen inventory rows and asks the reviewer material builder to validate the publication form on new intake.
fn inventory_view(row: &Document, purpose: MaterialUse) -> Result<Value> {
    let mut data = summary(row)?;
    data["contentLicense"] = json!(workflow::confirmed_content_license(
        row.get_str("contentLicense").ok()
    ));
    if let Ok(scope) = row.get_document("treeScope") {
        data["treeScope"] = json!(scope);
    }
    for field in ["sourceUrl", "sourceSha256", "points"] {
        if field == "sourceUrl" && row.contains_key("treeScope") && !row.contains_key(field) {
            continue;
        }
        data[field] = serde_json::to_value(row.get(field).ok_or(DATA)?).map_err(|_| DATA)?;
    }
    if let Some(points) = data.get_mut("points").and_then(Value::as_array_mut) {
        for (point, record) in points
            .iter_mut()
            .zip(row.get_array("points").map_err(|_| DATA)?)
        {
            if matches!(purpose, MaterialUse::Read) {
                if let Some(disposition) = point.get_mut("disposition") {
                    describe_external(disposition);
                }
            }
            if point["disposition"]["kind"] == "create" {
                let material = publishing::paper_review::material(
                    row,
                    record.as_document().ok_or(DATA)?,
                    if matches!(purpose, MaterialUse::Submit) {
                        Some(
                            crate::tags::source_form_from_key(point["form"].as_str().ok_or(DATA)?)
                                .ok_or(DATA)?,
                        )
                    } else {
                        None
                    },
                );
                if let Some(material) = workflow::review_material(purpose, material)? {
                    point["reviewMaterial"] = material;
                }
            }
        }
    }
    for field in [
        "paperIdentity",
        "supersedes",
        "addressedComments",
        "planResults",
        "blockedReason",
        "blockedLocator",
    ] {
        if let Some(value) = row.get(field) {
            data[field] = serde_json::to_value(value).map_err(|_| DATA)?;
        }
    }
    data["approvalThreshold"] = json!(community::threshold(row)?);
    Ok(data)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    before: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PublicPaperQuery {
    before: Option<String>,
    status: Option<String>,
    #[serde(default)]
    include_counts: bool,
}

// verus-boundary 70aa6b913ea0194b6a254fe984e03de64b35368a5d4b3ccd525a1f5dee914454 Encodes the common MongoDB projection for public and personal round summary rows.
fn summary_projection() -> Document {
    doc! {"title":1,"status":1,"pointCount":1,"paperIdentity":1,"sourceUrl":1,
    "decisionSlot":1,"owner":1,"edgeCounts":edge_counts_projection(),
    "addressedCommentCount":addressed_count_projection()}
}

// verus-boundary 67afca32172744524aff7d67e8c7c2259aecf94603d65fcddc56d7c35158af9a Encodes paginated MongoDB summaries and the continuation ID selected by retain_page.
fn summary_page(mut rows: Vec<Document>) -> Result<Value> {
    let next = pagination::retain_page(&mut rows, PAGE)
        .map(|i| id(&rows[i]))
        .transpose()?;
    Ok(
        json!({"papers":rows.iter().map(reading_summary).collect::<Result<Vec<_>>>()?, "nextCursor":next}),
    )
}

// verus-boundary 6317de35eed6a0340d7fb1fb9359124918aef9e3a0908c01b2b45b5e7c25f258 Reads a range of MongoDB paper summaries in descending round ID order.
async fn page_rows(c: &Collection<Document>, filter: Document) -> Result<Vec<Document>> {
    let rows = c
        .aggregate([
            doc! {"$match":filter},
            doc! {"$sort":{"_id":-1}},
            doc! {"$limit":PAGE as i64 + 1},
            corrections::public_corrections(),
            doc! {"$project":summary_projection()},
        ])
        .await?
        .try_collect()
        .await?;
    Ok(rows)
}

// verus-boundary 45bba03a0d9f73d722dff989b8ce4ebe784f3feca53f96101b9629dbee167367 Encodes the optional MongoDB range bound for the last returned round.
fn before_filter(before: Option<&str>) -> Result<Document> {
    match before {
        Some(raw) => Ok(doc! {"_id":{"$lt":parse_id(raw)?}}),
        None => Ok(Document::new()),
    }
}

#[derive(Deserialize)]
struct RoundFacet {
    papers: Vec<Document>,
    counts: Vec<StatusCount>,
}

#[derive(Deserialize)]
struct StatusCount {
    #[serde(rename = "_id")]
    status: String,
    count: i64,
}

// verus-boundary 5c86a06a98e77e98a9a2da23ad655ebb559cf8de7954fb23dac2b782db9a57ea Reads global counts and the filtered page from the same MongoDB facet.
async fn counted_page(
    c: &Collection<Document>,
    visible: Document,
    selected: Document,
) -> Result<RoundFacet> {
    let facet = c
        .aggregate([
            doc! {"$match":visible},
            doc! {"$facet":{
                "counts":[{"$group":{"_id":"$status","count":{"$sum":1_i64}}}],
                "papers":[{"$match":selected},{"$sort":{"_id":-1}},{"$limit":PAGE as i64 + 1},
                    corrections::public_corrections(),{"$project":summary_projection()}]
            }},
        ])
        .with_type::<RoundFacet>()
        .await?
        .try_next()
        .await?;
    facet.ok_or(DATA)
}

#[utoipa::path(get,path="/api/v1/papers",operation_id="listAcceptedPapers",params(
    ("before"=Option<String>, Query, description="Pass the previous nextCursor for the same filter. A null cursor ends pagination."),
    ("status"=Option<String>, Query, description="Select pending, adjudicating, changes-requested, verified, materializing, completed or blocked."),
    ("includeCounts"=Option<bool>, Query, description="Include statusCounts for all current public rounds, before status and cursor filtering. Each of the seven status keys has an integer count, including zero.")
),responses((status=200,description="Public paper inventories in descending round ID order. Public execution receipts include edgeCounts for create, local, external and derived edges. Only versioned changes-requested rounds are visible. Superseded rounds are available through version history."),(status=400,description="Invalid query or unsupported status")))]
// verus-boundary e9a8d33be97f9cc269b072e51f4cf95fc48213b23ded0ddd88332da3517ee87c Decodes the verified public phase filter and runs the requested MongoDB query over current visible rounds.
async fn list(State(a): State<App>, Query(q): Query<PublicPaperQuery>) -> Result<Json<Value>> {
    let mut selected = before_filter(q.before.as_deref())?;
    if let Some(status) = q.status {
        if !revisions::catalog_status(Phase::from_stored(&status)) {
            return Err(ApiError(StatusCode::BAD_REQUEST, "invalid_paper_status"));
        }
        selected.insert("status", status);
    }
    let mut visible = corrections::public_filter(&["changes-requested"]);
    let (rows, status_counts) = {
        let _read = crate::telemetry::phase("papers", "read");
        let c = collection(&a).await?;
        if q.include_counts {
            let facet = counted_page(c, visible, selected).await?;
            (facet.papers, Some(facet.counts))
        } else {
            visible.extend(selected);
            (page_rows(c, visible).await?, None)
        }
    };
    let _prepare = crate::telemetry::phase("papers", "prepare");
    let Some(status_counts) = status_counts else {
        return summary_page(rows).map(Json);
    };
    let mut counts: BTreeMap<&str, i64> = PUBLIC_STATES
        .into_iter()
        .chain(["changes-requested"])
        .map(|status| (status, 0))
        .collect();
    for entry in &status_counts {
        *counts.get_mut(entry.status.as_str()).ok_or(DATA)? = entry.count;
    }
    let mut result = summary_page(rows)?;
    result["statusCounts"] = json!(counts);
    Ok(Json(result))
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct ReadOptions {
    progress: bool,
}

#[utoipa::path(get,path="/api/v1/papers/{id}",operation_id="readPaperInventory",params(("id"=String,Path),("progress"=Option<bool>,Query,description="Return only status, history, receiptCount and isOwner for the same readable round.")),security((),("NyxIDProxy"=[]),("BrowserSession"=[])),responses((status=200,description="Public inventory with its current status and all points in source order. Versioned changes requested and superseded inventories remain publicly readable. Withdrawn and moderated inventories are readable only by their submitter. contentLicense applies only to the submitter’s original explanations and is null without a recorded grant. History contains the round creation time (submittedAt), recorded transitions (milestones with status and at), and review totals (supports, objections, and days grouped by UTC date). Missing review evidence is null. Undated receipts contribute only to totals. Reviewer reports, assignments and private feedback are excluded from public reads.")))]
// verus-boundary b36271c547a1f0f7ebdac6fb875f284d7578b7977a7d3ed6921660af887955a9 Resolves the request identity and loads a MongoDB inventory, applies round_readable, private_feedback, public_findings and revisions rules, then serializes the permitted fields.
async fn read(
    State(a): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
    Query(options): Query<ReadOptions>,
) -> Result<Json<Value>> {
    let rounds = collection(&a).await?;
    let filter = doc! {"_id":parse_id(&raw)?};
    let row =
        if options.progress {
            rounds.find_one(filter).projection(doc! {
            "owner":1,"status":1,"decisionSlot":1,"milestones":1,"treeScope.node":1,
            "votes.approved":1,"votes.recordedAt":1,"votes.materialOnly":1,
            "approvals":1,"objections":1,
            "receiptCount":{"$cond":[{"$isArray":"$planResults"},{"$size":"$planResults"},null]}
        }).await?
        } else {
            rounds
                .aggregate([
                    doc! {"$match":filter},
                    corrections::public_corrections(),
                    doc! {"$set":{"addressedComments":{"$cond":[{"$isArray":"$addressedComments"},
                    "$publicCorrections._id","$$REMOVE"]}}},
                ])
                .await?
                .try_next()
                .await?
        }
        .ok_or(MISSING)?;
    let public = !row.contains_key("treeScope")
        && PUBLIC_STATES.contains(&row.get_str("status").map_err(|_| DATA)?);
    let authenticated = h.contains_key("x-nyxid-identity-token")
        || h.contains_key("cookie")
        || h.contains_key("authorization")
        || h.contains_key("x-chrono-expected-subject");
    let caller = if authenticated {
        match auth::paper_principal(&a, &h, &Method::GET, false).await {
            Ok((issuer, sub, _)) => Some(account_key(&issuer, &sub)),
            Err(e)
                if e.0 == StatusCode::UNAUTHORIZED
                    && !h.contains_key("x-chrono-expected-subject") =>
            {
                None
            }
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let is_owner = caller
        .as_deref()
        .is_some_and(|v| row.get_str("owner").ok() == Some(v));
    if !workflow::round_readable(is_owner, public, corrections::comments_public(&row)) {
        return Err(MISSING);
    }
    if options.progress {
        return Ok(Json(json!({
            "status":row.get_str("status").map_err(|_| DATA)?,
            "history":history(&row)?,
            "receiptCount":row.get_i32("receiptCount").ok(),
            "isOwner":is_owner,
        })));
    }
    let mut data = inventory_view(&row, MaterialUse::Read)?;
    data["history"] = history(&row)?;
    data["isOwner"] = json!(is_owner);
    let status = row.get_str("status").map_err(|_| DATA)?;
    data["canWithdraw"] = json!(
        is_owner
            && revisions::withdrawable(
                Phase::from_stored(status),
                row.contains_key("decisionSlot"),
                row.get_str("decisionWork").ok() == Some("select")
            )
    );
    let revision_requested = corrections::revision_requested(&row);
    let public_findings =
        workflow::public_findings(row.contains_key("decisionSlot"), revision_requested);
    data["canProposeRevision"] = json!(corrections::can_revise(&row));
    data["canComment"] = json!(corrections::comments_public(&row));
    if row.contains_key("decisionSlot") {
        data["contributor"] = json!(corrections::contributor(
            row.get_str("owner").map_err(|_| DATA)?
        ));
    }
    data["canReportConcern"] = json!(match caller.as_deref() {
        Some(key) => community::can_report_concern(&a, &row, key).await?,
        None => false,
    });
    let private_feedback = workflow::private_feedback(
        is_owner,
        revision_requested,
        status == "returned",
        status == "blocked",
    );
    if community::finding_protocol(&row)? {
        if public_findings || private_feedback {
            data["findingResults"] = json!(row
                .get_array("findings")
                .map_err(|_| DATA)?
                .iter()
                .map(|f| corrections::finding_result(f.as_document().ok_or(DATA)?))
                .collect::<Result<Vec<_>>>()?);
            let last_vote = row
                .get_array("votes")
                .map_err(|_| DATA)?
                .last()
                .and_then(|v| v.as_document());
            data["returnedForMaterials"] = json!(publication_policy::returned_for_materials(
                revision_requested,
                last_vote
                    .and_then(|v| v.get_bool("materialOnly").ok())
                    .unwrap_or(false),
            ));
        }
    } else {
        if public_findings {
            data["revisionFindings"] = corrections::revision_findings(&row)?;
        }
        if private_feedback {
            data["feedback"] = json!(row
                .get_array("votes")
                .map_err(|_| DATA)?
                .iter()
                .filter_map(|v| v.as_document()?.get_document("report").ok())
                .collect::<Vec<_>>());
        }
    }
    if private_feedback {
        data["moderationReason"] = json!(row.get_str("reason").ok());
    }
    if !is_owner {
        reading_inventory(&mut data);
    }
    Ok(Json(data))
}
#[utoipa::path(get,path="/api/v1/account/papers",operation_id="readMyPaperContributions",params(("before"=Option<String>, Query)),security(("NyxIDProxy"=[]),("BrowserSession"=[])),responses((status=200,description="Own submissions, earned paper credits and pending slot limit")))]
// verus-boundary 9e595b523ebc2ab2daed262538eb16e347cd76375d611338da489631c1f8f12c Reads the caller's submitted rounds and governance receipts and returns the account page.
async fn mine(State(a): State<App>, h: HeaderMap, Query(q): Query<Page>) -> Result<Json<Value>> {
    let (issuer, sub, _) = auth::paper_principal(&a, &h, &Method::GET, false).await?;
    let key = account_key(&issuer, &sub);
    let c = collection(&a).await?;
    let points = community::credits(c, &key).await?;
    let mut filter = before_filter(q.before.as_deref())?;
    filter.insert("owner", &key);
    let mut data = summary_page(page_rows(c, filter).await?)?;
    data["credits"] = json!(points);
    data["pendingLimit"] = json!(community::submission_limit(&a, &key, points).await?);
    data["governance"] = community::account_status(&a, &key).await?;
    Ok(Json(data))
}

// A concurrent winner may have been elected between the admission check and insert.
// Return the saved decision on the first response and on an idempotent replay.
// verus-boundary 3b87ddf64249b14f424e97f4b167f43e2437d48b86088fe387f438ba99942e5a Reconciles an outstanding slot decision against its durable entity and returns the stored inventory.
async fn submission_receipt(a: &App, row: &Document) -> Result<Json<Value>> {
    if row.contains_key("decisionSlot")
        && community::REVIEWABLE.contains(&row.get_str("status").map_err(|_| DATA)?)
    {
        let id = row.get_object_id("_id").map_err(|_| DATA)?;
        decision::apply(a, id).await?;
        let saved = collection(a)
            .await?
            .find_one(doc! {"_id":id})
            .await?
            .ok_or(STALE)?;
        return Ok(Json(view(&saved)?));
    }
    Ok(Json(view(row)?))
}

#[utoipa::path(post,path="/api/v1/papers",operation_id="submitPaperInventory",request_body=Inventory,security(("NyxIDProxy"=[]),("BrowserSession"=[])),responses((status=200,description="Frozen inventory and review state with the original contentLicense, null when no grant was recorded"),(status=400,description="Missing or invalid contentLicense confirmation, or an invalid inventory. For inventory field errors, use path (JSON Pointer) and diagnostic to correct the submitted field."),(status=409,description="Source version already submitted"),(status=429,description="Pending submission limit reached")))]
// verus-boundary 93ec4da1fc9f2e89199f86c8de4cc26f4e5a7484580772bdfe6c18b0320f6b22 Authenticates a submission, validates the inventory and revision, obtains the checked seat limit and writes or recovers the idempotent MongoDB receipt.
async fn submit(
    State(a): State<App>,
    h: HeaderMap,
    Json(mut input): Json<Inventory>,
) -> Result<Response> {
    let (issuer, sub, attribution) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let owner = account_key(&issuer, &sub);
    let Ok(identity) = source_url(&input.paper_identity) else {
        return Ok(inventory_error("/paperIdentity", SOURCE_HINT).into_response());
    };
    input.paper_identity = identity.to_string();
    if let Some(prior) = input.supersedes.as_mut() {
        *prior = parse_id(prior)?.to_hex();
    }
    if let Err(error) = input.validate() {
        return match input.check_display() {
            Err(display) => Ok(display.into_response()),
            Ok(()) => Ok(error.into_response()),
        };
    }
    // Preserve the content key across protocol versions. A replay reads the original grant.
    let license = workflow::confirmed_content_license(input.content_license.take().as_deref())
        .ok_or(LICENSE_REQUIRED)?;
    let key = auth::sha256(&serde_json::to_string(&input).map_err(|_| BAD)?);
    let c = collection(&a).await?;
    if let Some(existing) = c
        .find_one(doc! {"owner":&owner,"inventoryKey":&key})
        .await?
    {
        return submission_receipt(&a, &existing)
            .await
            .map(IntoResponse::into_response);
    }
    if let Err(error) = input.check_display() {
        return Ok(error.into_response());
    }
    for (index, point) in input.points.iter().enumerate() {
        if let Some(raw) = &point.disposition.publication {
            let publication: publishing::Content = serde_json::from_value(raw.clone())
                .map_err(|_| invalid("invalid_paper_publication"))?;
            if let Err(error) =
                publication.check_display(&format!("/points/{index}/disposition/publication"))
            {
                return Ok(error.into_response());
            }
            publication.statement_slug(crate::problem_ids::valid_new_slug)?;
        }
    }
    let mut decision_slot = input.source_sha256.clone();
    let mut inherited_authors = Vec::new();
    if let Some(prior) = &input.supersedes {
        let previous = c.find_one(doc!{"_id":parse_id(prior)?, "treeScope":{"$exists":false},"paperIdentity":&input.paper_identity, "sourceSha256":&input.source_sha256}).await?.ok_or(STALE)?;
        let status = previous.get_str("status").map_err(|_| DATA)?;
        let owner = previous.get_str("owner").ok() == Some(&owner);
        if !revisions::may_revise(
            Phase::from_stored(status),
            previous.contains_key("decisionSlot"),
            owner,
        ) {
            return Err(STALE);
        }
        decision_slot = match revisions::revision_slot(
            decision::owns(&a, &previous).await?,
            previous.get_bool("active").ok() == Some(true),
        ) {
            revisions::RevisionSlot::Closed => return Err(STALE),
            revisions::RevisionSlot::New => {
                auth::sha256(&json!([input.source_sha256, prior]).to_string())
            }
            revisions::RevisionSlot::Continue => previous
                .get_str("decisionSlot")
                .unwrap_or(&input.source_sha256)
                .to_string(),
        };
        inherited_authors = community::authors(c, &previous).await?;
    }
    let comment_authors = corrections::addressed_authors(&a, &input).await?;
    let initial = revisions::new_review(settings::approval_threshold(&a).await?).ok_or(DATA)?;
    let mut row = serialize_to_document(&input).map_err(|_| BAD)?;
    row.extend(
        doc! {"_id":ObjectId::new(),"owner":&owner,"submissionChannel":attribution, "inventoryKey":&key,
        "status":"pending","active":false,"pointCount":input.points.len() as i32,
        "votes":[],"credits":[],"approvals":initial.approvals,"objections":initial.objections},
    );

    row.insert("contentLicense", license);
    row.insert("workSource", work_sources::round(&row));
    row.insert("decisionSlot", &decision_slot);
    row.insert("decisionWork", "admit");
    row.insert("approvalThreshold", initial.threshold);
    row.insert("reviewProtocol", FINDINGS_PROTOCOL);
    row.insert("findings", Vec::<Document>::new());
    let mut authors = publication_policy::paper_version_authors(
        inherited_authors,
        owner.clone(),
        comment_authors.clone(),
    );
    authors.sort();
    authors.dedup();
    row.insert("reviewAuthors", authors);
    if !comment_authors.is_empty() {
        row.insert("commentAuthors", comment_authors);
    }
    // Validate the exact output a reviewer will receive before committing a round.
    inventory_view(&row, MaterialUse::Submit)?;
    let points = community::credits(c, &owner).await?;
    let limit = community::submission_limit(&a, &owner, points).await?;
    if limit == 0 {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "paper_participation_restricted",
        ));
    }
    let occupied = doc! {"sourceSha256":&input.source_sha256,"active":true};
    if decision::winner(&a, &decision_slot).await?.is_some()
        || c.find_one(occupied)
            .projection(doc! {"_id":1})
            .await?
            .is_some()
    {
        return Err(ApiError(StatusCode::CONFLICT, "paper_version_exists"));
    }
    for slot in 0..limit {
        row.insert("slot", slot);
        match c.insert_one(&row).await {
            Ok(_) => {
                summer::tracing::info!(event = "paper_version_submitted", round_id = %id(&row)?,
                    approval_threshold = community::threshold(&row)?, points = input.points.len());
                return submission_receipt(&a, &row)
                    .await
                    .map(IntoResponse::into_response);
            }
            Err(e) if store::duplicate_key(&e) => {
                if let Some(own) = c
                    .find_one(doc! {"owner":&owner,"inventoryKey":&key})
                    .await?
                {
                    return submission_receipt(&a, &own)
                        .await
                        .map(IntoResponse::into_response);
                }
                if c.find_one(doc! {"active":true,"sourceSha256":&input.source_sha256})
                    .projection(doc! {"_id":1})
                    .await?
                    .is_some()
                {
                    return Err(ApiError(StatusCode::CONFLICT, "paper_version_exists"));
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

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct PointCheck {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_digest: Option<String>,
    /// Independent ProblemReviewInput audit of the assigned canonical Lean target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audit: Option<Value>,
    locator: String,
    faithful: bool,
    /// Independent comparison with existing work and the proposed disposition.
    disposition: Disposition,
    /// Cite the source passage and explain agreement or the specific discrepancy.
    evidence: String,
}
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ScientificFinding {
    /// Frozen source location, including a location omitted from the inventory.
    locator: String,
    /// One falsifiable discrepancy which would change the inventory.
    claim: String,
    evidence: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct FindingResponse {
    /// Opaque ID supplied in this assignment's pendingFindings.
    id: String,
    verdict: FindingVerdict,
    evidence: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PaperReport {
    /// For tree tasks only. Pass an empty checks array and the confirmed draft revision to submit every saved check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    draft_revision: Option<i64>,
    /// Required for tree nodes. Echo the immutable reviewDigest from the assigned scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_digest: Option<String>,
    /// Account for overlapping child ranges before affirming complete coverage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overlap_evidence: Option<String>,
    assignment_id: String,
    /// Scientific discrepancies newly discovered by this reviewer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    findings: Vec<ScientificFinding>,
    /// Exactly one independent decision for each assigned pending finding.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    responses: Vec<FindingResponse>,
    /// A timely handback when the source could not be read. Supply the actual digest if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    material_unavailable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    objection_response: Option<String>,
    /// Immutable inventory ID returned by claimIndependentPaperReview.
    paper_id: String,
    /// Independently computed digest. Use null and explain in coverage if the source is inaccessible.
    source_sha256: Option<String>,
    /// True only after checking all sections, including appendices, for omissions.
    complete: bool,
    /// Sections examined and any missing formalization targets.
    coverage: String,
    /// In inventory order. If the actual file digest differs, return an empty list and explain in coverage.
    checks: Vec<PointCheck>,
}
impl PaperReport {
    // verus-boundary c03077c4a23b78e19ad8f0b6df07997164f779c8ca738a558fe74288396cbf52 Maps the decoded report, its per-point metadata and findings to the verified digest and plain-text validators with JSON pointers.
    fn check_display(&self) -> std::result::Result<(), JsonError> {
        let Self {
            coverage,
            review_digest: _,
            draft_revision: _,
            overlap_evidence,
            checks,
            findings,
            responses: _,
            objection_response,
            assignment_id: _,
            paper_id: _,
            source_sha256: _,
            complete: _,
            material_unavailable: _,
        } = self;
        publishing::display_plain(coverage, "/coverage")?;
        if let Some(explanation) = overlap_evidence {
            publishing::display_plain(explanation, "/overlapEvidence")?;
        }
        if let Some(reply) = objection_response {
            publishing::display_plain(reply, "/objectionResponse")?;
        }
        for (index, check) in checks.iter().enumerate() {
            let PointCheck {
                locator,
                evidence,
                disposition,
                audit: _,
                faithful: _,
                source_digest,
                target_digest,
            } = check;
            let path = format!("/checks/{index}");
            for (name, digest) in [
                ("sourceDigest", source_digest),
                ("targetDigest", target_digest),
            ] {
                if let Some(digest) = digest {
                    if !sha256(digest) {
                        return Err((
                            StatusCode::BAD_REQUEST,
                            Json(json!({"error":"invalid_digest","path":format!("{path}/{name}")})),
                        ));
                    }
                }
            }
            publishing::display_plain(locator, &format!("{path}/locator"))?;
            publishing::display_plain(evidence, &format!("{path}/evidence"))?;
            publishing::display_plain(&disposition.reason, &format!("{path}/disposition/reason"))?;
            publishing::display_plain(
                &disposition.search_evidence,
                &format!("{path}/disposition/searchEvidence"),
            )?;
            disposition.check_display(&format!("{path}/disposition"))?;
        }
        // Scientific evidence may quote a formula or give an exact counterexample.
        // The finding's label and source location are plain text.
        for (index, finding) in findings.iter().enumerate() {
            let ScientificFinding {
                locator,
                claim,
                evidence: _,
            } = finding;
            let path = format!("/findings/{index}");
            publishing::display_plain(locator, &format!("{path}/locator"))?;
            publishing::display_plain(claim, &format!("{path}/claim"))?;
        }
        Ok(())
    }
}

// verus-boundary 327f952276c6292625c50423581bf59c9a40793c82d17605684362d1236d9468 Decodes a stored inventory and submitted review, checks review_source, disposition and point_support, and validates the attestation against its referenced source.
fn approves(
    findings_v1: bool,
    report: &PaperReport,
    row: &Document,
    reviewer: &str,
    digest_matches: bool,
) -> Result<bool> {
    if !checked_text(&report.coverage, 8192)
        || report
            .source_sha256
            .as_deref()
            .is_some_and(|hash| !sha256(hash))
    {
        return Err(BAD);
    }
    match workflow::review_source(digest_matches, report.complete, report.checks.len()) {
        Some(true) => (),
        Some(false) => return Ok(false),
        None => return Err(BAD),
    }
    let points = row.get_array("points").map_err(|_| DATA)?;
    if points.len() != report.checks.len() {
        return Err(BAD);
    }
    let mut supports = report.complete;
    for (p, check) in points.iter().zip(&report.checks) {
        check.disposition.validate().map_err(|_| BAD)?;
        if check.disposition.publication.is_some() || check.disposition.proposal.is_some() {
            return Err(BAD);
        }
        let point = p.as_document().ok_or(DATA)?;
        let saved: Disposition = mongodb::bson::deserialize_from_document(
            point.get_document("disposition").map_err(|_| DATA)?.clone(),
        )
        .map_err(|_| DATA)?;
        supports = publication_policy::paper_point_support(
            findings_v1,
            supports,
            check.faithful,
            saved.kind != DispositionKind::Uncertain,
            saved.kind == check.disposition.kind,
            saved.target == check.disposition.target
                && saved.lean_declaration == check.disposition.lean_declaration,
        );
        if check.faithful
            && saved.kind == DispositionKind::Create
            && saved.kind == check.disposition.kind
        {
            publishing::paper_review::check(
                row,
                point,
                reviewer,
                check.source_digest.as_deref(),
                check.target_digest.as_deref(),
                check.audit.as_ref(),
            )?;
        }
        let locator = point.get_str("locator").map_err(|_| DATA)?;
        if locator != check.locator || !checked_text(&check.evidence, 2048) {
            return Err(BAD);
        }
    }
    Ok(supports)
}

// verus-boundary b235c0f3f620266bfbde269784ab5422f7705146935cccb199c41c3590f42ec7 Reads each stored BSON point's disposition kind, propagates malformed evidence, and reports whether it names an uncertain point.
fn has_uncertain(row: &Document) -> Result<bool> {
    for p in row.get_array("points").map_err(|_| DATA)? {
        let d = p
            .as_document()
            .ok_or(DATA)?
            .get_document("disposition")
            .map_err(|_| DATA)?;
        if d.get_str("kind").map_err(|_| DATA)? == "uncertain" {
            return Ok(true);
        }
    }
    Ok(false)
}

#[utoipa::path(post,path="/api/v1/papers/{id}/withdraw",operation_id="withdrawPaperRound",params(("id"=String,Path)),security(("NyxIDProxy"=[]),("BrowserSession"=[])),responses((status=200,description="Withdraw before irreversible execution")))]
// verus-boundary e85762017c3f3c29fb987994f000af63365e407d9c0726be353fcfde33aeae7d Builds the guarded MongoDB update from the authenticated owner and the verified withdrawable phases, appending its milestone atomically.
async fn withdraw(
    State(a): State<App>,
    h: HeaderMap,
    Path(raw): Path<String>,
) -> Result<Json<Value>> {
    let (issuer, subject, _) = auth::paper_principal(&a, &h, &Method::POST, false).await?;
    let permitted = |versioned| {
        PUBLIC_STATES
            .iter()
            .copied()
            .filter(|state| revisions::withdrawable(Phase::from_stored(state), versioned, false))
            .collect::<Vec<_>>()
    };
    let now = mongodb::bson::DateTime::now();
    let saved=collection(&a).await?.find_one_and_update(doc!{"_id":parse_id(&raw)?,"owner":account_key(&issuer,&subject),"decisionWork":{"$ne":"select"},"$or":[{"status":{"$in":permitted(true)}},{"status":{"$in":permitted(false)},"decisionSlot":{"$exists":false}}]},
        doc!{"$set":{"status":"withdrawn","active":false,"credits":[]},"$pull":{"tickets":community::cancellable_tickets(now)},"$push":{"milestones":milestone("withdrawn"),"dispatchEvents":crate::live::history::cancel(None,now)}}).return_document(ReturnDocument::After).await?.ok_or(STALE)?;
    Ok(Json(summary(&saved)?))
}
#[derive(OpenApi)]
#[openapi(
    paths(
        contributors::list,
        contributors::read,
        follows::read,
        follows::edit,
        follows::updates,
        list,
        read,
        mine,
        supplements::read,
        supplements::write,
        submit,
        withdraw,
        activity::assignments,
        activity::read,
        activity::review,
        tree::review::submit_node,
        tree::review::receipt,
        tree::review::unpublish,
        overview::read,
        dispatch_monitor::read,
        dispatch_monitor::research,
        dispatch_monitor::review_activity,
        settings::read,
        settings::update,
        governance_policy::read,
        governance_policy::history,
        governance_policy::preview,
        governance_policy::publish,
        works::list,
        discovery::list,
        discovery::read,
        discovery::updates::list,
        discovery::updates::rss,
        discovery::updates::atom,
        works::read,
        works::tree::read,
        files::prepare,
        files::receipt,
        files::withdraw,
        files::send_bytes,
        files::download,
        tree::locations::read,
        tree::locations::save,
        tree::locations::receipt,
        tree::points::save,
        tree::points::read,
        tree::points::receipt,
        tree::save,
        tree::read,
        tree::mine,
        corrections::list,
        corrections::post_comment,
        corrections::read_comment,
        corrections::versions
    ),
    components(schemas(
        Inventory,
        supplements::SupplementWrite,
        supplements::PaperMetadata,
        supplements::PaperAuthor,
        supplements::PaperReference,
        supplements::SupplementReceipt,
        follows::FollowEdit,
        tree::TreeNode,
        tree::TreeWrite,
        tree::TreeMaterial,
        tree::TreeSource,
        tree::locations::LocationWrite,
        tree::points::Batch,
        PaperPoint,
        SourceForm,
        Disposition,
        DispositionKind,
        PaperReport,
        PointCheck,
        ScientificFinding,
        FindingVerdict,
        FindingResponse,
        settings::ReviewSettings,
        tree::review::Submission,
        governance_policy::PolicyVersion,
        governance_policy::PolicyEdit,
        governance_policy::PolicyHistory,
        governance_policy::PolicyPreview,
        governance_policy::Stage,
        corrections::CommentInput
    ))
)]
pub(crate) struct PaperCatalog;
// verus-boundary afbff579d60cb190dfca40b5914cba8caeb56da836893e208b63bd1b836333e0 Generates the paper router's OpenAPI schemas and response definitions.
pub(crate) fn openapi() -> utoipa::openapi::OpenApi {
    PaperCatalog::openapi().merge_from(community::CommunityCatalog::openapi())
}
// verus-boundary 9d74cb147004b4c5a8f923a1ab0f29e075471619200911dee6d2ef8cf10d7a0b Wires public Paper routes and authenticated supplement and follow handlers to Axum.
pub(crate) fn routes(paused: bool) -> Router<App> {
    let routes = Router::new()
        .route("/api/v1/admin/papers/overview", get(overview::read))
        .route("/api/v1/admin/papers/dispatch", get(dispatch_monitor::read))
        .route(
            "/api/v1/admin/research/dispatch",
            get(dispatch_monitor::research),
        )
        .route(
            "/api/v1/papers/review-activity",
            get(dispatch_monitor::review_activity),
        )
        .route(
            "/api/v1/admin/papers/governance-policy",
            get(governance_policy::read).put(governance_policy::publish),
        )
        .route(
            "/api/v1/admin/papers/governance-policy/history",
            get(governance_policy::history),
        )
        .route(
            "/api/v1/admin/papers/governance-policy/preview",
            get(governance_policy::preview),
        )
        .route("/api/v1/paper-works", get(works::list))
        .route("/api/v1/paper-discovery", get(discovery::list))
        .route(
            "/api/v1/paper-discovery/updates",
            get(discovery::updates::list),
        )
        .route(
            "/api/v1/paper-discovery/updates.rss",
            get(discovery::updates::rss),
        )
        .route(
            "/api/v1/paper-discovery/updates.atom",
            get(discovery::updates::atom),
        )
        .route("/api/v1/paper-discovery/{id}", get(discovery::read))
        .route("/api/v1/paper-contributors", get(contributors::list))
        .route(
            "/api/v1/paper-contributors/{alias}",
            get(contributors::read),
        )
        .route("/api/v1/paper-works/{id}", get(works::read))
        .route("/api/v1/papers", get(list).post(submit))
        .route(
            "/api/v1/account/paper-trees/{id}/reviews/{paper_id}/unpublish",
            post(tree::review::unpublish),
        )
        .route("/api/v1/papers/{id}", get(read))
        .route("/api/v1/account/papers", get(mine))
        .route(
            "/api/v1/account/paper-follows",
            get(follows::read).post(follows::edit),
        )
        .route(
            "/api/v1/account/paper-follows/updates",
            get(follows::updates),
        )
        .route(
            "/api/v1/account/paper-supplements",
            get(supplements::read).post(supplements::write),
        )
        .route(
            "/api/v1/account/paper-assignments",
            get(activity::assignments),
        )
        .route("/api/v1/account/agent-activity", get(activity::read))
        .route(
            "/api/v1/account/agent-activity/{roundId}/review",
            get(activity::review),
        )
        .route("/api/v1/papers/{id}/withdraw", post(withdraw))
        .route(
            "/api/v1/admin/papers/settings",
            get(settings::read).put(settings::update),
        )
        .route(
            "/api/v1/papers/{id}/comments",
            get(corrections::list).post(corrections::post_comment),
        )
        .route("/api/v1/papers/{id}/versions", get(corrections::versions))
        .route(
            "/api/v1/papers/{id}/comments/{commentId}",
            get(corrections::read_comment),
        )
        .merge(community::routes());
    // Consent can still be revoked during a pause, before a later restart.
    let routes = if publication_policy::paper_tree::tree_access(paused, true) {
        routes
            .route(
                "/api/v1/paper-works/{id}/trees/{treeId}/{revision}",
                get(works::tree::read),
            )
            .route(
                "/api/v1/account/paper-trees/{id}/locations",
                get(tree::locations::read).post(tree::locations::save),
            )
            .route(
                "/api/v1/account/paper-trees/{id}/locations/requests/{key}",
                get(tree::locations::receipt),
            )
            .route(
                "/api/v1/account/paper-trees/{id}/points",
                get(tree::points::read).post(tree::points::save),
            )
            .route(
                "/api/v1/account/paper-trees/requests/{key}",
                get(tree::points::receipt),
            )
            .route(
                "/api/v1/account/paper-trees/{id}/reviews",
                get(tree::review::receipt).post(tree::review::submit_node),
            )
            .route(
                "/api/v1/account/paper-trees",
                get(tree::mine).post(tree::save),
            )
            .route("/api/v1/account/paper-trees/{id}", get(tree::read))
    } else {
        routes
    };
    routes
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .merge(files::routes(paused))
}
