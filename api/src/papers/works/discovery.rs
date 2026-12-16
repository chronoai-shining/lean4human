//! Read-only Paper discovery. Match a single fixed record and a single ready
//! problem before deduplicating at work level, including for facet counts.
mod catalog;
mod index;
pub(crate) use index::prepare_search;
mod query;
pub(crate) mod updates;
use super::*;
use crate::papers::supplements;
use crate::publication_policy::discovery::{self as policy, Match};
use crate::tags::{self, Tag, TagCategory};
use axum::extract::RawQuery;
use catalog::{Problem, Work};
use query::{folded, invalid_query, Search, PROBLEM, WORK};
use std::cmp::Reverse;
use std::collections::BTreeSet;
pub(crate) use updates::updates;
type ResponseResult<T> = std::result::Result<T, JsonError>;

// verus-boundary 67a981e56e891f3ce25c5eb91f7e087c2c44945db16a55fcc906a9860300bea2 Encodes validated Search fields as a stable URL query without locale, paging or presentation options.
pub(in crate::papers) fn canonical_follow(raw: &str) -> Result<String> {
    let bad = ApiError(StatusCode::BAD_REQUEST, "invalid_paper_follow");
    let mut s = Search::parse(raw, false).map_err(|_| bad)?;
    if ["cursor", "facet", "facetCursor", "facetQ", "locale"]
        .iter()
        .any(|key| s.has(key))
    {
        return Err(bad);
    }
    let sort = s.params.remove("sort");
    let axis = s.params.remove("dateField").or(sort);
    if s.has("from") || s.has("to") || s.values("missing").iter().any(|k| k == "date") {
        if let Some(field) =
            axis.filter(|v| matches!(v[0].as_str(), "revised" | "collected" | "progress"))
        {
            s.params.insert("dateField".into(), field);
        }
    }
    if s.get("primaryOnly") == "false" {
        s.params.remove("primaryOnly");
    }
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (key, values) in s.params {
        for v in values {
            query.append_pair(&key, &v);
        }
    }
    let out = query.finish();
    if out.len() > 8192 {
        return Err(bad);
    }
    Ok(out)
}

// verus-boundary c532cfefa8391b477c82dfaa0543793a469ea8f09724b24a7d2208404e2a6c21 Decode a JSON list with the empty representation for absent optional fields.
fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
// verus-boundary abfefa7f9be1e5c4a49200e20f04032214888f3466010e2ba3555b124eb1cdf6 Read an optional JSON string without changing its displayed contents.
fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

// verus-boundary e47ffdb39bcb091c49f6ed85efd84df8074f83faa8b56e8fee5b871d2fdb5a44 Pass the projected work, round and revision coordinates to the verified attachment rule.
fn attached(source: &Value, supplement: &Value) -> bool {
    policy::attached(
        source["workId"] == supplement["workId"],
        source["treeId"].is_string(),
        source["treeId"] == supplement["treeId"],
        source["revision"].is_number() && source["revision"] == supplement["revision"],
        source["roundId"].is_string()
            && source["roundId"] == supplement["roundId"]
            && !supplement["treeId"].is_string(),
    )
}

#[derive(Clone)]
struct Label {
    group: &'static str,
    tag: Tag,
    aliases: Vec<String>,
}
impl Label {
    // verus-boundary c503d8a84578efd3ae53a9c7a981a9a908316acd0195f54d1e4afb3a926a5e13 Map a public category code or subject key to a tag DTO and the catalog label registry.
    fn simple(group: &'static str, key: &str) -> Self {
        let tag = if group == "workSubject" {
            Tag::from_subject(key, None, None)
        } else {
            Tag {
                category: if group == "problemStatus" {
                    TagCategory::Status
                } else {
                    TagCategory::Subject
                },
                key: key.to_owned(),
                en: key.to_owned(),
                zh: key.to_owned(),
            }
        };
        Self {
            group,
            tag,
            aliases: Vec::new(),
        }
    }
    // verus-boundary 375aea9a9f9f0ffe0dfd1137e4ac20e3c88351ae4774c0a48f33857d0666a9a7 Read canonical keys and their stored aliases from the decoded selection.
    fn selected(&self, s: &Search) -> bool {
        s.values(self.group)
            .iter()
            .any(|k| k == &self.tag.key || self.aliases.contains(k))
    }
}

// verus-boundary 37bd41390ec55dc401f66f955f8b03a95e4dcaef4bf18e947b05ef437a7da344 Encode matching stable keys into the per-record group bitmap consumed by covers.
fn hits(s: &Search, groups: &[&str], labels: &[Label]) -> u32 {
    groups.iter().enumerate().fold(0, |mask, (i, g)| {
        if labels.iter().any(|l| l.group == *g && l.selected(s)) {
            mask | (1 << i)
        } else {
            mask
        }
    })
}

// verus-boundary 48b54adb04fa1f8f98aa7d56d5504b0572a8d482e8cb040237796fa9344ee73a Project original category codes, published taxonomy parents and metadata into searchable label DTOs.
fn work_labels(s: &Search, record: &Value, m: &Value, gaps: &[&str]) -> Vec<Label> {
    let mut labels = Vec::new();
    for (i, key) in array(&m["categories"])
        .iter()
        .filter_map(Value::as_str)
        .enumerate()
    {
        if i > 0 && s.get("primaryOnly") == "true" {
            break;
        }
        labels.push(Label::simple("category", key));
        let mut parent = query::parent(key);
        while let Some(code) = parent {
            labels.push(Label::simple("category", code));
            parent = query::parent(code);
        }
    }
    for (group, field) in [
        ("workSubject", "subjects"),
        ("object", "objects"),
        ("method", "methods"),
        ("msc", "msc"),
    ] {
        for key in array(&m[field]).iter().filter_map(Value::as_str) {
            labels.push(Label::simple(group, key));
        }
    }
    for group in ["genre", "language"] {
        if let Some(value) = m[group].as_str() {
            labels.push(Label::simple(group, value));
        }
    }
    let identity = string(&record["identity"]);
    let kind = if identity.starts_with("arxiv:") {
        "arxiv"
    } else if identity.starts_with("doi:") {
        "doi"
    } else if identity.starts_with("rfc:") {
        "rfc"
    } else {
        "url"
    };
    if !identity.is_empty() || record["source"]["sourceUrl"].is_string() {
        labels.push(Label::simple("source", kind));
    }
    if m["journal"].is_string() {
        labels.push(Label::simple("source", "journal"));
    }
    if m["doi"].is_string() {
        labels.push(Label::simple("source", "doi"));
    }
    labels.extend(gaps.iter().map(|key| Label::simple("missing", key)));
    labels
}

