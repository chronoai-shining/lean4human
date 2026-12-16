//! Public works group visible round receipts and ready problem sources, including protocol and system specifications.
pub(crate) mod discovery;
pub(super) mod tree;
use super::community::text_field;
use super::*;
use bson::Bson;
use std::time::Duration;

const ORDER: &str = "paperWorkOrder";

// The dictionary stores only opaque keys. Membership always comes from this
// request's authorized sources, including when an old key remains indexed.
// verus-boundary d4911ce49c24d97f1b6c5f9e76135f9cb782fcfb7eceda2b4df380d568387e97 Reads the MongoDB identity index, fills missing keys and verifies the indexed result after concurrent upserts.
pub(super) async fn ordered_keys(
    app: &App,
    keys: &[String],
    after: Option<&str>,
    limit: usize,
) -> Result<Vec<String>> {
    use std::collections::HashSet;
    let ordered = app.store.durable_collection(ORDER);
    let mut pending: HashSet<&str> = keys
        .iter()
        .map(String::as_str)
        .filter(|id| after.is_none_or(|cursor| *id > cursor))
        .collect();
    if pending.is_empty() {
        return Ok(Vec::new());
    }
    let min = pending.iter().copied().min().ok_or(DATA)?;
    let max = pending.iter().copied().max().ok_or(DATA)?;
    // A call orders one domain: plain IDs, reverse dates or facet labels.
    // Never scan through another domain, even for large key sets.
    if (min < "~" && max >= "~") || (min < "~k" && max >= "~k") {
        return Err(DATA);
    }
    let mut bounds = doc! {"$gte":min,"$lte":max};
    // Large sets need not fit in one BSON command.
    if pending.len() <= 4096 {
        bounds.insert("$in", pending.iter().copied().collect::<Vec<_>>());
    }
    let filter = doc! {"_id":bounds};
    for attempt in 0..2 {
        let mut cursor = ordered
            .find(filter.clone())
            .hint(mongodb::options::Hint::Keys(doc! {"_id":1}))
            .sort(doc! {"_id":1})
            .projection(doc! {"_id":1})
            .max_time(Duration::from_secs(15))
            .await?;
        let mut page = Vec::new();
        while let Some(row) = cursor.try_next().await? {
            let id = text_field(&row, "_id")?;
            if pending.remove(id) {
                page.push(id.to_owned());
                if page.len() == limit {
                    // Only a missing earlier key could change this prefix.
                    pending.retain(|other| *other < id);
                    if pending.is_empty() {
                        return Ok(page);
                    }
                    break;
                }
            }
            if pending.is_empty() {
                return Ok(page);
            }
        }
        if attempt == 1 {
            return Err(ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "paper_work_order_unavailable",
            ));
        }
        // Concurrent readers may populate the same missing keys. Verify the
        // whole set via the index again before returning any page.
        // Expire orphaned keys as well as historical dates and facet values.
        // The dictionary is disposable; the live query detects any gap.
        let options = mongodb::options::IndexOptions::builder()
            .expire_after(Duration::from_secs(86400))
            .build();
        ordered
            .create_index(
                mongodb::IndexModel::builder()
                    .keys(doc! {"createdAt":1})
                    .options(options)
                    .build(),
            )
            .await?;
        let now = bson::DateTime::now().timestamp_millis();
        for batch in pending.iter().copied().collect::<Vec<_>>().chunks(1000) {
            if let Err(err) = ordered
                .insert_many(batch.iter().map(|id| {
                    // Stagger the TTL of a cold batch over twelve hours.
                    let hash = ring::digest::digest(&ring::digest::SHA256, id.as_bytes());
                    let spread =
                        i64::from(u16::from_be_bytes([hash.as_ref()[0], hash.as_ref()[1]])) % 43200;
                    doc! {"_id":*id,"createdAt":bson::DateTime::from_millis(now - 1000 * spread)}
                }))
                .ordered(false)
                .await
            {
                if !matches!(err.kind.as_ref(), mongodb::error::ErrorKind::InsertMany(e)
                    if e.write_concern_error.is_none() && e.write_errors.as_ref().is_some_and(|v| !v.is_empty() && v.iter().all(|w| w.code == 11000)))
                {
                    return Err(err.into());
                }
            }
        }
        pending.extend(
            keys.iter()
                .map(String::as_str)
                .filter(|id| after.is_none_or(|cursor| *id > cursor)),
        );
    }
    Err(DATA)
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Browse {
    locale: Option<String>,
    q: Option<String>,
    cursor: Option<String>,
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Detail {
    locale: Option<String>,
    status: Option<String>,
    problem_cursor: Option<String>,
    round_cursor: Option<String>,
    tree_cursor: Option<String>,
}

// Confirmed sources share a key. Other sources stay scoped to one problem.
// verus-boundary 0390cfa850c596d3d76fbc9cee6a73742e3af663a33482090b5e3460d32dc4c5 Builds the MongoDB key expression for confirmed and problem-scoped reference projections.
fn direct_key() -> Document {
    doc! {"$cond":["$workSources.confirmed","$workSources.id",{"$concat":["$workSources.id",".","$problemId"]}]}
}

// Normalize the ready problem's direct references into rows with the same
// keys as public round receipts. Never infer a work from a problem title.
// verus-boundary 3d08128d9aa7f3db059cca771bc7a9ac2b62b7a2649780631e028c341f591e32 Delegate the original ready-reference plan to direct_projection with no extra output fields.
fn direct_rows(locale: &str, work: Option<&str>) -> Vec<Document> {
    direct_projection(locale, work, Document::new())
}

// verus-boundary de2d0efd7d5cf07dab13be4e75f0379aa9b6d072b973d3afc5c599bdec3ff60d Build the ready-reference MongoDB projection with optional fields for the Paper discovery reader.
fn direct_projection(locale: &str, work: Option<&str>, extra: Document) -> Vec<Document> {
    let mut filter = problems::ready();
    if let Some(id) = work {
        // Provisional keys have a problem-scoped suffix; the final selection
        // below checks the complete key.
        filter.insert("workSources.id", id.split('.').next().unwrap_or(id));
    }
    let mut projection = doc! {"_id":0,"kind":{"$literal":"problem"},"key":"$problemId",
    "work":direct_key(),
    "confirmed":"$workSources.confirmed","citationKey":"$workSources.citationKey","url":"$workSources.url",
    "reference":{"locale":{"$literal":locale},"text":{"citation":"$ref.citation",
        "locator":"$ref.locator","translations":"$ref.translations"}},
    "label":{"$ifNull":[format!("$ref.translations.{locale}.citation"),"$ref.translations.en.citation",
        "$ref.citation","$workSources.citationKey","$problemId"]},
    "citationTerms":{"$concat":[{"$ifNull":["$ref.citation",""]}," ",{"$ifNull":["$ref.translations.en.citation",""]}," ",{"$ifNull":["$ref.translations.zh.citation",""]}]},
    "locator":{"$ifNull":[format!("$ref.translations.{locale}.locator"),"$ref.translations.en.locator","$ref.locator",Bson::Null]},
    "title":problems::translated(locale,"title","$title"),"status":{"$ifNull":["$publicEvidence.status","unknown"]}};
    projection.extend(extra);
    vec![
        doc! {"$match":filter},
        doc! {"$unwind":"$workSources"},
        doc! {"$set":{"ref":{"$arrayElemAt":["$references","$workSources.ref"]}}},
        doc! {"$project":projection},
    ]
}

// The proof lookup filters receipt targets against the authoritative ready
// catalog. Only public rounds can supply edges and searchable titles here.
// verus-boundary 9d6260988b7b640188c2b5d769fc36a906e593df1580f0eb2f3158488e178e5a Builds the public round pipeline with the shared visibility predicate and a ready problem lookup for each local receipt.
fn round_rows(locale: &str, work: Option<&str>) -> Vec<Document> {
    let mut filter = corrections::public_filter(&["changes-requested"]);
    if let Some(id) = work {
        filter.insert("workSource.id", id);
    }
    let mut ready = problems::ready();
    ready.insert("$expr", doc! {"$eq":["$problemId","$$target"]});
    vec![
        doc! {"$match":filter},
        corrections::public_corrections(),
        doc! {"$project":{"work":"$workSource.id","confirmed":"$workSource.confirmed","url":"$workSource.url","citationKey":"$workSource.citationKey",
        "label":"$workSource.title","pointCount":1,"status":1,
        "graph":{"owner":"$owner","decisionSlot":"$decisionSlot","edgeCounts":edge_counts_projection(),
            "addressedCommentCount":addressed_count_projection()},
        "charted":{"$isArray":"$planResults"},
        "entries":{"$concatArrays":[[{"kind":"round"}], {"$filter":{"input":{"$ifNull":["$planResults",[]]},"as":"r","cond":{"$and":[
            {"$in":["$$r.kind",["create","local"]]}, {"$eq":[{"$type":"$$r.problemId"},"string"]}]}}}]}}},
        doc! {"$unwind":"$entries"},
        doc! {"$lookup":{"from":"proofProblems","let":{"target":{"$ifNull":["$entries.problemId",Bson::Null]}},"pipeline":[
            {"$match":ready},{"$project":{"title":problems::translated(locale,"title","$title"),"status":"$publicEvidence.status"}}
        ],"as":"visible"}},
        doc! {"$match":{"$or":[{"entries.kind":"round"},{"visible.0":{"$exists":true}}]}},
        doc! {"$project":{"_id":0,"work":1,"confirmed":1,"url":1,"citationKey":1,"label":1,"pointCount":1,"locator":"$entries.locator",
        "kind":{"$cond":[{"$eq":["$entries.kind","round"]},"round","problem"]},
        "graph":{"$cond":[{"$eq":["$entries.kind","round"]},"$graph","$$REMOVE"]},
        "charted":{"$and":[{"$eq":["$entries.kind","round"]},"$charted"]},
        "key":{"$ifNull":["$entries.problemId",{"$toString":"$_id"}]},
        "status":{"$cond":[{"$eq":["$entries.kind","round"]},"$status",{"$ifNull":[{"$first":"$visible.status"},"unknown"]}]},
        "title":{"$ifNull":[{"$first":"$visible.title"},"$label"]}}},
    ]
}

// verus-boundary 769be2ba960fe2e6284d54e2397d9688bc1668170bf8ab3a8b3b2f6d853809ef Applies the common grouping and search plan to the direct sources and public rounds.
fn entities(locale: &str, id: Option<&str>, query: &str) -> Vec<Document> {
    group_sources(source_rows(locale, id), id, query, entity_group())
}

// verus-boundary 83b76044bce712904b25ebc4b40a0fe38258f80febac91e8c04218bb4dfda50d Combines the two public source pipelines before grouping.
fn source_rows(locale: &str, id: Option<&str>) -> Vec<Document> {
    let mut stages = direct_rows(locale, id);
    stages.push(doc! {"$unionWith":{"coll":"papers","pipeline":round_rows(locale,id)}});
    stages
}

// verus-boundary c6dbeb05d215d3144eb5e7406340b9c51fcb55cb7857089ae58c317a0308ff99 Groups source rows by the public work and entity keys and preserves the selected direct reference for localization.
fn entity_group() -> Document {
    doc! {"_id":{"work":"$work","kind":"$kind","key":"$key"},
    "label":{"$first":{"$ifNull":["$reference","$label"]}},"url":{"$first":"$url"},
    "locator":{"$first":{"$ifNull":["$reference","$locator"]}},
    "confirmed":{"$first":"$confirmed"},"title":{"$first":"$title"},"status":{"$first":"$status"},
    "pointCount":{"$first":"$pointCount"},"matched":{"$max":"$matched"},
    "graph":{"$first":"$graph"},"charted":{"$max":"$charted"}}
}

// verus-boundary e36221ec8bb398d622a709d6b32da0a1f324ba80904c7cbc6564ed8f8da714d8 Encodes the MongoDB search, sort and grouping stages for the selected sources.
fn group_sources(
    mut stages: Vec<Document>,
    id: Option<&str>,
    query: &str,
    group: Document,
) -> Vec<Document> {
    if let Some(id) = id {
        stages.push(doc! {"$match":{"work":id}});
    }
    let pattern = problems::literal_regex(query);
    let matched = if query.is_empty() {
        doc! {"$literal": true}
    } else {
        doc! {"$regexMatch":{"input":{"$concat":[{"$ifNull":["$label",""]}," ",{"$ifNull":["$citationTerms",""]}," ",{"$ifNull":["$citationKey",""]}," ",{"$ifNull":["$url",""]}]},"regex":pattern,"options":"i"}}
    };
    let mut group = group;
    // Select the canonical source within each entity without ordering the
    // entire input stream. The public page gets its order from the key index.
    for (_, value) in group.iter_mut() {
        if let Some(first) = value.as_document().and_then(|field| field.get("$first")) {
            *value = Bson::Document(
                doc! {"$top":{"sortBy":{"url":1,"locator":1},"output":first.clone()}},
            );
        }
    }
    stages.extend([doc! {"$set":{"matched":matched}}, doc! {"$group":group}]);
    stages
}

// verus-boundary 02505aea91f90879ed3af9fb4b63f6d257ce7878338e1601699019207e412350 Encodes per-work MongoDB counters over the already deduplicated round and problem IDs.
fn summaries() -> Vec<Document> {
    let mut group = doc! {"_id":"$_id.work","roundCount":{"$sum":{"$cond":[{"$eq":["$_id.kind","round"]},1,0]}},
    "treeCount":{"$sum":{"$cond":[{"$eq":["$_id.kind","edition"]},1,0]}},
    "identityConfirmed":{"$max":"$confirmed"},"matched":{"$max":"$matched"},
    "title":{"$top":{"sortBy":{"_id.kind":-1,"_id.key":1},"output":"$label"}},
    "sourceUrl":{"$top":{"sortBy":{"_id.kind":-1,"_id.key":1},"output":"$url"}},
    "latest":{"$top":{"sortBy":{"_id.kind":-1,"_id.key":-1},
        "output":{"$cond":[{"$eq":["$_id.kind","round"]},{"id":"$_id.key","graph":"$graph"},Bson::Null]}}},
    "edgeCounts":{"$top":{"sortBy":{"charted":-1,"_id.key":-1},"output":"$graph.edgeCounts"}}};
    for state in ["proved", "unproved", "disproved", "unknown"] {
        group.insert(state,doc!{"$sum":{"$cond":[{"$and":[{"$eq":["$_id.kind","problem"]},{"$eq":["$status",state]}]},1,0]}});
    }
    vec![
        doc! {"$group":group},
        doc! {"$match":{"matched":true}},
        doc! {"$project":{"_id":0,"id":"$_id","title":1,"sourceUrl":1,"identityConfirmed":1,"roundCount":1,"latest":1,"edgeCounts":1,
        "treeCount":{"$cond":[{"$gt":["$treeCount",0]},"$treeCount","$$REMOVE"]},
        "problemCounts":{"unproved":"$unproved","proved":"$proved","disproved":"$disproved","unknown":"$unknown"}}},
    ]
}

// verus-boundary 50f0cc26c467900b9590982129c2826029a2ff3a817a4a8f5e6a6304ee35073a Builds MongoDB range, sort and limit stages for an opaque cursor.
fn page(key: &str, after: Option<&str>) -> Vec<Document> {
    let mut stages = Vec::new();
    if let Some(after) = after {
        stages.push(doc! {"$match":{key:{"$gt":after}}});
    }
    stages.extend([doc! {"$sort":{key:1}}, doc! {"$limit":(PAGE+1) as i64}]);
    stages
}

// verus-boundary ec0020d38f6d38bd48b6d9af49025239ff15583822f6f6d498bbac81ca2b0871 Runs the public work aggregation with the prepared read concern and deadline, then reads its single facet document.
async fn collect(app: &App, stages: Vec<Document>) -> Result<Document> {
    let concern = work_sources::prepare(app).await?;
    app.store
        .durable_collection("proofProblems")
        .aggregate(stages)
        .read_concern(concern)
        .max_time(Duration::from_secs(15))
        .await?
        .try_next()
        .await?
        .ok_or(DATA)
}

// verus-boundary 93a936c7a4742147db2136acbfc6468e2d0ef2eeab8d9e2b25d29ce4d969cece Decodes MongoDB facet rows and invokes retain_page to derive a continuation cursor.
fn rows(
    doc: &Document,
    field: &str,
    id: &str,
    decode: fn(&Document) -> Result<Value>,
) -> Result<(Vec<Value>, Option<String>)> {
    let mut rows: Vec<Value> = doc
        .get_array(field)
        .map_err(|_| DATA)?
        .iter()
        .map(|v| decode(v.as_document().ok_or(DATA)?))
        .collect::<Result<_>>()?;
    let next = crate::pagination::retain_page(&mut rows, PAGE)
        .map(|idx| rows[idx][id].as_str().map(str::to_owned).ok_or(DATA))
        .transpose()?;
    Ok((rows, next))
}

// verus-boundary 9eb947a89e7a4a7ea2eaab4da8723d990aa6735fde2026faf0c33f7631a6359a Encodes the public work fields and replaces internal round attribution with a pseudonym.
fn work_summary(row: &Document) -> Result<Value> {
    let mut public = row.clone();
    let latest = public.remove("latest");
    let mut value = plain_row(&public)?;
    if let Some(Bson::Document(latest)) = latest {
        value["latestRoundId"] = json!(text_field(&latest, "id")?);
        add_round_graph(&mut value, latest.get_document("graph").map_err(|_| DATA)?)?;
    }
    value["edgeCounts"] = json!(projected_edge_counts(row)?.unwrap_or_default());
    Ok(value)
}

// Direct references retain their translations through search, sorting and pagination.
// Paper round titles and locator keys are scalar values and stay unchanged.
// verus-boundary 893e84bcb9752ba80e885cef60573f3e1d16c9e16e3eb7c670fe1e6161924ce3 Rejoins the projected BSON title with its source URL and serializes the public field selected by Reference::localized.
fn plain_row(row: &Document) -> Result<Value> {
    let mut value = serde_json::to_value(row).map_err(|_| DATA)?;
    for field in ["title", "locator"] {
        if let Ok(source) = row.get_document(field) {
            let mut text = source.get_document("text").map_err(|_| DATA)?.clone();
            if field == "title" {
                if let Ok(url) = row.get_str("sourceUrl") {
                    text.insert("url", url);
                }
            }
            let reference: publishing::Reference =
                bson::deserialize_from_document(text).map_err(|_| DATA)?;
            let public = reference.localized(source.get_str("locale").map_err(|_| DATA)?);
            value[field] = if field == "title" {
                json!(public.citation)
            } else {
                json!(public.locator)
            };
        }
    }
    Ok(value)
}

#[cfg(test)]
mod reference_tests {
    use super::*;

    #[test]
    fn work_title_keeps_compound_terms_and_identifies_unreadable_citations() {
        let url = "https://arxiv.org/pdf/2506.10796v1#page=8";
        let title = "Fan, Wu and Fei, α-z-relative Rényi entropy";
        for (url, citation, expected) in [
            (url, title, title),
            (url, "$Q_n$", "arxiv:2506.10796"),
            (
                "https://doi.org/10.1007/s11128-024-04309-w",
                "$x$",
                "doi:10.1007/s11128-024-04309-w",
            ),
            (
                "https://www.rfc-editor.org/rfc/rfc9110.html",
                "",
                "rfc:9110",
            ),
            ("https://example.org/paper", "$x$", "参考文献"),
        ] {
            let source = doc! {"locale":"zh","text":{"citation":citation}};
            let row = doc! {"title":source,"sourceUrl":url};
            let summary = work_summary(&row).unwrap();
            assert_eq!(summary["title"], expected);
            assert_eq!(summary["sourceUrl"], url);
        }
    }

    #[test]
    fn display_uses_readable_translations_without_changing_round_keys() {
        let source = doc! {"locale":"zh","text":{
            "citation":"Original", "locator":"k = 2",
            "translations":{"zh":{"citation":"$Q_n$", "locator":"n ≥ 7"},
                "en":{"citation":"English", "locator":"Section six"}}
        }};
        let summary = work_summary(&doc! {"title": &source, "id":"work"}).unwrap();
        assert_eq!(summary["title"], "English");
        let problem = plain_row(&doc! {"title":"Problem","locator":source}).unwrap();
        assert_eq!(problem, json!({"title":"Problem","locator":"Section six"}));
        let round = doc! {"title":"Round", "locator":"$Q_n$"};
        assert_eq!(plain_row(&round).unwrap()["locator"], "$Q_n$");
    }

    #[test]
    fn unreadable_or_missing_locators_preserve_the_source_link() {
        for text in [doc! {"citation":"$Q_n$","locator":"k = 2"}, doc! {}] {
            let source = doc! {"locale":"zh","text":text};
            let row = doc! {"title": &source, "locator":source, "sourceUrl":"https://example.org"};
            assert_eq!(
                plain_row(&row).unwrap(),
                json!({"title":"参考文献","locator":null,"sourceUrl":"https://example.org"})
            );
        }
    }
}

// verus-boundary a3135548f695432dfe1d9a2681ee8a124521484d9a06f122dabc9725699b919c Removes the internal attribution document and encodes the public round summary.
fn round_summary(row: &Document) -> Result<Value> {
    let mut public = row.clone();
    let graph = public.remove("graph").ok_or(DATA)?;
    let mut value = plain_row(&public)?;
    add_round_graph(&mut value, graph.as_document().ok_or(DATA)?)?;
    Ok(value)
}

const TOPOLOGY_LIMIT: i32 = 200;

// verus-boundary e7a8690a4f1fa3439a060e521d21d12d57e93f52efdd0e33542641febffc688e Queries the newest public round with an execution receipt and joins only ready problem targets in the bounded result.
fn topology_lookup(locale: &str, work: &str) -> Document {
    let mut eligible = corrections::public_filter(&["changes-requested"]);
    eligible.extend(doc! {"workSource.id":work,"planResults":{"$type":"array"}});
    doc! {"$lookup":{
        "from":"papers",
        "pipeline":[
            {"$match":eligible},{"$sort":{"_id":-1}},{"$limit":1},
            corrections::public_corrections(),
            {"$project":{
                "status":1,"decisionSlot":1,"owner":1,"supersedes":1,
                "addressedCommentCount":addressed_count_projection(),
                "planResults":{"$slice":[{"$filter":{"input":"$planResults","as":"receipt",
                    "cond":{"$in":["$$receipt.kind",["create","local","external","derived"]]}}},TOPOLOGY_LIMIT]},
                "points.locator":1,"points.locatorLabel":1,"points.form":1,"points.disposition.target":1,
                "points.disposition.leanDeclaration":1,
            }},
            {"$lookup":{"from":"proofProblems","localField":"planResults.problemId","foreignField":"problemId",
                "pipeline":[{"$match":problems::ready()},{"$project":{"_id":0,"problemId":1,
                    "title":problems::translated(locale,"title","$title"),
                    "status":{"$ifNull":["$publicEvidence.status","unknown"]}}}],
                "as":"readyProblems"}},
        ],
        "as":"topology",
    }}
}

// verus-boundary 72424f884846112190bbb0d9947d8fbc009201ec1ff0ecd402fe13a33c6d1db6 Joins BSON receipt and locator fields, then applies topology_problem_fields before encoding public node details.
fn topology(row: &Document) -> Result<Value> {
    let ready: BTreeMap<_, _> = row
        .get_array("readyProblems")
        .map_err(|_| DATA)?
        .iter()
        .filter_map(Bson::as_document)
        .filter_map(|p| Some((p.get_str("problemId").ok()?, p)))
        .collect();
    let points: BTreeMap<_, _> = row
        .get_array("points")
        .into_iter()
        .flatten()
        .filter_map(Bson::as_document)
        .enumerate()
        .filter_map(|(index, p)| Some((p.get_str("locator").ok()?, (index, p))))
        .collect();
    let mut edges = Vec::new();
    for entry in row.get_array("planResults").map_err(|_| DATA)? {
        let receipt = entry.as_document().ok_or(DATA)?;
        let locator = text_field(receipt, "locator")?;
        let kind = text_field(receipt, "kind")?;
        let point = points.get(locator).copied();
        let form = point
            .and_then(|(_, p)| p.get_str("form").ok())
            .unwrap_or("other");
        let mut edge = json!({"locator":locator,"form":form,"kind":kind});
        if let Some((index, point)) = point {
            if let Ok(label) = point.get_str("locatorLabel") {
                edge["locatorLabel"] = json!(label);
            } else {
                reading_locator(&mut edge, &format!("#{}", index + 1));
            }
        }
        let target = receipt.get_str("target").ok().or_else(|| {
            let (_, point) = point?;
            point
                .get_document("disposition")
                .ok()?
                .get_str("target")
                .ok()
        });
        let problem = receipt
            .get_str("problemId")
            .ok()
            .and_then(|id| ready.get(id).copied());
        let (show_problem, show_stage) = publication_policy::topology_problem_fields(
            kind == "create",
            kind == "local",
            problem.is_some(),
        );
        if let Some(target) =
            target.filter(|_| show_problem || matches!(kind, "external" | "derived"))
        {
            edge["target"] = json!(target);
            if kind == "external" {
                if let Some(declaration) = point
                    .and_then(|(_, p)| p.get_document("disposition").ok())
                    .filter(|d| d.get_str("target").ok() == Some(target))
                    .and_then(|d| d.get_str("leanDeclaration").ok())
                {
                    edge["leanDeclaration"] = json!(declaration);
                }
            }
        }
        super::describe_external(&mut edge);
        if show_problem {
            let problem = problem.ok_or(DATA)?;
            edge["problemId"] = json!(text_field(problem, "problemId")?);
            edge["problemTitle"] = json!(text_field(problem, "title")?);
            edge["problemStatus"] = json!(text_field(problem, "status")?);
        }
        if show_stage {
            if let Ok(stage) = receipt.get_str("publicationStage") {
                edge["publicationStage"] = json!(stage);
            }
        }
        edges.push(edge);
    }
    let mut value = json!({
        "roundId":id(row)?,"status":text_field(row, "status")?,
        "addressedCommentCount":addressed_comment_count(row),"edges":edges,
    });
    if let Some(contributor) = round_contributor(row) {
        value["contributor"] = json!(contributor);
    }
    if let Ok(parent) = row.get_str("supersedes") {
        value["supersedes"] = json!(parent);
    }
    Ok(value)
}

// verus-boundary 7caad06f5daf3aec031328fd504c182842fa7f70250f083e21821737de455e1c Adds the edition pipeline and edition coordinates only when tree_access allows them.
fn visible_entities(locale: &str, id: Option<&str>, query: &str, paused: bool) -> Vec<Document> {
    if !publication_policy::paper_tree::tree_access(paused, true) {
        return entities(locale, id, query);
    }
    let mut rows = source_rows(locale, id);
    rows.push(doc! {"$unionWith":{"coll":"papers","pipeline":tree::entries(locale,id)}});
    let mut group = entity_group();
    group.extend(doc! {"treeId":{"$first":"$treeId"},"revision":{"$first":"$revision"}});
    group_sources(rows, id, query, group)
}

// Unfiltered pages only need distinct public identities to determine order
// and total. A visible round or edition contributes its own identity even
// without ready receipts. Keep the visibility predicates shared with discovery.
// verus-boundary d157296608a3675b57fc53b30aed3535276dead03f3cb6074390e3167e647513 Projects MongoDB identity rows from ready problems, public rounds and tree_access-authorized editions.
fn visible_keys(locale: &str, paused: bool) -> Vec<Document> {
    let mut stages = vec![
        doc! {"$match":problems::ready()},
        doc! {"$unwind":"$workSources"},
        doc! {"$project":{"_id":0,"work":direct_key()}},
    ];
    stages.push(doc!{"$unionWith":{"coll":"papers","pipeline":[
        {"$match":corrections::public_filter(&["changes-requested"])},{"$project":{"_id":0,"work":"$workSource.id"}}]}});
    if publication_policy::paper_tree::tree_access(paused, true) {
        let mut editions = tree::roots(None, None, locale);
        editions.push(doc! {"$project":{"_id":0,"work":"$workSource.id"}});
        stages.push(doc! {"$unionWith":{"coll":"papers","pipeline":editions}});
    }
    stages
}

// Resolve the page in the same aggregation as the count. The source indexes
// match a base ID, so check the complete key again after expanding references:
// provisional IDs include a problem suffix and a problem can cite several works.
// verus-boundary 7a289f0ff2a1fd66da287cc5caafa32f2e2a4f1147075f5b1178aa3f795b11f7 Builds indexed lookups for the bounded cursor page and selects one source per entity before the shared summary projection.
fn page_summaries(locale: &str, paused: bool) -> Vec<Document> {
    let mut stages = Vec::new();
    let mut direct = direct_rows(locale, None);
    direct.push(doc! {"$match":{"$expr":{"$in":["$work","$$selected"]}}});
    stages.extend([
        doc! {"$group":{"_id":Bson::Null,"ids":{"$push":"$_id"},
        "base":{"$addToSet":{"$arrayElemAt":[{"$split":["$_id","."]},0]}}}},
        doc! {"$lookup":{"from":"proofProblems","localField":"base","foreignField":"workSources.id",
        "let":{"selected":"$ids"},"pipeline":direct,"as":"direct"}},
        doc! {"$lookup":{"from":"papers","localField":"ids","foreignField":"workSource.id",
        "pipeline":round_rows(locale,None),"as":"rounds"}},
    ]);
    let mut sources = vec!["$direct", "$rounds"];
    if publication_policy::paper_tree::tree_access(paused, true) {
        stages.push(
            doc! {"$lookup":{"from":"papers","localField":"ids","foreignField":"workSource.id",
            "pipeline":tree::entries(locale,None),"as":"editions"}},
        );
        sources.push("$editions");
    }
    stages.extend([
        doc! {"$project":{"rows":{"$concatArrays":sources}}},
        doc! {"$unwind":"$rows"},
        doc! {"$replaceWith":"$rows"},
        // Membership is already resolved. Select the canonical source once
        // per entity so the label, link and counts come from the same row.
        doc! {"$group":{
            "_id":{"work":"$work","kind":"$kind","key":"$key"},
            "charted":{"$max":"$charted"},
            "selected":{"$top":{"sortBy":{"url":1,"locator":1},"output":{
                "label":{"$ifNull":["$reference","$label"]},"url":"$url",
                "confirmed":"$confirmed","status":"$status","graph":"$graph"
            }}}
        }},
        doc! {"$replaceWith":{"$mergeObjects":["$selected",{"_id":"$_id","matched":true,"charted":"$charted"}]}},
    ]);
    stages.extend(summaries());
    stages
}

// Both list readers validate the indexed window against the same live
// aggregation that computes the total. An unseen key inside that window, or
// too few surviving keys, forces a repair before any page is published.
// verus-boundary 54fe1d1ed6073cb7fa86c024a01a04f5658f260fc67fb653c971091c7ff33408 Joins the MongoDB index range to current authorized aggregation rows, requerying the index on incomplete coverage.
async fn indexed_page(
    app: &App,
    locale: &str,
    after: Option<&str>,
    term: &str,
    excluded: &[String],
    summaries: bool,
) -> Result<Document> {
    use std::collections::HashMap;
    let paused = app.paper_trees_paused;
    let mut source = if term.is_empty() {
        visible_keys(locale, paused)
    } else {
        let key = work_sources::search_key(term);
        let mut rows = source_rows(locale, key.as_deref());
        if publication_policy::paper_tree::tree_access(paused, true) {
            rows.push(doc!{"$unionWith":{"coll":"papers","pipeline":tree::entries(locale,key.as_deref())}});
        }
        let mut stages = group_sources(
            rows,
            key.as_deref(),
            if key.is_some() { "" } else { term },
            doc! {"_id":"$work","matched":{"$max":"$matched"}},
        );
        stages.push(doc! {"$match":{"matched":true}});
        stages.push(doc! {"$project":{"work":"$_id"}});
        stages
    };
    if !excluded.is_empty() {
        source.push(doc! {"$match":{"work":{"$nin":excluded}}});
    }
    source.push(doc! {"$group":{"_id":"$work"}});
    let lower = after.unwrap_or_default();
    let mut order = Vec::new();
    let mut cursor = app
        .store
        .durable_collection(ORDER)
        .find(doc! {"_id":{"$gt":lower,"$lt":"~"}})
        .hint(mongodb::options::Hint::Keys(doc! {"_id":1}))
        .sort(doc! {"_id":1})
        .projection(doc! {"_id":1})
        .limit((PAGE + 2) as i64)
        .max_time(Duration::from_secs(15))
        .await?;
    while let Some(row) = cursor.try_next().await? {
        order.push(text_field(&row, "_id")?.to_owned());
    }
    for attempt in 0..2 {
        let bounded = order.len() > PAGE;
        let mut range = doc! {"$gt":lower};
        if let Some(last) = order.last().filter(|_| bounded) {
            range.insert("$lte", last);
        }
        let mut window = vec![
            doc! {"$match":{"_id":range}},
            doc! {"$limit":(PAGE+3) as i64},
        ];
        if summaries {
            window.extend(page_summaries(locale, paused));
        }
        let mut stages = source.clone();
        stages.push(doc! {"$facet":{"works":window,"total":[{"$count":"n"}]}});
        let mut result = collect(app, stages).await?;
        let mut rows = HashMap::new();
        for row in result.get_array("works").map_err(|_| DATA)? {
            let id = text_field(
                row.as_document().ok_or(DATA)?,
                if summaries { "id" } else { "_id" },
            )?;
            rows.insert(id, row);
        }
        let items = order
            .iter()
            .filter_map(|id| rows.remove(id.as_str()).cloned())
            .collect::<Vec<_>>();
        if rows.is_empty() && (!bounded || items.len() > PAGE) {
            result.insert("works", items);
            return Ok(result);
        }
        if attempt == 1 {
            break;
        }
        let mut refresh = source.clone();
        refresh.push(doc! {"$match":{"_id":{"$gt":lower}}});
        let mut live = app
            .store
            .durable_collection("proofProblems")
            .aggregate(refresh)
            .read_concern(work_sources::prepare(app).await?)
            .max_time(Duration::from_secs(15))
            .await?;
        let mut keys = Vec::new();
        while let Some(row) = live.try_next().await? {
            keys.push(text_field(&row, "_id")?.to_owned());
        }
        order = ordered_keys(app, &keys, after, PAGE + 1).await?;
    }
    Err(ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "paper_work_order_unavailable",
    ))
}

