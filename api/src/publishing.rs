use super::*;
use crate::catalog_policy::portal::{SourceForm, SourceFormSelection, SourceFormWrite};
use crate::tags::{english_key, legacy_key, saved_key, Tag, TagCategory, TagKeyAlias};
use axum::{
    extract::{rejection::JsonRejection, DefaultBodyLimit, Path, Query},
    http::Method,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{self, doc, oid::ObjectId, DateTime, Document},
    options::ReturnDocument,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

mod archive;
pub(crate) mod paper_review;

#[path = "source_correction.rs"]
mod source_correction;

pub(crate) use source_correction::{
    confirm_generated_correction, correction_input, idle as source_correction_idle,
    CONFLICT as SOURCE_CORRECTION_CONFLICT,
};

const PAGE_SIZE: usize = 20;
pub(super) const BAD_DATA: ApiError =
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, "invalid_problem_data");
const REVISION_CONFLICT: ApiError = ApiError(StatusCode::CONFLICT, "problem_revision_conflict");
const NOT_PUBLISHED: ApiError = ApiError(StatusCode::CONFLICT, "problem_not_published");
pub(crate) const MAX_SUBJECT_BYTES: usize = 192;

// verus-boundary 1a969820b784983d8fed2cba04c8be48f9dad43fe18e0bb11400e4bde039614d Registers the Axum publication, review and metadata endpoints and their body-size limit.
pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/problems/publications", post(publish_content))
        .route("/api/v1/admin/problems", get(list).post(create))
        .route(
            "/api/v1/admin/problems/{id}",
            get(read).put(save).delete(delete_problem),
        )
        .route("/api/v1/admin/problems/{id}/publish", post(publish))
        .route("/api/v1/admin/problems/{id}/recover", post(recover))
        .route("/api/v1/admin/problems/{id}/archive", post(archive::submit))
        .route(
            "/api/v1/admin/problems/{id}/source-correction",
            post(source_correction::submit),
        )
        .route(
            "/api/v1/admin/problems/{id}/title-erratum",
            post(source_correction::sign_title_erratum),
        )
        .route(
            "/api/v1/admin/problems/{id}/review",
            get(review_context).post(review_problem),
        )
        .route(
            "/api/v1/admin/problems/{id}/metadata",
            axum::routing::patch(edit_metadata),
        )
        .layer(DefaultBodyLimit::max(256 * 1024))
}

type Body<T> = std::result::Result<Json<T>, JsonRejection>;

// verus-boundary c387c362bbf3d97ac01ca9deb9d705826cc4d79b5134ce69b38c5150febaa2e0 Passes all scalar values of a stored display string to the same formula predicate used on intake.
pub(crate) fn readable_plain(text: &str) -> Option<&str> {
    crate::repository_policy::readable_public_prose(
        &text.chars().collect::<Vec<_>>(),
        !text.trim().is_empty(),
    )
    .then_some(text)
}

// Project only the visible prose. Keep the exact source document for review and replay.
// verus-boundary 961ec2e9e9244402af45f308dcc69943edeed24d83e7e986d03fe1c673e00171 Adapts JSON display fields and paragraph boundaries to readable_plain and inserts the requested source fallback.
pub(crate) fn reading_field(data: &mut Value, key: &str, fallback: &str) {
    let Some(text) = data.get(key).and_then(Value::as_str) else {
        return;
    };
    if text.is_empty() || readable_plain(text).is_some() {
        return;
    }
    let paragraphs: Vec<_> = text.split("\n\n").filter_map(readable_plain).collect();
    data[key] = if paragraphs.is_empty() {
        json!(fallback)
    } else {
        json!(paragraphs.join("\n\n"))
    };
}

/// Field validator shared by derived request DTOs and nested publication documents.
// verus-boundary 122171e2f8915e8cc6130ea6255e04df30613c32b93d2e97bdc69a486eeb49a2 Pass the exact submitted Unicode scalars to contains_display_formula and return validator’s field error.
pub(crate) fn plain_text(text: &str) -> std::result::Result<(), validator::ValidationError> {
    if crate::repository_policy::contains_display_formula(&text.chars().collect::<Vec<_>>()) {
        Err(validator::ValidationError::new("formula_in_plain_text"))
    } else {
        Ok(())
    }
}

// verus-boundary 147a637ed7d0adf74642697ea7c71a5f8bdafa23e3bf6066e68000c32fab80e1 Encode the offending pointer with the HTTP 400 validation diagnostic.
pub(crate) fn formula_field_error(path: &str) -> JsonError {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error":"formula_in_plain_text", "path":path,
                    "diagnostic":"Use plain language in this field."})),
    )
}

// verus-boundary 6449027eca4fc25a8b5c4df3fc8940963cdad35f0d320a3c43c3c01acfc76185 Map the field validator result to the pointer used by the submitting HTTP route.
pub(crate) fn display_plain(text: &str, path: &str) -> std::result::Result<(), JsonError> {
    plain_text(text).map_err(|_| formula_field_error(path))
}

// verus-boundary b14a998c0adb7601e8e837c2737dcb0610a56e46ee2d2c098156631a2e103c81 Reads the labelled digest and byte-location tokens of each source line and applies source_receipt_line.
fn display_source(text: &str, path: &str) -> std::result::Result<(), JsonError> {
    for line in text.lines().map(str::trim) {
        let receipt = [
            "Source SHA-256:",
            "Target SHA-256:",
            "Public package SHA-256:",
        ]
        .into_iter()
        .find_map(|label| line.strip_prefix(label));
        let digest =
            |value: &str| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit());
        let locator = line
            .strip_prefix("Statement location:")
            .unwrap_or(line)
            .trim();
        if crate::repository_policy::source_receipt_line(
            receipt.is_some(),
            receipt.is_some_and(|value| digest(value.trim())),
            line.starts_with("Mathesis target: mathesis-papers/"),
            locator.starts_with("quote_"),
            locator.contains(": bytes ") && locator.contains(".."),
            locator
                .rsplit_once(" sha256 ")
                .is_some_and(|(_, value)| digest(value)),
        ) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error":"machine_provenance_in_reference","path":path,
                    "diagnostic":"Cite the work with a readable section, theorem or page. Keep verification receipts with the frozen evidence."
                })),
            ));
        }
    }
    Ok(())
}

// verus-boundary 7291ce02658fb35535b7199c6d833acc4e5b4896de8554eba9563d6ba9a9059a Walks the Serde document using escaped JSON Pointer tokens and checks each text leaf against the verified placement and formula rules.
fn display_tree<'a>(
    value: &'a Value,
    segments: &mut Vec<&'a str>,
    prefix: &str,
    correction: bool,
) -> std::result::Result<(), JsonError> {
    use crate::repository_policy::{
        non_prose_publication_field, PublicationTextKey as Key, PublicationTextLocation as Location,
    };
    match value {
        Value::String(text) => {
            let Some((field, parent)) = segments.split_last() else {
                return Ok(());
            };
            let location = match parent {
                [] if correction => Location::Correction,
                [] => Location::Document,
                ["translations", locale] if !correction && registered_locale(locale).is_some() => {
                    Location::Translation
                }
                ["en" | "zh"] if correction => Location::Translation,
                ["references", index] if !correction && index.parse::<usize>().is_ok() => {
                    Location::Reference
                }
                _ => Location::Other,
            };
            let key = match *field {
                "statement" => Key::Statement,
                "assumptions" => Key::Assumptions,
                "leanStatement" => Key::LeanStatement,
                "url" => Key::Url,
                _ => Key::Other,
            };
            if non_prose_publication_field(location, key) {
                return Ok(());
            }
            let mut path = String::from(prefix);
            for segment in segments.iter() {
                path.push('/');
                path.push_str(&segment.replace('~', "~0").replace('/', "~1"));
            }
            if matches!(*field, "source" | "citation" | "locator") {
                display_source(text, &path)?;
            }
            if let Err(mut error) = display_plain(text, &path) {
                if *field == "title"
                    && matches!(location, Location::Document | Location::Translation)
                {
                    error.1 .0["error"] = json!("formula_in_problem_title");
                }
                return Err(error);
            }
        }
        Value::Object(fields) => {
            for (name, child) in fields {
                segments.push(name);
                display_tree(child, segments, prefix, correction)?;
                segments.pop();
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                let index = index.to_string();
                let mut item_segments = segments.clone();
                item_segments.push(&index);
                display_tree(child, &mut item_segments, prefix, correction)?;
            }
        }
        _ => {}
    }
    Ok(())
}

// verus-boundary 26e185654b57135c1d3243435b186312480f12f06db2743e6a60e124cbb412ee Converts the typed publication or correction to its exact Serde wire shape before traversing its strings.
fn display_fields(
    input: &impl Serialize,
    prefix: &str,
    correction: bool,
) -> std::result::Result<(), JsonError> {
    let value = serde_json::to_value(input).map_err(|_| BAD_DATA)?;
    display_tree(&value, &mut Vec::new(), prefix, correction)
}

// verus-boundary f8168a5e534b448795d33b5bd765a9ba71963d2e7acf7583a87f813ecc7da679 Extracts the user-supplied reading notes from a Mathesis proposal and reports the exact path of any invalid note.
pub(crate) fn display_review_reading(
    proposal: &Value,
    prefix: &str,
) -> std::result::Result<(), JsonError> {
    display_tree(&proposal["reading"], &mut vec!["reading"], prefix, false)
}

// verus-boundary 392fbf7dd7d48af33bd1ee366656b3913d52c004c16134bb3273f03ac225230f Maps Axum JSON rejection statuses to publication API errors.
fn input<T>(body: Body<T>) -> Result<T> {
    body.map(|Json(value)| value)
        .map_err(|error| match error.status() {
            StatusCode::UNSUPPORTED_MEDIA_TYPE => ApiError(error.status(), "expected_json"),
            StatusCode::PAYLOAD_TOO_LARGE => ApiError(error.status(), "input_too_large"),
            _ => invalid("invalid_problem_input"),
        })
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Reference {
    citation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    locator: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    translations: BTreeMap<String, ReferenceTranslation>,
    // Omission by older clients preserves an unchanged citation's annotation.
    // Explicit null removes it. Writes normalize null to an absent BSON field.
    #[serde(
        deserialize_with = "present_optional",
        skip_serializing_if = "Option::is_none"
    )]
    role: Option<Option<String>>,
    #[serde(
        deserialize_with = "present_optional",
        skip_serializing_if = "Option::is_none"
    )]
    origin: Option<Option<Origin>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    as_of: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    contribution: Option<Contribution>,
}

// verus-boundary cd334f735fccf5dde41f7f52da3ec803a6933327654fdcf28f39dfcc744408e4 Decodes supplied JSON null and values while preserving missing-field semantics for serde.
fn present_optional<'de, D, T>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Origin {
    #[serde(default)]
    proposers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_year: Option<u16>,
}

