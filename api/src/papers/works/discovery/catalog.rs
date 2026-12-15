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

// verus-boundary 082660c258d4b34fec6e371f710a42e3108f28b5f9509f25097e65f1b4280aa7 Join public sources to ready problem fields in the MongoDB pipeline, respecting tree_access.
fn pipeline(s: &Search, paused: bool, detail: Option<&str>) -> Vec<Document> {
    let id = detail.or_else(|| s.has("workId").then(|| s.get("workId")));
    let mut rows = direct_rows(s.locale, id);
    rows.push(doc! {"$unionWith":{"coll":"papers","pipeline":rounds(id)}});
    if publication_policy::paper_tree::tree_access(paused, true) {
        rows.push(doc! {"$unionWith":{"coll":"papers","pipeline":editions(s.locale,id)}});
    }
    if let Some(work) = id {
        rows.push(doc! {"$match":{"work":work}});
    }
    let mut fields = doc! {"_id":0,"status":{"$ifNull":["$publicEvidence.status","unknown"]},
    "title":problems::translated(s.locale,"title","$title")};
    let labels = detail.is_some()
        || s.mask(PROBLEM) != 0
        || s.values("facet")
            .iter()
            .any(|g| PROBLEM.contains(&g.as_str()));
    if labels {
        fields.extend(doc!{"tags":{"$cond":["$tagMigrationError",[],{"$ifNull":["$tags",[]]}]},
            "aliases":{"$cond":["$tagMigrationError",[],{"$ifNull":["$tagKeyAliases",[]]}]},
            "roles":{"$ifNull":["$references.role",[]]},"contribution":"$publicEvidence.verifiedContribution.kind"});
    }
    rows.extend([
        doc! {"$lookup":{"from":"proofProblems","localField":"key","foreignField":"problemId",
        "pipeline":[{"$match":problems::ready()},{"$project":fields}],"as":"ready"}},
        doc! {"$match":{"$or":[{"kind":{"$ne":"problem"}},{"ready.0":{"$exists":true}}]}},
        doc! {"$set":{"ready":{"$first":"$ready"}}},
        doc! {"$sort":{"work":1,"kind":1,"key":1,"url":1,"locator":1,"roundId":1}},
    ]);
    rows
}

// verus-boundary fcc48cf5f44cca3ce0d8136e50df942c60485223ccb02ee97eca8c9c1fb706fb Decode editorial labels, published roles, aliases and verified contribution keys into the catalog tag protocol.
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
    for tag in tags::system_tags() {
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
            tag,
            aliases: Vec::new(),
        });
    }
    if ready["status"] == "unknown" {
        out.push(Label::simple("problemStatus", "unknown"));
    }
    out
}

impl Work {
    // verus-boundary fe5ee3235c8cfe1e567f5fa5ab067324d4d8d6e23c0ab8dc205afd1f8e171f1c Decode the projected BSON rows and serialize public references, pseudonyms and deduplicated ready problem locations.
    fn push(&mut self, row: &Document) -> Result<()> {
        let key = text_field(row, "key")?;
        let kind = text_field(row, "kind")?;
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
            let problem = self
                .problems
                .entry(key.to_owned())
                .or_insert_with(|| Problem {
                    data: json!({"problemId":key,"title":ready["title"],"status":ready["status"],
                    "sourceUrl":source["sourceUrl"],"locator":source["locator"]}),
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
        self.records.push(json!({"kind":kind,"key":key,"source":source,"title":title,"terms":data["citationTerms"],
            "url":data["url"],"identity":data["citationKey"],"confirmed":data["confirmed"],"charted":data["charted"]}));
        Ok(())
    }

    // verus-boundary a74f7f41f43314918a7c4dd4a9e65b01d7ca28f0e6d7fcf55182baaa3af043ff Serialize counts from distinct problem keys and the public round and edition maps into the existing work format.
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
            "edgeCounts":PaperEdgeCounts::default()});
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

// verus-boundary ff341a7af6abab498edf8d4a628b3cb66373245f1ebd63f055da50385552cbe5 Execute the public MongoDB aggregation and attach only supplements passing the verified coordinate rule.
pub(super) async fn load(app: &App, s: &Search, detail: Option<&str>) -> Result<Vec<Work>> {
    let concern = work_sources::prepare(app).await?;
    let collection = app.store.durable_collection("proofProblems");
    let mut cursor = collection
        .aggregate(pipeline(s, app.paper_trees_paused, detail))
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
