//! A request-local view of existing visible publications. No writes or cached grants.
use super::*;
use crate::proofs;

const DECISION_BATCH: usize = 512;

#[derive(Default)]
pub(super) struct Work {
    pub(super) id: String,
    pub(super) records: Vec<Value>,
    pub(super) supplements: Vec<Value>,
    pub(super) problems: BTreeMap<String, Problem>,
    pub(super) rounds: BTreeMap<String, Value>,
    pub(super) editions: BTreeMap<String, Value>,
    pub(super) topology: Option<Value>,
    pub(super) collected: Option<String>,
    pub(super) progress: Option<String>,
}
#[derive(Default)]
pub(super) struct Problem {
    pub(super) data: Value,
    pub(super) labels: Vec<Label>,
    pub(super) sources: Vec<Value>,
}

// Each round contributes a header even if it has no ready local receipts.
// Lookup of targets is shared with direct and chapter references below.
// verus-boundary 92ec974ebe090dddd3e3f3915af64be8688543847b5eb203748b4724778c4bb7 Build the public round and receipt MongoDB projection using the shared public_filter and public_corrections.
fn rounds(work: Option<&str>) -> Vec<Document> {
    let mut filter = corrections::public_filter(&["changes-requested"]);
    if let Some(id) = work {
        filter.insert("workSource.id", id);
    }
    vec![
        doc! {"$match":filter},
        corrections::public_corrections(),
        doc! {"$project":{"work":"$workSource.id","confirmed":"$workSource.confirmed","url":"$workSource.url",
        "citationKey":"$workSource.citationKey","label":"$workSource.title","roundId":{"$toString":"$_id"},
        "sourceUrl":1,"sourceSha256":1,"supersedes":1,"pointCount":1,
        "graph":{"owner":"$owner","decisionSlot":"$decisionSlot","edgeCounts":edge_counts_projection(),
            "addressedCommentCount":addressed_count_projection()},
        "charted":{"$isArray":"$planResults"},
        "entries":{"$concatArrays":[[{"kind":"round","status":"$status","problemId":{"$toString":"$_id"}}],
            {"$filter":{"input":{"$ifNull":["$planResults",[]]},"as":"r","cond":{"$and":[
            {"$in":["$$r.kind",["create","local"]]}, {"$eq":[{"$type":"$$r.problemId"},"string"]}]}}}]}}},
        doc! {"$unwind":"$entries"},
        doc! {"$set":{"kind":{"$cond":[{"$eq":["$entries.kind","round"]},"round","problem"]},
        "key":"$entries.problemId","locator":"$entries.locator","status":"$entries.status"}},
        doc! {"$unset":["_id","entries"]},
    ]
}

// verus-boundary fdf08a3a3c46fae4715703355e42597bafcf983933545ad7b50ec41e327d502a Project pinned chapter and receipt coordinates from the existing consenting roots aggregation.
fn editions(locale: &str, work: Option<&str>) -> Vec<Document> {
    let mut stages = tree::roots(work, None, locale);
    stages.extend([
        doc!{"$project":{"work":"$workSource.id","confirmed":"$workSource.confirmed","url":"$workSource.url",
            "citationKey":"$workSource.citationKey","label":"$workSource.title","treeId":1,"revision":1,
            "entries":{"$concatArrays":[[{"kind":"edition","key":{"$toString":"$_id"},"status":"$status"}],
                {"$reduce":{"input":"$chapters","initialValue":[],"in":{"$concatArrays":["$$value",
                    {"$map":{"input":"$$this.receipts","as":"p","in":{"kind":"problem","key":"$$p.problemId",
                        "node":"$$this.node","locator":"$$p.locator","roundId":"$$this.roundId"}}}]}}}]}}},
        doc!{"$unwind":"$entries"},
        doc!{"$project":{"_id":0,"work":1,"confirmed":1,"url":1,"citationKey":1,"label":1,"treeId":1,"revision":1,
            "kind":"$entries.kind","key":"$entries.key","status":"$entries.status","node":"$entries.node",
            "roundId":"$entries.roundId","locator":"$entries.locator"}}
    ]);
    stages
}

#[derive(Clone, Copy)]
enum View {
    Full,
    Labels,
    Progress,
}