impl Origin {
    // verus-boundary 0ef68c9c37b6fff471e8d6ca9dca351daf2dddc384ede31a3bd5b40759dad203 Trims source names and applies reference_origin and subject_name to author counts, years and names.
    fn normalize(&mut self) -> Result<()> {
        if !crate::repository_policy::reference_origin(
            self.proposers.len(),
            self.year,
            self.source_year,
        ) {
            return Err(invalid("invalid_reference_origin"));
        }
        for name in &mut self.proposers {
            *name = name.trim().to_owned();
            if !crate::repository_policy::subject_name(
                name.len(),
                320,
                name.chars().any(char::is_control),
            ) {
                return Err(invalid("invalid_reference_origin"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Contribution {
    kind: String,
    proof_sha: String,
    explanation: Explanation,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Explanation {
    en: String,
    zh: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ReferenceTranslation {
    #[serde(skip_serializing_if = "String::is_empty")]
    citation: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    locator: String,
}

impl Reference {
    // verus-boundary 38bb0fd9589970946e61ddc6e5a0a9533da734109d036766a351a049ae5c5769 Projects the inner value from the optional serde role field for evidence rendering.
    fn role(&self) -> Option<&str> {
        self.role.as_ref().and_then(Option::as_deref)
    }

    // verus-boundary 13752e7b3a705fce249c13076e2c93f56e6fb74b185358eb74a1027993451766 Projects readable_plain translations and work_sources::identity from the source URL into the localized reference response.
    pub(crate) fn localized(&self, locale: &str) -> problems::Reference {
        let translations =
            || display_locales(locale).filter_map(|code| self.translations.get(code));
        problems::Reference {
            citation: translations()
                .map(|text| text.citation.as_str())
                .chain([self.citation.as_str()])
                .find_map(readable_plain)
                .map(str::to_owned)
                .or_else(|| {
                    let id = crate::papers::work_sources::identity(self.url.as_deref()?, false)?;
                    readable_plain(&id).map(str::to_owned)
                })
                .unwrap_or_else(|| {
                    if locale == "zh" {
                        "参考文献"
                    } else {
                        "Reference"
                    }
                    .to_owned()
                }),
            locator: translations()
                .map(|text| text.locator.as_str())
                .chain(self.locator.as_deref())
                .find_map(readable_plain)
                .map(str::to_owned),
            url: self.url.clone(),
            role: self.role().and_then(readable_plain).map(str::to_owned),
            as_of: self
                .as_of
                .as_deref()
                .and_then(readable_plain)
                .map(str::to_owned),
        }
    }
}

// verus-boundary 5e4dd7893c880ba303c9bcc9155ed5bacac1b75d8f172001cc0e33ae6e3a1285 Projects stored references into API records using first_literature_role, replace_open_date, visible_claim and the catalog label selector.
pub(crate) fn literature(
    references: &[Reference],
    original_authors: &[String],
    locale: &str,
    verified_sha: Option<&str>,
) -> problems::Literature {
    use crate::repository_policy::{first_literature_role, replace_open_date, visible_claim};

    let mut roles = Vec::new();
    let mut open_as_of: Option<&str> = None;
    let mut contribution = None;
    let mut origin = None;
    for (reference_index, reference) in references.iter().enumerate() {
        if let Some(Some(source)) = &reference.origin {
            origin = Some(problems::LiteratureOrigin {
                proposers: source.proposers.clone(),
                year: source.year,
                source_year: source.source_year,
                reference_index,
            });
        }
        let Some(role) = reference.role() else {
            continue;
        };
        if first_literature_role(&roles, role.as_bytes()) {
            roles.push(role.to_owned());
        }
        let candidate = reference.as_of.as_deref();
        if replace_open_date(
            role.as_bytes(),
            open_as_of.map(str::as_bytes),
            candidate.map(str::as_bytes),
        ) {
            open_as_of = candidate;
        }
        if let Some(claim) = &reference.contribution {
            if visible_claim(verified_sha.map(str::as_bytes), claim.proof_sha.as_bytes()) {
                let (preferred, alternate) = if locale == "zh" {
                    (&claim.explanation.zh, &claim.explanation.en)
                } else {
                    (&claim.explanation.en, &claim.explanation.zh)
                };
                let explanation = readable_plain(preferred)
                    .or_else(|| readable_plain(alternate))
                    .unwrap_or_default();
                contribution = Some(problems::LiteratureContribution {
                    kind: claim.kind.clone(),
                    explanation: explanation.to_owned(),
                    proof_sha: claim.proof_sha.clone(),
                    reference_index,
                });
            }
        }
    }
    let mut literature = problems::Literature {
        roles,
        original_authors: original_authors.to_vec(),
        open_as_of: open_as_of.map(str::to_owned),
        contribution,
        origin,
    };
    literature.public_text();
    literature
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubjectLabel {
    key: String,
    label: String,
}

type Translations = BTreeMap<String, Translation>;

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Translation {
    #[serde(skip_serializing_if = "String::is_empty")]
    title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    statement: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    assumptions: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    subjects: Vec<SubjectLabel>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct TargetRegistration {
    pub kind: String,
    pub locator: String,
    pub authors: Vec<String>,
    pub prior_credit: String,
    pub value: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ReplacementAttestation {
    VerifiedIndependentContentReview,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SourceReview {
    pub reviewer_subject: String,
    pub submission_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_attestation: Option<ReplacementAttestation>,
    pub reviewer: String,
    pub source_revision: String,
    pub target_digest: String,
    pub proposal: Value,
    pub audit: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewSubmission {
    revision: i64,
    source_revision: String,
    target_digest: String,
    proposal: Value,
    audit: Value,
    replacement_attestation: Option<ReplacementAttestation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct FrozenRegistration {
    pub registration: TargetRegistration,
    pub reading: BTreeMap<String, Value>,
}

// Mathesis checks each source and reading field with reviewed_text when it loads a preparing row.
// verus-boundary f8fee6318443bee04008bab495cb1aa4bdd53606fbf07959906fc87bd37a9079 Supplies Unicode-trimmed lengths, NUL and Mathesis placeholder observations to reviewed_text.
fn complete_text(value: &str) -> bool {
    crate::repository_policy::reviewed_text(
        value.trim().len(),
        value.len(),
        value.contains('\0'),
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "todo"
                | "tbd"
                | "pending"
                | "unknown"
                | "n/a"
                | "..."
                | "…"
                | "not reviewed"
                | "to be determined"
                | "see above"
                | "see paper"
                | "see source"
                | "same as source"
        ),
    )
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Content {
    #[serde(skip_serializing_if = "Option::is_none")]
    target_registration: Option<TargetRegistration>,
    translations: Translations,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    statement_slug: Option<String>,
    statement: String,
    source: String,
    assumptions: String,
    lean_statement: String,
    lean_input_kind: LeanInputKind,
    #[serde(default, deserialize_with = "present_array")]
    tags: Option<Vec<Tag>>,
    subjects: Vec<String>,
    references: Vec<Reference>,
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LeanInputKind {
    /// A standalone Lean 4 module preserved verbatim, including any state machine or specification definitions.
    #[default]
    File,
    /// A closed Lean Prop expression wrapped in the standard Mathlib template.
    Proposition,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Frozen {
    /// Verbatim citation included in the pre-reviewed paper manuscript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_citation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_registration: Option<FrozenRegistration>,
    pub title: String,
    pub statement: String,
    pub source: String,
    pub assumptions: String,
    pub lean_statement: String,
    #[serde(default)]
    pub lean_input_kind: LeanInputKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manuscript: Option<RevisedManuscript>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_replacement: Option<TargetReplacement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TargetReplacement {
    pub subject: String,
    pub source_revision: String,
    pub target_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RevisedManuscript {
    pub previous_revision: String,
    pub chinese_assumptions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chinese_source: Option<String>,
    // Earlier revisions must still render the exact bytes pinned in GitHub.
    #[serde(default)]
    pub show_chinese_title: bool,
    #[serde(default)]
    pub show_registration_kind: bool,
    #[serde(default)]
    pub show_values: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DraftEdit {
    revision: i64,
    content: Content,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MetadataEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    translations: Option<Translations>,
    #[serde(skip_serializing)]
    revision: i64,
    title: String,
    #[serde(default, deserialize_with = "present_array")]
    tags: Option<Vec<Tag>>,
    #[serde(default, deserialize_with = "present_array")]
    subjects: Option<Vec<String>>,
    references: Vec<Reference>,
}

// verus-boundary 46cf28b31be1423f7d4a21f6b8d4e1bc46e3dfbd3588212412a5f2dba9f1ce38 Decodes a present JSON array with serde so omitted fields can retain previous values.
fn present_array<'de, D, T>(deserializer: D) -> std::result::Result<Option<Vec<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Vec::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publish {
    revision: i64,
}

// verus-boundary 27abf9021bca78e18f94e47de295fcd6e8a7484f3dd5f1b7924908a3769ba68f Supplies the Unicode control-character observation and UTF-8 length to publishable_text.
fn validate_text(text: &str, max: usize) -> Result<()> {
    if !crate::repository_policy::publishable_text(
        text.len(),
        max,
        text.chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
    ) {
        return Err(invalid("invalid_problem_input"));
    }
    Ok(())
}

// verus-boundary b80515b3425f93f0abec4bb8fab82e2105447043a49453efbb6a1fae75ebecc7 Trims the incoming translation after validate_text checks its byte limit.
fn normalize_translation(text: &mut String, limit: usize) -> Result<()> {
    validate_text(text, limit)?;
    *text = text.trim().to_owned();
    Ok(())
}

// verus-boundary d0b98d080370af568d2cba24551715bc4132dc075a2d089532ca162909b7eb13 Trims UTF-8 text and applies subject_name to the proposed label and control characters.
fn normalize_subject(subject: &mut String) -> Result<()> {
    *subject = subject.trim().to_owned();
    validate_text(subject, MAX_SUBJECT_BYTES)?;
    if !crate::repository_policy::subject_name(
        subject.len(),
        MAX_SUBJECT_BYTES,
        subject.chars().any(char::is_control),
    ) {
        return Err(invalid("invalid_subject"));
    }
    Ok(())
}

// verus-boundary cc2340889f6b02aff4d7d87ea1f340eead699c21472ff8c2b1c34f4116068d58 Maps localized title, statement, source and subject values through the text and subject validators.
fn normalize_translations(translations: &mut Translations, subjects: &[String]) -> Result<()> {
    for (locale, text) in translations.iter_mut() {
        if registered_locale(locale).is_none() {
            return Err(invalid("invalid_problem_locale"));
        }
        for (field, limit) in [
            (&mut text.title, 320),
            (&mut text.statement, 32 * 1024),
            (&mut text.source, 8192),
            (&mut text.assumptions, 32 * 1024),
        ] {
            normalize_translation(field, limit)?;
        }
        let mut keys = HashSet::new();
        for subject in &mut text.subjects {
            normalize_subject(&mut subject.key)?;
            normalize_subject(&mut subject.label)?;
            if !subjects.contains(&subject.key) || !keys.insert(&subject.key) {
                return Err(invalid("invalid_subject_translation"));
            }
        }
    }
    translations.retain(|_, text| {
        !(text.title.is_empty()
            && text.statement.is_empty()
            && text.source.is_empty()
            && text.assumptions.is_empty()
            && text.subjects.is_empty())
    });
    Ok(())
}

// verus-boundary fcd7e08989bff5c49e38e7954eca38359138c46230dcddd08422ca06359aa0be Projects legacy subject identifiers and localized labels into publication Tag records.
fn tags_from_subjects(
    subjects: &[String],
    translations: &Translations,
    saved_tags: &[Tag],
    aliases: &[TagKeyAlias],
) -> Vec<Tag> {
    let label = |locale: &str, key: &str| {
        translations
            .get(locale)?
            .subjects
            .iter()
            .find(|subject| subject.key == key)
            .map(|entry| entry.label.as_str())
    };
    subjects
        .iter()
        .map(|key| {
            let en = label("en", key);
            let zh = label("zh", key);
            if let Some(saved) = saved_tags
                .iter()
                .find(|tag| tag.key == saved_key(key, aliases))
            {
                Tag {
                    en: en.unwrap_or(&saved.en).to_owned(),
                    zh: zh.unwrap_or(&saved.zh).to_owned(),
                    ..saved.clone()
                }
            } else {
                Tag::from_subject(key, en, zh)
            }
        })
        .collect()
}

// verus-boundary bd310e4ff05caaf846b4a621b29bd2dc07f09e4aa139c267a28401204e6ccb90 Derives canonical and legacy tag strings and applies disambiguate_tag and record_alias when updating aliases.
fn assign_keys(
    tags: &mut Vec<Tag>,
    aliases: &mut Vec<TagKeyAlias>,
    historical: bool,
) -> Result<()> {
    if historical {
        tags.retain(|tag| tag.category.is_editorial());
        aliases.retain(|alias| alias.category.is_editorial());
    }
    let mut reserved: HashSet<String> = tags
        .iter()
        .filter(|tag| english_key(&tag.key).as_deref() == Some(&tag.key))
        .map(|tag| tag.key.clone())
        .collect();
    let mut assigned = HashSet::new();
    for tag in tags.iter_mut() {
        let original = tag.key.as_str();
        let mut key = match aliases.iter().find(|item| item.alias == original) {
            Some(item) => item.key.clone(),
            None if historical => legacy_key(original),
            None => english_key(original)
                .filter(|key| key == original)
                .ok_or_else(|| invalid("invalid_tag_key"))?,
        };
        if crate::repository_policy::disambiguate_tag(
            key != original,
            historical,
            reserved.contains(&key),
            assigned.contains(&key),
        ) {
            let base = crate::tags::disambiguated_key(original);
            key = base.clone();
            let mut suffix = 2;
            while reserved.contains(&key) || assigned.contains(&key) {
                key = format!("{base}-{suffix}");
                suffix += 1;
            }
        }
        if !assigned.insert(key.clone()) || (key != original && !reserved.insert(key.clone())) {
            return Err(invalid("duplicate_tag_key"));
        }
        if crate::repository_policy::record_alias(
            original != key,
            aliases
                .iter()
                .any(|item| item.alias == original && item.key == key),
        ) {
            aliases.push(TagKeyAlias {
                alias: original.to_owned(),
                key: key.clone(),
                category: tag.category,
            });
        }
        tag.key = key;
    }
    aliases.retain_mut(|item| {
        let Some(tag) = tags.iter().find(|tag| tag.key == item.key) else {
            return false;
        };
        item.category = tag.category;
        true
    });
    Ok(())
}

// verus-boundary 1ac0531beb9b8b819626864fd03662efcd0d8f335ca5ba767416ab131976890b Adds missing localized JSON subject labels from already registered tag translations.
fn complete_subject_labels(
    subjects: &[String],
    translations: &mut Translations,
    tags: &[Tag],
    aliases: &[TagKeyAlias],
) -> bool {
    let mut changed = false;
    for subject in subjects {
        let Some(tag) = tags
            .iter()
            .find(|tag| tag.key == saved_key(subject, aliases))
        else {
            continue;
        };
        for (locale, label, fallback) in [("en", &tag.en, subject), ("zh", &tag.zh, &tag.en)] {
            if label == fallback {
                continue;
            }
            let entries = &mut translations.entry(locale.to_owned()).or_default().subjects;
            if !entries.iter().any(|entry| &entry.key == subject) {
                entries.push(SubjectLabel {
                    key: subject.clone(),
                    label: label.clone(),
                });
                changed = true;
            }
        }
    }
    changed
}

// A new write has a publisher who can supply names. Historical backfill separately
// preserves original text and identifiers when translations have never existed.
// verus-boundary 3964a0c5657bc535305a2adb7dba1142566eca9799e84d2c8da08968f4950c29 Builds English-derived identifiers from bilingual labels and checks collisions through new_subject_key.
fn register_new_subjects(
    subjects: &[String],
    translations: &Translations,
    saved_tags: &[Tag],
    aliases: &mut Vec<TagKeyAlias>,
) -> Result<()> {
    let mut keys = HashSet::new();
    for subject in subjects {
        let old = saved_key(subject, aliases);
        if saved_tags.iter().any(|tag| tag.key == old)
            || crate::tags::known_label(subject).is_some()
        {
            continue;
        }
        let label = |locale: &str| {
            translations
                .get(locale)?
                .subjects
                .iter()
                .find(|entry| entry.key == *subject)
                .map(|entry| entry.label.as_str())
        };
        let (Some(en), Some(_)) = (label("en"), label("zh")) else {
            return Err(invalid("bilingual_subject_names_required"));
        };
        let key = en
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase();
        if english_key(&key).as_deref() != Some(&key) {
            return Err(invalid("explicit_tag_key_required"));
        }
        if !crate::repository_policy::new_subject_key(
            keys.insert(key.clone()),
            saved_tags.iter().any(|tag| tag.key == key),
            subject != &key && subjects.contains(&key),
            subjects.iter().any(|other| {
                other != subject
                    && crate::tags::known_label(other).is_some()
                    && english_key(other).as_ref() == Some(&key)
            }),
        ) {
            return Err(invalid("duplicate_tag_key"));
        }
        if subject != &key {
            aliases.push(TagKeyAlias {
                category: crate::tags::TagCategory::Subject,
                key,
                alias: subject.clone(),
            });
        }
    }
    Ok(())
}

// verus-boundary 0b74a21fc7e12e0964885891b5691c60fae25911fa316e8965bda9c6ff647225 Converts either supplied tags or legacy localized subjects into the stored canonical records through assign_keys.
fn normalize_tags(
    tags: Option<Vec<Tag>>,
    subjects: &mut Vec<String>,
    translations: &mut Translations,
    saved_tags: &[Tag],
    aliases: &mut Vec<TagKeyAlias>,
) -> Result<Vec<Tag>> {
    let tags = if let Some(mut tags) = tags {
        for tag in &mut tags {
            if !tag.category.is_editorial() {
                return Err(invalid("computed_tag_is_read_only"));
            }
            for field in [&mut tag.key, &mut tag.en, &mut tag.zh] {
                normalize_subject(field).map_err(|_| invalid("invalid_tag"))?;
            }
        }
        assign_keys(&mut tags, aliases, false)?;
        // Old readers see the original subject keys and localized labels.
        subjects.clear();
        for translation in translations.values_mut() {
            translation.subjects.clear();
        }
        for tag in tags.iter().filter(|tag| tag.legacy_subject()) {
            let subject_key = aliases
                .iter()
                .find(|item| item.key == tag.key)
                .map_or(&tag.key, |item| &item.alias);
            subjects.push(subject_key.clone());
        }
        complete_subject_labels(subjects, translations, &tags, aliases);
        normalize_translations(translations, subjects)?;
        tags
    } else {
        normalize_translations(translations, subjects)?;
        register_new_subjects(subjects, translations, saved_tags, aliases)?;
        let mut tags = tags_from_subjects(subjects, translations, saved_tags, aliases);
        tags.extend(
            saved_tags
                .iter()
                .filter(|tag| {
                    !tag.legacy_subject()
                        && !subjects
                            .iter()
                            .any(|key| saved_key(key, aliases) == tag.key)
                })
                .cloned(),
        );
        assign_keys(&mut tags, aliases, true)?;
        complete_subject_labels(subjects, translations, &tags, aliases);
        tags
    };
    if tags.len() > 32 {
        return Err(invalid("too_many_tags"));
    }
    Ok(tags)
}

// verus-boundary 637a5b5164273cea76d5fe329c400f82f32acdfaad37e458f7020212b59813d8 Reads the canonical keys from typed form tags for the verified source form selector.
fn primary_form(tags: &[Tag]) -> SourceFormSelection {
    crate::tags::source_forms(
        tags.iter()
            .filter(|t| t.category == TagCategory::Form)
            .map(|t| t.key.as_str()),
    )
}

// verus-boundary e2bc111e32c5d20adb598042f37b55cd2b40e56ce5a89d50ebcb8d53c3916f92 Maps the verified direct-publication and paper inheritance decision onto wire diagnostics and bilingual editorial tags.
fn resolve_form(tags: &[Tag], paper: Option<SourceForm>) -> Result<Option<Tag>> {
    match primary_form(tags).for_write(paper) {
        SourceFormWrite::Keep => Ok(None),
        SourceFormWrite::Missing => Err(invalid("source_form_required")),
        SourceFormWrite::Conflict => Err(invalid("source_form_conflict")),
        SourceFormWrite::Inherit(form) => {
            if tags.len() >= 32 {
                return Err(invalid("too_many_tags"));
            }
            if tags.iter().any(|tag| tag.key == form.key()) {
                return Err(invalid("duplicate_tag_key"));
            }
            let (en, zh) = match form {
                SourceForm::ProvedInSource => ("Proved in the source", "原文已证"),
                SourceForm::Conjecture => ("Conjecture", "猜想"),
                SourceForm::OpenQuestion => ("Open question", "开放问题"),
                SourceForm::Definition => ("Definition", "定义"),
                SourceForm::Other => ("Other source form", "其他原文形式"),
            };
            Ok(Some(Tag {
                key: form.key().into(),
                category: TagCategory::Form,
                en: en.into(),
                zh: zh.into(),
            }))
        }
    }
}

// verus-boundary b8dab8b03642ce4d5e3161503fc9622053dc16271dc107c0d2221828cd520eec Copies stored annotations for matching citation, locator and URL values from the previous publication document.
fn restore_reference_annotations(reference: &mut Reference, saved: &[Reference]) -> Result<()> {
    let missing_role =
        reference.role.is_none() && reference.as_of.is_none() && reference.contribution.is_none();
    let missing_origin = reference.origin.is_none();
    if !missing_role && !missing_origin {
        return Ok(());
    }
    let matching: Vec<_> = saved
        .iter()
        .filter(|previous| {
            previous.citation == reference.citation
                && previous.locator == reference.locator
                && previous.url == reference.url
        })
        .collect();
    match matching.as_slice() {
        [previous] => {
            if missing_role {
                reference.role = previous.role.clone();
                reference.as_of = previous.as_of.clone();
                reference.contribution = previous.contribution.clone();
            }
            if missing_origin {
                reference.origin = previous.origin.clone();
            }
        }
        duplicates
            if duplicates.iter().any(|item| {
                (missing_role && item.role().is_some()) || (missing_origin && item.origin.is_some())
            }) =>
        {
            return Err(invalid("ambiguous_reference_evidence"))
        }
        _ => {}
    }
    Ok(())
}

// verus-boundary 7c86c96c27b1ee96d3caf011a8c1b07db50ff7466db452979238adc60e789310 Decodes contribution kinds and passes role, date and proof-digest observations to applicable_contribution.
fn normalize_evidence(references: &mut [Reference], saved: &[Reference]) -> Result<()> {
    let mut contribution_kind = None;
    let mut prior_solution = false;
    let mut has_origin = false;
    for reference in references {
        restore_reference_annotations(reference, saved)?;
        reference.origin = reference.origin.take().flatten().map(Some);
        if let Some(Some(origin)) = &mut reference.origin {
            if reference.locator.is_none() || has_origin {
                return Err(invalid("invalid_reference_origin"));
            }
            origin.normalize()?;
            has_origin = true;
        }
        let Some(role) = reference.role().map(str::to_owned) else {
            if reference.as_of.is_some() || reference.contribution.is_some() {
                return Err(invalid("reference_role_required"));
            }
            reference.role = None;
            continue;
        };
        if role == "unknown"
            || !crate::tags::system_key(TagCategory::Background, &role)
            || reference.locator.is_none()
        {
            return Err(invalid("invalid_reference_evidence"));
        }
        prior_solution |= role == "prior-solution";
        if let Some(date) = reference.as_of.as_deref() {
            let valid = date.len() == 10
                && date.as_bytes()[4] == b'-'
                && date.as_bytes()[7] == b'-'
                && !date.starts_with("0000")
                && time::Date::parse(
                    date,
                    &time::format_description::well_known::Iso8601::DEFAULT,
                )
                .is_ok();
            if !valid {
                return Err(invalid("invalid_reference_date"));
            }
        } else if role == "open-as-of" {
            return Err(invalid("reference_date_required"));
        }
        let Some(claim) = &mut reference.contribution else {
            continue;
        };
        use crate::repository_policy::Contribution as EvidenceKind;
        let kind = match claim.kind.as_str() {
            "formalized-proof" | "independent-proof" => EvidenceKind::Proof,
            "open-resolution" => EvidenceKind::Resolution,
            "special-case" => EvidenceKind::SpecialCase,
            _ => EvidenceKind::Unknown,
        };
        if !crate::repository_policy::applicable_contribution(
            kind,
            matches!(role.as_str(), "written-proof" | "prior-solution"),
            role == "open-as-of",
            proofs::sha(&claim.proof_sha),
        ) {
            return Err(invalid("invalid_contribution"));
        }
        for text in [&mut claim.explanation.en, &mut claim.explanation.zh] {
            normalize_translation(text, 2048)?;
            if text.is_empty() {
                return Err(invalid("contribution_explanation_required"));
            }
        }
        if contribution_kind.replace(claim.kind.as_str()).is_some() {
            return Err(invalid("multiple_contributions"));
        }
    }
    if contribution_kind == Some("open-resolution") && prior_solution {
        return Err(invalid("prior_solution_already_recorded"));
    }
    Ok(())
}

// verus-boundary c1525d4bd8ac2c6a14100780bb9559866f4549e68f2a75be3487cd7a5e711857 Normalizes localized fields and applies metadata_size and reference_url to the submitted records.
fn normalize_metadata(
    title: &mut String,
    subjects: &mut Vec<String>,
    references: &mut [Reference],
    saved_references: &[Reference],
) -> Result<()> {
    validate_text(title, 320)?;
    *title = title.trim().to_owned();
    if !crate::repository_policy::metadata_size(subjects.len(), references.len()) {
        return Err(invalid("too_many_subjects_or_references"));
    }
    let mut seen = HashSet::new();
    for subject in subjects.iter_mut() {
        normalize_subject(subject)?;
    }
    subjects.retain(|subject| seen.insert(subject.clone()));
    for reference in references.iter_mut() {
        for (locale, text) in &mut reference.translations {
            if registered_locale(locale).is_none() {
                return Err(invalid("invalid_problem_locale"));
            }
            normalize_translation(&mut text.citation, 2048)?;
            normalize_translation(&mut text.locator, 512)?;
        }
        reference
            .translations
            .retain(|_, text| !text.citation.is_empty() || !text.locator.is_empty());
        reference.citation = reference.citation.trim().to_owned();
        validate_text(&reference.citation, 2048)?;
        if reference.citation.is_empty() {
            return Err(invalid("reference_citation_required"));
        }
        if let Some(locator) = &mut reference.locator {
            *locator = locator.trim().to_owned();
            validate_text(locator, 512)?;
        }
        reference.locator = reference.locator.take().filter(|text| !text.is_empty());
        if let Some(link) = &mut reference.url {
            *link = link.trim().to_owned();
            validate_text(link, 2048)?;
            if !link.is_empty() {
                let url = url::Url::parse(link).map_err(|_| invalid("invalid_reference_url"))?;
                if !crate::repository_policy::reference_url(
                    matches!(url.scheme(), "http" | "https"),
                    url.host_str().is_some(),
                    !url.username().is_empty(),
                    url.password().is_some(),
                    link.chars().any(char::is_whitespace),
                ) {
                    return Err(invalid("invalid_reference_url"));
                }
            }
        }
        reference.url = reference.url.take().filter(|text| !text.is_empty());
    }
    normalize_evidence(references, saved_references)
}

impl Content {
    // verus-boundary 82ed21fb71e19c0ebd25a8330b3e9b742f6529a74f0c48072553379b5edab41c Passes complete publication fields and their JSON pointer prefix to the display validators.
    pub(crate) fn check_display(&self, prefix: &str) -> std::result::Result<(), JsonError> {
        display_fields(self, prefix, false)
    }

    // verus-boundary 572bf1c3e8d44608a24e04bbed7ced4d3c97c212cf2772cd579f5014a8e65199 Maps explicit or title-derived publication content through the supplied identifier policy to the HTTP slug diagnostics.
    pub(crate) fn statement_slug(&self, valid: fn(&str) -> bool) -> Result<String> {
        if let Some(slug) = &self.statement_slug {
            return valid(slug)
                .then(|| slug.clone())
                .ok_or_else(|| invalid("invalid_statement_slug"));
        }
        let derive = |title: &str| problem_ids::default_slug(title).filter(|slug| valid(slug));
        self.translations
            .get(&LOCALES.default_locale)
            .and_then(|text| derive(&text.title))
            .or_else(|| derive(&self.title))
            .ok_or_else(|| invalid("statement_slug_required"))
    }

    // verus-boundary 24dbbd4ff3d347b13abbbbdce3202a9350922ff2b06111d4e78f5d5bcbd137f3 Decodes legacy subject-based tags when needed and passes them through the canonical key assignment.
    fn take_saved_tags(&mut self, aliases: &mut Vec<TagKeyAlias>) -> Result<Vec<Tag>> {
        let mut tags = self
            .tags
            .take()
            .unwrap_or_else(|| tags_from_subjects(&self.subjects, &self.translations, &[], &[]));
        assign_keys(&mut tags, aliases, true)?;
        Ok(tags)
    }

    // verus-boundary f95e3672ae64287e7b1c53e8aa60b05f6e9c00189e21fc52a70c702c7a6b78ff Hydrates the incoming publication fields and delegates text, metadata and tag validation to the normalization functions.
    fn normalized(
        mut self,
        saved_tags: &[Tag],
        aliases: &mut Vec<TagKeyAlias>,
        saved_references: &[Reference],
        valid_slug: fn(&str) -> bool,
    ) -> Result<Self> {
        normalize_metadata(
            &mut self.title,
            &mut self.subjects,
            &mut self.references,
            saved_references,
        )?;
        self.tags = Some(normalize_tags(
            self.tags.take(),
            &mut self.subjects,
            &mut self.translations,
            saved_tags,
            aliases,
        )?);
        if self
            .statement_slug
            .as_deref()
            .is_some_and(|slug| !valid_slug(slug))
        {
            return Err(invalid("invalid_statement_slug"));
        }
        validate_text(&self.statement, 32 * 1024)?;
        validate_text(&self.source, 8192)?;
        validate_text(&self.assumptions, 32 * 1024)?;
        validate_text(&self.lean_statement, 64 * 1024)?;
        if let Some(registration) = &mut self.target_registration {
            if registration.authors.len() > 128
                || registration
                    .value
                    .keys()
                    .any(|code| !matches!(code.as_str(), "en" | "zh"))
            {
                return Err(invalid("invalid_target_registration"));
            }
            for field in registration
                .authors
                .iter_mut()
                .chain(registration.value.values_mut())
                .chain([
                    &mut registration.locator,
                    &mut registration.prior_credit,
                    &mut registration.kind,
                ])
            {
                normalize_translation(field, 30_000)?;
            }
        }
        Ok(self)
    }

    // verus-boundary be55af68ea3ff61eab1b97e0a4b7501cb8e4ac64443f14f2b6ee23f09bbf795f Builds the persisted snapshot with field diagnostics and applies valid_registration_kind to the source category.
    fn frozen(self) -> std::result::Result<Frozen, JsonError> {
        let registration = self.target_registration.unwrap_or_default();
        let mut missing = Vec::new();
        let title = !self.title.trim().is_empty();
        let statement = !self.statement.trim().is_empty();
        let lean = !self.lean_statement.trim().is_empty();
        if !crate::publication_policy::freezable(title, statement, lean) {
            for (field, present) in [
                ("title", title),
                ("statement", statement),
                ("leanStatement", lean),
            ] {
                if !present {
                    missing.push(field.to_owned());
                }
            }
        }
        for (path, valid) in [
            ("source", !self.source.trim().is_empty()),
            ("assumptions", !self.assumptions.trim().is_empty()),
            (
                "targetRegistration.kind",
                crate::repository_policy::valid_registration_kind(&registration.kind),
            ),
            (
                "targetRegistration.authors",
                !registration.authors.is_empty()
                    && registration.authors.len() <= 128
                    && registration.authors.iter().all(|name| complete_text(name)),
            ),
            (
                "targetRegistration.locator",
                complete_text(&registration.locator),
            ),
            (
                "targetRegistration.priorCredit",
                complete_text(&registration.prior_credit),
            ),
        ] {
            if !valid {
                missing.push(path.to_owned());
            }
        }
        let mut reading = BTreeMap::new();
        for locale in ["en", "zh"] {
            let text = self.translations.get(locale);
            let title = text
                .map(|t| t.title.as_str())
                .filter(|t| !t.is_empty())
                .unwrap_or(if locale == "en" { &self.title } else { "" });
            let statement = text
                .map(|t| t.statement.as_str())
                .filter(|t| !t.is_empty())
                .unwrap_or(if locale == "en" { &self.statement } else { "" });
            let value = registration.value.get(locale).map_or("", String::as_str);
            for (path, text) in [
                (format!("translations.{locale}.title"), title),
                (format!("translations.{locale}.statement"), statement),
                (format!("targetRegistration.value.{locale}"), value),
            ] {
                if !complete_text(text) {
                    missing.push(path);
                }
            }
            reading.insert(
                locale.to_owned(),
                json!({"title":title,"statement":statement,"value":value}),
            );
        }
        if !missing.is_empty() {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({"error":"incomplete_target_registration","fields":missing})),
            ));
        }
        Ok(Frozen {
            paper_citation: None,
            target_registration: Some(FrozenRegistration {
                registration,
                reading,
            }),
            title: self.title,
            statement: self.statement,
            source: self.source,
            assumptions: self.assumptions,
            lean_statement: self.lean_statement,
            lean_input_kind: self.lean_input_kind,
            manuscript: None,
            target_replacement: None,
        })
    }
}

// verus-boundary 05aeb555a4f7d5960e6a30cf0395c4befe5b3d241b69c8a5c5ab61b4b6e8fbf2 Serializes a typed publication value into MongoDB BSON.
fn document<T: Serialize>(value: &T) -> Result<Document> {
    bson::serialize_to_document(value).map_err(|_| BAD_DATA)
}

// verus-boundary a91b53231cffa4c663661b906d962d1ef9c88caa359fd4f578f7180449af761a Selects and deserializes named BSON fields into a publication projection.
fn from_fields<T: DeserializeOwned>(row: &Document, fields: &[&str]) -> Result<T> {
    let data: Document = fields
        .iter()
        .filter_map(|key| row.get(*key).map(|value| (key.to_string(), value.clone())))
        .collect();
    bson::deserialize_from_document(data).map_err(|_| BAD_DATA)
}

// verus-boundary c163aa1c3dc358f8b263cf189a19e672368350c8c50a45b8dd1b753596da54c3 Declares the persisted content fields read from each MongoDB publication document.
fn content(row: &Document) -> Result<Content> {
    from_fields(
        row,
        &[
            "title",
            "statementSlug",
            "targetRegistration",
            "translations",
            "statement",
            "source",
            "assumptions",
            "leanStatement",
            "leanInputKind",
            "subjects",
            "tags",
            "references",
        ],
    )
}

// verus-boundary 867ee7a4905556502b96216066da8311e9c8df9d478272591548e3e57a92ce85 Decodes the stored tagKeyAliases BSON field, with an empty list for earlier records.
fn stored_aliases(row: &Document) -> Result<Vec<TagKeyAlias>> {
    match row.get("tagKeyAliases") {
        Some(value) => bson::deserialize_from_bson(value.clone()).map_err(|_| BAD_DATA),
        None => Ok(Vec::new()),
    }
}

// verus-boundary ed549f69b503d28d3019ada3692b371c65af303b84392125d1aa9aec614ef9b4 Serializes canonical tag aliases into the MongoDB publication row.
fn write_aliases(row: &mut Document, aliases: &[TagKeyAlias]) -> Result<()> {
    row.insert(
        "tagKeyAliases",
        bson::serialize_to_bson(&aliases).map_err(|_| BAD_DATA)?,
    );
    Ok(())
}

// verus-boundary bb0778915e1ad1b8826cf7ba56863a7823fab74762f721ea6e0e74a64859de4c Constructs the BSON selector for invalid historical tag shapes or missing canonical tags and aliases.
pub(crate) fn pending_tag_migration() -> Document {
    doc! {"$or":[
        {"tagMigrationError":{"$exists":true}},
        {"subjects":{"$exists":true, "$not":{"$type":"array"}}},
        {"tags":{"$exists":true, "$not":{"$type":"array"}}},
        {"tagKeyAliases":{"$exists":false}},
        {"tags":{"$exists":false}},
        {"tags":{"$elemMatch":{"key":{"$not":{"$regex": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$"}}}}}
    ]}
}

// verus-boundary 50071c9aefb52e493f95fddfd365e62aa4c237fa2649d151995df9f4f09a8d36 Computes BSON updates for derived tags, aliases and localized label arrays using the registered key assignment.
fn migrated_tags(row: &Document) -> Result<Document> {
    let mut state: Content = from_fields(row, &["tags", "subjects", "translations"])?;
    let mut aliases = stored_aliases(row)?;
    let tags = state.take_saved_tags(&mut aliases)?;
    let mut update = doc! {"tags": bson::serialize_to_bson(&tags).map_err(|_| BAD_DATA)?};
    if complete_subject_labels(&state.subjects, &mut state.translations, &tags, &aliases) {
        // Only write the derived per-locale arrays; keep all unrelated BSON fields verbatim.
        for locale in ["en", "zh"] {
            if let Some(translation) = state.translations.get(locale) {
                update.insert(
                    format!("translations.{locale}.subjects"),
                    bson::serialize_to_bson(&translation.subjects).map_err(|_| BAD_DATA)?,
                );
            }
        }
    }
    write_aliases(&mut update, &aliases)?;
    Ok(update)
}

// The original subject keys, translations and proof documents are inputs only.
// Match the entire observed tag state so concurrent publishers or replicas cannot be overwritten.
// verus-boundary b83e7056ad9df64d700795bb5bbd4e247358737baff1530362316283a6dcefea Stream MongoDB rows through bounded conditional writes and sum acknowledged repairs.
pub(crate) async fn migrate_tag_keys(
    collection: &mongodb::Collection<Document>,
) -> problems::CatalogResult<u64> {
    use problems::CatalogFailure;
    let pending = pending_tag_migration();
    let fields = [
        "tags",
        "tagKeyAliases",
        "subjects",
        "translations",
        "tagMigrationError",
    ];
    let projection: Document = fields
        .iter()
        .map(|key| ((*key).to_owned(), 1.into()))
        .collect();
    use futures_util::StreamExt;
    let cursor = collection
        .find(pending.clone())
        .projection(projection.clone())
        .await
        .map_err(|e| CatalogFailure::mongo("migrate_tags", e))?;
    let mut writes = cursor
        .map_err(|e| CatalogFailure::mongo("migrate_tags", e))
        .map_ok(|row| migrate_tag_row(collection, row, &fields, &pending, &projection))
        .try_buffer_unordered(8);
    let mut migrated = 0;
    while let Some(result) = writes.next().await {
        migrated += result?;
    }
    Ok(migrated)
}

// verus-boundary 4a3a7998eb4d806b07b6a17c904ab81cdfe75c91cfc1fe65ed8dbe8fa7f98fdc Conditionally persist a MongoDB row, reloading concurrent edits before deriving new tags.
async fn migrate_tag_row(
    collection: &mongodb::Collection<Document>,
    mut row: Document,
    fields: &[&str],
    pending: &Document,
    projection: &Document,
) -> problems::CatalogResult<u64> {
    use problems::CatalogFailure;
    loop {
        let id = row
            .get("_id")
            .ok_or_else(|| CatalogFailure::data("migrate_tags", BAD_DATA))?;
        let (update, repaired) = match migrated_tags(&row) {
            Ok(tags) => (doc! {"$set": tags, "$unset":{"tagMigrationError":""}}, true),
            Err(error) => {
                tracing::warn!(event = "catalog_tag_record_invalid", record_id = %id, reason = error.1);
                if row.get_str("tagMigrationError").ok() == Some(error.1) {
                    return Ok(0);
                }
                (doc! {"$set":{"tagMigrationError":error.1}}, false)
            }
        };
        let mut observed = doc! {"_id":id};
        for &field in fields {
            // Use $eq explicitly; old literal keys and translations may contain dollar signs.
            observed.insert(
                field,
                row.get(field)
                    .map_or_else(|| doc! {"$exists":false}, |value| doc! {"$eq":value}),
            );
        }
        if collection
            .update_one(observed, update)
            .await
            .map_err(|e| CatalogFailure::mongo("migrate_tags", e))?
            .matched_count
            == 1
        {
            return Ok(u64::from(repaired));
        }
        let mut stale = pending.to_owned();
        stale.insert("_id", id);
        let Some(current) = collection
            .find_one(stale)
            .projection(projection.clone())
            .await
            .map_err(|e| CatalogFailure::mongo("migrate_tags", e))?
        else {
            return Ok(0);
        };
        row = current;
    }
}

// verus-boundary d2f556a466958c435dd76ec2b65076afe1fe6fb702e414dd3560fa0ed8ecc83d Borrows the BSON problem identifier only after checking it through problem_ids::valid.
fn problem_id(row: &Document) -> Option<&str> {
    row.get_str("problemId")
        .ok()
        .filter(|id| problem_ids::valid(id))
}

// verus-boundary d00eab0a0bd52824452553f693c72f7af84882766ab6530fb59484050210f68e Decodes the stored repository URL and checks it against the assigned problem identity.
fn publication_repository_url(row: &Document, repo: &Document) -> Option<url::Url> {
    let id = problem_id(row)?;
    let root = problems::repository_url(repo.get_str("url").ok()?)?;
    (root.path() == format!("/{}/{id}", provisioning::repository_owner())).then_some(root)
}

// verus-boundary ba0027322cd097e863d6bb14716760b339dacc0c3371cbf811c9eb9c66611101 Maps the persisted deleted-stage marker to the publication API conflict response.
fn ensure_not_deleted(row: &Document) -> Result<()> {
    if matches!(row.get_str("stage").ok(), Some("archived" | "archiving")) {
        return Err(ApiError(StatusCode::CONFLICT, "problem_archived"));
    }
    if row.get_str("stage").ok() == Some("deleted") {
        return Err(ApiError(StatusCode::CONFLICT, "problem_deleted"));
    }
    Ok(())
}

// verus-boundary 54b33f2c5c9af1369272ede06551284725614f121971df8ec58b1c8c3923b56a Projects a stored publication's summary fields into the admin API JSON response.
fn summary(row: &Document) -> Result<Value> {
    Ok(json!({
        "id": row.get_object_id("_id").map_err(|_| BAD_DATA)?.to_hex(),
        "revision": row.get_i64("revision").unwrap_or(0),
        "problemId": problem_id(row),
        "stage": row.get_str("stage").map_err(|_| BAD_DATA)?,
        "title": row.get_str("title").unwrap_or_default(),
    }))
}

// verus-boundary 549fd56fd741e07bf7eaaa3a71fbcf0748944d5e2a24977a6530de69ff8f6b22 Passes the stored publication to the default localized JSON renderer.
fn view(row: Document) -> Result<Json<Value>> {
    localized_view(row, &LOCALES.default_locale)
}

// verus-boundary 55560913885cbae58a5722eb0c45a307b98bc6df1fbb859efdd8968d34fa2e24 Adds the persisted BSON paper-origin record to the public JSON view.
fn include_paper_origin(value: &mut Value, row: &Document) -> Result<()> {
    if let Some(origin) = row.get("paperOrigin") {
        value["paperOrigin"] =
            serde_json::to_value(origin.as_document().ok_or(BAD_DATA)?).map_err(|_| BAD_DATA)?;
    }
    Ok(())
}

// verus-boundary f2d4f61e693d70a2ba5d06e7334f1e00781b7a08fe109c57274840ecf4d818fd Renders localized MongoDB fields, canonical tags, preview names and revision-bound repository links.
fn localized_view(row: Document, locale: &str) -> Result<Json<Value>> {
    let mut value = summary(&row)?;
    include_paper_origin(&mut value, &row)?;
    let mut content = content(&row)?;
    let preview = if row.get_str("stage").ok() == Some("draft") {
        let slug = content.statement_slug(problem_ids::valid_new_slug).ok();
        if content.statement_slug.is_none() {
            content.statement_slug.clone_from(&slug);
        }
        let id = row.get_object_id("_id").map_err(|_| BAD_DATA)?;
        slug.and_then(|slug| problem_ids::candidates(id, &slug).next())
            .map(|(name, _)| name)
    } else {
        None
    };
    value["problemIdPreview"] = json!(preview);
    let mut aliases = stored_aliases(&row)?;
    let tags = content.tags.get_or_insert_with(|| {
        tags_from_subjects(&content.subjects, &content.translations, &[], &[])
    });
    assign_keys(tags, &mut aliases, true)?;
    // The editable view can race the first replica migrating this legacy row.
    complete_subject_labels(&content.subjects, &mut content.translations, tags, &aliases);
    let subjects: Vec<_> = content
        .subjects
        .iter()
        .map(|key| {
            tags.iter()
                .find(|tag| tag.key == saved_key(key, &aliases))
                .map_or(key.as_str(), |tag| tag.label(locale))
        })
        .collect();
    let labels: Vec<_> = tags.iter().map(|tag| tag.label(locale)).collect();
    let references: Vec<_> = content
        .references
        .iter()
        .map(|reference| reference.localized(locale))
        .collect();
    let mut preview = serde_json::Map::new();
    preview.insert("subjects".into(), json!(subjects));
    preview.insert("tags".into(), json!(labels));
    preview.insert("references".into(), json!(references));
    let content = serde_json::to_value(content).map_err(|_| BAD_DATA)?;
    let frozen = row.get_document("frozen").ok();
    for field in ["title", "statement", "source", "assumptions"] {
        let translated =
            display_locales(locale).find_map(|code| content["translations"][code][field].as_str());
        let frozen_text = frozen
            .filter(|_| field != "title")
            .and_then(|input| input.get_str(field).ok());
        let text = translated
            .or(frozen_text)
            .or_else(|| content[field].as_str())
            .ok_or(BAD_DATA)?;
        preview.insert(field.to_owned(), json!(text));
    }
    value["title"] = preview["title"].clone();
    value["preview"] = Value::Object(preview);
    value["content"] = content;
    value["publishedRevision"] = json!(row.get_i64("publishedRevision").ok());
    value["publishedBy"] = json!(row.get_str("publishedBy").ok());
    value["provisioning"] = row
        .get_document("provisioning")
        .ok()
        .map_or(Value::Null, |progress| {
            let error = progress.get_document("error").ok();
            let mut observed = json!({
                "step": progress.get_str("step").ok(),
                "errorCode": error.and_then(|error| error.get_str("code").ok()),
                "httpStatus": error.and_then(|error| error.get_i32("httpStatus").ok()),
                "requestId": error.and_then(|error| error.get_str("requestId").ok()),
            });
            if let Ok(failure) = progress.get_document("generationFailure") {
                observed["generationFailure"] = json!({
                    "errorCode": failure.get_str("code").ok(),
                    "httpStatus": failure.get_i32("httpStatus").ok(),
                    "requestId": failure.get_str("requestId").ok(),
                    "transportReason": failure.get_str("transportReason").ok(),
                });
            }
            observed
        });
    value["repository"] = row
        .get_document("repository")
        .ok()
        .map_or(Value::Null, |repo| {
            let root = publication_repository_url(&row, repo);
            let publication_url = root.as_ref().and_then(|root| {
                provisioning::publication_url(root, repo.get_str("publicationCommitSha").ok()?)
            });
            json!({
                "id": repo.get_str("id").ok(),
                "url": root.map(String::from),
                "defaultBranch": repo.get_str("defaultBranch").ok(),
                "initialCommitSha": repo.get_str("initialCommitSha").ok(),
                "publicationUrl": publication_url,
            })
        });
    Ok(Json(value))
}

// verus-boundary 2d7dc040332b4a08cdd7f1a832669104fbdad72ea8c06416f448529c36d07dc3 Converts the URL path segment to a BSON ObjectId with an input diagnostic.
fn parse_id(id: &str) -> Result<ObjectId> {
    ObjectId::parse_str(id).map_err(|_| MISSING)
}

// verus-boundary ba580494fd8961e85a58ca6f8d5dc78220454555c5b1af41ceeb820b7283c860 Builds the optimistic MongoDB update selector after writable_revision accepts the input.
fn revision_filter(id: ObjectId, revision: i64) -> Result<Document> {
    if !crate::publication_policy::writable_revision(revision) {
        return Err(invalid("invalid_problem_revision"));
    }
    let mut filter = doc! {"_id": id, "revision": revision};
    if revision == 0 {
        filter.remove("revision");
        filter.insert(
            "$or",
            [
                doc! {"revision": 0_i64},
                doc! {"revision": {"$exists": false}},
            ],
        );
    }
    Ok(filter)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    before: Option<String>,
    locale: Option<String>,
}

// verus-boundary b02d380884c5cfd61d18744a33370561072be6777131a868a805f9ae2d3425d1 Authorizes and pages the MongoDB publication query and serializes the next cursor.
async fn list(State(a): State<App>, h: HeaderMap, Query(q): Query<Page>) -> Result<Json<Value>> {
    auth::publisher(&a, &h, Method::GET, &permissions::READ_PROBLEMS).await?;
    let locale = LocaleQuery { locale: q.locale }.resolve()?;
    let mut filter = admin_filter();
    if let Some(id) = q.before {
        filter.insert("_id", doc! {"$lt": parse_id(&id)?});
    }
    let mut rows: Vec<_> = a
        .store
        .problems()
        .await?
        .find(filter)
        .projection(doc! {
            "revision": 1, "problemId": 1, "stage": 1, "title": problems::translated(locale, "title", "$title"),
        })
        .sort(doc! {"_id": -1})
        .limit((PAGE_SIZE + 1) as i64)
        .await?
        .try_collect()
        .await?;
    let cursor_row = crate::pagination::retain_page(&mut rows, PAGE_SIZE);
    let results: Vec<_> = rows.iter().map(summary).collect::<Result<_>>()?;
    let next = cursor_row.map(|last| &results[last]["id"]);
    Ok(Json(json!({"problems": results, "nextCursor": next})))
}

// verus-boundary af4af4aa1aa01fc68f13eade3570e7183a51340c36e8d33f46bb315a767c7646 Authorizes draft creation and stores the normalized content and tag aliases.
async fn create(State(a): State<App>, h: HeaderMap, body: Body<Content>) -> Result<Response> {
    auth::publisher(&a, &h, Method::POST, &permissions::EDIT_PROBLEMS).await?;
    let mut aliases = Vec::new();
    let content = input(body)?;
    if let Err(error) = content.check_display("") {
        return Ok(error.into_response());
    }
    let content = content.normalized(&[], &mut aliases, &[], problem_ids::valid_new_slug)?;
    if let Err(error) = content.check_display("") {
        return Ok(error.into_response());
    }
    let mut row = document(&content)?;
    write_aliases(&mut row, &aliases)?;
    crate::papers::work_sources::write_problem_sources(&mut row);
    row.extend(doc! {"_id": ObjectId::new(), "revision": 1_i64, "stage": "draft"});
    a.store.problems().await?.insert_one(&row).await?;
    Ok((StatusCode::CREATED, view(row)?).into_response())
}

/// Prepare the same validated, frozen publication as the authenticated publishing
/// endpoint. The paper worker only persists it after an attested plan is due.
// verus-boundary 665264bae979ad2c77b1e70c1c0c4a1634dc255f2f1bcf3447c2a15d6cda3a4b Decodes a paper round's BSON and builds the same validated frozen publication and citation used at intake.
pub(crate) fn paper_publication(
    input: &Document,
    round: &Document,
    point: &Document,
    id: ObjectId,
    reviewed_form: Option<SourceForm>,
) -> Result<Document> {
    let content: Content = bson::deserialize_from_document(input.clone())
        .map_err(|_| invalid("invalid_paper_publication"))?;
    let mut aliases = Vec::new();
    // Only new publications are subject to today's display policy. Rebuilding
    // accepted material must hash the original manuscript, including its source.
    if reviewed_form.is_some() {
        content
            .check_display("")
            .map_err(|_| invalid("invalid_paper_publication"))?;
    }
    let mut content = content.normalized(&[], &mut aliases, &[], problem_ids::valid_slug)?;
    if let Some(form) = reviewed_form {
        content
            .check_display("")
            .map_err(|_| invalid("invalid_paper_publication"))?;
        let tags = content.tags.as_mut().ok_or(BAD_DATA)?;
        if let Some(inherited) = resolve_form(tags, Some(form))? {
            tags.push(inherited);
        }
    }
    let mut row = document(&content)?;
    write_aliases(&mut row, &aliases)?;
    crate::papers::work_sources::write_problem_sources(&mut row);
    let get = |d: &Document, key: &str| d.get_str(key).map(str::to_owned).map_err(|_| BAD_DATA);
    let citation = if let Ok(scope) = round.get_document("treeScope") {
        let source = round
            .get_str("sourceUrl")
            .map(|s| format!("\n\n{s}"))
            .unwrap_or_default();
        format!(
            "{}{source}\n\nPaper {} / {} / {}\n\nSHA-256: {}\n\n{}\n\n{}\n",
            get(round, "title")?,
            get(scope, "treeId")?,
            scope.get_i64("revision").map_err(|_| BAD_DATA)?,
            get(scope, "node")?,
            get(round, "sourceSha256")?,
            get(point, "locator")?,
            get(point, "quote")?
        )
    } else {
        format!(
            "{}\n\n{}\n\nFile SHA-256: {}\n\n{}\n\n{}\n",
            get(round, "title")?,
            get(round, "sourceUrl")?,
            get(round, "sourceSha256")?,
            get(point, "locator")?,
            get(point, "quote")?
        )
    };
    // Rebuild material for saved rounds even when their issued names use the old syntax.
    let slug = content
        .statement_slug(problem_ids::valid_new_slug)
        .or_else(|_| content.statement_slug(problem_ids::valid_slug));
    let (_, mut frozen) = publication(content, slug, 1, &get(round, "owner")?)
        .map_err(|_| invalid("invalid_paper_publication"))?;
    frozen
        .get_document_mut("frozen")
        .map_err(|_| BAD_DATA)?
        .insert("paperCitation", citation);
    row.extend(frozen);
    row.extend(doc! {"_id":id, "revision":1_i64});
    Ok(row)
}

// verus-boundary 3ec43fa8aae9f1b677989dac2e9f6ddeb2b504a0ce2c4b8b528178923efe647d Reads a selected MongoDB publication by BSON id and returns the missing-record diagnostic.
async fn load(a: &App, id: ObjectId) -> Result<Document> {
    let mut filter = admin_filter();
    filter.insert("_id", id);
    a.store
        .problems()
        .await?
        .find_one(filter)
        .await?
        .ok_or(MISSING)
}

// verus-boundary 5dd24b0c2aca64113a975e582f13460178160b806200c3939240be5fb6f630d0 Encodes the MongoDB visibility predicate for draft, deleted and assigned publication rows.
fn admin_filter() -> Document {
    doc! {"$or": [doc! {"stage": {"$in":["draft","deleted"]}}, problem_ids::assigned_filter()]}
}

// verus-boundary 7318c4790d7a6dbb1926317dcdfbbd9130f9cad004495c434cf9465464335030 Authorizes the admin GET and renders the MongoDB record in the requested locale.
async fn read(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<LocaleQuery>,
) -> Result<Json<Value>> {
    auth::publisher(&a, &h, Method::GET, &permissions::READ_PROBLEMS).await?;
    let locale = query.resolve()?;
    localized_view(load(&a, parse_id(&id)?).await?, locale)
}

// verus-boundary c30ec281a39d966a9ca4025f8989f6116939e3ad6d0acd1b7728fedaeb91894e Authorizes withdrawal, atomically captures the previous stage, and invalidates the public views that contained this publication.
async fn delete_problem(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Body<Publish>,
) -> Result<Json<Value>> {
    auth::publisher(&a, &h, Method::DELETE, &permissions::PUBLISH_PROBLEMS).await?;
    let id = parse_id(&id)?;
    let revision = input(body)?.revision;
    let mut filter = revision_filter(id, revision)?;
    filter.insert(
        "stage",
        doc! {"$in":["draft","queued","provisioning","ready","failed"]},
    );
    filter.extend(source_correction::idle());
    let updated = a
        .store
        .problems()
        .await?
        .find_one_and_update(
            filter,
            doc! {"$set":{"stage":"deleted"},"$inc":{"revision":1_i64}},
        )
        .return_document(ReturnDocument::Before)
        .await?;
    if let Some(mut row) = updated {
        if row.get_str("stage").ok() == Some("ready") {
            a.public_stats.catalog_changed().await;
            if row.contains_key("acceptedSolution") {
                if let Some(id) = problem_id(&row) {
                    honors_projection::changed(&a, id).await;
                }
            }
        }
        row.insert(
            "revision",
            revision.checked_add(1).ok_or(REVISION_CONFLICT)?,
        );
        row.insert("stage", "deleted");
        return view(row);
    }
    let row = load(&a, id).await?;
    if row.get_str("stage").ok() == Some("deleted") {
        return view(row);
    }
    Err(REVISION_CONFLICT)
}

// verus-boundary 01e9023b982345f7a2b71eca6685105de4d8d54bced69adcb7afa751150cbf74 Submits an optimistic MongoDB edit and serializes the updated publication or conflict.
async fn edit(a: &App, filter: Document, fields: Document, id: ObjectId) -> Result<Json<Value>> {
    let updated = a
        .store
        .problems()
        .await?
        .find_one_and_update(filter, doc! {"$set": fields, "$inc": {"revision": 1_i64}})
        .return_document(ReturnDocument::After)
        .await?;
    if let Some(row) = updated {
        return view(row);
    }
    load(a, id).await?;
    Err(REVISION_CONFLICT)
}

// verus-boundary 6ee98d06757df29792fc32d34232ac38af2c433838799d46cc2c089e61473959 Authorizes the draft update, normalizes incoming and stored values and saves the canonical BSON fields.
async fn save(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Body<DraftEdit>,
) -> Result<Response> {
    auth::publisher(&a, &h, Method::PUT, &permissions::EDIT_PROBLEMS).await?;
    let input = input(body)?;
    let id = parse_id(&id)?;
    let filter = draft_filter(id, input.revision)?;
    let saved = load(&a, id).await?;
    let mut aliases = stored_aliases(&saved)?;
    let mut saved = content(&saved)?;
    let saved_tags = saved.take_saved_tags(&mut aliases)?;
    if let Err(error) = input.content.check_display("/content") {
        return Ok(error.into_response());
    }
    let content = input.content.normalized(
        &saved_tags,
        &mut aliases,
        &saved.references,
        problem_ids::valid_new_slug,
    )?;
    if let Err(error) = content.check_display("/content") {
        return Ok(error.into_response());
    }
    let mut fields = document(&content)?;
    write_aliases(&mut fields, &aliases)?;
    crate::papers::work_sources::write_problem_sources(&mut fields);
    // PUT replaces draft content. Null also lets a caller return to the title-derived slug.
    if !fields.contains_key("targetRegistration") {
        fields.insert("targetRegistration", bson::Bson::Null);
    }
    if !fields.contains_key("statementSlug") {
        fields.insert("statementSlug", bson::Bson::Null);
    }
    edit(&a, filter, fields, id)
        .await
        .map(IntoResponse::into_response)
}

// verus-boundary 8e0020bafdc1e2f70736d40686fa14fb7282624a2365cdcaa3e407cc7bba7e5c Commits the revision-bound edit and invalidates the published taxonomy, honors and hot views.
async fn edit_metadata(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Body<MetadataEdit>,
) -> Result<Response> {
    auth::publisher(&a, &h, Method::PATCH, &permissions::EDIT_PROBLEMS).await?;
    let mut input = input(body)?;
    let id = parse_id(&id)?;
    let mut filter = revision_filter(id, input.revision)?;
    filter.insert(
        "stage",
        doc! {"$in": ["queued", "provisioning", "ready", "failed"]},
    );
    filter.extend(problem_ids::assigned_filter());
    filter.extend(source_correction::idle());
    if input.tags.is_none() && input.subjects.is_none() {
        return Err(invalid("invalid_problem_input"));
    }
    if let Err(error) = display_fields(&input, "", false) {
        return Ok(error.into_response());
    }
    let subjects = input.subjects.get_or_insert_with(Vec::new);
    let saved = load(&a, id).await?;
    let saved_problem_id = (saved.get_str("stage").ok() == Some("ready"))
        .then(|| problem_id(&saved))
        .flatten()
        .map(str::to_owned);
    let mut aliases = stored_aliases(&saved)?;
    let mut saved = content(&saved)?;
    normalize_metadata(
        &mut input.title,
        subjects,
        &mut input.references,
        &saved.references,
    )?;
    if input.title.is_empty() {
        return Err(invalid("incomplete_problem"));
    }
    let saved_tags = saved.take_saved_tags(&mut aliases)?;
    // Retain other localized fields when the metadata patch omits translations.
    let mut translations = input.translations.take().unwrap_or_else(|| {
        for text in saved.translations.values_mut() {
            text.subjects
                .retain(|subject| subjects.contains(&subject.key));
        }
        saved.translations
    });
    input.tags = Some(normalize_tags(
        input.tags.take(),
        subjects,
        &mut translations,
        &saved_tags,
        &mut aliases,
    )?);
    resolve_form(input.tags.as_deref().unwrap_or_default(), None)?;
    input.translations = Some(translations);
    if let Err(error) = display_fields(&input, "", false) {
        return Ok(error.into_response());
    }
    let mut fields = document(&input)?;
    write_aliases(&mut fields, &aliases)?;
    crate::papers::work_sources::write_problem_sources(&mut fields);
    if let Some(problem_id) = saved_problem_id {
        filter.insert("stage", "ready");
        let row = problems::public_evidence::publish(
            a.store.problems().await?,
            filter,
            doc! {"$set":fields,"$inc":{"revision":1_i64}},
            ReturnDocument::After,
        )
        .await?
        .ok_or(REVISION_CONFLICT)?;
        a.public_stats.metadata_changed().await;
        honors_projection::changed(&a, &problem_id).await;
        view(row).map(IntoResponse::into_response)
    } else {
        // A publisher may admit the target between load and this update without
        // changing the editorial revision. A retried edit then uses the ready path.
        filter.insert("stage", doc! {"$in":["queued","provisioning","failed"]});
        edit(&a, filter, fields, id)
            .await
            .map(IntoResponse::into_response)
    }
}

// verus-boundary 134261fc629688bf4c0647ba38b0f5742a8bdcf5a72edbb97e43bd38d49aaea3 Maps the request revision and BSON publication state to the verified publish decision.
fn publication_action(row: &Document, revision: i64) -> crate::publication_policy::Publish {
    crate::publication_policy::publish(
        revision,
        row.get_i64("revision").unwrap_or(0),
        row.get_i64("publishedRevision").ok(),
        row.get_str("stage").ok() == Some("draft"),
        row.contains_key("problemId"),
        problem_id(row).is_some(),
    )
}

// verus-boundary de7fc55343e17822edcd76538de61bbddba19eadae764462861665735b6d3854 Adds the draft-stage and unassigned-id constraints to the checked MongoDB revision filter.
fn draft_filter(id: ObjectId, revision: i64) -> Result<Document> {
    let mut filter = revision_filter(id, revision)?;
    filter.extend(doc! {
        "stage": "draft",
        "problemId": {"$exists": false},
    });
    Ok(filter)
}

// verus-boundary 5a8721f10d4433f4f710a7b13211b55528a782183681a6a86a91c3d97a52d70c Validates the frozen proposition through Mathesis and constructs the queued BSON publication fields.
fn publication(
    content: Content,
    slug: Result<String>,
    revision: i64,
    publisher: &str,
) -> std::result::Result<(String, Document), JsonError> {
    let frozen = content.frozen()?;
    let slug = slug?;
    validate_frozen_target(&frozen, "/leanStatement")?;
    let publication = doc! {
        "statementSlug": &slug, "stage": "queued", "publishedRevision": revision,
        "frozen": document(&frozen)?, "publishedAt": DateTime::now(),
        "publishedBy": publisher,
    };
    Ok((slug, publication))
}

// verus-boundary bff7ef9ac29d2877e0b8b745f063bed52a2575c39726cfbd0cfb7177ff406758 Runs the pinned Mathesis validator on the bytes destined for GitHub and returns its diagnostic at the caller's field.
fn validate_frozen_target(frozen: &Frozen, path: &str) -> std::result::Result<(), JsonError> {
    if let Err(diagnostic) = mathesis_verifier::validate_target(&provisioning::lean_file(frozen)) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_lean_target", "path": path, "diagnostic": diagnostic})),
        ));
    }
    Ok(())
}

// verus-boundary 31eb891ea3d2b8bd0b1eddb53ca4496922c49ce7c305ec8ae7070d12aebced28 Validates the original source-form metadata before committing a new numbered publication, preserving the frozen-content diagnostics for incomplete drafts.
fn checked_publication(
    content: Content,
    revision: i64,
    publisher: &str,
) -> std::result::Result<(String, Document), JsonError> {
    content.check_display("")?;
    let form = resolve_form(content.tags.as_deref().unwrap_or_default(), None);
    let slug = content.statement_slug(problem_ids::valid_new_slug);
    let result = publication(content, slug, revision, publisher)?;
    form?;
    Ok(result)
}

// verus-boundary 41abd730f0960b18357c4dc7c1a49f306946c9b9614ba38aa2554ebcec6b637b Resolves publisher identity and its idempotency key and atomically saves the normalized publication through the store.
async fn publish_content(
    State(a): State<App>,
    h: HeaderMap,
    body: Body<Content>,
) -> axum::response::Result<Response> {
    let publisher = auth::publication_publisher(&a, &h).await?;
    let bad_key = invalid("invalid_idempotency_key");
    let key = identity::one(&h, "idempotency-key")
        .map_err(|_| bad_key)?
        .filter(|key| bson::Uuid::parse_str(key).is_ok_and(|uuid| uuid.to_string() == *key))
        .ok_or(bad_key)?;
    let mut aliases = Vec::new();
    let content = input(body)?;
    let raw_display = content.check_display("");
    let content = content.normalized(&[], &mut aliases, &[], problem_ids::valid_slug)?;
    let digest = auth::sha256(&serde_json::to_string(&content).map_err(|_| BAD_DATA)?);
    let mut row = document(&content)?;
    write_aliases(&mut row, &aliases)?;
    crate::papers::work_sources::write_problem_sources(&mut row);
    let missing_registration = content.target_registration.is_none();
    let checked = checked_publication(content, 1, publisher.subject());
    // A legacy key authenticates normalized content. A marker discarded during
    // normalization is outside that identity and cannot qualify for replay.
    if let Err(raw_error) = raw_display {
        if checked
            .as_ref()
            .err()
            .is_none_or(|canonical| canonical.1 .0 != raw_error.1 .0)
        {
            return Err(raw_error.into_response().into());
        }
    }
    let row = match checked {
        Ok((slug, fields)) => {
            row.extend(fields);
            row.insert("revision", 1_i64);
            a.store
                .insert_publication(&publisher, key, &slug, &digest, row)
                .await?
        }
        // Frozen publications remain replayable under the original key and normalized input.
        Err(error)
            if missing_registration
                || matches!(
                    error.1 .0["error"].as_str(),
                    Some(
                        "source_form_required"
                            | "invalid_statement_slug"
                            | "statement_slug_required"
                            | "source_form_conflict"
                            | "formula_in_problem_title"
                            | "formula_in_plain_text"
                            | "machine_provenance_in_reference"
                    )
                ) =>
        {
            match a
                .store
                .matching_publication(&publisher, key, &digest)
                .await?
            {
                Some(original) => original,
                None => return Err(error.into_response().into()),
            }
        }
        Err(error) => return Err(error.into_response().into()),
    };
    ensure_not_deleted(&row)?;
    if row.get_str("stage").map_err(|_| BAD_DATA)? == "queued" {
        let id = row.get_object_id("_id").map_err(|_| BAD_DATA)?;
        return Ok(provision(&a, id, row).await?);
    }
    Ok(view(row)?.into_response())
}

// verus-boundary 2b1550af72a2b0943a420a4685d17cd6d59b5143c1061abe39f5cd586c694f4f Interprets the verified publish outcome and starts or resumes provisioning after the conditional MongoDB write.
async fn publish(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    body: Body<Publish>,
) -> axum::response::Result<Response> {
    let publisher = auth::publisher(&a, &h, Method::POST, &permissions::PUBLISH_PROBLEMS).await?;
    let id = parse_id(&id)?;
    let revision = input(body)?.revision;
    let filter = draft_filter(id, revision)?;
    let row = load(&a, id).await?;
    ensure_not_deleted(&row)?;
    use crate::publication_policy::Publish;
    match publication_action(&row, revision) {
        Publish::AlreadyFrozen => return Ok(view(row)?.into_response()),
        Publish::Conflict => return Err(REVISION_CONFLICT.into()),
        Publish::Freeze => {}
    }
    let (slug, publication) = checked_publication(content(&row)?, revision, &publisher.subject)?;
    let updated = a
        .store
        .freeze_problem(id, &slug, filter, publication)
        .await?;
    if let Some(row) = updated {
        return Ok(provision(&a, id, row).await?);
    }
    let row = load(&a, id).await?;
    if matches!(publication_action(&row, revision), Publish::AlreadyFrozen) {
        Ok(view(row)?.into_response())
    } else {
        Err(REVISION_CONFLICT.into())
    }
}

// verus-boundary b2b7786974856f68982e4028a1097240cf2c648cf4cefc111a74267b41d2fc08 Computes a SHA-256 identifier from the reviewer subject, BSON publication id and source revision.
fn review_operation(subject: &str, id: ObjectId, source_revision: &str) -> String {
    let digest = auth::sha256(
        &json!([
            "lean4human.source-review.v1",
            id.to_hex(),
            source_revision,
            subject
        ])
        .to_string(),
    );
    format!("site-review-{digest}")
}

// verus-boundary b0d3137e72f19f148d1453d28593b15c53362af45338f5de5247d68075eb5df8 Authorizes access and renders the frozen review inputs and commit-bound GitHub material URLs.
async fn review_context(
    State(a): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let actor = auth::publisher(&a, &headers, Method::GET, &permissions::REVIEW_PROBLEMS).await?;
    let id = parse_id(&id)?;
    let row = load(&a, id).await?;
    ensure_not_deleted(&row)?;
    let repository = row.get_document("repository").map_err(|_| NOT_PUBLISHED)?;
    let source_revision = repository
        .get_str("publicationCommitSha")
        .map_err(|_| NOT_PUBLISHED)?;
    let frozen: Frozen = bson::deserialize_from_document(
        row.get_document("frozen")
            .map_err(|_| NOT_PUBLISHED)?
            .clone(),
    )
    .map_err(|_| BAD_DATA)?;
    if frozen.target_registration.is_none() {
        return Err(NOT_PUBLISHED);
    }
    let root = publication_repository_url(&row, repository).ok_or(BAD_DATA)?;
    let (manuscript_url, target_url) =
        provisioning::review_material_urls(&root, source_revision).ok_or(BAD_DATA)?;
    let state = if row.get_str("stage").ok() == Some("ready") {
        "ready"
    } else if source_correction::pending(&row) {
        "correction_pending"
    } else if row.contains_key("sourceReview") {
        "submitted"
    } else {
        "awaiting_review"
    };
    let mut context = json!({
        "revision": row.get_i64("revision").map_err(|_| BAD_DATA)?,
        "sourceRevision": source_revision,
        "manuscriptUrl": manuscript_url,
        "targetUrl": target_url,
        "targetDigest": mathesis_verifier::digest(&provisioning::lean_file(&frozen)),
        "reviewerOperation": review_operation(&actor.subject, id, source_revision),
        "repositoryUrl": root.as_str(),
        "state": state,
    });
    include_paper_origin(&mut context, &row)?;
    Ok(Json(context))
}

// verus-boundary a8ca86d1a8dbfae80737c7bdf606bbf4b6820daa6794d6c5dc4ca11d9f63e41c Authenticates the reviewer, loads the frozen source and submits or resumes its review operation.
async fn review_problem(
    State(a): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body<ReviewSubmission>,
) -> axum::response::Result<Response> {
    let (reviewer, role) =
        auth::publisher_with_role(&a, &headers, Method::POST, &permissions::REVIEW_PROBLEMS)
            .await?;
    let id = parse_id(&id)?;
    let input = input(body)?;
    let row = load(&a, id).await?;
    ensure_not_deleted(&row)?;
    if row.contains_key("paperPreReview") {
        return Err(ApiError(StatusCode::CONFLICT, "paper_review_already_attested").into());
    }
    let review = make_review(reviewer.subject, id, &input);
    if source_correction::pending(&row) {
        return Err(source_correction::CONFLICT.into());
    }
    if row
        .get_document("repository")
        .ok()
        .and_then(|repo| repo.get_str("publicationCommitSha").ok())
        != Some(&review.source_revision)
    {
        return Err(ApiError(StatusCode::CONFLICT, "stale_source_review").into());
    }
    if row.contains_key("sourceReview") {
        return resume_same_review(&a, id, row, &review).await;
    }
    let frozen: Frozen = bson::deserialize_from_document(
        row.get_document("frozen")
            .map_err(|_| NOT_PUBLISHED)?
            .clone(),
    )
    .map_err(|_| BAD_DATA)?;
    if row.get_i64("revision").ok() != Some(input.revision)
        || mathesis_verifier::digest(&provisioning::lean_file(&frozen)) != review.target_digest
    {
        return Err(ApiError(StatusCode::CONFLICT, "stale_source_review").into());
    }
    let (saved, review) = validate_and_save(
        &a,
        id,
        input.revision,
        review,
        role.as_deref() == Some("admin"),
        None,
    )
    .await?;
    match saved {
        Some(row) => Ok(provision(&a, id, row).await?),
        None => {
            let row = load(&a, id).await?;
            if source_correction::pending(&row) {
                return Err(source_correction::CONFLICT.into());
            }
            resume_same_review(&a, id, row, &review).await
        }
    }
}

// verus-boundary b1f8643de7124702cc2361b13a1f4c8dfbca1f75ae61a3d76edd5d6d2bf04cec Encodes the submitted proposal, audit and source digests as the idempotent review record.
fn make_review(subject: String, id: ObjectId, input: &ReviewSubmission) -> SourceReview {
    // The first four elements are the replay identity of existing reviews.
    let mut contents = vec![
        json!(input.source_revision),
        json!(input.target_digest),
        input.proposal.clone(),
        input.audit.clone(),
    ];
    if let Some(attestation) = &input.replacement_attestation {
        contents.push(json!(attestation));
    }
    SourceReview {
        reviewer: review_operation(&subject, id, &input.source_revision),
        reviewer_subject: subject,
        submission_digest: auth::sha256(&Value::Array(contents).to_string()),
        replacement_attestation: input.replacement_attestation.clone(),
        source_revision: input.source_revision.clone(),
        target_digest: input.target_digest.clone(),
        proposal: input.proposal.clone(),
        audit: input.audit.clone(),
    }
}

// verus-boundary 9e444a60c05eaab02f015c987ccf1b1195182037ef8078edd4cd03ed3f863c69 Sends the review for repository validation and uses MongoDB compare-and-set to persist the confirmed result.
async fn validate_and_save(
    a: &App,
    id: ObjectId,
    revision: i64,
    mut review: SourceReview,
    administrator: bool,
    paper_source: Option<&str>,
) -> std::result::Result<(Option<Document>, SourceReview), JsonError> {
    let mut filter = revision_filter(id, revision)?;
    display_review_reading(&review.proposal, "/proposal")?;
    a.problem_provisioner
        .validate_review(id, &mut review, administrator)
        .await?;
    if let Some(digest) = paper_source {
        let profile = mathesis_proof_harness::paper::source_review::preparation_profile("mathlib")
            .map_err(|_| BAD_DATA)?;
        if review.proposal["source_digest"] != digest
            || review.proposal["environment"] != profile["environment"]
        {
            return Err(ApiError(StatusCode::CONFLICT, "paper_review_environment_changed").into());
        }
    }
    filter.insert("paperPreReview", doc! {"$exists":paper_source.is_some()});
    filter.extend(doc! {
        "sourceReview": {"$exists": false}, "provisioning.step":"awaiting_target",
        "repository.publicationCommitSha": &review.source_revision,
    });
    filter.extend(source_correction::idle());
    let saved = a
        .store
        .problems_with_decisions()
        .find_one_and_update(
            filter,
            doc! {
                "$set":{"sourceReview": document(&review)?}, "$inc":{"revision":1_i64}
            },
        )
        .return_document(ReturnDocument::After)
        .await
        .map_err(ApiError::from)?;
    Ok((saved, review))
}

// verus-boundary 66fc0a6180941da61576319a32dbef3be2245a3a4cb26f07ee5d5f4914726823 Checks the stored review identity with correction_replay and resumes its provisioning if needed.
async fn resume_same_review(
    a: &App,
    id: ObjectId,
    row: Document,
    review: &SourceReview,
) -> axum::response::Result<Response> {
    let saved = row
        .get_document("sourceReview")
        .ok()
        .and_then(|doc| bson::deserialize_from_document::<SourceReview>(doc.clone()).ok());
    if !saved.as_ref().is_some_and(|saved| {
        crate::repository_policy::correction_replay(
            saved.reviewer_subject == review.reviewer_subject,
            saved.submission_digest == review.submission_digest,
        )
    }) {
        return Err(ApiError(StatusCode::CONFLICT, "source_review_conflict").into());
    }
    if row.get_str("stage").ok() == Some("ready") {
        return Ok(view(row)?.into_response());
    }
    Ok(provision(a, id, row).await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecoveryQuery {
    confirmed_no_creation: Option<String>,
}

// verus-boundary e7eeaf883550e441d7add3ac2faba9c5b191bec9c64883345470a3419b7c926f Authorizes explicit publication recovery, including lost generation events, against the current MongoDB record.
async fn recover(
    State(a): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<RecoveryQuery>,
) -> Result<Response> {
    let (_, role) =
        auth::publisher_with_role(&a, &h, Method::POST, &permissions::PUBLISH_PROBLEMS).await?;
    let id = parse_id(&id)?;
    let row = load(&a, id).await?;
    ensure_not_deleted(&row)?;
    if let Some(lookup) = query.confirmed_no_creation {
        if !crate::publication_policy::confirm_absent_creation(
            role.as_deref() == Some("admin"),
            !lookup.is_empty(),
        ) {
            return Err(DENIED);
        }
        match a.problem_provisioner.resume_absent(id, &lookup).await {
            Ok(_) => return Ok(view(load(&a, id).await?)?.into_response()),
            Err(provisioning::ResumeError::Changed | provisioning::ResumeError::NotPublished) => {
                return Err(REVISION_CONFLICT)
            }
            Err(provisioning::ResumeError::Database) => return Err(BAD_DATA),
        }
    }
    if let Ok(input) = row.get_document("problemInput") {
        return match a
            .problem_provisioner
            .recover_problem_input(&a, id, input)
            .await
        {
            Ok(true) => Ok(view(load(&a, id).await?)?.into_response()),
            Ok(false) => Ok((StatusCode::ACCEPTED, view(row)?).into_response()),
            Err(error) => Ok((
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "error":"provisioning_unavailable","provider":error
                })),
            )
                .into_response()),
        };
    }
    if source_correction::pending(&row) {
        return source_correction::recover(&a, id).await;
    }
    let assigned = problem_id(&row).is_some();
    let stage = match row.get_str("stage") {
        Ok(stage) => stage,
        Err(_) if assigned => return Err(BAD_DATA),
        Err(_) => return Err(NOT_PUBLISHED),
    };
    use crate::publication_policy::{recovery, Recovery};
    match recovery(
        assigned,
        stage == "ready",
        matches!(stage, "queued" | "provisioning" | "failed"),
        row.get_i64("publishedRevision").is_ok(),
        row.get_document("frozen").is_ok(),
    ) {
        Recovery::Read => Ok(view(row)?.into_response()),
        Recovery::Resume => provision(&a, id, row).await,
        Recovery::Reject => Err(NOT_PUBLISHED),
    }
}

// verus-boundary f0b6ddd1c4d0712df41a79b4917f0991b43fc21c1073806ca3b7d3f49eeda8e8 Resumes the GitHub provisioner and renders the resulting MongoDB publication or provider error.
async fn provision(a: &App, id: ObjectId, last_saved: Document) -> Result<Response> {
    use provisioning::ResumeError;

    let attempt = if last_saved.get_str("stage").ok() == Some("queued") {
        a.problem_provisioner.start(id).await
    } else {
        a.problem_provisioner.resume(id).await
    };
    let current = load(a, id).await;
    match (attempt, current) {
        (_, Err(error)) if error.0 == StatusCode::NOT_FOUND => Err(error),
        (Ok(_) | Err(ResumeError::Changed), Ok(row)) => Ok(view(row)?.into_response()),
        (Err(ResumeError::NotPublished), Ok(row)) if row.get_str("stage").ok() == Some("ready") => {
            Ok(view(row)?.into_response())
        }
        (_, current) => {
            let mut problem = view(current.unwrap_or(last_saved))?.0;
            problem["error"] = json!("provisioning_unavailable");
            Ok((StatusCode::SERVICE_UNAVAILABLE, Json(problem)).into_response())
        }
    }
}

#[cfg(test)]
mod evidence_tests {
    use super::*;
    #[test]
    fn original_authors_do_not_invent_a_proposal_or_replace_a_reference() {
        let mut row = doc! {"targetRegistration": {"authors": ["Tong Niu", "B. Lee"]}};
        let read = |row: &Document| json!(problems::projected_literature(row, "zh", None).unwrap());
        assert_eq!(read(&row)["originalAuthors"], json!(["Tong Niu", "B. Lee"]));
        assert!(read(&row).get("origin").is_none());
        row.insert(
            "references",
            vec![doc! {"citation":"source", "origin":{"sourceYear":2026}}],
        );
        let public = read(&row);
        assert_eq!(public["origin"]["sourceYear"], 2026);
        assert_eq!(public["origin"]["referenceIndex"], 0);
        assert_eq!(public["originalAuthors"][0], "Tong Niu");
        row.insert("targetRegistration", doc! {"authors":["A", "$x$"]});
        assert!(read(&row).get("originalAuthors").is_none());
        row.remove("targetRegistration");
        assert!(read(&row).get("originalAuthors").is_none());
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
    #[test]
    fn formula_permissions_use_the_entire_field_path() {
        let math = "$x$";
        let publication = json!({
            "statement":math, "assumptions": math, "leanStatement":"def x := 1",
            "translations":{"zh":{"statement":math,"assumptions":math}},
            "references":[{"url":"https://example.org/page?id=1"}]
        });
        display_fields(&publication, "/content", false).unwrap();
        let correction =
            json!({"zh":{"statement":math,"assumptions":math},"leanStatement":"def x := 1"});
        display_fields(&correction, "/changes", true).unwrap();
        for (value, path, correction) in [
            (json!({"new":{"statement": math}}), "/new/statement", false),
            (json!({"new":{"url": math}}), "/new/url", false),
            (json!({"new":{"key": math}}), "/new/key", false),
            (
                json!({"translations":{"not-a-locale":{"statement":math}}}),
                "/translations/not-a-locale/statement",
                false,
            ),
            (
                json!({"references":[{"translations":{"zh":{"url":math}}}]}),
                "/references/0/translations/zh/url",
                false,
            ),
            (json!({"with/~key": math}), "/with~1~0key", false),
            (json!({"statement":math}), "/statement", true),
            (
                json!({"attribution":{"assumptions":math}}),
                "/attribution/assumptions",
                true,
            ),
        ] {
            let (status, error) = display_fields(&value, "/input", correction).unwrap_err();
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(error["path"], format!("/input{path}"));
            assert_eq!(error["error"], "formula_in_plain_text");
        }
    }

    #[test]
    fn every_primary_form_set_is_checked_for_direct_and_reviewed_publications() {
        let keys = [
            "proved-in-source",
            "conjecture",
            "open-question",
            "definition",
            "other",
        ];
        for mask in 0u32..32 {
            let mut tags = vec![Tag {
                key: "descriptor".into(),
                category: TagCategory::Form,
                en: "Descriptor".into(),
                zh: "补充说明".into(),
            }];
            for (index, key) in keys.iter().enumerate() {
                if mask & (1 << index) != 0 {
                    tags.push(Tag {
                        key: (*key).into(),
                        category: TagCategory::Form,
                        en: (*key).into(),
                        zh: "表述".into(),
                    });
                }
            }
            let direct = resolve_form(&tags, None);
            assert_eq!(direct.is_ok(), mask.count_ones() == 1, "{mask}");
            for (index, key) in keys.iter().enumerate() {
                let form = crate::tags::source_form_from_key(key).unwrap();
                let recorded = resolve_form(&tags, Some(form));
                if mask == 0 {
                    let inherited = recorded.unwrap().unwrap();
                    assert_eq!(inherited.category, TagCategory::Form);
                    assert_eq!(&inherited.key, key);
                } else if mask == 1 << index {
                    assert!(recorded.unwrap().is_none());
                } else {
                    assert_eq!(recorded.unwrap_err().1, "source_form_conflict");
                }
            }
        }
    }

    fn checked(input: Value, saved: &[Reference]) -> Result<Vec<Reference>> {
        let mut refs: Vec<Reference> = serde_json::from_value(input).unwrap();
        normalize_metadata(&mut String::new(), &mut vec![], &mut refs, saved)?;
        Ok(refs)
    }

    #[test]
    fn historic_origin_follows_its_citation_through_metadata_edits() {
        let mut basis = json!({"citation":"Original paper","url":"https://example.org/paper","locator":"Question 1"});
        let origin = json!({"proposers":["A. Author","B. Author"],"year":1957});
        let saved = checked(json!([{
            "citation":basis["citation"],"url":basis["url"],"locator":basis["locator"],"origin":origin
        }]), &[]).unwrap();
        let other = json!({"citation":"Modern proof","locator":"p. 1"});
        // A client that knows literature roles but predates historic attribution can edit the role.
        basis["role"] = json!("original-conjecture");
        let moved = checked(json!([other, basis]), &saved).unwrap();
        for locale in ["en", "zh"] {
            assert_eq!(
                json!(literature(&moved, &[], locale, None))["origin"],
                json!({"proposers":["A. Author","B. Author"],"year":1957,"referenceIndex":1})
            );
        }
        for (field, value) in [
            ("citation", "Different work"),
            ("url", "https://example.org/other"),
            ("locator", "Question 2"),
        ] {
            let mut replaced = basis.clone();
            replaced[field] = json!(value);
            let changed = checked(json!([replaced]), &saved).unwrap();
            assert!(json!(literature(&changed, &[], "en", None))
                .get("origin")
                .is_none());
        }
        basis["origin"] = Value::Null;
        let cleared = checked(json!([basis]), &saved).unwrap();
        assert!(json!(cleared)[0].get("origin").is_none());
        assert_eq!(cleared[0].role(), Some("original-conjecture"));
    }

    #[test]
    fn a_single_located_origin_can_record_only_the_known_names_or_year() {
        let reference =
            |origin: Value| json!({"citation":"Paper","locator":"p. 10","origin":origin});
        for (partial, expected) in [
            (
                json!({"sourceYear":1970}),
                json!({"sourceYear":1970,"proposers":[],"referenceIndex":0}),
            ),
            (
                json!({"year":1957,"sourceYear":1970,"proposers":["A. Author"]}),
                json!({"year":1957,"sourceYear":1970,"proposers":["A. Author"],"referenceIndex":0}),
            ),
            (
                json!({"year":2011}),
                json!({"year":2011,"proposers":[],"referenceIndex":0}),
            ),
            (
                json!({"proposers":[" A. Author "]}),
                json!({"proposers":["A. Author"],"referenceIndex":0}),
            ),
        ] {
            let refs = checked(json!([reference(partial)]), &[]).unwrap();
            assert_eq!(
                json!(literature(&refs, &[], "en", None))["origin"],
                expected
            );
        }
        for origin in [
            json!({}),
            json!({"proposers":["  "]}),
            json!({"year":0}),
            json!({"year":10000}),
            json!({"sourceYear":0}),
            json!({"year":1957,"sourceYear":10000}),
        ] {
            assert!(checked(json!([reference(origin)]), &[]).is_err());
        }
        let annotated = reference(json!({"year":1957}));
        let mut unlocated = annotated.clone();
        unlocated["locator"] = json!(" ");
        assert!(checked(json!([unlocated]), &[]).is_err());
        assert!(checked(json!([annotated, reference(json!({"year":1974}))]), &[]).is_err());

        let duplicate = json!({"citation":"Paper","locator":"p. 10"});
        let saved = checked(json!([annotated, duplicate]), &[]).unwrap();
        assert!(checked(json!([duplicate]), &saved).is_err());
    }

    #[test]
    fn open_resolution_needs_a_located_dated_reference_and_exact_verified_commit() {
        let input = json!([{"citation":"Survey","locator":"Thm. 3","role":"open-as-of","asOf":"2024-02-29",
            "contribution":{"kind":"open-resolution","proofSha":SHA,"explanation":{"en":"Same assumptions","zh":"假设一致"}}}]);
        let refs = checked(input.clone(), &[]).unwrap();
        let record = literature(&refs, &[], "zh", Some(SHA));
        assert_eq!(record.open_as_of.as_deref(), Some("2024-02-29"));
        assert_eq!(record.contribution.unwrap().explanation, "假设一致");
        assert!(literature(&refs, &[], "en", None).contribution.is_none());
        assert!(literature(&refs, &[], "zh", Some("another"))
            .contribution
            .is_none());
        for (field, value) in [
            ("role", json!("prior-solution")),
            ("locator", json!(" ")),
            ("asOf", json!("2023-02-29")),
            ("asOf", Value::Null),
            ("asOf", json!("0000-01-01")),
            ("asOf", json!("2024-2-29")),
        ] {
            let mut bad = input.clone();
            bad[0][field] = value;
            assert!(checked(bad, &[]).is_err(), "{field}");
        }
        let mut contradiction = input.clone();
        contradiction
            .as_array_mut()
            .unwrap()
            .push(json!({"citation":"Earlier proof","role":"prior-solution","locator":"p. 2"}));
        assert!(checked(contradiction, &[]).is_err());
        let mut duplicate = input.clone();
        duplicate.as_array_mut().unwrap().push(input[0].clone());
        assert!(checked(duplicate, &[]).is_err());
        for (field, value) in [
            ("kind", json!("formalized-proof")),
            ("proofSha", json!(SHA.to_uppercase())),
            ("explanation", json!({"en":" ","zh":"摘要"})),
        ] {
            let mut bad = input.clone();
            bad[0]["contribution"][field] = value;
            assert!(checked(bad, &[]).is_err(), "{field}");
        }
    }

    #[test]
    fn older_clients_preserve_evidence_only_for_the_same_citation_and_locator() {
        let unannotated = json!({"citation":"Old proof","locator":"p. 1"});
        let mut annotated = unannotated.clone();
        annotated["role"] = json!("written-proof");
        annotated["contribution"] = json!({"kind":"formalized-proof","proofSha":SHA,
            "explanation":{"en":"Reproduced step 1","zh":"复现第一步"}});
        let saved = checked(json!([annotated]), &[]).unwrap();
        let incoming = checked(json!([{"citation":"Elsewhere"},unannotated]), &saved).unwrap();
        assert_eq!(incoming[0].role(), None);
        assert_eq!(incoming[1].role(), Some("written-proof"));
        assert_eq!(
            literature(&incoming, &[], "en", Some(SHA))
                .contribution
                .unwrap()
                .reference_index,
            1
        );
        let updated = checked(json!([{"citation":"Old proof","locator":"p. 2"}]), &saved).unwrap();
        assert_eq!(updated[0].role(), None);
        let cleared = checked(
            json!([{"citation":"Old proof","locator":"p. 1","role":null}]),
            &saved,
        )
        .unwrap();
        assert_eq!(json!(cleared), json!([unannotated]));
        let corrected=checked(json!([{"citation":"Old proof","locator":"p. 1","role":"written-proof","contribution":null}]), &saved).unwrap();
        assert_eq!(corrected[0].role(), Some("written-proof"));
        assert!(corrected[0].contribution.is_none());
    }
}