#[utoipa::path(get,path="/api/v1/paper-works",operation_id="listPaperWorks",
params(("q"=Option<String>, Query, description="Search by title, citation, DOI, arXiv identifier or RFC number, such as RFC 9000."),("locale"=Option<String>, Query),("cursor"=Option<String>, Query)),
responses((status=200,description="Public works grouped by bibliographic identity. Returns works, total and nextCursor. Counts use distinct ready problem IDs and current public rounds. Each work includes edgeCounts for create, local, external and derived receipts from its latest charted public round.")))]
// verus-boundary 2874291290345a7acebcf34aca9d360e186f726505cea99aa40768be6ee9cb8b Decodes public search parameters, executes the work aggregation and serializes its bounded page and total.
pub(super) async fn list(
    State(app): State<App>,
    Query(query): Query<Browse>,
) -> Result<Json<Value>> {
    let locale = LocaleQuery {
        locale: query.locale,
    }
    .resolve()?;
    let term = query.q.as_deref().unwrap_or("").trim();
    if term.chars().count() > 120 || query.cursor.as_ref().is_some_and(|v| v.len() > 180) {
        return Err(BAD);
    }
    let result = {
        let _read = crate::telemetry::phase("paper_works", "read");
        indexed_page(&app, locale, query.cursor.as_deref(), term, &[], true).await?
    };
    let _prepare = crate::telemetry::phase("paper_works", "prepare");
    let (works, next) = rows(&result, "works", "id", work_summary)?;
    let total = result
        .get_array("total")
        .map_err(|_| DATA)?
        .first()
        .and_then(Bson::as_document)
        .map(|v| v.get_i32("n").map_err(|_| DATA))
        .transpose()?
        .unwrap_or(0);
    Ok(Json(json!({"works":works,"total":total,"nextCursor":next})))
}