// verus-boundary d1429fe8e6ef0aede2c41da4d3297e43f649a80d1dea408719f0cb405d8b2a2a Project public sources, ready problems and optional frozen receipt coordinates in MongoDB, respecting tree_access.
fn pipeline(
    s: &Search,
    paused: bool,
    detail: Option<&str>,
    candidates: Option<&[String]>,
    view: View,
    decisions: bool,
) -> Vec<Document> {
    let id = detail.or_else(|| s.has("workId").then(|| s.get("workId")));
    let mut receipts = rounds(id);
    if publication_policy::paper_tree::tree_access(paused, true) {
        let mut pins = editions(s.locale, id);
        if let Some(keys) = candidates {
            pins.insert(0, doc! {"$match":{"workSource.id":{"$in":keys}}});
        }
        receipts.push(doc! {"$unionWith":{"coll":"papers","pipeline":pins}});
    }
    if let Some(keys) = candidates {
        receipts.insert(0, doc! {"$match":{"workSource.id":{"$in":keys}}});
    }
    let mut fields = doc! {"status":{"$ifNull":["$publicEvidence.status","unknown"]}};
    if !matches!(view, View::Progress) {
        fields.insert("title", problems::translated(s.locale, "title", "$title"));
        fields.insert("publishedAt", problems::publication_time());
    }
    let labels = s.events
        || detail.is_some()
        || s.mask(PROBLEM) != 0
        || s.values("facet")
            .iter()
            .any(|g| PROBLEM.contains(&g.as_str()));
    if labels && !matches!(view, View::Progress) {
        fields.extend(doc!{"tags":{"$cond":["$tagMigrationError",[],{"$ifNull":["$tags",[]]}]},
            "aliases":{"$cond":["$tagMigrationError",[],{"$ifNull":["$tagKeyAliases",[]]}]},
            "roles":{"$ifNull":["$references.role",[]]},"contribution":"$publicEvidence.verifiedContribution.kind"});
    }
    let mut ready = vec![doc! {"$match":problems::ready()}];
    if decisions {
        let mut binding = proofs::catalog_binding();
        binding.insert("proofDecision", "$proofDecision");
        fields.insert(
            "binding",
            doc! {"$cond":[
            {"$in":["$publicEvidence.status",["proved","disproved"]]},binding,"$$REMOVE"]},
        );
    }
    let mut rows = if matches!(view, View::Progress) {
        // Group by the same public work key without loading citation text.
        let mut filter = problems::ready();
        filter.insert("workSources.id", doc! {"$type":"string"});
        vec![
            doc! {"$match":filter},
            doc! {"$unwind":"$workSources"},
            doc! {"$project":{"_id":0,"work":direct_key(),"key":"$problemId","ready":&fields}},
        ]
    } else {
        direct_projection(s.locale, id, doc! {"ready":&fields})
    };
    if matches!(view, View::Labels) {
        let requested = |key: &str| s.has(key) || s.values("facet").iter().any(|v| v == key);
        let mut projection = doc! {"work":1,"key":1,"kind":1,"citationKey":1,"url":1,
        "ready.status":1,"directFilter":{"$literal":true}};
        if ["problemSubject", "form", "collection"]
            .into_iter()
            .any(requested)
        {
            projection.extend(doc! {"ready.tags":1,"ready.aliases":1});
        }
        if requested("background") {
            projection.insert("ready.roles", 1);
        }
        if requested("contribution") {
            projection.insert("ready.contribution", 1);
        }
        rows.push(doc! {"$project":projection});
    }
    if let Some(keys) = candidates {
        let base: Vec<_> = keys
            .iter()
            .map(|id| id.split('.').next().unwrap_or(id))
            .collect();
        rows.insert(0, doc! {"$match":{"workSources.id":{"$in":base}}});
        rows.push(doc! {"$match":{"work":{"$in":keys}}});
    }
    if let Some(work) = id {
        rows.push(doc! {"$match":{"work":work}});
    }
    fields.insert("_id", 0);
    ready.push(doc! {"$project":fields});
    receipts.extend([
        doc! {"$lookup":{"from":"proofProblems","localField":"key","foreignField":"problemId",
        "pipeline":ready,"as":"ready"}},
        doc! {"$match":{"$or":[{"kind":{"$ne":"problem"}},{"ready.0":{"$exists":true}}]}},
        doc! {"$set":{"ready":{"$first":"$ready"}}},
    ]);
    rows.push(doc! {"$unionWith":{"coll":"papers","pipeline":receipts}});
    if matches!(view, View::Progress) {
        // ObjectId timestamps increase with the verified UTC day. Keep one
        // upper bound per work, but never publish it without the receipt.
        rows.extend([
            doc!{"$group":{"_id":"$work","statuses":{"$addToSet":"$ready.status"},
                "legacy":{"$max":{"$and":[
                    {"$eq":[{"$type":"$ready.binding"},"object"]},
                    {"$eq":[{"$type":"$ready.binding.proofDecision"},"missing"]}
                ]}},
                "latest":{"$max":{"$cond":[
                    {"$eq":[{"$type":"$ready.binding.proofDecision"},"objectId"]},
                    {"id":"$ready.binding.proofDecision","key":"$key","ready":"$ready"},
                    Bson::Null
                ]}}}},
            doc!{"$project":{"statuses":1,"legacy":1,"key":{"$ifNull":["$latest.key",""]},"ready":"$latest.ready"}}
        ]);
    }
    rows
}

