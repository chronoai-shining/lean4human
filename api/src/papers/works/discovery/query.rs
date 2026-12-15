use super::*;
pub(super) use supplements::folded;

pub(super) const PROBLEM: &[&str] = &[
    "problemSubject",
    "form",
    "collection",
    "background",
    "contribution",
    "problemStatus",
];
pub(super) const WORK: &[&str] = &[
    "category",
    "workSubject",
    "source",
    "genre",
    "language",
    "msc",
    "object",
    "method",
    "missing",
];
const SINGLE: &[&str] = &[
    "locale",
    "q",
    "title",
    "abstract",
    "authorId",
    "workId",
    "roundId",
    "treeId",
    "revision",
    "dateField",
    "from",
    "to",
    "sort",
    "primaryOnly",
    "cursor",
    "facetCursor",
    "facetQ",
];
const DETAIL: &[&str] = &["problemCursor", "roundCursor", "treeCursor", "status"];
pub(super) const GAPS: &[&str] = &[
    "authors",
    "abstract",
    "categories",
    "source",
    "inventory",
    "problems",
    "date",
];

// Source: https://arxiv.org/category_taxonomy. Historical codes remain exact keys.
// Standalone archives such as quant-ph have an explicit group too.
const GROUPS: &[(&str,&str)] = &[
    ("cs","cs.AI cs.AR cs.CC cs.CE cs.CG cs.CL cs.CR cs.CV cs.CY cs.DB cs.DC cs.DL cs.DM cs.DS cs.ET cs.FL cs.GL cs.GR cs.GT cs.HC cs.IR cs.IT cs.LG cs.LO cs.MA cs.MM cs.MS cs.NA cs.NE cs.NI cs.OH cs.OS cs.PF cs.PL cs.RO cs.SC cs.SD cs.SE cs.SI cs.SY"),
    ("econ","econ.EM econ.GN econ.TH"),
    ("eess","eess.AS eess.IV eess.SP eess.SY"),
    ("math","math.AC math.AG math.AP math.AT math.CA math.CO math.CT math.CV math.DG math.DS math.FA math.GM math.GN math.GR math.GT math.HO math.IT math.KT math.LO math.MG math.MP math.NA math.NT math.OA math.OC math.PR math.QA math.RA math.RT math.SG math.SP math.ST"),
    ("physics","astro-ph cond-mat gr-qc hep-ex hep-lat hep-ph hep-th math-ph nlin nucl-ex nucl-th physics.acc-ph physics.ao-ph physics.app-ph physics.atm-clus physics.atom-ph physics.bio-ph physics.chem-ph physics.class-ph physics.comp-ph physics.data-an physics.ed-ph physics.flu-dyn physics.gen-ph physics.geo-ph physics.hist-ph physics.ins-det physics.med-ph physics.optics physics.plasm-ph physics.pop-ph physics.soc-ph physics.space-ph quant-ph"),
    ("astro-ph","astro-ph.CO astro-ph.EP astro-ph.GA astro-ph.HE astro-ph.IM astro-ph.SR"),
    ("cond-mat","cond-mat.dis-nn cond-mat.mes-hall cond-mat.mtrl-sci cond-mat.other cond-mat.quant-gas cond-mat.soft cond-mat.stat-mech cond-mat.str-el cond-mat.supr-con"),
    ("nlin","nlin.AO nlin.CD nlin.CG nlin.PS nlin.SI"),
    ("q-bio","q-bio.BM q-bio.CB q-bio.GN q-bio.MN q-bio.NC q-bio.OT q-bio.PE q-bio.QM q-bio.SC q-bio.TO"),
    ("q-fin","q-fin.CP q-fin.EC q-fin.GN q-fin.MF q-fin.PM q-fin.PR q-fin.RM q-fin.ST q-fin.TR"),
    ("stat","stat.AP stat.CO stat.ME stat.ML stat.OT stat.TH")
];

// verus-boundary 85ba4d1664020dea5a73703261be12d2e9a664112d7d574c14a2eb1a8a3fa876 Look up a published arXiv code in its explicit archive table.
pub(super) fn parent(code: &str) -> Option<&'static str> {
    GROUPS
        .iter()
        .find(|(_, codes)| codes.split_ascii_whitespace().any(|v| v == code))
        .map(|(name, _)| *name)
}

// verus-boundary 753a3f7aa9ddcd05512cdaaa575207c7d8bd12840232575478c000cd2c67d827 Serialize the rejected field name as an Axum JSON error.
pub(super) fn invalid_query(field: &str) -> JsonError {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error":"invalid_paper_discovery_query","field":field})),
    )
}

