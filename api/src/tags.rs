use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub(crate) use crate::catalog_policy::portal::TagCategory;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tag {
    pub key: String,
    pub category: TagCategory,
    pub en: String,
    pub zh: String,
}

pub(crate) const PROVED_IN_SOURCE: &str = "proved-in-source";
pub(crate) const CONJECTURE: &str = "conjecture";
pub(crate) const OPEN_QUESTION: &str = "open-question";

// verus-boundary 6b090870380e512cbcc04f2eb8b440b9d8b9f750a46688376f274ae2a5201a8b Deserializes the published schema's five source-form wire values with Serde.
pub(crate) fn source_form_from_key(key: &str) -> Option<crate::catalog_policy::portal::SourceForm> {
    use serde::de::value::{Error, StrDeserializer};
    crate::catalog_policy::portal::SourceForm::deserialize(StrDeserializer::<Error>::new(key)).ok()
}

// verus-boundary df986a5be3b7c5817c2afc277deef5929cd3ead53f7cc077d0e207516bc21eb9 Decodes form keys supplied by the catalog or a publisher and delegates uniqueness to the verified selector.
pub(crate) fn source_forms<'a>(
    keys: impl Iterator<Item = &'a str>,
) -> crate::catalog_policy::portal::SourceFormSelection {
    use crate::catalog_policy::portal::select_source_form;
    select_source_form(&keys.filter_map(source_form_from_key).collect::<Vec<_>>())
}

const SYSTEM_TAGS: &[(TagCategory, &str, &str, &str)] = &[
    (
        TagCategory::Status,
        "unproved",
        "Awaiting Lean verification",
        "待 Lean 验证",
    ),
    (
        TagCategory::Status,
        "proved",
        "Lean proved this statement",
        "Lean 已证明本题陈述",
    ),
    (
        TagCategory::Status,
        "disproved",
        "Lean disproved this statement",
        "Lean 已否证本题陈述",
    ),
    (
        TagCategory::Background,
        "written-proof",
        "Proof in the literature",
        "文献载有证明",
    ),
    (
        TagCategory::Background,
        "open-as-of",
        "Listed as open",
        "文献列为开放问题",
    ),
    (
        TagCategory::Background,
        "original-conjecture",
        "Originally posed as a conjecture",
        "原文提出猜想",
    ),
    (
        TagCategory::Background,
        "prior-solution",
        "Prior solution",
        "已有解答",
    ),
    (
        TagCategory::Background,
        "unknown",
        "Literature context unknown",
        "文献背景待考",
    ),
    (
        TagCategory::Contribution,
        "formalized-proof",
        "Original proof formalized",
        "原证明已形式化",
    ),
    (
        TagCategory::Contribution,
        "independent-proof",
        "Independent proof",
        "独立证明",
    ),
    (
        TagCategory::Contribution,
        "open-resolution",
        "Previously open problem resolved",
        "此前开放的问题获解",
    ),
    (
        TagCategory::Contribution,
        "special-case",
        "Special case verified",
        "特例已验证",
    ),
];

// verus-boundary e9735aefce1c276c3d88b4bb0baa4a7203c839be5567972565372f80b4e4f398 Project the canonical multilingual registry into owned public tag DTOs.
pub(crate) fn system_tags() -> impl Iterator<Item = Tag> {
    SYSTEM_TAGS.iter().map(|&(category, key, en, zh)| Tag {
        category,
        key: key.to_owned(),
        en: en.to_owned(),
        zh: zh.to_owned(),
    })
}

// verus-boundary d784e8901e3ccdd33bfa4b8524377a7f55da36d526f9376ae0ff35e8c0d0b0aa Scan protocol registry entries using the verified registered_tag membership predicate.
pub(crate) fn system_key(category: TagCategory, key: &str) -> bool {
    SYSTEM_TAGS.iter().any(|entry| {
        crate::catalog_policy::portal::registered_tag(entry.0 == category, entry.1 == key)
    })
}

// Bilingual fallbacks for the subjects already used in the public catalog.
pub(crate) const LEGACY_LABELS: &[(&str, &str, TagCategory)] = &[
    ("Mathematics", "数学", TagCategory::Subject),
    ("Computer science", "计算机科学", TagCategory::Subject),
    ("Algorithms", "算法", TagCategory::Subject),
    ("Physics", "物理学", TagCategory::Subject),
    ("Kinematics", "运动学", TagCategory::Subject),
    ("Number theory", "数论", TagCategory::Subject),
    ("Arithmetic", "算术", TagCategory::Subject),
    ("Integration pilot", "集成试点", TagCategory::Collection),
];