// verus-boundary 8f992d5a45beff2a8cfa4388ba23974227245327b366d0800ca294a9eb5193f9 Decode editorial labels, published roles, aliases and verified contribution keys into the catalog tag protocol.
fn labels(ready: &Value) -> Vec<Label> {
    let mut out = Vec::new();
    for value in array(&ready["tags"]) {
        let Ok(mut tag) = serde_json::from_value::<Tag>(value.clone()) else {
            continue;
        };
        if !tag.category.is_editorial() || !problems::public_tag(&mut tag) {
            continue;
        }
        let group = match tag.category {
            TagCategory::Subject => "problemSubject",
            TagCategory::Form => "form",
            TagCategory::Collection => "collection",
            _ => continue,
        };
        let aliases = array(&ready["aliases"])
            .iter()
            .filter(|a| a["key"] == tag.key && a["category"] == tag.category.as_str())
            .filter_map(|a| a["alias"].as_str().map(String::from))
            .collect();
        out.push(Label {
            group,
            tag,
            aliases,
        });
    }
    let roles = array(&ready["roles"]);
    let background = roles.iter().any(|r| {
        r.as_str()
            .is_some_and(|key| key != "unknown" && tags::system_key(TagCategory::Background, key))
    });
    static SYSTEM_TAGS: std::sync::LazyLock<Vec<Tag>> =
        std::sync::LazyLock::new(|| tags::system_tags().collect());
    for tag in SYSTEM_TAGS.iter() {
        let group = match tag.category {
            TagCategory::Status if ready["status"] == tag.key => "problemStatus",
            TagCategory::Contribution if ready["contribution"] == tag.key => "contribution",
            TagCategory::Background
                if roles.iter().any(|r| *r == tag.key) || (!background && tag.key == "unknown") =>
            {
                "background"
            }
            _ => continue,
        };
        out.push(Label {
            group,
            tag: tag.clone(),
            aliases: Vec::new(),
        });
    }
    if ready["status"] == "unknown" {
        out.push(Label::simple("problemStatus", "unknown"));
    }
    out
}

