//! A request-local view of existing visible publications. No writes or cached grants.
use super::*;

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

// verus-boundary 436e6bfe7562b3ccdaa1cedb8865826f29b21c4f7094b134f3c108991962c31f Join public sources to ready problem fields in the MongoDB pipeline, respecting tree_access.
fn pipeline(
    s: &Search,
    paused: bool,
    detail: Option<&str>,
    candidates: Option<&[String]>,
    filters_only: bool,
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
    let mut fields = doc! {"status":{"$ifNull":["$publicEvidence.status","unknown"]},
    "title":problems::translated(s.locale,"title","$title")};
    let labels = s.events
        || detail.is_some()
        || s.mask(PROBLEM) != 0
        || s.values("facet")
            .iter()
            .any(|g| PROBLEM.contains(&g.as_str()));
    if labels {
        fields.extend(doc!{"tags":{"$cond":["$tagMigrationError",[],{"$ifNull":["$tags",[]]}]},
            "aliases":{"$cond":["$tagMigrationError",[],{"$ifNull":["$tagKeyAliases",[]]}]},
            "roles":{"$ifNull":["$references.role",[]]},"contribution":"$publicEvidence.verifiedContribution.kind"});
    }
    let mut ready = vec![doc! {"$match":problems::ready()}];
    fields.insert("publishedAt", problems::publication_time());
    let decisions = s.events || s.get("sort") == "progress" || s.date() == "progressAt";
    if decisions {
        ready.push(updates::decision_lookup());
        fields.insert("decision", doc! {"$first":"$decision"});
    }
    let mut rows = direct_projection(s.locale, id, doc! {"ready":&fields});
    if filters_only {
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
    if decisions {
        rows.insert(1, updates::decision_lookup());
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
    rows.push(doc! {"$sort":{"work":1,"kind":1,"key":1,"url":1,"locator":1,"roundId":1}});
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

    // verus-boundary eb9b8c63dcb0cd7c82cf418cfeba4fa69bb4a189aaa8d43aff5e3edf21025068 Serialize counts from distinct problem keys and the public round and edition maps into the existing work format.
    pub(super) fn summary(&self) -> Value {
        let head = self
            .records
            .iter()
            .min_by_key(|row| std::cmp::Reverse(row["kind"].as_str()))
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
        if let Some(record) = self.records.iter().rev().find(|r| r["charted"] == true) {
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

// verus-boundary f0bc6ff5739019d8d2c9bc37a83e27a56218a901e6a40484388233b8b7fdecb8 Read public records for filtering or detail and authorize supplements at their fixed coordinates.
async fn read_catalog(
    app: &App,
    s: &Search,
    detail: Option<&str>,
    candidates: Option<&[String]>,
    filters_only: bool,
) -> Result<Vec<Work>> {
    if candidates.is_some_and(|ids| ids.is_empty()) {
        return Ok(Vec::new());
    }
    let concern = work_sources::prepare(app).await?;
    let collection = app.store.durable_collection("proofProblems");
    let mut cursor = collection
        .aggregate(pipeline(
            s,
            app.paper_trees_paused,
            detail,
            candidates,
            filters_only,
        ))
        .read_concern(concern.clone())
        .max_time(Duration::from_secs(15))
        .await?;
    let mut works = BTreeMap::new();
    while let Some(row) = cursor.try_next().await? {
        let id = text_field(&row, "work")?;
        let work = works.entry(id.to_owned()).or_insert_with(|| Work {
            id: id.to_owned(),
            ..Default::default()
        });
        work.push(&row)?;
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

// verus-boundary 30a1e3b18f815b2bf088cd58e8a83989c031dc5accebafc36ad298ff9da3476a Batch the visible reference and receipt lookups for a page of ready problem IDs.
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
    rows.push(doc! {"$sort":{"workId":1,"key":1,"roundId":1,"locator":1}});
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
// verus-boundary 88af918460b9675d0f26db6113b653f51e57ea4204803a39c4da2069cf2de988 Read a bounded page and total of distinct ready reference, public round and authorized tree keys.
async fn page_keys(app: &App, s: &Search, excluded: &[String]) -> Result<(Vec<String>, u64)> {
    let mut stages = direct_rows(s.locale, None);
    stages.push(doc! {"$project":{"_id":0,"work":1}});
    stages.push(doc!{"$unionWith":{"coll":"papers","pipeline":[
        {"$match":corrections::public_filter(&["changes-requested"])},{"$project":{"_id":0,"work":"$workSource.id"}}]}});
    if publication_policy::paper_tree::tree_access(app.paper_trees_paused, true) {
        let mut editions = tree::roots(None, None, s.locale);
        editions.push(doc! {"$project":{"_id":0,"work":"$workSource.id"}});
        stages.push(doc! {"$unionWith":{"coll":"papers","pipeline":editions}});
    }
    if !excluded.is_empty() {
        stages.push(doc! {"$match":{"work":{"$nin":excluded}}});
    }
    stages.push(doc! {"$group":{"_id":"$work"}});
    stages.push(doc!{"$facet":{"ids":page("_id",s.has("cursor").then(||s.get("cursor"))),"total":[{"$count":"n"}]}});
    let result = collect(app, stages).await?;
    let ids = result
        .get_array("ids")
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

// A word in the folded phrase must occur in a source field, unless that
// field needs Unicode normalization. Keep those fields for the Rust check.
// verus-boundary bdd1194e8c136c197cf714d2d2df4b8127212745a4d13bbef259c41a634650d3 Project candidate literal citation, identity and source fields from ready references, public rounds and consenting roots.
async fn text_keys(app: &App, s: &Search, excluded: &[String]) -> Result<(Vec<String>, u64)> {
    let mut ids = BTreeSet::new();
    let word = s
        .needle
        .split_whitespace()
        .filter(|w| w.is_ascii())
        .max_by_key(|w| w.len());
    let pattern = word.map_or_else(
        || r"[^\x00-\x7f]".to_owned(),
        |w| format!(r"{}|[^\x00-\x7f]", problems::literal_regex(w)),
    );
    let pattern = doc! {"$regex":pattern,"$options":"i"};
    let mut stages = direct_rows(s.locale, None);
    stages.insert(
        0,
        doc! {"$match":{"$or":[
        {"references.citation":&pattern},{"references.translations.en.citation":&pattern},
        {"references.translations.zh.citation":&pattern},{"workSources.url":&pattern},
        {"workSources.citationKey":&pattern}]}},
    );
    stages.push(doc! {"$project":{"work":1,"citationTerms":1,"citationKey":1,"url":1}});
    let source = doc! {"$project":{"_id":0,"work":"$workSource.id",
    "citationTerms":"$workSource.title","citationKey":"$workSource.citationKey","url":"$workSource.url","sourceUrl":1}};
    stages.push(doc! {"$unionWith":{"coll":"papers","pipeline":[
    {"$match":corrections::public_filter(&["changes-requested"])},&source]}});
    if publication_policy::paper_tree::tree_access(app.paper_trees_paused, true) {
        let mut roots = tree::roots(None, None, s.locale);
        roots.push(source);
        stages.push(doc! {"$unionWith":{"coll":"papers","pipeline":roots}});
    }
    let mut cursor = app
        .store
        .durable_collection("proofProblems")
        .aggregate(stages)
        .read_concern(work_sources::prepare(app).await?)
        .max_time(Duration::from_secs(15))
        .await?;
    while let Some(row) = cursor.try_next().await? {
        if ["citationTerms", "citationKey", "url", "sourceUrl"]
            .iter()
            .filter_map(|field| row.get_str(field).ok())
            .any(|value| folded(value).contains(&s.needle))
        {
            ids.insert(text_field(&row, "work")?.to_owned());
        }
    }
    for key in excluded {
        ids.remove(key);
    }
    let total = ids.len() as u64;
    let page = ids
        .into_iter()
        .filter(|id| id.as_str() > s.get("cursor"))
        .take(PAGE + 1)
        .collect();
    Ok((page, total))
}

// No publication writer maintains a citation token index. Limit this branch
// to a literal text scan and only return work keys. The normal reader checks
// the actual reference, current visibility and all other fields afterwards.
// verus-boundary 30aab4e2aec512a434a2b3296c48fdb447c14066c1078cf151e8b120cf7fd3e1 Collect exact identifier, arXiv, direct citation and supplement candidate IDs before rechecking visibility.
async fn identifier_keys(app: &App, s: &Search, key: &str) -> Result<Vec<String>> {
    let mut ids = BTreeSet::from([key.to_owned()]);
    let text = s.identifier_text();
    if let Some(arxiv) = text.strip_prefix("10.48550/arxiv.") {
        if let Some(id) = work_sources::search_key(arxiv) {
            ids.insert(id);
        }
    }
    let pattern = doc! {"$regex":problems::literal_regex(text),"$options":"i"};
    let mut cursor = app
        .store
        .durable_collection("proofProblems")
        .find(doc! {"$or":[
        {"references.citation":&pattern},{"references.translations.en.citation":&pattern},
        {"references.translations.zh.citation":&pattern}]})
        .projection(doc! {"_id":0,"workSources.id":1,"workSources.confirmed":1,"problemId":1})
        .read_concern(work_sources::prepare(app).await?)
        .max_time(Duration::from_secs(15))
        .await?;
    while let Some(row) = cursor.try_next().await? {
        for src in row
            .get_array("workSources")
            .into_iter()
            .flatten()
            .filter_map(Bson::as_document)
        {
            let Ok(id) = src.get_str("id") else { continue };
            if src.get_bool("confirmed").unwrap_or(false) {
                ids.insert(id.to_owned());
            } else if let Ok(problem) = row.get_str("problemId") {
                ids.insert(format!("{id}.{problem}"));
            }
        }
    }
    ids.extend(supplements::identifier_candidates(app, text).await?);
    Ok(ids.into_iter().collect())
}

// The first page_len keys have already been counted. Supplement candidates
// follow them and contribute only after checking live grants and metadata.
pub(super) struct Counted {
    pub(super) total: u64,
    pub(super) page_len: usize,
    pub(super) facets: Option<Facets>,
}

// verus-boundary 1b6e4eda66bf33e2405423290765c8c42a2784994d06d2c455f0bbecbba352db Select the MongoDB page or exact identifier plan from the decoded filter and cursor fields.
pub(super) async fn candidates(
    app: &App,
    s: &Search,
) -> Result<(Option<Vec<String>>, Option<Counted>)> {
    let metadata_only = s.values("facet").iter().all(|g| {
        matches!(
            g.as_str(),
            "category" | "workSubject" | "genre" | "language" | "msc" | "object" | "method"
        )
    });
    let fallback = if s.locale == "zh" {
        "参考文献"
    } else {
        "reference"
    };
    if policy::key_page(
        s.old_order(),
        metadata_only,
        !s.needle.is_empty() && fallback.contains(&s.needle),
    ) {
        let extra = if s.has("facet") || !s.needle.is_empty() {
            const MAX_KEYS: usize = 1024;
            let keys = supplements::search_keys(app, MAX_KEYS as i64 + 1).await?;
            if keys.len() > MAX_KEYS {
                return Ok((None, None));
            }
            keys
        } else {
            Vec::new()
        };
        let (mut ids, total) = if s.needle.is_empty() {
            page_keys(app, s, &extra).await?
        } else {
            text_keys(app, s, &extra).await?
        };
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
        // In default order every match has the same kind and date. The
        // catalog's work ID order therefore matches the rendered order.
        let (after, anchor) = if s.old_order() {
            (s.get("cursor"), false)
        } else if let Some((_, id)) = s.get("cursor").split_once(':') {
            (id, true)
        } else {
            ("", false)
        };
        let ids: Vec<_> = matches
            .into_iter()
            .map(|hit| &hit.work.id)
            .filter(|key| key.as_str() > after || (anchor && key.as_str() == after))
            .take(PAGE + 1 + usize::from(anchor))
            .cloned()
            .collect();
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
    if let Some(key) = &s.identity {
        let text = s.identifier_text();
        if !s.has("workId")
            && text.is_ascii()
            && !text.contains(char::is_whitespace)
            && !text.is_empty()
        {
            return Ok((Some(identifier_keys(app, s, key).await?), None));
        }
    }
    Ok((None, None))
}