// verus-boundary 763326255070bed4a762f2ffbd00cc0d0e5d6b94089afd810f8c690284853f77 Read optional public fields and emit their missing-field keys without interpreting write privileges.
fn gaps(w: &Work, s: &Search) -> Vec<&'static str> {
    let has = |field: &str| {
        w.supplements.iter().any(|v| {
            let val = &v["metadata"][field];
            !array(val).is_empty() || !string(val).trim().is_empty()
        })
    };
    [
        ("authors", !has("authors")),
        ("abstract", !has("abstract")),
        ("categories", !has("categories")),
        (
            "date",
            match s.date() {
                "collectedAt" => w.collected.is_none(),
                "progressAt" => w.progress.is_none(),
                _ => !has(s.date()),
            },
        ),
        (
            "source",
            !w.records
                .iter()
                .any(|r| r["source"]["sourceUrl"].is_string()),
        ),
        ("inventory", w.rounds.is_empty() && w.editions.is_empty()),
        ("problems", w.problems.is_empty()),
    ]
    .into_iter()
    .filter_map(|(field, missing)| missing.then_some(field))
    .collect()
}

// verus-boundary 28c572f13ef34075b2eced303f7357fa66f2dad3c80151ffd323eaeeb8ca83da Decode scoped source keys, dates and literal metadata phrases for the date_matches predicate.
fn fields_match(s: &Search, w: &Work, r: &Value, m: &Value) -> bool {
    let source = &r["source"];
    for name in ["roundId", "treeId"] {
        if !policy::source_scope(
            s.has(name),
            source[name] == s.get(name),
            source[name].is_string(),
        ) {
            return false;
        }
    }
    if s.has("revision") && source["revision"].as_i64() != s.get("revision").parse().ok() {
        return false;
    }
    let authors = array(&m["authors"]);
    if s.has("authorId") && !authors.iter().any(|a| a["orcid"] == s.get("authorId")) {
        return false;
    }
    if !s.values("author").iter().all(|name| {
        authors
            .iter()
            .any(|a| folded(string(&a["name"])).contains(name))
    }) {
        return false;
    }
    if s.has("title")
        && ![&r["title"], &m["title"]]
            .iter()
            .any(|v| index::phrase(string(v), s.get("title")))
    {
        return false;
    }
    if s.has("abstract") && !folded(string(&m["abstract"])).contains(s.get("abstract")) {
        return false;
    }
    let date = match s.date() {
        "collectedAt" => w.collected.as_deref().unwrap_or_default(),
        "progressAt" => w.progress.as_deref().unwrap_or_default(),
        _ => string(&m[s.date()]),
    }
    .get(..10)
    .unwrap_or_default();
    policy::date_matches(
        !date.is_empty(),
        s.has("from"),
        s.has("to"),
        date >= s.get("from"),
        date <= s.get("to"),
    )
}

// verus-boundary 941871301df2c8560541b78306d311a45342d0402f3f95e09ae332f509275253 Normalize lookup keys and textual evidence for the verified match classifier.
fn classify(s: &Search, w: &Work, r: &Value, m: &Value) -> Option<Match> {
    if s.needle.is_empty() {
        return Some(Match::All);
    }
    let mut primary = false;
    let mut related = false;
    let mut needle = s.needle.as_str();
    let mut text = false;
    if let Some(id) = s.identity.as_ref() {
        primary = *id == w.id;
        if let Some(doi) = m["doi"].as_str() {
            related = work_sources::search_key(doi).as_ref() == Some(id);
        }
        if let Some(arxiv) = string(&r["identity"]).strip_prefix("arxiv:") {
            related |=
                work_sources::search_key(&format!("10.48550/arxiv.{arxiv}")).as_ref() == Some(id);
        }
        needle = s.identifier_text();
    } else {
        text = [
            &r["title"],
            &r["identity"],
            &r["url"],
            &r["source"]["sourceUrl"],
            &m["title"],
            &m["abstract"],
            &m["journal"],
            &m["doi"],
        ]
        .iter()
        .any(|v| index::phrase(string(v), needle))
            || array(&m["authors"])
                .iter()
                .any(|a| index::phrase(string(&a["name"]), needle))
            || ["categories", "subjects", "objects", "methods", "msc"]
                .iter()
                .any(|field| {
                    array(&m[field])
                        .iter()
                        .any(|v| index::phrase(string(v), needle))
                });
    }
    let citation = index::phrase(string(&r["terms"]), needle)
        || array(&m["references"]).iter().any(|v| {
            index::phrase(string(&v["citation"]), needle)
                || v["url"].as_str().is_some_and(|url| {
                    if let Some(key) = &s.identity {
                        work_sources::search_key(url).as_ref() == Some(key)
                    } else {
                        index::phrase(url, needle)
                    }
                })
        });
    policy::classify(true, s.identity.is_some(), primary, related, citation, text)
}