impl Work {
    // verus-boundary 159599e32c2ace55a468e94aa61f7e34b84b9e5889ee563e40a8d9cd16b48074 Decode the projected BSON rows and serialize public references, pseudonyms and deduplicated ready problem locations.
    fn push(&mut self, row: &Document) -> Result<()> {
        let key = text_field(row, "key")?;
        let kind = text_field(row, "kind")?;
        if row.get_bool("directFilter").unwrap_or(false) {
            let ready = serde_json::to_value(row.get_document("ready").map_err(|_| DATA)?)
                .map_err(|_| DATA)?;
            self.problems
                .entry(key.to_owned())
                .or_insert_with(|| Problem {
                    labels: labels(&ready),
                    ..Default::default()
                });
            self.records
                .push(json!({"identity":row.get_str("citationKey").ok(),
                "source":{"sourceUrl":row.get_str("url").ok()}}));
            return Ok(());
        }
        let mut data = plain_row(row)?;
        let mut source = json!({"workId":self.id,"sourceUrl":data["sourceUrl"].as_str().or_else(||data["url"].as_str()),
            "locator":data["locator"]});
        for name in [
            "roundId",
            "treeId",
            "revision",
            "sourceSha256",
            "supersedes",
            "node",
        ] {
            if !data[name].is_null() {
                source[name] = data[name].clone();
            }
        }
        if kind == "problem" {
            let ready = data["ready"].take();
            let status = string(&ready["status"]);
            let decision = &ready["decision"];
            let receipt = decision["id"]
                .as_str()
                .and_then(|id| ObjectId::parse_str(id).ok())
                .filter(|_| {
                    policy::decision_event(
                        true,
                        decision["verdict"] == status,
                        status == "proved",
                        status == "disproved",
                    )
                });
            let verified = receipt.map(crate::proofs::verified_at);
            if verified > self.progress {
                self.progress = verified.clone();
            }
            source["collectedAt"] = ready["publishedAt"].clone();
            let problem = self
                .problems
                .entry(key.to_owned())
                .or_insert_with(|| Problem {
                    data: json!({"problemId":key,"title":ready["title"],"status":ready["status"],
                    "sourceUrl":source["sourceUrl"],"locator":source["locator"],
                    "publishedAt":ready["publishedAt"],"receiptId":receipt.map(|id|id.to_hex()),"verifiedAt":verified}),
                    labels: labels(&ready),
                    sources: Vec::new(),
                });
            if !problem.sources.contains(&source) {
                problem.sources.push(source.clone());
            }
            if data["reference"].is_null() {
                return Ok(());
            }
        } else if kind == "round" {
            source["collectedAt"] = json!(ObjectId::parse_str(key)
                .ok()
                .map(crate::proofs::verified_at));
            let mut header = json!({"id":key,"title":data["label"],"status":data["status"],"pointCount":data["pointCount"]});
            add_round_graph(&mut header, row.get_document("graph").map_err(|_| DATA)?)?;
            if let Some(alias) = header.get("contributor") {
                source["contributor"] = alias.clone();
            }
            self.rounds.insert(key.to_owned(), header);
        } else {
            self.editions.insert(
                key.to_owned(),
                json!({"id":key,"title":data["label"],"status":data["status"],
                "treeId":data["treeId"],"revision":data["revision"]}),
            );
        }
        let title = if kind == "problem" {
            plain_row(
                &doc! {"title":row.get_document("reference").map_err(|_|DATA)?,
                "sourceUrl":row.get("url").cloned().unwrap_or(Bson::Null)},
            )?["title"]
                .clone()
        } else {
            data["label"].clone()
        };
        let date = source["collectedAt"].as_str().map(String::from);
        if self.records.is_empty() || date < self.collected {
            self.collected = date;
        }
        self.records.push(json!({"kind":kind,"key":key,"source":source,"title":title,"terms":data["citationTerms"],
            "url":data["url"],"identity":data["citationKey"],"confirmed":data["confirmed"],"charted":data["charted"]}));
        Ok(())
    }

    // verus-boundary 55b2c396a747d26ff2cb1e4d49348b33f1382b510bca7023c61f7485d64bc902 Serialize counts from distinct problem keys and the public round and edition maps into the existing work format.
    pub(super) fn summary(&self) -> Value {
        let head = self
            .records
            .iter()
            .min_by_key(|row| {
                (
                    std::cmp::Reverse(row["kind"].as_str()),
                    string(&row["key"]),
                    string(&row["url"]),
                    string(&row["source"]["locator"]),
                )
            })
            .expect("visible work");
        let mut counts = json!({"proved":0,"disproved":0,"unproved":0,"unknown":0});
        for p in self.problems.values() {
            let status = p.data["status"].as_str().unwrap_or("unknown");
            counts[status] = json!(counts[status].as_u64().unwrap_or_default() + 1);
        }
        let mut work = json!({"id":self.id,"title":head["title"],"sourceUrl":head["url"],
            "identityConfirmed":self.records.iter().any(|r|r["confirmed"]==true),
            "problemCounts":counts,"roundCount":self.rounds.len(),
            "edgeCounts":PaperEdgeCounts::default(),"collectedAt":self.collected});
        if !self.editions.is_empty() {
            work["treeCount"] = json!(self.editions.len());
        }
        if let Some((id, round)) = self.rounds.last_key_value() {
            work["latestRoundId"] = json!(id);
            for name in ["contributor", "addressedCommentCount"] {
                if let Some(value) = round.get(name) {
                    work[name] = value.clone();
                }
            }
        }
        if let Some(record) = self
            .records
            .iter()
            .filter(|r| r["charted"] == true)
            .max_by_key(|r| string(&r["key"]))
        {
            if let Some(counts) = self.rounds[record["key"].as_str().unwrap()].get("edgeCounts") {
                work["edgeCounts"] = counts.clone();
            }
        }
        work
    }
}