#[utoipa::path(get,path="/api/v1/paper-works/{id}",operation_id="readPaperWork",
params(("id"=String,Path),("locale"=Option<String>,Query),("status"=Option<String>,Query),("problemCursor"=Option<String>,Query),("roundCursor"=Option<String>,Query),("treeCursor"=Option<String>,Query)),
responses((status=200,description="A public work with independently pageable ready problems, submission rounds and authorized tree editions, located citations and current proof status. Includes edgeCounts on the work and an optional topology with up to 200 edges from its latest charted public round."),(status=404,description="No visible source for this work.")))]
// verus-boundary e75499047b05002c1d6378ca3c4a02bdc48cf3ec50b7556bc2c35eb2a4da55f2 Decodes the public work ID and filters, then serializes the work with independent problem and round cursors.
pub(super) async fn read(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(q): Query<Detail>,
) -> Result<Json<Value>> {
    let locale = LocaleQuery { locale: q.locale }.resolve()?;
    if id.len() > 180 {
        return Err(MISSING);
    }
    let mut problem_filter = doc! {"_id.kind":"problem"};
    if let Some(status) = q.status.as_deref() {
        if !matches!(status, "unproved" | "proved" | "disproved" | "unknown") {
            return Err(BAD);
        }
        problem_filter.insert("status", status);
    }
    let mut problems = vec![
        doc! {"$match":problem_filter},
        doc! {"$project":{"_id":0,"problemId":"$_id.key","title":1,"status":1,"locator":{"$ifNull":["$locator",Bson::Null]},"sourceUrl":{"$ifNull":["$url",Bson::Null]}}},
    ];
    problems.extend(page("problemId", q.problem_cursor.as_deref()));
    let mut rounds = vec![
        doc! {"$match":{"_id.kind":"round"}},
        doc! {"$project":{"_id":0,"id":"$_id.key","title":1,"status":1,"pointCount":1,"graph":1}},
    ];
    rounds.extend(page("id", q.round_cursor.as_deref()));
    let mut trees = vec![
        doc! {"$match":{"_id.kind":"edition"}},
        doc! {"$project":{"_id":0,"id":"$_id.key","title":1,"status":1,"treeId":1,"revision":1}},
    ];
    trees.extend(page("id", q.tree_cursor.as_deref()));
    let mut stages = visible_entities(locale, Some(&id), "", app.paper_trees_paused);
    stages.push(
        doc! {"$facet":{"work":summaries(),"problems":problems,"rounds":rounds,"trees":trees}},
    );
    stages.push(topology_lookup(locale, &id));
    let result = collect(&app, stages).await?;
    let work = result
        .get_array("work")
        .map_err(|_| DATA)?
        .first()
        .and_then(Bson::as_document)
        .ok_or(MISSING)?;
    let (problems, next_p) = rows(&result, "problems", "problemId", plain_row)?;
    let (rounds, next_r) = rows(&result, "rounds", "id", round_summary)?;
    let mut value = json!({"work":work_summary(work)?,"problems":problems,"rounds":rounds,
        "nextProblemCursor":next_p,"nextRoundCursor":next_r});
    if !app.paper_trees_paused {
        if let Some(storage) = &app.paper_files.cdn {
            value["paperCdn"] = json!(storage.base_url);
        }
    }
    if work.contains_key("treeCount") {
        let (trees, next) = rows(&result, "trees", "id", plain_row)?;
        value["trees"] = json!(trees);
        value["nextTreeCursor"] = json!(next);
    }
    if let Some(round) = result.get_array("topology").map_err(|_| DATA)?.first() {
        value["topology"] = topology(round.as_document().ok_or(DATA)?)?;
    }
    Ok(Json(value))
}