// verus-boundary 132344dda3cd239697cbb0c47b35891b229b2251f4838e22fbbe4bba562ce83a Decode typed wire values with the calendar, BSON object ID and registered system tag parsers.
fn valid(field: &str, text: &str) -> bool {
    match field {
        "q" => text.chars().count() <= 120,
        "primaryOnly" => matches!(text, "true" | "false"),
        "problemStatus" | "status" => {
            matches!(text, "proved" | "disproved" | "unproved" | "unknown")
        }
        "source" => matches!(text, "arxiv" | "rfc" | "doi" | "url" | "journal"),
        "background" => tags::system_key(TagCategory::Background, text),
        "contribution" => tags::system_key(TagCategory::Contribution, text),
        "form" => tags::source_form_from_key(text).is_some(),
        "missing" => GAPS.contains(&text),
        "facet" => WORK.contains(&text) || PROBLEM.contains(&text),
        "dateField" => matches!(text, "submitted" | "revised" | "collected" | "progress"),
        "sort" => matches!(
            text,
            "default" | "submitted" | "revised" | "collected" | "progress"
        ),
        "from" | "to" => {
            text.len() == 10
                && time::Date::parse(
                    text,
                    &time::format_description::well_known::Iso8601::DEFAULT,
                )
                .is_ok_and(|d| d.to_string() == text)
        }
        "revision" => text.parse::<i64>().is_ok_and(|n| n > 0),
        "treeId" | "roundId" => ObjectId::parse_str(text).is_ok(),
        "category" => {
            text.len() <= 64
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
        }
        _ => text.chars().count() <= 256,
    }
}

#[derive(Default)]
pub(super) struct Search {
    pub(super) params: BTreeMap<String, Vec<String>>,
    pub(super) locale: &'static str,
    pub(super) identity: Option<String>,
    pub(super) requested: Option<String>,
    pub(super) needle: String,
    pub(super) events: bool,
}