// verus-boundary 6d820a03b65ce710cf1f0efb6019ec2057f9a377563ff54905154575a327ce8c Execute the public MongoDB aggregation and attach only supplements passing the verified coordinate rule.
pub(super) async fn load(
    app: &App,
    s: &Search,
    detail: Option<&str>,
    candidates: Option<&[String]>,
) -> Result<Vec<Work>> {
    read_catalog(app, s, detail, candidates, false).await
}

// verus-boundary 2a84904d9efc9701e099676c7a653b804cb10ed882de9910714ce689b4b17a5c Stream public MongoDB rows, batch requested decision reads and authorize supplements at their fixed coordinates.
async fn read_catalog(
    app: &App,
    s: &Search,
    detail: Option<&str>,
    candidates: Option<&[String]>,
    filters_only: bool,
) -> Result<Vec<Work>> {
    if s.text_search() && candidates.is_none() {
        return Err(index::UNAVAILABLE);
    }
    if candidates.is_some_and(|ids| ids.is_empty()) {
        return Ok(Vec::new());
    }
    let concern = work_sources::prepare(app).await?;
    let collection = app.store.durable_collection("proofProblems");
    let decisions = s.events || s.get("sort") == "progress" || s.date() == "progressAt";
    let query = collection
        .aggregate(pipeline(
            s,
            app.paper_trees_paused,
            detail,
            candidates,
            if filters_only {
                View::Labels
            } else {
                View::Full
            },
            decisions,
        ))
        .read_concern(concern.clone())
        .max_time(Duration::from_secs(15));
    let mut cursor = if candidates.is_some() {
        query
            .hint(mongodb::options::Hint::Keys(doc! {"workSources.id":1}))
            .await?
    } else {
        query.await?
    };
    let mut works = BTreeMap::new();
    let mut push = |row: Document| -> Result<()> {
        let id = text_field(&row, "work")?;
        let work = works.entry(id.to_owned()).or_insert_with(|| Work {
            id: id.to_owned(),
            ..Default::default()
        });
        work.push(&row)
    };
    if decisions {
        let mut batches = cursor.try_chunks(DECISION_BATCH);
        while let Some(mut rows) = batches.try_next().await.map_err(|err| err.1)? {
            attach_decisions(app, &mut rows, &concern).await?;
            for row in rows {
                push(row)?;
            }
        }
    } else {
        while let Some(row) = cursor.try_next().await? {
            push(row)?;
        }
    }
    if let Some(id) = detail {
        let work = works.get_mut(id).ok_or(MISSING)?;
        let result = collection
            .aggregate([
                doc! {"$limit":1},
                doc! {"$facet":{"anchor":[{"$limit":1}]}},
                topology_lookup(s.locale, id),
            ])
            .read_concern(concern)
            .max_time(Duration::from_secs(15))
            .await?
            .try_next()
            .await?
            .ok_or(DATA)?;
        if let Some(row) = result.get_array("topology").map_err(|_| DATA)?.first() {
            work.topology = Some(topology(row.as_document().ok_or(DATA)?)?);
        }
    }
    let ids = works.keys().cloned().collect::<Vec<_>>();
    for supplement in supplements::visible(app, &ids).await? {
        if let Some(w) = supplement["workId"]
            .as_str()
            .and_then(|id| works.get_mut(id))
        {
            if w.records
                .iter()
                .any(|r| attached(&r["source"], &supplement))
            {
                w.supplements.push(supplement);
            }
        }
    }
    Ok(works.into_values().collect())
}

