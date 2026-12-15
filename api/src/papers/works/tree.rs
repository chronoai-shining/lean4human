//! Public Work editions are explicit grants on a reviewed tree root. The
//! directory, detail and receipts all use the same live grant and pins.
use super::*;
use crate::papers::tree as manuscript;
use crate::publication_policy::work_tree as policy;

// verus-boundary 663b2241f8fa63f27288effc79ae33f5afb4daa6b8546e77384064aa3287b66c Applies root consent, projects only confirmed revision locations for returned editions and joins pinned rounds and ready problems.
pub(in crate::papers) fn roots(
    work: Option<&str>,
    edition: Option<(&str, i64)>,
    locale: &str,
) -> Vec<Document> {
    let visible = doc! {
        "contentLicense":"CC-BY-4.0", "treeScope.node":{"$type":"string"},
        "$or":[{"status":{"$in":PUBLIC_STATES.to_vec()}},{"status":"changes-requested","decisionSlot":{"$type":"string"}}]
    };
    let mut filter = visible.clone();
    filter.extend(doc! {"treeScope.node":"root","treeScope.public":true,"treeScope.pinnedRoundIds":{"$type":"array"}});
    // The editor obtains consent for publication only after root approval.
    // Only signed API submissions explicitly authorize a pending edition.
    filter.insert(
        "$and",
        vec![doc! {"$or":[
            {"submissionChannel":"proxy"},
            {"status":{"$in":["verified","materializing","completed"]}}
        ]}],
    );
    if let Some(id) = work {
        filter.insert("workSource.id", id);
    }
    if let Some((id, revision)) = edition {
        filter.extend(doc! {"treeScope.treeId":id, "treeScope.revision":revision});
    }
    let mut root = doc! {"owner":1, "workSource":1,"status":1,"treeId":"$treeScope.treeId","revision":"$treeScope.revision",
    "pins":{"$concatArrays":[["$_id"],"$treeScope.pinnedRoundIds"]}};
    if edition.is_some() {
        root.insert(
            "revisionLocations",
            doc! {"$cond":[{"$eq":["$status","changes-requested"]},
            {"$map":{"input":{"$filter":{"input":{"$ifNull":["$findings",[]]},"as":"f",
                "cond":{"$eq":["$$f.status","confirmed"]}}},"as":"f","in":"$$f.locator"}},
            "$$REMOVE"]},
        );
    }
    vec![
        doc! {"$match":filter},
        doc! {"$project":root},
        doc! {"$lookup":{"from":"papers","localField":"pins","foreignField":"_id",
        "pipeline":[{"$match":visible},{"$project":{"_id":0,"node":"$treeScope.node","digest":"$treeScope.reviewDigest","status":1,
            "roundId":{"$toString":"$_id"},
            "receipts":{"$map":{"input":{"$filter":{"input":{"$ifNull":["$planResults",[]]},"as":"result",
                "cond":{"$in":["$$result.kind",["local","create"]]}}},"as":"r",
                "in":{"problemId":"$$r.problemId","locator":"$$r.locator"}}}
        }}],"as":"chapters"}},
        doc! {"$match":{"$expr":{"$eq":[{"$size":"$pins"},{"$size":"$chapters"}]}}},
        doc! {"$lookup":{"from":"proofProblems","localField":"chapters.receipts.problemId","foreignField":"problemId",
        "pipeline":[{"$match":problems::ready()},{"$project":{"_id":0,"problemId":1,"title":problems::translated(locale,"title","$title"),
            "status":{"$ifNull":["$publicEvidence.status","unknown"]}}}],"as":"ready"}},
    ]
}

// verus-boundary bebc88b27a39c1355ae897b6e481560f8d7da0223100010548f725b23512b128 Converts consenting root editions and their ready receipts to the existing work entity grouping keys.
pub(super) fn entries(locale: &str, work: Option<&str>) -> Vec<Document> {
    let mut stages = roots(work, None, locale);
    stages.extend([
        doc! {"$project":{"work":"$workSource.id","confirmed":"$workSource.confirmed","url":"$workSource.url",
            "citationKey":"$workSource.citationKey","label":"$workSource.title","treeId":1,"revision":1,
            "entries":{"$concatArrays":[[{"kind":"edition","key":{"$toString":"$_id"},"status":"$status","title":"$workSource.title"}],
                {"$map":{"input":"$ready","as":"p","in":{"kind":"problem","key":"$$p.problemId","status":"$$p.status","title":"$$p.title"}}}]}}},
        doc! {"$unwind":"$entries"},
        doc! {"$project":{"_id":0,"work":1,"confirmed":1,"url":1,"citationKey":1,"label":1,"treeId":1,"revision":1,
            "kind":"$entries.kind","key":"$entries.key","title":"$entries.title","status":"$entries.status","charted":{"$literal":false}}},
    ]);
    stages
}