#[derive(Default)]
struct Facets(BTreeMap<String, BTreeMap<String, (Label, usize)>>);
impl Facets {
    // verus-boundary abacb53576ea1768dbc34c341fae53aa4d1f9597488e586cf9098ea7d6f87b15 Pass per-work option-set insertion to count_work and attach the resulting count to a label.
    fn add(&mut self, label: &Label, seen: &mut BTreeSet<(&'static str, String)>) -> Result<()> {
        let entry = self
            .0
            .entry(label.group.to_owned())
            .or_default()
            .entry(label.tag.key.clone())
            .or_insert_with(|| (label.clone(), 0));
        entry.1 = policy::count_work(entry.1, seen.insert((label.group, label.tag.key.clone())))
            .ok_or(DATA)?;
        Ok(())
    }

    // verus-boundary 92007b301c48b2aebf6d8b491462b15db4bf0bc81609f250753832d7b03cdfdf Encode localized labels, selected keys and retain_page continuation cursors.
    async fn page(mut self, app: &App, s: &Search) -> ResponseResult<Value> {
        let mut result = json!({});
        for group in s.values("facet") {
            let mut rows = self.0.remove(group).unwrap_or_default();
            for key in s.values(group) {
                if !rows.values().any(|(l, _)| l.aliases.contains(key)) {
                    let name = PROBLEM
                        .iter()
                        .chain(WORK)
                        .copied()
                        .find(|k| *k == group)
                        .ok_or_else(|| invalid_query("facet"))?;
                    rows.entry(key.clone())
                        .or_insert_with(|| (Label::simple(name, key), 0));
                }
            }
            let mut labels = std::collections::HashMap::new();
            let mut keys = Vec::new();
            let mut pinned = Vec::new();
            for (label, n) in rows.into_values() {
                let tag = &label.tag;
                let entry = json!({"key":tag.key,"en":tag.en,"zh":tag.zh,"count":n});
                if label.selected(s) {
                    pinned.push(entry);
                } else if !s.has("facetQ")
                    || [&tag.key, &tag.en, &tag.zh]
                        .into_iter()
                        .chain(label.aliases.iter())
                        .any(|v| folded(v).contains(s.get("facetQ")))
                {
                    let name = format!("~k{}", tag.key);
                    keys.push(name.clone());
                    labels.insert(name, entry);
                }
            }
            let mut options = Vec::new();
            for key in ordered_keys(app, &keys, None, 0).await? {
                options.push(labels.remove(&key).ok_or(DATA)?);
            }
            if s.has("facetCursor") {
                let offset = options
                    .iter()
                    .position(|r| {
                        s.cursor(group, string(&r["key"]), &r["count"].to_string())
                            == s.get("facetCursor")
                    })
                    .ok_or_else(|| invalid_query("facetCursor"))?;
                options.drain(..=offset);
            }
            let next = crate::pagination::retain_page(&mut options, PAGE).map(|i| {
                s.cursor(
                    group,
                    string(&options[i]["key"]),
                    &options[i]["count"].to_string(),
                )
            });
            pinned.extend(options);
            result[group] = json!({"options":pinned,"nextCursor":next});
        }
        Ok(result)
    }
}

struct Hit<'a> {
    work: &'a Work,
    record: &'a Value,
    metadata: &'a Value,
    kind: Match,
    problems: Vec<&'a Problem>,
    missing: Vec<&'static str>,
    date: &'a str,
}
impl Hit<'_> {
    // verus-boundary bf8a006fca345d9c9679be741d0ecf0a6eb2aad029f42ea7b53487c94ea804fe Serialize the public work, selected metadata evidence and matched problem sample.
    fn summary(&self, s: &Search) -> Value {
        let mut row = self.work.summary();
        row["metadata"] = if self.metadata.is_null() {
            json!({})
        } else {
            self.metadata.clone()
        };
        row["metadataSource"] = if self.metadata.is_null() {
            Value::Null
        } else {
            self.record["source"].clone()
        };
        row["missing"] = json!(self.missing);
        row["matchedProblemCount"] = json!(self.problems.len());
        row["matchedProblemIds"] = json!(self
            .problems
            .iter()
            .take(5)
            .map(|p| &p.data["problemId"])
            .collect::<Vec<_>>());
        row["matchKind"] = json!(match self.kind {
            Match::All => "all",
            Match::Text => "text",
            Match::Primary => "primary",
            Match::Related => "related",
            Match::Citation => "citation",
        });
        row["requestedVersion"] = json!(s.requested);
        row["matchSource"] = self.record["source"].clone();
        if s.date() == "progressAt" || s.get("sort") == "progress" {
            row["progressAt"] = json!(self.work.progress);
        }
        row
    }
    // verus-boundary ddc53efd5a60aa027f8930c50c5f23feb5900204bcf30fffdd27b8596da1848f Encode the ordering tuple and filter fingerprint for the work page.
    fn cursor(&self, s: &Search) -> String {
        if s.old_order() {
            self.work.id.clone()
        } else {
            s.cursor(
                "works",
                &self.work.id,
                &format!("{:?}{}", self.kind, self.date),
            )
        }
    }
}

// verus-boundary 5f33c8dd2259d4905de2fc6b63f1f09cb40c04e178aa4a2dfce0b82092459c7f Map the protocol dimension name to the bit consumed by excluding.
fn dimension(group: &str, groups: &[&str]) -> u32 {
    groups
        .iter()
        .position(|g| *g == group)
        .map_or(0, |i| 1 << i)
}

// verus-boundary 06010f508a1741314c71366b2e490b4261d78fff9a72a8ce10ecde157c8cfa61 Feed each record and each ready problem separately to covers, excluding and include, collecting visible facet DTOs.
fn select<'a>(s: &Search, w: &'a Work, facets: &mut Facets) -> Result<Option<Hit<'a>>> {
    if s.has("workId") && s.get("workId") != w.id {
        return Ok(None);
    }
    let work_mask = s.mask(WORK);
    let problem_mask = s.mask(PROBLEM);
    let missing = gaps(w, s);
    let mut records = Vec::new();
    for r in &w.records {
        let m = w
            .supplements
            .iter()
            .find(|v| attached(&r["source"], v))
            .map_or(&Value::Null, |v| &v["metadata"]);
        if !fields_match(s, w, r, m) {
            continue;
        }
        let Some(kind) = classify(s, w, r, m) else {
            continue;
        };
        let labels = work_labels(s, r, m, &missing);
        let mask = hits(s, WORK, &labels);
        let date = match s.get("sort") {
            "submitted" => string(&m["submittedDate"]),
            "revised" => string(&m["revisedDate"]),
            "collected" => w
                .collected
                .as_deref()
                .unwrap_or_default()
                .get(..10)
                .unwrap_or_default(),
            "progress" => w
                .progress
                .as_deref()
                .unwrap_or_default()
                .get(..10)
                .unwrap_or_default(),
            _ => "",
        };
        records.push((r, m, kind, labels, mask, date));
    }
    let best = records
        .iter()
        .filter(|(_, _, _, _, mask, _)| policy::covers(work_mask, *mask))
        .min_by_key(|(r, m, k, _, _, date)| {
            (
                *k,
                Reverse(*date),
                m.is_null(),
                string(&r["kind"]),
                string(&r["key"]),
                string(&r["url"]),
                string(&r["source"]["locator"]),
            )
        });
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for problem in w.problems.values() {
        if (s.has("treeId") || s.has("roundId"))
            && !problem.sources.iter().any(|r| {
                (!s.has("treeId") || r["treeId"] == s.get("treeId"))
                    && (!s.has("revision")
                        || r["revision"].as_i64() == s.get("revision").parse().ok())
                    && (!s.has("roundId") || r["roundId"] == s.get("roundId"))
            })
        {
            continue;
        }
        let mask = hits(s, PROBLEM, &problem.labels);
        if policy::covers(problem_mask, mask) {
            problems.push(problem);
        }
        if best.is_some() {
            for label in &problem.labels {
                if s.values("facet").iter().any(|key| key == label.group)
                    && policy::covers(
                        policy::excluding(problem_mask, dimension(label.group, PROBLEM)),
                        mask,
                    )
                {
                    facets.add(label, &mut seen)?;
                }
            }
        }
    }
    if policy::include(true, problem_mask != 0, !problems.is_empty()) {
        for (_, _, _, labels, mask, _) in &records {
            for label in labels {
                if s.values("facet").iter().any(|key| key == label.group)
                    && policy::covers(
                        policy::excluding(work_mask, dimension(label.group, WORK)),
                        *mask,
                    )
                {
                    facets.add(label, &mut seen)?;
                }
            }
        }
        if let Some((record, metadata, kind, _, _, date)) = best {
            return Ok(Some(Hit {
                work: w,
                record,
                metadata,
                kind: *kind,
                problems,
                missing,
                date,
            }));
        }
    }
    Ok(None)
}