// No other predicate affects membership in this view. If the greatest
// pointer is stale, a lower one might still provide a valid date.
// verus-boundary 425959653d51c5f43ec2dad971e067983d45c3a4bfc9501fc71557c317334cd9 Read grouped status and receipt candidates from MongoDB and recheck the indexed page with decision_event and current source grants.
pub(super) async fn progress_page(app: &App, s: &Search) -> ResponseResult<Option<Value>> {
    if !policy::progress_view(
        s.get("sort") == "progress",
        s.params.keys().all(|name| {
            matches!(
                name.as_str(),
                "sort" | "locale" | "cursor" | "problemStatus" | "facet" | "facetCursor" | "facetQ"
            )
        }),
        s.values("facet")
            .iter()
            .all(|group| group == "problemStatus"),
    ) {
        return Ok(None);
    }
    let concern = work_sources::prepare(app).await?;
    let mut batches = app
        .store
        .durable_collection("proofProblems")
        .aggregate(pipeline(
            s,
            app.paper_trees_paused,
            None,
            None,
            View::Progress,
            true,
        ))
        .hint(mongodb::options::Hint::Keys(doc! {"workSources.id":1}))
        .batch_size(DECISION_BATCH as u32)
        .read_concern(concern.clone())
        .max_time(Duration::from_secs(15))
        .await
        .map_err(ApiError::from)?
        .try_chunks(DECISION_BATCH);
    let mut facets = Facets::default();
    let mut keys = Vec::new();
    let mut after = None;
    while let Some(rows) = batches
        .try_next()
        .await
        .map_err(|err| ApiError::from(err.1))?
    {
        let mut matching = Vec::new();
        for row in rows {
            let statuses = row.get_array("statuses").map_err(|_| DATA)?;
            let mut selected = !s.has("problemStatus");
            let mut seen = BTreeSet::new();
            for status in statuses
                .iter()
                .filter_map(Bson::as_str)
                .filter(|_| s.has("facet") || s.has("problemStatus"))
            {
                let labels = labels(&json!({"status":status}));
                for label in labels.iter().filter(|l| l.group == "problemStatus") {
                    selected |= label.selected(s);
                    if s.has("facet") {
                        facets.add(label, &mut seen)?;
                    }
                }
            }
            if selected {
                if row.get_bool("legacy").map_err(|_| DATA)? {
                    return Ok(None);
                }
                matching.push(row);
            }
        }
        attach_decisions(app, &mut matching, &concern).await?;
        for row in matching {
            let id = text_field(&row, "_id")?;
            let date = if let Ok(ready) = row.get_document("ready") {
                let Ok(decision) = ready.get_document("decision") else {
                    return Ok(None);
                };
                let status = text_field(ready, "status")?;
                if !policy::decision_event(
                    true,
                    text_field(decision, "verdict")? == status,
                    status == "proved",
                    status == "disproved",
                ) {
                    return Ok(None);
                }
                let receipt = ObjectId::parse_str(text_field(decision, "id")?).map_err(|_| DATA)?;
                proofs::verified_at(receipt)
            } else {
                String::new()
            };
            let day = date.get(..10).unwrap_or_default();
            let key = order_key(id, day, true)?;
            if s.get("cursor").ends_with(id)
                && s.cursor("works", id, &format!("{:?}{day}", Match::All)) == s.get("cursor")
            {
                after = Some(key.clone());
            }
            keys.push(key);
        }
    }
    if s.has("cursor") && after.is_none() {
        return Err(invalid_query("cursor"));
    }
    let page = ordered_keys(app, &keys, after.as_deref(), PAGE + 1).await?;
    let ids = page
        .iter()
        .map(|key| key.split_once(':').map(|(_, id)| id.to_owned()).ok_or(DATA))
        .collect::<Result<Vec<_>>>()?;
    let works = load(app, s, None, Some(&ids)).await?;
    let (matches, _) = hits_and_facets(s, &works)?;
    let mut selected = std::collections::HashMap::new();
    for hit in matches {
        selected.insert(order_key(&hit.work.id, hit.date, true)?, hit);
    }
    let Some(hits) = page
        .iter()
        .map(|key| selected.remove(key))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    Ok(Some(render(app, s, keys.len() as u64, hits, facets).await?))
}