impl Tag {
    // verus-boundary 52cd09859e47152034e1123bd120e97bdd6270adb657fbabf0b8a540e83281b1 Populate a wire tag using subject_label for the English and Chinese fallbacks.
    pub(crate) fn from_subject(key: &str, english: Option<&str>, chinese: Option<&str>) -> Self {
        let known = known_label(key);
        let en =
            crate::catalog_policy::portal::subject_label(english, known.map(|entry| entry.0), key);
        Self {
            key: key.to_owned(),
            category: known.map_or(TagCategory::Subject, |entry| entry.2),
            en: en.to_owned(),
            zh: crate::catalog_policy::portal::subject_label(
                chinese,
                known.map(|entry| entry.1),
                en,
            )
            .to_owned(),
        }
    }

    // verus-boundary bb710549c87b7eec9d0b2c472e4373d8c5acd79927b887e048154412fd51907d Project the verified locale choice onto the two localized strings in the tag DTO.
    pub(crate) fn label(&self, locale: &str) -> &str {
        crate::catalog_policy::portal::label(locale == "zh", &self.en, &self.zh)
    }

    // verus-boundary 86cc021f8eebaff39360aef6551f567bcfa22899b63975ce3c6bad5306d619a7 Translate a persisted historical category using the verified subject_category rule.
    pub(crate) fn legacy_subject(&self) -> bool {
        crate::catalog_policy::portal::subject_category(
            self.category == TagCategory::Subject,
            known_label(&self.key).is_some_and(|(_, _, category)| self.category == *category),
        )
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct TagKeyAlias {
    pub category: TagCategory,
    pub key: String,
    pub alias: String,
}

// verus-boundary be74f68209bb4de435993a371bf2538a03535eb02d8933afb45d105bc577137f Normalize the lookup spelling and match localized registry entries using matches_label.
pub(crate) fn known_label(key: &str) -> Option<&'static (&'static str, &'static str, TagCategory)> {
    LEGACY_LABELS.iter().find(|(en, zh, _)| {
        crate::catalog_policy::portal::matches_label(
            *en == key,
            *zh == key,
            en.to_ascii_lowercase().replace(' ', "-") == key,
        )
    })
}

// verus-boundary 8d7def4f776332896b2c0c4bf5708ac6157962c5bd361335e87ad4c3f51ce291 Normalize known wire labels and apply the verified english_key rule to user-supplied spellings.
pub(crate) fn english_key(key: &str) -> Option<String> {
    if let Some((en, _, _)) = known_label(key) {
        return Some(en.to_ascii_lowercase().replace(' ', "-"));
    }
    let valid = crate::catalog_policy::english_key(
        key.len(),
        crate::publishing::MAX_SUBJECT_BYTES,
        key.as_bytes().first().is_some_and(u8::is_ascii_lowercase),
        key.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        }),
    );
    valid.then(|| key.to_owned())
}

// verus-boundary 538652e1bcadd7d8ebcba4e7c0b371d0820e4c5380374e524e649038b008b0d3 Encode ring's SHA-256 of the stored tag spelling as hexadecimal.
fn legacy_digest(key: &str) -> String {
    use ring::digest::{digest, SHA256};
    digest(&SHA256, key.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// verus-boundary 454d1e2b7aa066fbfb589df8834d8919341f87a57b816e0b597454bd53ce4bf0 Convert a stored subject to its canonical key or its digest-qualified representation.
pub(crate) fn legacy_key(key: &str) -> String {
    english_key(key).unwrap_or_else(|| disambiguated_key(key))
}

// verus-boundary 375a53dc74ea07c21f8298658053edc560bb21275b2d5a7ddc8e3003f01e4be5 Encode the stored subject as a bounded ASCII stem and SHA-256 for its persistent key.
pub(crate) fn disambiguated_key(key: &str) -> String {
    // Different translations of one historical key must still resolve to the same filter.
    let english = key
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    let stem = if english
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_lowercase)
    {
        english[..crate::catalog_policy::portal::subject_stem_length(english.len())]
            .trim_end_matches('-')
    } else {
        "legacy"
    };
    format!("{stem}-{}", legacy_digest(key))
}

// verus-boundary d172cca13d73ec7319b7c4b5985821797ad52b3162da690981567df0b4610da3 Decode the first alias in the persisted tag-key mapping with the raw key as fallback.
pub(crate) fn saved_key<'a>(raw: &'a str, aliases: &'a [TagKeyAlias]) -> &'a str {
    aliases
        .iter()
        .find(|item| item.alias == raw)
        .map_or(raw, |item| item.key.as_str())
}