// verus-boundary 001bf5f5c4288223564e98f9581fc2acd5f1c4e7814be1fdb9e685e6f327ec84 Match each loaded work once and collect all requested facet counts before pagination.
fn hits_and_facets<'a>(s: &Search, works: &'a [Work]) -> Result<(Vec<Hit<'a>>, Facets)> {
    let mut facets = Facets::default();
    let mut matches = Vec::new();
    for work in works {
        if let Some(hit) = select(s, work, &mut facets)? {
            matches.push(hit);
        }
    }
    Ok((matches, facets))
}

// A work can match different fixed sources in two searches. Index their distinct
// public days, never a user's query, grants or cursor.
// verus-boundary 15b98faaee112156266618a4245a8137b1cf9c151f0a0fc00d9fcdd9d22246b3 Encode the verified reverse_day and visible work ID as one MongoDB order key.
fn order_key(id: &str, date: &str, dated: bool) -> Result<String> {
    if !dated {
        return Ok(id.to_owned());
    }
    let day = if date.is_empty() {
        0
    } else {
        date.replace('-', "").parse::<u32>().map_err(|_| DATA)?
    };
    Ok(format!("~{:08x}:{id}", policy::reverse_day(day)))
}

// verus-boundary 70f6de03d0db2f746781e5556d4e61987dbaa87f8aa65b71139a122f68ad8a11 Pass the matched public rows and facets to the indexed MongoDB reader.
async fn browse(app: &App, s: &Search, works: &[Work]) -> ResponseResult<Value> {
    let (matches, facets) = hits_and_facets(s, works)?;
    discovery_page(app, s, matches.len() as u64, matches, facets).await
}

// verus-boundary 9f65b7c6866197d2b6340282b8af264df12ec494a6fe51ee34cac5b1855650da Read each match class via ordered_keys with the validated cursor and one lookahead row.
async fn discovery_page(
    app: &App,
    s: &Search,
    total: u64,
    matches: Vec<Hit<'_>>,
    facets: Facets,
) -> ResponseResult<Value> {
    let mut by_key = std::collections::HashMap::with_capacity(matches.len());
    let mut groups = BTreeMap::<Match, Vec<String>>::new();
    let cursor = s.get("cursor");
    let old = s.old_order();
    let mut anchor = None;
    for hit in matches {
        let key = order_key(&hit.work.id, hit.date, s.has("sort"))?;
        if !old && cursor.ends_with(&hit.work.id) && hit.cursor(s) == cursor {
            anchor = Some((hit.kind, key.clone()));
        }
        groups.entry(hit.kind).or_default().push(key.clone());
        by_key.insert(key, hit);
    }
    if !old && s.has("cursor") && anchor.is_none() {
        return Err(invalid_query("cursor"));
    }
    let mut page = Vec::new();
    for (kind, keys) in groups {
        let after = match &anchor {
            Some((k, _)) if kind < *k => continue,
            Some((k, key)) if kind == *k => Some(key.as_str()),
            _ if old && !cursor.is_empty() => Some(cursor),
            _ => None,
        };
        for key in ordered_keys(app, &keys, after, PAGE + 1 - page.len()).await? {
            page.push(by_key.remove(&key).ok_or(DATA)?);
        }
        if page.len() > PAGE {
            break;
        }
    }
    render(app, s, total, page, facets).await
}

// verus-boundary 6db59228c2ac9c12a649b56a9b63411e2482efa8c6020368eb90b8e6107eb404 Serialize the indexed page, retain_page cursor and live facet options.
async fn render(
    app: &App,
    s: &Search,
    total: u64,
    mut matches: Vec<Hit<'_>>,
    facets: Facets,
) -> ResponseResult<Value> {
    let next = crate::pagination::retain_page(&mut matches, PAGE).map(|i| matches[i].cursor(s));
    let works = matches
        .into_iter()
        .map(|h| h.summary(s))
        .collect::<Vec<_>>();
    Ok(json!({"total":total,"works":works,"nextCursor":next,"facets":facets.page(app,s).await?}))
}

// verus-boundary d4871ac3f27c00b4d07c7234df721bf9dd7079ac3f6d75483886bd40df93049a Apply the existing retain_page cursor to sorted public round and edition DTOs.
fn portion<'a>(
    items: &'a BTreeMap<String, Value>,
    after: &str,
) -> (Vec<&'a Value>, Option<&'a str>) {
    let mut rows = items
        .iter()
        .filter(|(id, _)| id.as_str() > after)
        .take(PAGE + 1)
        .map(|(_, v)| v)
        .collect::<Vec<_>>();
    let next = crate::pagination::retain_page(&mut rows, PAGE).map(|i| string(&rows[i]["id"]));
    (rows, next)
}

// verus-boundary 7af9dcd00bc96a5274b6d691fe49bd5aa99c3a067b693b4a6f01893a037b5d20 Assemble paged public problem, topology, supplement and fixed source JSON.
async fn detail(app: &App, s: &Search, hit: Hit<'_>) -> Result<Value> {
    let w = hit.work;
    let (rounds, round_cursor) = portion(&w.rounds, s.get("roundCursor"));
    let mut problems = hit
        .problems
        .iter()
        .filter(|p| string(&p.data["problemId"]) > s.get("problemCursor"))
        .take(PAGE + 1)
        .map(|p| {
            let mut v = p.data.clone();
            v["tags"] = json!(p.labels.iter().map(|l| &l.tag).collect::<Vec<_>>());
            v["sources"] = json!(p.sources);
            v
        })
        .collect::<Vec<_>>();
    let next = crate::pagination::retain_page(&mut problems, PAGE)
        .map(|i| problems[i]["problemId"].clone());
    catalog::cross_sources(app, s, &w.id, &mut problems).await?;
    let sources = w.records.iter().map(|r| &r["source"]).collect::<Vec<_>>();
    let mut response = json!({"work":hit.summary(s),"problems":problems,"rounds":rounds,
        "nextRoundCursor":round_cursor,"nextProblemCursor":next,"sources":sources,"supplements":w.supplements});
    if let Some(topology) = &w.topology {
        response["topology"] = topology.clone();
    }
    if !w.editions.is_empty() {
        let (editions, next) = portion(&w.editions, s.get("treeCursor"));
        response["trees"] = json!(editions);
        response["nextTreeCursor"] = json!(next);
    }
    if !app.paper_trees_paused {
        if let Some(storage) = &app.paper_files.cdn {
            response["paperCdn"] = json!(storage.base_url);
        }
    }
    Ok(response)
}