// Only visible references reach this point. Key historical decisions by the
// complete frozen target, never by the repository alone.
// verus-boundary c64114f932940f2246cc722bc4593dd523ee15ec6e3851d5eaa079431d1881df Fetch verified_proofs in MongoDB and pass BSON target and scope comparisons to decision_binding.
async fn attach_decisions(
    app: &App,
    rows: &mut [Document],
    concern: &mongodb::options::ReadConcern,
) -> Result<()> {
    let mut ids = BTreeSet::new();
    let mut repositories = BTreeSet::new();
    for row in rows.iter() {
        let Ok(binding) = row
            .get_document("ready")
            .and_then(|p| p.get_document("binding"))
        else {
            continue;
        };
        match binding.get("proofDecision") {
            Some(Bson::ObjectId(id)) => {
                ids.insert(*id);
            }
            None => {
                if let Ok(repository) = binding.get_str("repositoryId") {
                    repositories.insert(repository);
                }
            }
            _ => {}
        }
    }
    if ids.is_empty() && repositories.is_empty() {
        return Ok(());
    }
    let mut filters = Vec::new();
    if !ids.is_empty() {
        filters.push(doc! {"_id":{"$in":ids.into_iter().collect::<Vec<_>>()}});
    }
    if !repositories.is_empty() {
        filters.push(doc!{"repositoryId":{"$in":repositories.into_iter().collect::<Vec<_>>()},"problemId":{"$exists":false}});
    }
    let fields = proofs::catalog_binding();
    let mut projection = doc! {"_id":1, "problemId":1, "verdict":1};
    for name in fields.keys() {
        projection.insert(name, 1);
    }
    let target = |doc: &Document| {
        fields
            .keys()
            .map(|key| doc.get_str(key).ok().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
    };
    let mut receipts = app
        .store
        .durable_collection(crate::store::PROOF_RECORDS)
        .find(proofs::verified_proofs(doc! {"$or":filters}))
        .projection(projection)
        .batch_size(DECISION_BATCH as u32)
        .read_concern(concern.clone())
        .max_time(Duration::from_secs(15))
        .await?;
    let mut selected = BTreeMap::new();
    let mut historical = BTreeMap::new();
    while let Some(receipt) = receipts.try_next().await? {
        let id = receipt.get_object_id("_id").map_err(|_| DATA)?;
        let binding = target(&receipt).ok_or(DATA)?;
        if !receipt.contains_key("problemId") {
            let earliest = historical.entry(binding.clone()).or_insert(id);
            *earliest = (*earliest).min(id);
        }
        selected.insert(id, (binding, receipt));
    }
    for row in rows {
        let problem = row.get_str("key").map_err(|_| DATA)?.to_owned();
        let Ok(ready) = row.get_document_mut("ready") else {
            continue;
        };
        let Some(Bson::Document(binding)) = ready.remove("binding") else {
            continue;
        };
        let Some(key) = target(&binding) else {
            continue;
        };
        let id = match binding.get("proofDecision") {
            Some(Bson::ObjectId(id)) => id,
            None => match historical.get(&key) {
                Some(id) => id,
                None => continue,
            },
            _ => continue,
        };
        if let Some((actual, receipt)) = selected.get(id) {
            if policy::decision_binding(
                actual == &key,
                receipt.contains_key("problemId"),
                receipt.get_str("problemId").ok() == Some(&problem),
            ) {
                ready.insert(
                    "decision",
                    doc! {"id":id.to_hex(),"verdict":text_field(receipt,"verdict")?},
                );
            }
        }
    }
    Ok(())
}

// verus-boundary 8ae56ec6f46b588ea80eef6472266bad955633829b48d031cfa1a1736a14d807 Batch the visible reference and receipt lookups for a page of ready problem IDs.
pub(super) async fn cross_sources(
    app: &App,
    s: &Search,
    id: &str,
    problems: &mut [Value],
) -> Result<()> {
    if problems.is_empty() {
        return Ok(());
    }
    let ids = problems
        .iter()
        .map(|p| string(&p["problemId"]).to_owned())
        .collect::<Vec<_>>();
    let mut rows = direct_rows(s.locale, None);
    rows.insert(0, doc! {"$match":{"problemId":{"$in":&ids}}});
    let mut other = rounds(None);
    other.insert(0, doc! {"$match":{"planResults.problemId":{"$in":&ids}}});
    rows.push(doc! {"$unionWith":{"coll":"papers","pipeline":other}});
    if publication_policy::paper_tree::tree_access(app.paper_trees_paused, true) {
        rows.push(doc! {"$unionWith":{"coll":"papers","pipeline":editions(s.locale,None)}});
    }
    rows.push(doc! {"$match":{"work":{"$ne":id},"kind":"problem","key":{"$in":&ids}}});
    rows.push(doc!{"$project":{"_id":0,"workId":"$work","key":1,"sourceUrl":{"$ifNull":["$sourceUrl","$url",Bson::Null]},
        "locator":{"$ifNull":["$locator",Bson::Null]},"roundId":1,"treeId":1,"revision":1,"node":1}});
    let mut cursor = app
        .store
        .durable_collection("proofProblems")
        .aggregate(rows)
        .read_concern(work_sources::prepare(app).await?)
        .max_time(Duration::from_secs(15))
        .await?;
    while let Some(mut row) = cursor.try_next().await? {
        let key = row.remove("key").ok_or(DATA)?;
        let p = problems
            .iter_mut()
            .find(|p| p["problemId"].as_str() == key.as_str())
            .ok_or(DATA)?;
        let sources = p["sources"].as_array_mut().ok_or(DATA)?;
        let source = plain_row(&row)?;
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    Ok(())
}

// Only unfiltered ID-order pages may be sliced before matching. A round or a
// consenting edition contributes its own work key even when no receipt is ready.
// verus-boundary eb4c2fc6273803f1ac5ae8b2c9739811fcfdbefc36c1666609952be3824d4b18 Read a bounded page and total of distinct ready reference, public round and authorized tree keys.
async fn page_keys(app: &App, s: &Search, excluded: &[String]) -> Result<(Vec<String>, u64)> {
    let result = indexed_page(
        app,
        s.locale,
        s.has("cursor").then(|| s.get("cursor")),
        "",
        excluded,
        false,
    )
    .await?;
    let ids = result
        .get_array("works")
        .map_err(|_| DATA)?
        .iter()
        .map(|v| Ok(text_field(v.as_document().ok_or(DATA)?, "_id")?.to_owned()))
        .collect::<Result<Vec<_>>>()?;
    let total = result
        .get_array("total")
        .map_err(|_| DATA)?
        .first()
        .map(|v| {
            v.as_document()
                .and_then(|doc| doc.get_i32("n").ok())
                .ok_or(DATA)
        })
        .transpose()?
        .unwrap_or_default();
    Ok((ids, total as u64))
}

// The first page_len keys have already been counted. Supplement candidates
// follow them and contribute only after checking live grants and metadata.
pub(super) struct Counted {
    pub(super) total: u64,
    pub(super) page_len: usize,
    pub(super) facets: Option<Facets>,
}

// verus-boundary 01021283fab1cff09dd0dac0e350a46d722e1bd3f1b63c47e07f99798abeaa28 Select the MongoDB page or exact identifier plan from the decoded filter and cursor fields.
pub(super) async fn candidates(
    app: &App,
    s: &Search,
) -> Result<(Option<Vec<String>>, Option<Counted>)> {
    if let Some(ids) = index::keys(app, s).await? {
        return Ok((Some(ids), None));
    }
    let metadata_only = s.values("facet").iter().all(|g| {
        matches!(
            g.as_str(),
            "category" | "workSubject" | "genre" | "language" | "msc" | "object" | "method"
        )
    });
    if policy::key_page(s.old_order(), metadata_only, s.text_search()) {
        let extra = if s.has("facet") {
            const MAX_KEYS: usize = 1024;
            let keys = supplements::search_keys(app, MAX_KEYS as i64 + 1).await?;
            if keys.len() > MAX_KEYS {
                return Ok((None, None));
            }
            keys
        } else {
            Vec::new()
        };
        let (mut ids, total) = page_keys(app, s, &extra).await?;
        let page_len = ids.len();
        ids.extend(extra);
        return Ok((
            Some(ids),
            Some(Counted {
                total,
                page_len,
                facets: None,
            }),
        ));
    }
    // Direct references supply only their identity and ready problem labels
    // for these dimensions. Preserve the complete round and edition grants.
    if s.params.keys().all(|k| {
        matches!(
            k.as_str(),
            "locale" | "cursor" | "facet" | "facetQ" | "facetCursor" | "primaryOnly"
        ) || PROBLEM.contains(&k.as_str())
            || (WORK.contains(&k.as_str()) && k != "missing")
    }) && !s.values("facet").iter().any(|k| k == "missing")
    {
        let works = read_catalog(app, s, None, None, true).await?;
        let (matches, facets) = hits_and_facets(s, &works)?;
        let total = matches.len() as u64;
        let anchor = (!s.old_order())
            .then(|| s.get("cursor").split_once(':').map(|(_, id)| id))
            .flatten();
        let keys: Vec<_> = matches.into_iter().map(|hit| hit.work.id.clone()).collect();
        let after = anchor.or_else(|| s.has("cursor").then(|| s.get("cursor")));
        let mut ids = ordered_keys(app, &keys, after, PAGE + 1).await?;
        if let Some(id) = anchor.filter(|id| keys.iter().any(|key| key == id)) {
            ids.insert(0, id.to_owned());
        }
        let page_len = ids.len();
        return Ok((
            Some(ids),
            Some(Counted {
                total,
                page_len,
                facets: Some(facets),
            }),
        ));
    }
    Ok((None, None))
}