impl Search {
    // verus-boundary d9ad5e9e76d0ff7aa6fd68bf02a59a37d3c3db29e727fb2d5ee2b31a6495d975 Decode URL pairs and typed filter parameters, canonical identifiers and requested arXiv versions using the shared budget.
    pub(super) fn parse(raw: &str, detail: bool) -> std::result::Result<Self, JsonError> {
        if raw.len() > 8192 {
            return Err(invalid_query("query"));
        }
        let mut s = Self::default();
        let mut selected = 0;
        for (name, raw_value) in url::form_urlencoded::parse(raw.as_bytes()) {
            let mut field = name.as_ref();
            let mut text = raw_value.trim().to_owned();
            let grouped = WORK.contains(&field) || PROBLEM.contains(&field);
            let single = SINGLE.contains(&field) || (detail && DETAIL.contains(&field));
            if !(single || grouped || matches!(field, "facet" | "author")) {
                return Err(invalid_query(field));
            }
            if text.is_empty() && matches!(field, "q" | "facetQ") {
                continue;
            }
            if text.is_empty() || text.chars().any(char::is_control) || !valid(field, &text) {
                return Err(invalid_query(field));
            }
            if field == "status" {
                field = "problemStatus";
            }
            if field == "authorId" {
                text = supplements::orcid(&text).ok_or_else(|| invalid_query(field))?;
            }
            if matches!(field, "title" | "abstract" | "author" | "facetQ") {
                text = folded(&text);
            }
            let values = s.params.entry(field.to_owned()).or_default();
            if !values.is_empty() && single {
                return Err(invalid_query(field));
            }
            if !values.contains(&text) {
                if grouped || field == "author" {
                    if !crate::tag_filter_budget::can_add(selected) {
                        return Err(invalid_query(field));
                    }
                    selected += 1;
                }
                values.push(text);
            }
        }
        for values in s.params.values_mut() {
            values.sort();
        }
        if s.has("from") && s.has("to") && s.get("from") > s.get("to") {
            return Err(invalid_query("to"));
        }
        if s.has("revision") && !s.has("treeId") {
            return Err(invalid_query("revision"));
        }
        if s.has("treeId") && s.has("roundId") {
            return Err(invalid_query("roundId"));
        }
        if s.has("facetCursor") && s.values("facet").len() != 1 {
            return Err(invalid_query("facetCursor"));
        }
        s.locale = LocaleQuery {
            locale: s.params.get("locale").map(|v| v[0].clone()),
        }
        .resolve()
        .map_err(|_| invalid_query("locale"))?;
        let term = s.get("q");
        s.needle = folded(term);
        s.identity = work_sources::search_key(s.get("q"))
            .or_else(|| work_sources::identity(s.get("q"), true).map(|id| auth::sha256(&id)));
        let term = if s.identity.is_some() {
            s.identifier_text()
        } else {
            &s.needle
        };
        for (field, text) in [("q", term), ("title", s.get("title"))] {
            if s.has(field) && index::anchor(text).is_none() {
                return Err(invalid_query(field));
            }
        }
        if s.identity.is_some() {
            let bare = s
                .needle
                .split(['?', '#'])
                .next()
                .unwrap_or_default()
                .trim_end_matches(".pdf");
            if let Some((base, v)) = bare
                .rsplit_once('v')
                .filter(|(_, v)| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            {
                let matched = work_sources::search_key(base);
                if matched.is_some() && matched == s.identity {
                    s.requested = Some(format!("v{v}"));
                }
            }
        }
        Ok(s)
    }

    // verus-boundary c3727536b4c4636c1c027b4b48d80fb7d3576f3f17867741d30af5b613fb1030 Identify the parameters requiring a successful index read, including compound filters with work IDs.
    pub(super) fn text_search(&self) -> bool {
        ["q", "title", "author", "abstract", "authorId"]
            .iter()
            .any(|key| self.has(key))
    }

    // verus-boundary 76f63b14bfa48c240b8bbd461f523e7c2a85f024b7243c4761883664f0c0f597 Return the decoded multivalued query parameter as a slice.
    pub(super) fn values(&self, key: &str) -> &[String] {
        self.params.get(key).map_or(&[], Vec::as_slice)
    }
    // verus-boundary 5c48ce811c899fc922cfb0da8ba39ccf936ed14d87b910596748b6ea164d6da6 Read the first string of the decoded query parameter.
    pub(super) fn get(&self, key: &str) -> &str {
        self.values(key).first().map_or("", String::as_str)
    }
    // verus-boundary c18800f268b0a477625091c79db20dcd189e63cfd807ae7b08814a215ea490e1 Read parameter presence from the URL query map.
    pub(super) fn has(&self, key: &str) -> bool {
        self.params.contains_key(key)
    }
    // verus-boundary e796e4f87744f2c3a0c0a60c9849fb5e466c47fa7124c8ccf32d31251287e713 Strip supported resolver and display prefixes from the literal citation search term.
    pub(super) fn identifier_text(&self) -> &str {
        let term = self.needle.split(['?', '#']).next().unwrap_or_default();
        [
            "https://doi.org/",
            "https://dx.doi.org/",
            "http://doi.org/",
            "http://dx.doi.org/",
            "doi:",
            "arxiv:",
        ]
        .iter()
        .find_map(|p| term.strip_prefix(p))
        .unwrap_or(term)
        .trim()
    }
    // verus-boundary 2e2610cc955088975c598177b55dbb870dda842073aa538e9c4c158920a19fee Map the date axis to its supplement wire field.
    pub(super) fn date(&self) -> &'static str {
        let axis = if self.has("dateField") {
            self.get("dateField")
        } else {
            self.get("sort")
        };
        if axis == "collected" {
            return "collectedAt";
        }
        if axis == "progress" {
            return "progressAt";
        }
        if axis == "revised" {
            "revisedDate"
        } else {
            "submittedDate"
        }
    }
    // verus-boundary a6f024ebed8691a53d8bb0af3af09b46c3ee774d771a7697f4a7d9fcee214f9f Encode requested group names into the bitmap consumed by covers.
    pub(super) fn mask(&self, groups: &[&str]) -> u32 {
        groups
            .iter()
            .enumerate()
            .filter(|(_, key)| self.has(key))
            .fold(0, |mask, (i, _)| mask | (1 << i))
    }
    // verus-boundary 25cba48da9a4d15d28db8cddbce11b46873a52ae195ed29c9074ae032aca91bb Hash and encode the canonical query map and ordering tuple into a continuation token.
    pub(super) fn cursor(&self, scope: &str, key: &str, order: &str) -> String {
        let conditions: BTreeMap<_, _> = self
            .params
            .iter()
            .filter(|(name, _)| {
                !matches!(
                    name.as_str(),
                    "cursor"
                        | "facetCursor"
                        | "locale"
                        | "problemCursor"
                        | "treeCursor"
                        | "roundCursor"
                ) && (scope != "works" || !matches!(name.as_str(), "facetQ" | "facet"))
            })
            .collect();
        let digest = auth::sha256(&json!([scope, conditions, order, key]).to_string());
        format!("{digest}:{key}")
    }
    // verus-boundary 9bab3eb9963ae2ae3de1574c87404af5e9b9db0b1d349fe29804d83a4096982b Recognize legacy URL fields that use the existing raw work ID cursor.
    pub(super) fn old_order(&self) -> bool {
        self.params.keys().all(|k| {
            matches!(
                k.as_str(),
                "locale" | "q" | "cursor" | "facet" | "facetQ" | "facetCursor"
            )
        }) && self.identity.is_none()
    }
}