#[utoipa::path(get,path="/api/v1/paper-discovery",operation_id="listPaperDiscovery",
params(("locale"=Option<String>,Query),
("q"=Option<String>,Query,description="An identifier or a literal phrase of whole words. An uninterrupted Chinese character sequence is one word. Requires search indexes."),
("title"=Option<String>,Query,description="Case-insensitive whole words or a contiguous phrase in a published title. Punctuation is literal."),
("author"=Option<String>,Query),
("abstract"=Option<String>,Query),
("authorId"=Option<String>,Query),
("workId"=Option<String>,Query),
("roundId"=Option<String>,Query),
("treeId"=Option<String>,Query),
("revision"=Option<i64>,Query),
("dateField"=Option<String>,Query),
("from"=Option<String>,Query),
("to"=Option<String>,Query),
("sort"=Option<String>,Query,description="Indexed submitted, revised, collected or progress day descending, then work ID ascending. Unknown days come last. An unavailable ordering index returns 503."),
("primaryOnly"=Option<bool>,Query),
("category"=Option<String>,Query),
("workSubject"=Option<String>,Query),
("source"=Option<String>,Query),
("genre"=Option<String>,Query),
("language"=Option<String>,Query),
("msc"=Option<String>,Query),
("object"=Option<String>,Query),
("method"=Option<String>,Query),
("missing"=Option<String>,Query),
("problemSubject"=Option<String>,Query),
("form"=Option<String>,Query),
("collection"=Option<String>,Query),
("background"=Option<String>,Query),
("contribution"=Option<String>,Query),
("problemStatus"=Option<String>,Query),
("cursor"=Option<String>,Query),
("facet"=Option<String>,Query),
("facetQ"=Option<String>,Query),
("facetCursor"=Option<String>,Query)),
responses((status=200,description="Public works, exact total, nextCursor and requested facets. Each work includes metadata, metadataSource, matchKind, matchSource, requestedVersion, missing fields, matchedProblemCount and the first five matchedProblemIds. Repeat a group for OR, repeat author for AND. One problem must satisfy all problem groups. Facet counts exclude that group's current choices."),
(status=400,description="Invalid query field or cursor."),(status=503,description="Public records unavailable.")))]
// verus-boundary 99d8a316c35f4e65348beb0c10477250e755cc278e46964394792183bbce5727 Decode public filters and serialize the discovery page with its full candidate count.
pub(in crate::papers) async fn list(
    State(app): State<App>,
    RawQuery(raw): RawQuery,
) -> ResponseResult<Json<Value>> {
    let s = Search::parse(raw.as_deref().unwrap_or_default(), false)?;
    if let Some(page) = catalog::progress_page(&app, &s).await? {
        return Ok(Json(page));
    }
    let (candidates, total) = catalog::candidates(&app, &s).await?;
    Ok(Json(listed(&app, &s, candidates.as_deref(), total).await?))
}

// verus-boundary dd778aa2e49b09b7b7f046d5cf05c8ae6fd7e5900b7a57ba10e89de269efafd1 Check counted keys against current public matches and rebuild on a lost grant or match.
async fn listed(
    app: &App,
    s: &Search,
    candidates: Option<&[String]>,
    total: Option<catalog::Counted>,
) -> ResponseResult<Value> {
    let works = catalog::load(app, s, None, candidates).await?;
    let Some(counted) = total else {
        return browse(app, s, &works).await;
    };
    let page = candidates
        .and_then(|ids| ids.get(..counted.page_len))
        .ok_or(DATA)?;
    let (matches, facets) = hits_and_facets(s, &works)?;
    let visible = matches
        .iter()
        .filter(|hit| page.binary_search(&hit.work.id).is_ok())
        .count();
    let Some(total) = policy::page_total(
        counted.total,
        page.len() as u64,
        visible as u64,
        matches.len() as u64,
    ) else {
        // A grant or textual match was lost after selecting the key page.
        // Rebuild counts and rows together, without using the earlier keys.
        return browse(app, s, &catalog::load(app, s, None, None).await?).await;
    };
    let facets = counted.facets.unwrap_or(facets);
    if matches.len() == page.len() {
        let mut hits = matches
            .into_iter()
            .map(|h| (h.work.id.as_str(), h))
            .collect::<std::collections::HashMap<_, _>>();
        let mut rows = page
            .iter()
            .map(|key| hits.remove(key.as_str()).ok_or(DATA))
            .collect::<Result<Vec<_>>>()?;
        if s.has("cursor") && !s.old_order() {
            if rows.first().is_none_or(|h| h.cursor(s) != s.get("cursor")) {
                return Err(invalid_query("cursor"));
            }
            rows.remove(0);
        }
        return render(app, s, total, rows, facets).await;
    }
    discovery_page(app, s, total, matches, facets).await
}