// verus-boundary 72a6b97a7c564c6265137feb2dada6aaf1c16aaf0f0c4f320e72aab58faa9a0a Decodes inclusive page coordinates, sorts ranges and folds unseen suffixes from the verified uncovered policy into coverage and gaps.
fn coverage(scope: Option<[u32; 2]>, mut spans: Vec<[u32; 2]>) -> Result<Value> {
    spans.sort_unstable();
    let mut cursor = scope.map_or(1, |[first, _]| u64::from(first));
    let mut checked = 0;
    let mut missing = Vec::new();
    for [first, last] in spans {
        if scope.is_some_and(|[a, b]| first < a || last > b) || first == 0 || last < first {
            return Err(DATA);
        }
        if let Some((start, end)) = policy::uncovered(first, last, cursor) {
            if scope.is_some() && start > cursor {
                missing.push([cursor, start - 1]);
            }
            checked += end - start;
            cursor = end;
        }
    }
    let total = if let Some([first, last]) = scope {
        if first == 0 || last < first {
            return Err(DATA);
        }
        if cursor <= u64::from(last) {
            missing.push([cursor, u64::from(last)]);
        }
        Some(u64::from(last) - u64::from(first) + 1)
    } else {
        None
    };
    Ok(json!({"checked":checked,"total":total,"missing":missing}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::papers) struct Selection {
    locale: Option<String>,
    node: Option<String>,
    point: Option<String>,
    after: Option<usize>,
    disposition: Option<String>,
    pending: Option<bool>,
}

// verus-boundary 8a218320f7eaffe19e7df80701ad7bb1f5f1952bc489ba9bee9f54ecbde9b8b8 Encodes the selected edition, authorized revision locations, point columns, proof outcomes and review status of its pinned nodes.
fn render(root: &Value, view: &Value, node: &str, query: &Selection) -> Result<Value> {
    let chapters: BTreeMap<_, _> = root["chapters"]
        .as_array()
        .ok_or(DATA)?
        .iter()
        .map(|r| Ok((r["node"].as_str().ok_or(DATA)?, r)))
        .collect::<Result<_>>()?;
    let mut ready = BTreeMap::new();
    let mut counts = json!({"proved":0,"unproved":0,"disproved":0,"unknown":0});
    for problem in root["ready"].as_array().ok_or(DATA)? {
        let id = problem["problemId"].as_str().ok_or(DATA)?;
        let status = problem["status"]
            .as_str()
            .filter(|s| matches!(*s, "proved" | "unproved" | "disproved"))
            .unwrap_or("unknown");
        if ready.insert(id, status).is_none() {
            counts[status] = json!(counts[status].as_u64().ok_or(DATA)? + 1);
        }
    }
    let mut nodes = Vec::new();
    let mut scope = None;
    let mut spans = Vec::new();
    let (mut verified, mut total) = (0u64, 0u64);
    for item in view["nodes"].as_array().ok_or(DATA)? {
        let key = item["key"].as_str().ok_or(DATA)?;
        let round = chapters.get(key).ok_or(MISSING)?;
        let status = round["status"].as_str().ok_or(DATA)?;
        let digest = view["nodePins"][key]["reviewDigest"].as_str().ok_or(DATA)?;
        let same = round["digest"] == digest;
        if !same {
            return Err(MISSING);
        }
        let approved = policy::approved(
            same,
            status == "verified",
            status == "materializing",
            status == "completed",
        );
        let pages: Option<[u32; 2]> =
            serde_json::from_value(item["pages"].clone()).map_err(|_| DATA)?;
        if key == "root" {
            scope = pages;
        }
        let count = view["pointPins"][key]["count"].as_u64().unwrap_or(0);
        if item["children"].as_array().ok_or(DATA)?.is_empty() {
            total += count;
            if approved {
                verified += count;
                if let Some(range) = pages {
                    spans.push(range);
                }
            }
        }
        nodes.push(json!({"key":key,"title":item["title"],"pages":pages,"children":item["children"],"status":status,
            "pointCount":count,"roundId":round["roundId"],"revision":view["nodePins"][key]["revision"]}));
    }
    let chapter = chapters.get(node).ok_or(MISSING)?;
    let points: Vec<_> = view["points"]
        .as_array()
        .ok_or(DATA)?
        .iter()
        .filter(|p| {
            query
                .disposition
                .as_deref()
                .is_none_or(|kind| p["disposition"] == kind)
        })
        .filter(|p| {
            query.pending.is_none_or(|pending| {
                p["key"]
                    .as_str()
                    .is_some_and(|key| view["relations"]["byKey"][key]["pending"] == pending)
            })
        })
        .collect();
    let start = if let Some(target) = query.point.as_deref() {
        points
            .iter()
            .position(|p| p["key"] == target)
            .ok_or(MISSING)?
            / PAGE
            * PAGE
    } else {
        query.after.unwrap_or(0)
    };
    if start > points.len() {
        return Err(BAD);
    }
    let mut page = Vec::new();
    for p in points.iter().skip(start).take(PAGE) {
        let key = p["key"].as_str().ok_or(DATA)?;
        let edges = &view["relations"]["byKey"][key];
        let mut public = json!({"node":node});
        for field in [
            "key",
            "locator",
            "statement",
            "form",
            "assumptions",
            "reason",
            "disposition",
        ] {
            if !p[field].is_null() {
                public[field] = p[field].clone();
            }
        }
        for field in ["derive", "cite", "usedBy", "citedBy"] {
            let visible: Vec<_> = edges[field]
                .as_array()
                .ok_or(DATA)?
                .iter()
                .filter_map(Value::as_str)
                .filter(|target| {
                    if target.contains(':') {
                        return view["relations"]["byKey"].get(*target).is_some();
                    }
                    view["relations"]["byKey"][*target]["node"]
                        .as_str()
                        .is_some_and(|key| chapters.contains_key(key))
                })
                .collect();
            public[field] = json!(visible);
        }
        public["pending"] = edges.get("pending").ok_or(DATA)?.clone();
        if p["disposition"] == "external" {
            public["evidence"] = json!({"target":p["evidence"]["target"],"leanDeclaration":p["evidence"]["leanDeclaration"]});
        }
        let receipt = chapter["receipts"]
            .as_array()
            .ok_or(DATA)?
            .iter()
            .find(|r| r["locator"] == p["locator"]);
        if let Some(id) = receipt.and_then(|r| r["problemId"].as_str()) {
            if let Some(status) = ready.get(id) {
                public["problemId"] = json!(id);
                public["problemStatus"] = json!(status);
            }
        }
        page.push(public);
    }
    let next = (start + page.len() < points.len()).then_some(start + page.len());
    let mut output = json!({"treeId":view["treeId"],"revision":view["revision"],"rootStatus":root["status"],
        "nodes":nodes,"node":node,"points":page,"nextCursor":next,
        "metrics":{"coverage":coverage(scope,spans)?,"points":{"verified":verified,"total":total},"problems":counts}});
    if let Some(text) = view["material"]["text"].as_str() {
        output["text"] = json!(text);
    }
    if let Some(locations) = root.get("revisionLocations") {
        output["revisionLocations"] = locations.clone();
    }
    if let Some(source) = view["source"].as_object() {
        output["source"] = json!({"sourceUrl":source.get("sourceUrl"),"sourceSha256":source.get("sourceSha256"),"edition":source.get("edition")});
    }
    Ok(output)
}

#[utoipa::path(get,path="/api/v1/paper-works/{id}/trees/{treeId}/{revision}",operation_id="readPaperWorkTree",
params(("id"=String,Path),("treeId"=String,Path),("revision"=i64,Path),("locale"=Option<String>,Query),
    ("node"=Option<String>,Query),("point"=Option<String>,Query),("after"=Option<usize>,Query),
    ("disposition"=Option<String>,Query),("pending"=Option<bool>,Query)),
responses((status=200,description="A consenting fixed edition. Returns the outline, one node's text and 20 points per page, plus whole-edition coverage, verified point counts and distinct ready proof results. Set point to locate its page or nextCursor as after."),(status=404,description="No readable edition or location.")))]
// verus-boundary 1de6d26d449327d39bc81ead0aa3642571b7091ef167b98890031f146669a54e Resolves the public work and revision, checks pins, and joins authorized chapter locations before serializing the response.
pub(in crate::papers) async fn read(
    State(app): State<App>,
    Path((work, tree, revision)): Path<(String, String, i64)>,
    Query(query): Query<Selection>,
) -> Result<Json<Value>> {
    let locale = LocaleQuery {
        locale: query.locale.clone(),
    }
    .resolve()?;
    if work.len() > 180
        || tree.len() != 24
        || revision <= 0
        || query.point.is_some() && query.after.is_some()
        || query.disposition.as_deref().is_some_and(|s| {
            !matches!(s, "create" | "local" | "external" | "uncertain" | "derived")
        })
        || query.point.as_deref().is_some_and(|s| s.contains(':'))
    {
        return Err(BAD);
    }
    let concern = work_sources::prepare(&app).await?;
    let row = app
        .store
        .durable_collection("papers")
        .aggregate(roots(Some(&work), Some((&tree, revision)), locale))
        .read_concern(concern)
        .max_time(Duration::from_secs(15))
        .await?
        .try_next()
        .await?
        .ok_or(MISSING)?;
    let owner = text_field(&row, "owner")?;
    let mut node = query.node.as_deref().unwrap_or("root").to_owned();
    let mut view = manuscript::review_material(&app, owner, &tree, revision, &node).await?;
    if let Some(target) = query.point.as_deref() {
        let key = view["relations"]["byKey"][target]["node"]
            .as_str()
            .ok_or(MISSING)?;
        if key != node {
            node = key.to_owned();
            view = manuscript::review_material(&app, owner, &tree, revision, &node).await?;
        }
    }
    let root = plain_row(&row)?;
    let mut page = render(&root, &view, &node, &query)?;
    match manuscript::locations::reading(&app, owner, &view, &root, &node, locale).await {
        Ok(reading) => page["reading"] = reading,
        Err(err) => {
            tracing::warn!(error = err.1, "paper_locations_unavailable");
            page["readingUnavailable"] = json!(true);
        }
    }
    Ok(Json(page))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection() -> Selection {
        Selection {
            node: None,
            point: None,
            after: None,
            disposition: None,
            pending: None,
            locale: None,
        }
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn directory_requires_live_grant_and_all_pins_and_deduplicates_public_receipts() {
        let (_, db) = crate::auth::tests::mongo_fixture().await;
        let papers = db.collection::<Document>("papers");
        let root = ObjectId::new();
        let child = ObjectId::new();
        let visible = "L4H-20261211-031638-F772-Visible";
        let hidden = "L4H-20261211-031638-F771-Hidden";
        db.collection::<Document>("proofProblems").insert_many([
            doc!{"problemId":visible,"title":"Result","stage":"ready","publicEvidence":{"status":"proved"}},
            doc!{"problemId":hidden,"title":"Private","stage":"draft"}
        ]).await.unwrap();
        papers.insert_many([
            doc!{"_id":root,"owner":"owner","submissionChannel":"proxy","workSource":{"id":"work","title":"Edition","confirmed":false},
                "status":"pending","contentLicense":"CC-BY-4.0","treeScope":{"node":"root","public":true,
                    "pinnedRoundIds":[child],"treeId":"tree","revision":2_i64}},
            doc!{"_id":child,"status":"verified","contentLicense":"CC-BY-4.0","treeScope":{"node":"chapter","public":false,"revision":1_i64},
                "planResults":[{"kind":"local","problemId":visible,"locator":"A"},{"kind":"local","problemId":visible,"locator":"B"},
                    {"kind":"local","problemId":hidden,"locator":"C"}]}
        ]).await.unwrap();
        let rows: Vec<Document> = papers
            .aggregate(entries("en", Some("work")))
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get_str("kind").unwrap(), "edition");
        assert_eq!(rows[1].get_str("key").unwrap(), visible);
        papers
            .update_one(doc! {"_id":root}, doc! {"$set":{"treeScope.public":false}})
            .await
            .unwrap();
        assert!(papers
            .aggregate(entries("en", None))
            .await
            .unwrap()
            .try_next()
            .await
            .unwrap()
            .is_none());
        papers
            .update_one(doc! {"_id":child}, doc! {"$set":{"status":"withdrawn"}})
            .await
            .unwrap();
        papers
            .update_one(doc! {"_id":root}, doc! {"$set":{"treeScope.public":true}})
            .await
            .unwrap();
        assert!(papers
            .aggregate(roots(Some("work"), Some(("tree", 2)), "en"))
            .await
            .unwrap()
            .try_next()
            .await
            .unwrap()
            .is_none());
        db.drop().await.unwrap();
    }

    #[test]
    fn overlap_missing_appendix_and_unknown_denominator_are_distinct() {
        assert_eq!(
            coverage(
                Some([1, 100]),
                vec![[51, 75], [1, 20], [76, 100], [20, 40], [4, 8]]
            )
            .unwrap(),
            json!({"checked":90,"total":100,"missing":[[41,50]]})
        );
        assert_eq!(
            coverage(Some([1, 12]), vec![[1, 8]]).unwrap()["missing"],
            json!([[9, 12]])
        );
        assert_eq!(
            coverage(None, vec![]).unwrap(),
            json!({"checked":0,"total":null,"missing":[]})
        );
        assert_eq!(
            coverage(None, vec![[5, 10], [7, 12]]).unwrap(),
            json!({"checked":8,"total":null,"missing":[]})
        );
        assert!(coverage(Some([4, 12]), vec![[2, 3]]).is_err());
        assert_eq!(
            coverage(Some([1, u32::MAX]), vec![[1, u32::MAX]]).unwrap()["checked"],
            u32::MAX
        );
    }

    #[test]
    fn leaf_progress_problem_outcomes_and_root_approval_remain_independent() {
        let mut view = json!({"nodes":[{"key":"root","pages":[1,12],"children":["a","b","c"]},
            {"key":"a","pages":[1,4],"children":[]},{"key":"b","pages":[5,8],"children":[]},{"key":"c","pages":[9,12],"children":[]}],
            "nodePins":{},"pointPins":{"a":{"count":300},"b":{"count":320},"c":{"count":230}},
            "points":[], "source":{"authorization":"private"}});
        let mut chapters = Vec::new();
        for key in ["root", "a", "b", "c"] {
            let status = if matches!(key, "a" | "b") {
                "verified"
            } else {
                "changes-requested"
            };
            chapters.push(json!({"node":key,"digest":key,"status":status,"receipts":[]}));
            view["nodePins"][key] = json!({"reviewDigest":key});
        }
        let mut ready: Vec<_> = (0..300)
            .map(|i| {
                let state = match i {
                    0..80 => "proved",
                    80..120 => "disproved",
                    120..290 => "unproved",
                    _ => "unknown",
                };
                json!({"problemId":i.to_string(),"status":state})
            })
            .collect();
        ready.push(ready[0].clone());
        let mut root = json!({"status":"changes-requested","chapters":chapters,"ready":ready,"owner":"private"});
        let detail = render(&root, &view, "root", &selection()).unwrap();
        assert_eq!(
            detail["metrics"],
            json!({"coverage":{"checked":8,"total":12,"missing":[[9,12]]},
            "points":{"verified":620,"total":850},"problems":{"proved":80,"disproved":40,"unproved":170,"unknown":10}})
        );
        assert!(!detail.to_string().contains("private"));
        root["chapters"][3]["status"] = json!("verified");
        let filled = render(&root, &view, "root", &selection()).unwrap();
        assert_eq!(filled["metrics"]["coverage"]["checked"], 12);
        assert_eq!(filled["rootStatus"], "changes-requested");
        root["chapters"][2]["digest"] = json!("changed");
        assert!(render(&root, &view, "root", &selection()).is_err());
    }

    #[test]
    fn a_fixed_location_can_open_its_page_without_disclosing_hidden_receipts() {
        let root = json!({"status":"completed","ready":[{"problemId":"ready-id","status":"proved"}],
            "chapters":[{"node":"root","status":"completed","digest":"root",
                "receipts":[{"locator":"item-0","problemId":"private"},{"locator":"item-20","problemId":"ready-id"}]}]});
        let mut view = json!({"nodes":[{"key":"root","children":[]}],
            "nodePins":{"root":{"reviewDigest":"root"}},"pointPins":{"root":{"count":21}},
            "points":[],"relations":{"byKey":{}}});
        for i in 0..21 {
            let key = format!("item-{i}");
            view["points"]
                .as_array_mut()
                .unwrap()
                .push(json!({"key":key,"locator":key,"problemId":"private","proposal":"private"}));
            view["relations"]["byKey"][&key] =
                json!({"derive":[],"cite":[],"usedBy":[],"citedBy":[],"pending":false});
        }
        let first = render(&root, &view, "root", &selection()).unwrap();
        assert_eq!(first["nextCursor"], 20);
        assert_eq!(first["points"].as_array().unwrap().len(), 20);
        assert!(!first.to_string().contains("private"));
        let mut page = selection();
        page.after = Some(20);
        let last = render(&root, &view, "root", &page).unwrap();
        assert!(last["nextCursor"].is_null());
        assert_eq!(last["points"][0]["problemId"], "ready-id");
        assert_eq!(first["metrics"], last["metrics"]);
        assert!(last["metrics"]["coverage"]["total"].is_null());
        let mut by_key = selection();
        by_key.point = Some("item-20".into());
        assert_eq!(render(&root, &view, "root", &by_key).unwrap(), last);
        let mut pending = selection();
        pending.pending = Some(true);
        let empty = render(&root, &view, "root", &pending).unwrap();
        assert_eq!(empty["points"], json!([]));
        assert_eq!(empty["metrics"], last["metrics"]);
    }
}