#[utoipa::path(get,path="/api/v1/paper-discovery/{id}",operation_id="readPaperDiscovery",
params(("id"=String,Path),("locale"=Option<String>,Query),
("q"=Option<String>,Query,description="An identifier or a literal phrase of whole words. An uninterrupted Chinese character sequence is one word. Requires search indexes."),
("title"=Option<String>,Query,description="Case-insensitive whole words or a contiguous phrase in a published title. Punctuation is literal."),
("author"=Option<String>,Query),
("abstract"=Option<String>,Query),
("authorId"=Option<String>,Query),
("workId"=Option<String>,Query),
("roundId"=Option<String>,Query),
("treeId"=Option<String>,Query),
("revision"=Option<i64>,Query),
("dateField"=Option<String>,Query),
("from"=Option<String>,Query),
("to"=Option<String>,Query),
("sort"=Option<String>,Query),
("primaryOnly"=Option<bool>,Query),
("category"=Option<String>,Query),
("workSubject"=Option<String>,Query),
("source"=Option<String>,Query),
("genre"=Option<String>,Query),
("language"=Option<String>,Query),
("msc"=Option<String>,Query),
("object"=Option<String>,Query),
("method"=Option<String>,Query),
("missing"=Option<String>,Query),
("problemSubject"=Option<String>,Query),
("form"=Option<String>,Query),
("collection"=Option<String>,Query),
("background"=Option<String>,Query),
("contribution"=Option<String>,Query),
("problemStatus"=Option<String>,Query),
("status"=Option<String>,Query),
("problemCursor"=Option<String>,Query),
("roundCursor"=Option<String>,Query),
("treeCursor"=Option<String>,Query)),
responses((status=200,description="Public work, fixed sources, visible supplements and matching problems with tags and cross-work sources. Rounds, editions and matching problems are independently paged."),
(status=400,description="Invalid query field."),(status=404,description="No matching public source."),(status=503,description="Public records unavailable.")))]
// verus-boundary 1b11547169043bb6efd774444ce92875a283708611fea7e3c2c058a085d32131 Decode Axum query and path extractors and render the selected public work.
pub(in crate::papers) async fn read(
    State(app): State<App>,
    Path(id): Path<String>,
    RawQuery(raw): RawQuery,
) -> ResponseResult<Json<Value>> {
    let s = Search::parse(raw.as_deref().unwrap_or_default(), true)?;
    if id.len() > 180 || (s.has("workId") && id != s.get("workId")) {
        return Err(MISSING.into());
    }
    let indexed = index::keys(&app, &s).await?;
    if indexed
        .as_ref()
        .is_some_and(|keys| keys.binary_search(&id).is_err())
    {
        return Err(MISSING.into());
    }
    let works = catalog::load(
        &app,
        &s,
        Some(&id),
        indexed.as_ref().map(|_| std::slice::from_ref(&id)),
    )
    .await?;
    let work = works.first().ok_or(MISSING)?;
    let hit = select(&s, work, &mut Facets::default())?.ok_or(MISSING)?;
    Ok(Json(detail(&app, &s, hit).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn indexed_text_keeps_the_full_search_result_and_rechecks_changed_citations() {
        use crate::auth::tests::{defaults, mongo_fixture};
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let problems = app
            .public_problems
            .evidence_collection(&app.store)
            .await
            .unwrap();
        for i in 0..45 {
            let mut row = doc! {"stage":"ready","problemId":format!("L4H-20261211-145831-{i:04X}-Search"),
            "title":"Unrelated","tags":[{"category":"source","key":"research-paper"}],
            "references":[{"role":"open-as-of","citation":"Geometry   note",
                "translations":{"en":{"citation":"Cafe\u{301}"},"zh":{"citation":"几何文献"}},
                "url":format!("https://doi.org/10.1234/Example{}",i/2)},
                {"role":"open-as-of","citation":"Other [notes]"}]};
            work_sources::write_problem_sources(&mut row);
            problems.insert_one(row).await.unwrap();
        }
        let papers = crate::papers::collection(&app).await.unwrap();
        papers.insert_one(doc!{"status":"completed","pointCount":0,"title":"GEOMETRY",
            "paperIdentity":"https://doi.org/10.1234/round","sourceUrl":"https://example.org/scan"}).await.unwrap();
        prepare_search(&app).await.unwrap();
        for raw in [
            "q=MeTrY&facet=category",
            "q=几何",
            "q=几何文献",
            "title=几何文献&locale=zh",
            "title=Geometry&facet=category",
            "title=CAFÉ&locale=en",
            "q=geometry&title=geometry&source=doi",
            "q=CAFÉ",
            "q=note+café",
            "q=geometry+note",
            "q=example1",
            "q=org/scan",
            "q=[notes]",
            "q=文献&locale=zh",
            "q=algebra",
            "facet=category",
            "q=metry&facet=problemStatus",
            "q=example1&source=doi",
            "problemStatus=unknown&source=doi",
            "problemStatus=unknown&facet=problemSubject",
            "facet=problemStatus&facet=source",
            "background=open-as-of&facet=source",
        ] {
            let mut s = Search::parse(raw, false).unwrap();
            let mut reference = Search::parse(raw, false).unwrap();
            reference.params.remove("q");
            reference.params.remove("title");
            reference.needle.clear();
            let works = catalog::load(&app, &reference, None, None).await.unwrap();
            for _ in 0..2 {
                let expected = browse(&app, &s, &works).await.unwrap();
                let (keys, count) = catalog::candidates(&app, &s).await.unwrap();
                if raw.starts_with("problemStatus=") {
                    assert!(keys.as_ref().is_some_and(|v| v.len() <= PAGE + 2));
                }
                let actual = listed(&app, &s, keys.as_deref(), count).await.unwrap();
                assert_eq!(actual, expected, "{raw}");
                let Some(cursor) = expected["nextCursor"].as_str() else {
                    break;
                };
                s = Search::parse(&format!("{raw}&cursor={cursor}"), false).unwrap();
            }
        }
        let s = Search::parse("q=geometry&facet=category", false).unwrap();
        assert!(matches!(
            catalog::load(&app, &s, None, None).await,
            Err(ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "paper_search_index_unavailable"
            ))
        ));
        let (keys, count) = catalog::candidates(&app, &s).await.unwrap();
        assert_eq!(keys.as_ref().map(Vec::len), Some(69));
        assert!(count.is_none());
        problems
            .update_many(doc! {}, doc! {"$set":{"references.0.citation":"Changed"}})
            .await
            .unwrap();
        let response = listed(&app, &s, keys.as_deref(), count).await.unwrap();
        assert_eq!(response["total"], 1);
        assert_eq!(index::keys(&app, &s).await.unwrap().unwrap().len(), 1);
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn withdrawal_between_key_selection_and_public_read_invalidates_the_count() {
        use crate::auth::tests::{defaults, mongo_fixture};
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let papers = crate::papers::collection(&app).await.unwrap();
        let gone = ObjectId::new();
        for (round, n) in [(gone, 1), (ObjectId::new(), 2)] {
            papers.insert_one(doc!{"_id":round,"status":"completed","pointCount":0,
                "paperIdentity":format!("https://doi.org/10.1234/{n}"),"title":format!("Round {n}")}).await.unwrap();
        }
        let s = Search::parse("", false).unwrap();
        let (keys, total) = catalog::candidates(&app, &s).await.unwrap();
        assert_eq!(total.as_ref().map(|count| count.total), Some(2));
        papers
            .update_one(doc! {"_id":gone}, doc! {"$set":{"status":"withdrawn"}})
            .await
            .unwrap();
        let response = listed(&app, &s, keys.as_deref(), total).await.unwrap();
        assert_eq!(response["total"], 1);
        assert_eq!(response["works"][0]["title"], "Round 2");
        db.drop().await.unwrap();
    }

    fn sample(id: &str, metadata: Value) -> Work {
        let source = json!({"workId":id,"roundId":"615dec01ccfab1ff92123520","sourceUrl":"https://arxiv.org/pdf/2506.10796v4"});
        let mut record = source.clone();
        record["metadata"] = metadata;
        Work {
            id: id.into(),
            records: vec![json!({"kind":"round","title":"Report","source":source,
            "identity":"arxiv:2506.10796","confirmed":true})],
            supplements: vec![record],
            rounds: BTreeMap::from([("615dec01ccfab1ff92123520".into(), json!({}))]),
            ..Work::default()
        }
    }

    fn page(q: &str, works: &[Work]) -> Value {
        let s = Search::parse(q, false).unwrap();
        let (matches, _) = hits_and_facets(&s, works).unwrap();
        assert!(matches.len() <= 1 && !s.has("facet"));
        json!({"total":matches.len(),"works":matches.iter().map(|hit|hit.summary(&s)).collect::<Vec<_>>()})
    }

    #[test]
    fn saved_dates_keep_the_public_axis_on_replay() {
        for axis in ["submitted", "revised", "collected", "progress"] {
            let filter = format!("from=2026-01-01&sort={axis}");
            let stored = canonical_follow(&filter).unwrap();
            assert_eq!(
                Search::parse(&stored, false).unwrap().date(),
                Search::parse(&filter, false).unwrap().date()
            );
            assert_eq!(canonical_follow(&stored).unwrap(), stored);
        }
    }
    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn identifiers_keep_primary_association_and_citation_distinct() {
        use crate::auth::tests::{defaults, mongo_fixture};
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let doi = "10.1234/paper";
        let works = [
            sample(
                "citation",
                json!({"references":[{"citation":"See DOI:10.1234/Paper"}]}),
            ),
            sample("related", json!({"doi":doi})),
            sample(&work_sources::search_key(doi).unwrap(), json!({})),
            sample("abs", json!({"abstract":doi})),
        ];
        let s = Search::parse("q=https://doi.org/10.1234/Paper%3Fsource%3Darticle", false).unwrap();
        let p = browse(&app, &s, &works).await.unwrap();
        assert_eq!(p["total"], 3);
        for (i, k) in ["primary", "related", "citation"].iter().enumerate() {
            assert_eq!(p["works"][i]["matchKind"], *k);
        }
        let arxiv = [sample(
            &work_sources::search_key("2506.10796").unwrap(),
            json!({}),
        )];
        let p = page("q=https://arxiv.org/pdf/2506.10796v1.pdf%23page=8", &arxiv);
        assert_eq!(p["works"][0]["requestedVersion"], "v1");
        assert_eq!(
            p["works"][0]["matchSource"]["sourceUrl"],
            "https://arxiv.org/pdf/2506.10796v4"
        );
        assert_eq!(
            page("q=10.48550/arXiv.2506.10796", &arxiv)["works"][0]["matchKind"],
            "related"
        );
        db.drop().await.unwrap();
    }

    #[test]
    fn one_fixed_source_must_supply_all_selected_fields() {
        let mut w = sample(
            "work",
            json!({"authors":[{"name":"Kovač","orcid":"0000-0002-1825-0097"},{"name":"Tao"}],
            "categories":["math.NT","math.CA"],"submittedDate":"2024-02-29","objects":["partition"]}),
        );
        let tree = json!({"treeId":"615dec01ccfab1ff92123523","revision":2,"workId":"work"});
        w.records.push(json!({"kind":"edition","source":tree}));
        w.supplements
            .push(json!({"treeId":tree["treeId"],"revision":2,"workId":"work",
            "metadata":{"abstract":"A   result","categories":["quant-ph"]}}));
        let works = [w];
        for q in [
            "author=Kovac%CC%8C&author=tao&authorId=0000-0002-1825-0097",
            "abstract=a+result&category=physics",
            "category=math.CA&object=partition",
            "category=math&dateField=submitted&from=2024-02-29&to=2024-02-29",
        ] {
            assert_eq!(page(q, &works)["total"], 1, "{q}");
        }
        for q in [
            "author=Tao&abstract=result",
            "category=math.CA&primaryOnly=true",
            "abstract=.*",
            "category=physics&object=partition",
            "from=2024-03-01",
            "missing=authors",
            "treeId=615dec01ccfab1ff92123523&revision=1",
        ] {
            assert_eq!(page(q, &works)["total"], 0, "{q}");
        }
        let empty = [sample("unknown", json!({}))];
        assert_eq!(page("missing=authors&missing=abstract", &empty)["total"], 1);
        assert_eq!(page("missing=date", &empty)["total"], 1);
        assert!(!attached(
            &tree,
            &json!({"workId":"work","treeId":tree["treeId"],"revision":1})
        ));
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn date_pages_use_the_mongodb_order_index_and_recover_missing_keys() {
        use crate::auth::tests::{defaults, mongo_fixture};
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let problems = app
            .public_problems
            .evidence_collection(&app.store)
            .await
            .unwrap();
        let mut rows = Vec::new();
        for i in 0..45 {
            let mut row = doc! {"stage":"ready","problemId":format!("L4H-20261211-145831-{i:04X}-Search"),
            "title":"Test","publicEvidence":{"version":1_i64,"status":"unproved"},
            "references":[{"role":"open-as-of","citation":"Geometry","url":format!("https://doi.org/10.1234/Example{i}")}]};
            work_sources::write_problem_sources(&mut row);
            rows.push(row);
        }
        problems.insert_many(rows).await.unwrap();
        prepare_search(&app).await.unwrap();
        let order = db.collection::<Document>(ORDER);
        let profile = db.collection::<Document>("system.profile");
        let read = async |query: &str| {
            list(State(app.clone()), RawQuery(Some(query.to_owned())))
                .await
                .unwrap()
                .0
        };
        let cold = "sort=submitted&facet=problemStatus";
        let (left, right) = tokio::join!(read(cold), read(cold));
        assert_eq!(left, right);
        let size = order.count_documents(doc! {}).await.unwrap();
        assert_eq!(size, 46);
        read("sort=submitted&facet=problemSubject&problemSubject=user-input&facetQ=arbitrary")
            .await;
        assert_eq!(order.count_documents(doc! {}).await.unwrap(), size);
        assert_eq!(
            order
                .count_documents(doc! {"_id":"~kunproved"})
                .await
                .unwrap(),
            1
        );
        let mut raw = String::from("sort=progress&facet=problemStatus&problemStatus=unproved");
        for _ in 0..3 {
            let s = Search::parse(&raw, false).unwrap();
            let expected = listed(&app, &s, None, None).await.unwrap();
            let actual = catalog::progress_page(&app, &s).await.unwrap().unwrap();
            assert_eq!(expected, actual);
            let Some(cursor) = actual["nextCursor"].as_str() else {
                break;
            };
            raw =
                format!("sort=progress&facet=problemStatus&problemStatus=unproved&cursor={cursor}");
        }
        let unrelated = Search::parse("sort=progress&from=2025-05-01", false).unwrap();
        assert!(catalog::progress_page(&app, &unrelated)
            .await
            .unwrap()
            .is_none());
        for axis in ["submitted", "revised", "collected", "progress"] {
            let mut anchor = String::new();
            let mut first = BTreeSet::new();
            for step in ["first", "next", "filter"] {
                let mut query = format!("sort={axis}");
                match step {
                    "next" => query.push_str(&format!("&cursor={anchor}")),
                    "filter" => query.push_str("&problemStatus=unproved"),
                    _ => {}
                }
                profile.drop().await.unwrap();
                db.run_command(
                    doc! {"profile":2,"filter":{"command.find":ORDER,"command.sort._id":1}},
                )
                .await
                .unwrap();
                let page = read(&query).await;
                db.run_command(doc! {"profile":0}).await.unwrap();
                let scan = profile
                    .find_one(doc! {"command.find":ORDER,"command.sort._id":1})
                    .await
                    .unwrap()
                    .expect("indexed order read");
                println!(
                    "axis={axis} step={step} plan={:?} keys={:?} sort={:?}",
                    scan.get("planSummary"),
                    scan.get("keysExamined"),
                    scan.get("hasSortStage")
                );
                assert!(scan
                    .get_str("planSummary")
                    .unwrap()
                    .contains("IXSCAN { _id: 1 }"));
                assert!(matches!(
                    scan.get("hasSortStage"),
                    None | Some(Bson::Boolean(false))
                ));
                assert_eq!(page["total"], 45);
                let works = page["works"].as_array().unwrap();
                assert_eq!(works.len(), PAGE);
                if step == "first" {
                    anchor = string(&page["nextCursor"]).to_owned();
                    first.extend(works.iter().map(|w| string(&w["id"]).to_owned()));
                } else if step == "next" {
                    assert!(works.iter().all(|w| !first.contains(string(&w["id"]))));
                    let lower = scan
                        .get_document("command")
                        .unwrap()
                        .get_document("filter")
                        .unwrap()
                        .get_document("_id")
                        .unwrap()
                        .get_str("$gte")
                        .unwrap();
                    let first_key = string(&works[0]["id"]);
                    assert!(lower.ends_with(first_key));
                    assert!(!lower.ends_with(anchor.split_once(':').unwrap().1));
                }
            }
        }
        order.delete_many(doc! {}).await.unwrap();
        assert_eq!(read(cold).await, left);
        assert_eq!(order.count_documents(doc! {}).await.unwrap(), size);
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn filtered_cursors_bind_order_and_keep_unknown_dates_last() {
        use crate::auth::tests::{defaults, mongo_fixture};
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let works = (0..22)
            .map(|i| {
                sample(
                    &format!("w{i:02}"),
                    json!({"categories":["math.NT","math.CO"],
            "submittedDate":if i==0{None}else{Some("2025-01-02")}}),
                )
            })
            .collect::<Vec<_>>();
        let q = "sort=submitted&category=math&facet=category";
        let first = browse(&app, &Search::parse(q, false).unwrap(), &works)
            .await
            .unwrap();
        assert_eq!(first["total"], 22);
        assert_eq!(first["works"][0]["id"], "w01");
        assert_eq!(first["works"][19]["id"], "w20");
        assert_eq!(first["facets"]["category"]["options"][0]["count"], 22);
        let cursor = string(&first["nextCursor"]);
        let last = browse(
            &app,
            &Search::parse(&format!("{q}&locale=zh&cursor={cursor}"), false).unwrap(),
            &works,
        )
        .await
        .unwrap();
        assert_eq!(last["works"][0]["id"], "w21");
        assert_eq!(last["works"][1]["id"], "w00");
        assert!(last["nextCursor"].is_null());
        for changed in [
            format!("category=math.NT&cursor={cursor}"),
            format!("{q}&cursor={cursor}x"),
        ] {
            assert!(
                browse(&app, &Search::parse(&changed, false).unwrap(), &works)
                    .await
                    .is_err()
            );
        }
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn long_tail_aliases_and_zero_counts_stay_reachable() {
        use crate::auth::tests::{defaults, mongo_fixture};
        let (env, db) = mongo_fixture().await;
        let app = Application::new(defaults(), &env).await.unwrap();
        let mut w = sample("work", json!({}));
        let mut labels = (0..23)
            .map(|i| Label::simple("problemSubject", &format!("topic-{i:02}")))
            .collect::<Vec<_>>();
        labels[22].aliases.push("historical".into());
        labels[22].tag.zh = "数论".into();
        w.problems.insert(
            "p".into(),
            Problem {
                labels,
                data: json!({"problemId":"p","status":"unproved"}),
                ..Problem::default()
            },
        );
        let works = [w];
        let q = "facet=problemSubject";
        let read = async |raw: &str| {
            browse(&app, &Search::parse(raw, false).unwrap(), &works)
                .await
                .unwrap()
        };
        let first = read(q).await;
        let cursor = string(&first["facets"]["problemSubject"]["nextCursor"]);
        let tail = read(&format!("{q}&facetCursor={cursor}")).await;
        assert_eq!(
            tail["facets"]["problemSubject"]["options"][2]["key"],
            "topic-22"
        );
        for search in ["historical", "数论", "topic-22"] {
            let p = read(&format!("{q}&facetQ={search}")).await;
            assert_eq!(
                p["facets"]["problemSubject"]["options"][0]["key"],
                "topic-22"
            );
        }
        let p = read("problemSubject=historical&facet=problemSubject&facetQ=absent").await;
        assert_eq!(p["facets"]["problemSubject"]["options"][0]["count"], 1);
        db.drop().await.unwrap();
    }

    #[test]
    fn malformed_filters_do_not_broaden_a_query() {
        for raw in [
            "q=.*",
            "title=---",
            "q=one&q=two",
            "from=2025-02-29",
            "to=2026-01-01&from=2026-02-01",
            "problemStatus=accepted",
            "revision=3",
            "owner=secret",
            "primaryOnly=1",
            "facetCursor=other",
            "facet=typo",
            "missing=doi",
        ] {
            let err = Search::parse(raw, false).err().unwrap();
            assert_eq!(err.0, StatusCode::BAD_REQUEST);
            assert!(!string(&err.1 .0["field"]).is_empty());
        }
    }
}
