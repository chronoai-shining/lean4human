//! Paper A2/D1. Both routes use the same database, canonical IDs and HTTP client.
//! Run the ignored paper_quality tests with TEST_MONGODB_URI. WORKS_BATCHES=3
//! selects the full #1505 matrix. Only set PAPER_QUALITY_BASELINE=1 against
//! the pre-extension build, where both new routes must return 404.
use super::*;
use futures_util::{future::join_all, TryStreamExt};
use std::time::{Duration, Instant};

const WORKS: &str = "/api/v1/paper-works";
const DISCOVERY: &str = "/api/v1/paper-discovery";
const SUPPLEMENTS: &str = "/api/v1/account/paper-supplements";

// A baseline build has neither extension route. Never silently downgrade a failed comparison.
fn baseline() -> bool {
    match std::env::var_os("PAPER_QUALITY_BASELINE") {
        None => false,
        Some(v) if v == "1" => true,
        _ => panic!("PAPER_QUALITY_BASELINE must be 1 or unset"),
    }
}

fn work_id(i: usize) -> String {
    crate::auth::sha256(&format!("doi:10.1234/distinct{i}"))
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn paper_discovery_supplement_options_cover_every_search_page() {
    let (app, _server) = fixture_on(mongo_settings()).await;
    let paper = create(&app, "author", 'b').await;
    let mut input = supplement(&paper);
    input["metadata"] =
        json!({"title":"Geometry","categories":["math.NT"],"authors":[{"name":"Éva"}]});
    let saved = expect(
        &app,
        M::POST,
        SUPPLEMENTS,
        &agent("author"),
        input.clone(),
        200,
    )
    .await;
    seed(&app, 0, 220).await;
    let headers = HeaderMap::new();
    crate::papers::discovery::prepare_search(&app)
        .await
        .unwrap();
    let query = format!("{DISCOVERY}?q=Geometry&facet=category");
    let mut page = expect(&app, M::GET, &query, &headers, Value::Null, 200).await;
    let mut ids = Vec::new();
    for n in 0..2 {
        assert_eq!(page["total"], 23);
        assert!(page["facets"]["category"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["key"] == "math.NT" && v["count"] == 1));
        ids.extend(
            page["works"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| w["id"].as_str().unwrap().to_owned()),
        );
        if n == 0 {
            let next = format!("{query}&cursor={}", page["nextCursor"].as_str().unwrap());
            page = expect(&app, M::GET, &next, &headers, Value::Null, 200).await;
        }
    }
    let mut expected: Vec<_> = (0..220).step_by(10).map(work_id).collect();
    expected.push(saved["workId"].as_str().unwrap().to_owned());
    expected.sort();
    assert_eq!(ids, expected);
    let author = format!("{DISCOVERY}?q=E%CC%81va&facet=category");
    assert_eq!(
        expect(&app, M::GET, &author, &headers, Value::Null, 200).await["total"],
        1
    );
    input["requestId"] = json!(uuid::Uuid::new_v4().to_string());
    input["expectedVersion"] = json!(1);
    input["withdraw"] = json!(true);
    input.as_object_mut().unwrap().remove("metadata");
    expect(&app, M::POST, SUPPLEMENTS, &agent("author"), input, 200).await;
    let current = expect(&app, M::GET, &query, &headers, Value::Null, 200).await;
    assert_eq!(current["total"], 22);
    assert_eq!(current["facets"]["category"]["options"], json!([]));
    app.store.db.drop().await.unwrap();
}

// Keep the #1505 DOI distribution. Compute expectations independently of the source writer.
async fn seed(app: &App, start: usize, rows: usize) {
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    for begin in (start..rows).step_by(500) {
        problems
            .insert_many((begin..rows.min(begin + 500)).map(|i| {
                let label = if i % 10 == 0 { "Geometry" } else { "Algebra" };
                let mut row = doc! {
                    "problemId":format!("L4H-20261211-145831-{i:06X}-DistinctArticle"),
                    "stage":"ready","title":"Question","revision":1,
                    "publicEvidence":{"status":"unproved","version":1_i64},
                    "tags":[{"category":"source","key":"research-paper"}],
                    "references":[{"role":"open-as-of","citation":format!("{label} {i}"),
                        "url":format!("https://doi.org/10.1234/distinct{i}")}]
                };
                crate::papers::work_sources::write_problem_sources(&mut row);
                row
            }))
            .await
            .unwrap();
    }
}

struct Page<'a> {
    url: Url,
    expected: &'a [String],
    offset: usize,
}

impl Page<'_> {
    async fn read(
        &self,
        client: &reqwest::Client,
    ) -> std::result::Result<(u128, usize, Option<String>), String> {
        let start = Instant::now();
        let response = client
            .get(self.url.clone())
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(|e| e.to_string())?;
        let elapsed = start.elapsed().as_micros();
        if status != StatusCode::OK {
            return Err(format!("{status} {bytes:?}"));
        }
        let body: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let end = self.expected.len().min(self.offset + 20);
        let cursor = body["nextCursor"].as_str().map(str::to_owned);
        let valid_cursor = if end == self.expected.len() {
            body.get("nextCursor") == Some(&Value::Null)
        } else if self
            .url
            .query_pairs()
            .any(|(key, _)| key == "problemStatus")
        {
            // Filtered pages bind their opaque cursor to the selected conditions.
            cursor.as_deref().is_some_and(|c| !c.is_empty())
        } else {
            cursor.as_ref() == Some(&self.expected[end - 1])
        };
        let rows = body["works"].as_array().ok_or("missing works")?;
        if body["total"] != self.expected.len()
            || (self.url.path() == DISCOVERY
                && rows.iter().any(|row| {
                    row["metadata"] != json!({}) || row.get("metadataSource") != Some(&Value::Null)
                }))
            || (self
                .url
                .query_pairs()
                .any(|(key, value)| key == "facet" && value == "problemSubject")
                && !body["facets"]["problemSubject"]["options"].is_array())
            || (self
                .url
                .query_pairs()
                .any(|(key, value)| key == "facet" && value == "category")
                && !body["facets"]["category"]["options"].is_array())
            || !valid_cursor
            || rows.len() != end - self.offset
            || rows
                .iter()
                .zip(&self.expected[self.offset..end])
                .any(|(row, id)| row["id"] != *id || row["problemCounts"]["unproved"] != 1)
        {
            return Err(format!("wrong total, order, counts or cursor: {body}"));
        }
        Ok((elapsed, bytes.len(), cursor))
    }

    async fn profile(
        &self,
        client: &reqwest::Client,
        db: &mongodb::Database,
        rows: usize,
    ) -> std::result::Result<(), String> {
        let (result, reads) = profiled(db, self.read(client)).await;
        println!(
            "paper_plan {}",
            json!({"rows":rows,"url":self.url.as_str(),"reads":reads})
        );
        result?;
        if reads.is_empty() {
            return Err(format!("no database reads observed for {}", self.url));
        }
        Ok(())
    }
}

async fn profiled<T>(
    db: &mongodb::Database,
    read: impl std::future::Future<Output = T>,
) -> (T, Vec<Document>) {
    // Only this fixture owns the database. Include all reads, not just the old $facet.
    let profile = db.collection::<Document>("system.profile");
    profile.drop().await.unwrap();
    db.run_command(doc! {"profile":2,"filter":{"$or":[
        {"command.aggregate":{"$exists":true}},{"command.find":{"$exists":true}},
        {"command.getMore":{"$exists":true}},{"command.count":{"$exists":true}},
        {"command.distinct":{"$exists":true}}
    ]}})
    .await
    .unwrap();
    let result = read.await;
    db.run_command(doc! {"profile":0}).await.unwrap();
    let reads: Vec<Document> = profile
        .find(doc! {})
        .projection(doc! {
            "ns":1,"op":1,"keysExamined":1,"docsExamined":1,"planSummary":1,
            "hasSortStage":1,"usedDisk":1,"millis":1
        })
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    (result, reads)
}

const SEARCH_INDEXES: [(&str, &str); 3] = [
    ("proofProblems", "paper_reference_text_v1"),
    ("papers", "paper_source_text_v1"),
    ("paperWorkIdentities", "paper_supplement_search_v1"),
];

async fn index_accesses(db: &mongodb::Database) -> [i64; 3] {
    let mut accesses = [0; 3];
    for (i, (collection, name)) in SEARCH_INDEXES.iter().enumerate() {
        let row = db
            .collection::<Document>(collection)
            .aggregate([doc! {"$indexStats":{}}, doc! {"$match":{"name":*name}}])
            .await
            .unwrap()
            .try_next()
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("missing {collection}.{name}"));
        accesses[i] = row
            .get_document("accesses")
            .unwrap()
            .get_i64("ops")
            .unwrap();
    }
    accesses
}

fn no_scan(query: &str, reads: &[Document]) {
    for row in reads {
        let plan = row.get_str("planSummary").unwrap_or_default();
        assert!(!plan.contains("COLLSCAN"), "{query}: {row}");
        // An unrelated IXSCAN on stage still reads all 350 ready references.
        let examined = row
            .get("docsExamined")
            .and_then(|v| v.as_i64().or_else(|| v.as_i32().map(i64::from)));
        assert!(examined.is_none_or(|n| n < 350), "{query}: {row}");
    }
}

#[tokio::test]
#[ignore = "requires isolated TEST_MONGODB_URI with profiling"]
async fn discovery_text_index_plans() {
    let (app, _server) = fixture().await;
    app.store.initialize_catalog_indexes().await.unwrap();
    seed(&app, 0, 350).await;
    let paper = create(&app, "owner", 'b').await;
    let mut input = supplement(&paper);
    input["metadata"] = json!({"title":"Gnomon","abstract":"Heliotrope","authors":[{"name":"Emmy Noether","orcid":"0000-0002-1825-0097"}],"categories":["math.NT"]});
    let receipt = expect(&app, M::POST, SUPPLEMENTS, &agent("owner"), input, 200).await;
    let linked = receipt["workId"].as_str().unwrap().to_owned();
    let direct = work_id(120);
    let db = &app.store.db;
    let h = HeaderMap::new();
    let old = expect(&app, M::GET, WORKS, &h, Value::Null, 200).await;
    crate::papers::discovery::prepare_search(&app)
        .await
        .unwrap();
    for (query, expected) in [
        ("q=Geometry%20120", &direct),
        ("title=Geometry%20120", &direct),
        ("q=10.1234%2Fdistinct120", &direct),
        ("q=Geometry%20120&problemStatus=unproved", &direct),
        ("title=Gnomon", &linked),
        ("title=Example", &linked),
        ("author=Noether", &linked),
        ("authorId=0000-0002-1825-0097", &linked),
        ("abstract=Heliotrope", &linked),
        ("title=Gnomon&author=Noether&category=math.NT", &linked),
    ] {
        let url = format!("{DISCOVERY}?locale=zh&{query}");
        let before = index_accesses(db).await;
        let ((status, _, page), reads) =
            profiled(db, call(&app, M::GET, &url, h.clone(), Value::Null)).await;
        let after = index_accesses(db).await;
        let delta = std::array::from_fn::<_, 3, _>(|i| after[i] - before[i]);
        println!(
            "paper_index {}",
            json!({"query":query,"status":status.as_u16(),"total":page["total"],"reads":reads,"index_ops":delta})
        );
        assert_eq!(status, 200, "{query}: {page}");
        assert_eq!(page["total"], 1, "{query}: {page}");
        assert_eq!(page["works"][0]["id"], expected.as_str(), "{query}");
        assert!(!reads.is_empty(), "{query}");
        no_scan(query, &reads);
        assert!(delta[2] > 0, "{query}: {delta:?}");
        if query.starts_with("q=") || query.starts_with("title=") {
            assert!(delta[0] > 0 && delta[1] > 0, "{query}: {delta:?}");
        }
    }
    let url = format!("{DISCOVERY}?title=Geometry%20120");
    for (collection, name) in SEARCH_INDEXES {
        db.collection::<Document>(collection)
            .drop_index(name)
            .await
            .unwrap();
        let ((status, _, error), reads) =
            profiled(db, call(&app, M::GET, &url, h.clone(), Value::Null)).await;
        assert_eq!(status, 503, "{name}: {error}");
        let code = if collection == "paperWorkIdentities" {
            "paper_supplement_index_unavailable"
        } else {
            "paper_search_index_unavailable"
        };
        assert_eq!(error["error"], code, "{name}");
        no_scan(name, &reads);
        assert_eq!(expect(&app, M::GET, WORKS, &h, Value::Null, 200).await, old);
        crate::papers::discovery::prepare_search(&app)
            .await
            .unwrap();
        let recovered = expect(&app, M::GET, &url, &h, Value::Null, 200).await;
        assert_eq!(recovered["works"][0]["id"], direct);
    }
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated TEST_MONGODB_URI with profiling"]
async fn directory_cost_and_visibility() {
    let full = std::env::var("WORKS_BATCHES").ok();
    let batches = full.as_ref().map_or(1, |v| v.parse::<usize>().unwrap());
    assert!((1..=100).contains(&batches));
    let (env, db) = mongo_fixture().await;
    let app = Application::new(defaults(), &env).await.unwrap();
    app.store.initialize_catalog_indexes().await.unwrap();
    let server = MockServer::start(crate::router(app.clone()).await.unwrap()).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let old_only = baseline();
    if !old_only {
        crate::papers::discovery::prepare_search(&app)
            .await
            .unwrap();
    }
    if old_only {
        assert_eq!(
            client
                .get(server.url.join(DISCOVERY).unwrap())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    let mut window = DateTime::now();
    let mut ids = Vec::new();
    let mut failures = Vec::new();
    for rows in [350, 2500, 5000, 10000] {
        if rows > 350 && full.is_none() {
            break;
        }
        seed(&app, ids.len(), rows).await;
        ids.extend((ids.len()..rows).map(work_id));
        ids.sort_unstable();
        let mut search: Vec<_> = (0..rows).step_by(10).map(work_id).collect();
        search.sort_unstable();
        let exact = [work_id(0)];
        let mut cases = vec![("default", 4)];
        if rows >= 5000 {
            cases.push(("default", 8));
        }
        if rows == 5000 {
            cases.push(("refresh", 8));
        }
        if rows == 10000 {
            cases.push(("default", 16));
        }
        if rows == 10000 || full.is_none() {
            let width = if rows == 10000 { 8 } else { 1 };
            cases.extend(
                [
                    "search",
                    "page-search",
                    "last",
                    "exact",
                    "empty",
                    "filters",
                    "facet",
                ]
                .map(|name| (name, width)),
            );
        }
        for (case, concurrency) in cases {
            let (query, expected, offset) = match case {
                "search" => ("&q=Geometry", search.as_slice(), 0),
                "page-search" => ("&q=Geometry&facet=category", search.as_slice(), 0),
                "last" => ("", ids.as_slice(), rows - 20),
                "exact" => ("&q=10.1234%2Fdistinct0", exact.as_slice(), 0),
                "empty" => ("&q=AbsentArticle", &[][..], 0),
                "filters" => ("&source=doi&problemStatus=unproved", ids.as_slice(), 0),
                "facet" => (
                    "&problemStatus=unproved&facet=problemSubject",
                    ids.as_slice(),
                    0,
                ),
                _ => ("", ids.as_slice(), 0),
            };
            for path in [WORKS, DISCOVERY] {
                if (old_only && path == DISCOVERY)
                    || (path == WORKS && matches!(case, "filters" | "facet" | "page-search"))
                {
                    continue;
                }
                let mut url = server
                    .url
                    .join(&format!("{path}?locale=zh{query}"))
                    .unwrap();
                if offset > 0 {
                    url.query_pairs_mut()
                        .append_pair("cursor", &ids[offset - 1]);
                }
                let page = Page {
                    url,
                    expected,
                    offset,
                };
                match page.read(&client).await {
                    Ok((_, _, Some(cursor))) if matches!(case, "filters" | "facet") => {
                        let mut url = page.url.clone();
                        url.query_pairs_mut().append_pair("cursor", &cursor);
                        let next = Page {
                            url,
                            expected,
                            offset: 20,
                        };
                        if let Err(e) = next.read(&client).await {
                            failures.push(format!("{rows} {case} {path} page 2: {e}"));
                        }
                    }
                    Err(e) => failures.push(format!("{rows} {case} {path} warmup: {e}")),
                    _ => {}
                }
                let mut times = Vec::new();
                let mut sizes = Vec::new();
                let mut errors = Vec::new();
                let mut refresh_us = Vec::new();
                let start = DateTime::now().timestamp_millis();
                for _ in 0..batches {
                    let group = join_all((0..concurrency).map(|_| page.read(&client)));
                    let samples = if case == "refresh" {
                        window = next_snapshot_window(window);
                        let refresh = async {
                            let tick = Instant::now();
                            let (ledger, board) = tokio::join!(
                                app.catalog_overview.refresh(window),
                                app.leaderboard.ask(snapshots::RefreshAt(window)).send()
                            );
                            ledger.unwrap();
                            board.unwrap();
                            refresh_us.push(tick.elapsed().as_micros());
                        };
                        tokio::join!(group, refresh).0
                    } else {
                        group.await
                    };
                    for sample in samples {
                        match sample {
                            Ok((us, bytes, _)) => {
                                times.push(us);
                                sizes.push(bytes);
                            }
                            Err(e) => errors.push(e),
                        }
                    }
                }
                let n = times.len() + errors.len();
                times.sort_unstable();
                let quantile =
                    |q: usize| times.get((q * times.len()).div_ceil(100).saturating_sub(1));
                println!(
                    "paper_sample {}",
                    json!({"rows":rows,"url":page.url.as_str(),"case":case,
                    "start_ms":start,"end_ms":DateTime::now().timestamp_millis(),"concurrency":concurrency,
                    "n":n,"total":expected.len(),"errors":errors.len(),"error_rate":errors.len() as f64/n as f64,
                    "p50_us":quantile(50),"p95_us":quantile(95),"times_us":times,"bytes":sizes,"refresh_us":refresh_us})
                );
                if let Some(e) = errors.first() {
                    failures.push(format!(
                        "{rows} {case} {path} concurrency {concurrency}: {e}"
                    ));
                }
                if case != "refresh" && (case != "default" || concurrency == 4) {
                    if let Err(e) = page.profile(&client, &db, rows).await {
                        failures.push(format!("{rows} {case} {path} profile: {e}"));
                    }
                }
            }
        }
    }
    drop(server);
    db.drop().await.unwrap();
    app.store.db.client().clone().shutdown().await;
    db.client().clone().shutdown().await;
    assert!(failures.is_empty(), "{failures:?}");
}

// R43. Set WORKS_100K=1 for one independent Release run. Keep shared CI small.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires isolated TEST_MONGODB_URI with profiling"]
async fn directory_tail_contention() {
    use mongodb::event::{cmap::CmapEvent, EventHandler};
    use std::sync::{Arc, Mutex};

    let full = std::env::var("WORKS_100K").as_deref() == Ok("1");
    let (env, db) = mongo_fixture().await;
    let mut app = Application::new(defaults(), &env).await.unwrap();
    // Observe terminal checkout events on the directory's real read pool.
    let waits = Arc::new(Mutex::new(Vec::new()));
    let observed = waits.clone();
    let mut options = crate::store::client_options(&env).await.unwrap();
    options.cmap_event_handler = Some(EventHandler::callback(move |event| {
        if let CmapEvent::ConnectionCheckedOut(event) = event {
            observed.lock().unwrap().push(event.duration.as_micros());
        }
    }));
    let mut store = crate::store::Store::new(&env).await.unwrap();
    store.db = mongodb::Client::with_options(options)
        .unwrap()
        .database(db.name());
    Arc::get_mut(&mut app).unwrap().store = Arc::new(store);
    app.store.initialize_catalog_indexes().await.unwrap();
    let server = MockServer::start(crate::router(app.clone()).await.unwrap()).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(80))
        .build()
        .unwrap();
    let mut ids = Vec::new();
    let mut failures = Vec::new();
    for rows in if full { [50_000, 100_000] } else { [40, 60] } {
        seed(&app, ids.len(), rows).await;
        ids.extend((ids.len()..rows).map(work_id));
        ids.sort_unstable();
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        if rows == 100_000 {
            assert_eq!(
                ids[rows - 21],
                "zzAghsGknshRgF_IE29zZn9XYt_F5-IL2Epjb0oI_xQ"
            );
        }
        let page = |path: &str, offset: usize| {
            let mut url = server.url.join(&format!("{path}?locale=zh")).unwrap();
            if offset > 0 {
                url.query_pairs_mut()
                    .append_pair("cursor", &ids[offset - 1]);
            }
            Page {
                url,
                expected: &ids,
                offset,
            }
        };
        for path in [WORKS, DISCOVERY] {
            let home = page(path, 0);
            if full && path == WORKS && rows == 100_000 {
                let dictionary = db.collection::<Document>("paperWorkOrder");
                dictionary.drop().await.unwrap();
                let (result, reads) = profiled(&db, home.read(&client)).await;
                let elapsed = result.unwrap().0;
                let keys = dictionary.count_documents(doc! {}).await.unwrap();
                assert_eq!(keys, rows as u64);
                println!(
                    "paper_cold {}",
                    json!({"rows":rows,"elapsed_us":elapsed,"index_keys":keys,"reads":reads})
                );
            } else {
                home.read(&client).await.unwrap();
            }
        }
        if rows == 50_000 || rows == 40 {
            continue;
        }
        for offset in [rows - 20, 0] {
            for &width in if full { &[8, 16, 32][..] } else { &[2][..] } {
                for path in [DISCOVERY, WORKS] {
                    let page = page(path, offset);
                    waits.lock().unwrap().clear();
                    let results = join_all((0..width).map(|_| page.read(&client))).await;
                    let mut pool = std::mem::take(&mut *waits.lock().unwrap());
                    pool.sort_unstable();
                    let mut times = Vec::new();
                    for result in results {
                        match result {
                            Ok((us, _, _)) => times.push(us),
                            Err(e) => failures.push(format!("{path} {offset} {width}: {e}")),
                        }
                    }
                    times.sort_unstable();
                    let q = |v: &[u128], p: usize| {
                        v.get((v.len() * p).div_ceil(100).saturating_sub(1))
                            .copied()
                    };
                    println!(
                        "paper_tail {}",
                        json!({"path":path,"offset":offset,"rows":rows,"n":width,
                        "errors":width-times.len(),"p50_us":q(&times,50),"p95_us":q(&times,95),
                        "times_us":times,"checkouts":pool.len(),"pool_p50_us":q(&pool,50),"pool_p95_us":q(&pool,95),"pool_us":pool})
                    );
                }
            }
            for path in [DISCOVERY, WORKS] {
                let p = page(path, offset);
                p.profile(&client, &db, rows).await.unwrap();
                let profile = db.collection::<Document>("system.profile");
                let order = profile
                    .find_one(doc! {"command.find":"paperWorkOrder"})
                    .await
                    .unwrap()
                    .unwrap();
                let cmd = order.get_document("command").unwrap();
                let mut find = doc! {"find":"paperWorkOrder"};
                for key in ["filter", "hint", "sort", "projection", "limit"] {
                    find.insert(key, cmd.get(key).unwrap().clone());
                }
                let plan = db
                    .run_command(doc! {"explain":find,"verbosity":"executionStats"})
                    .await
                    .unwrap();
                let winning = plan
                    .get_document("queryPlanner")
                    .unwrap()
                    .get_document("winningPlan")
                    .unwrap();
                let rendered = serde_json::to_string(winning).unwrap();
                assert!(rendered.contains("\"indexName\":\"_id_\""), "{rendered}");
                assert!(!rendered.contains("\"stage\":\"SORT\""), "{rendered}");
                println!(
                    "paper_order {}",
                    json!({"path":path,"offset":offset,"plan":plan})
                );
                if full {
                    let filter = doc! {
                        "command.aggregate":"proofProblems",
                        "command.pipeline.$facet":{"$exists":true}
                    };
                    let command = profile.find_one(filter).await.unwrap().unwrap();
                    let pipeline = command
                        .get_document("command")
                        .unwrap()
                        .get_array("pipeline")
                        .unwrap();
                    let explain = doc! {
                        "explain":{"aggregate":"proofProblems","pipeline":pipeline.clone(),"cursor":{}},
                        "verbosity":"executionStats"
                    };
                    let plan = db.run_command(explain).await.unwrap();
                    println!(
                        "tail_plan {}",
                        json!({"path":path,"offset":offset,"plan":plan})
                    );
                }
            }
        }
    }
    drop(server);
    db.drop().await.unwrap();
    app.store.db.client().clone().shutdown().await;
    db.client().clone().shutdown().await;
    assert!(failures.is_empty(), "{failures:?}");
}

#[tokio::test]
#[ignore = "requires isolated TEST_MONGODB_URI"]
async fn directory_index_recovers_without_republishing_hidden_works() {
    let (app, _server) = fixture_on(mongo_settings()).await;
    seed(&app, 0, 45).await;
    let order = app.store.durable_collection("paperWorkOrder");
    let paths = [WORKS, DISCOVERY];
    let headers = HeaderMap::new();
    let read = |path| expect(&app, M::GET, path, &headers, Value::Null, 200);
    let initial = join_all(paths.map(read)).await;
    assert_eq!(order.count_documents(doc! {}).await.unwrap(), 45);
    let dates = order.distinct("createdAt", doc! {}).await.unwrap();
    assert!(dates.len() > 1);
    let indexes: Vec<_> = order
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!(indexes.iter().any(|idx| idx.keys == doc! {"createdAt":1}
        && idx.options.as_ref().unwrap().expire_after == Some(Duration::from_secs(86400))));
    order.drop().await.unwrap();
    assert_eq!(join_all(paths.map(read)).await, initial);
    assert_eq!(order.count_documents(doc! {}).await.unwrap(), 45);
    let hidden = initial[0]["works"][0]["id"].as_str().unwrap();
    app.store
        .durable_collection("proofProblems")
        .update_one(
            doc! {"workSources.id":hidden},
            doc! {"$set":{"stage":"draft"}},
        )
        .await
        .unwrap();
    let visible = join_all(paths.map(read)).await;
    let mut ids = (0..45).map(work_id).collect::<Vec<_>>();
    ids.sort_unstable();
    for body in visible {
        assert_eq!(body["total"], 44);
        assert_eq!(body["works"][0]["id"], initial[0]["works"][1]["id"]);
        assert_eq!(body["nextCursor"], ids[20]);
    }
    app.store.db.drop().await.unwrap();
}

async fn original(app: &App, draft: &Value) -> Value {
    let mut invalid = draft.clone();
    invalid["sourceSha256"] = json!("invalid");
    let error = expect(app, M::POST, PAPERS, &agent("author"), invalid, 400).await;
    assert_eq!(error["path"], "/sourceSha256");
    let receipt = expect(app, M::POST, PAPERS, &agent("author"), draft.clone(), 200).await;
    let review = claim(app, "reviewer").await;
    assert_eq!(review["paper"]["id"], receipt["id"]);
    let list = expect(app, M::GET, WORKS, &HeaderMap::new(), Value::Null, 200).await;
    let balance = personal_balance(app, "reviewer").await;
    json!({"error":error,"receipt":receipt,"review":review,"list":list,"balance":balance})
}

fn supplement(round: &Value) -> Value {
    json!({"requestId":uuid::Uuid::new_v4().to_string(),"expectedVersion":0,
        "roundId":round["id"],"sourceSha256":round["sourceSha256"],
        "metadata":{"title":"Additional title","doi":"10.1234/test"}})
}

async fn stored_rounds(app: &App) -> Vec<Document> {
    app.store
        .durable_collection("papers")
        .find(doc! {})
        .sort(doc! {"_id":1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires isolated TEST_MONGODB_URI"]
async fn original_receipts_survive_supplement_failure() {
    let (app, _server) = fixture().await;
    let draft = inventory('a');
    let before = original(&app, &draft).await;
    assert_eq!(before["list"]["total"], 1);
    let frozen = stored_rounds(&app).await;
    let request = supplement(&before["receipt"]);
    // A conflicting non-unique index fails lazy DOI registration in this fixture only.
    app.store
        .db
        .run_command(doc! {"createIndexes":"paperWorkIdentities",
        "indexes":[{"key":{"doi":1},"name":"doi_1"}]})
        .await
        .unwrap();
    let (status, _, body) =
        call(&app, M::POST, SUPPLEMENTS, agent("author"), request.clone()).await;
    assert_eq!(stored_rounds(&app).await, frozen);
    if baseline() {
        assert_eq!(status, StatusCode::NOT_FOUND);
    } else {
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body, json!({"error":"database_unavailable"}));
        let lookup = format!(
            "{SUPPLEMENTS}?requestId={}",
            request["requestId"].as_str().unwrap()
        );
        expect(&app, M::GET, &lookup, &agent("author"), Value::Null, 404).await;
    }
    assert_eq!(original(&app, &draft).await, before);
    let report = ballot(&before["review"]);
    expect(&app, M::POST, CAST, &agent("another"), report.clone(), 409).await;
    expect(&app, M::POST, CAST, &agent("reviewer"), report, 200).await;
    if !baseline() {
        let reviewed = stored_rounds(&app).await;
        let identities = app.store.durable_collection("paperWorkIdentities");
        assert_eq!(identities.count_documents(doc! {}).await.unwrap(), 0);
        identities.drop_index("doi_1").await.unwrap();
        let recovered = expect(
            &app,
            M::POST,
            SUPPLEMENTS,
            &agent("author"),
            request.clone(),
            200,
        )
        .await;
        assert_eq!(recovered["requestId"], request["requestId"]);
        assert_eq!(recovered["version"], 1);
        assert_eq!(recovered["doiRegistered"], true);
        assert_eq!(stored_rounds(&app).await, reviewed);
    }
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires isolated TEST_MONGODB_URI"]
async fn lost_supplement_reply_and_doi_conflict_leave_the_original_intact() {
    let (app, _server) = fixture().await;
    let draft = inventory('a');
    let first = original(&app, &draft).await;
    let mut second = inventory('b');
    second["paperIdentity"] = json!("https://paper.example/another");
    second["sourceUrl"] = json!("https://paper.example/another/v1.pdf");
    let other = expect(&app, M::POST, PAPERS, &agent("other"), second, 200).await;
    let before = original(&app, &draft).await;
    assert_eq!(before["list"]["total"], 2);
    assert_eq!(first["review"], before["review"]);
    let request = supplement(&before["receipt"]);
    let frozen = stored_rounds(&app).await;
    // Hold delivery after the real handler has returned. The client loses the
    // reply and can only recover by request ID, independently of the original.
    let response = call(&app, M::POST, SUPPLEMENTS, agent("author"), request.clone()).await;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    assert!(tokio::time::timeout(Duration::ZERO, receiver)
        .await
        .is_err());
    let (status, _, reply) = sender
        .send(response)
        .expect_err("late reply reached client");
    assert_eq!(stored_rounds(&app).await, frozen);
    if baseline() {
        assert_eq!(status, StatusCode::NOT_FOUND);
    } else {
        assert_eq!(status, StatusCode::OK, "{reply}");
        let path = format!(
            "{SUPPLEMENTS}?requestId={}",
            request["requestId"].as_str().unwrap()
        );
        expect(&app, M::GET, &path, &agent("other"), Value::Null, 404).await;
        assert_eq!(
            expect(&app, M::GET, &path, &agent("author"), Value::Null, 200).await,
            reply
        );
        let conflict = expect(
            &app,
            M::POST,
            SUPPLEMENTS,
            &agent("other"),
            supplement(&other),
            409,
        )
        .await;
        assert_eq!(conflict, json!({"error":"doi_in_use"}));
        assert_eq!(stored_rounds(&app).await, frozen);
    }
    assert_eq!(original(&app, &draft).await, before);
    // A supplement cannot keep its sole public source visible after withdrawal.
    let withdraw = format!(
        "{PAPERS}/{}/withdraw",
        before["receipt"]["id"].as_str().unwrap()
    );
    expect(&app, M::POST, &withdraw, &agent("author"), Value::Null, 200).await;
    for path in [WORKS, DISCOVERY] {
        if baseline() && path == DISCOVERY {
            continue;
        }
        let list = expect(&app, M::GET, path, &HeaderMap::new(), Value::Null, 200).await;
        assert_eq!(list["total"], 1);
        assert_eq!(list["works"].as_array().unwrap().len(), 1);
        assert_ne!(list["works"][0]["id"], first["list"]["works"][0]["id"]);
        assert_eq!(
            list["works"][0]["id"],
            crate::auth::sha256("https://paper.example/another")
        );
    }
    app.store.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires isolated TEST_MONGODB_URI"]
async fn doi_search_keeps_primary_related_and_citing_works_separate() {
    let (app, _server) = fixture().await;
    if !baseline() {
        crate::papers::discovery::prepare_search(&app)
            .await
            .unwrap();
    }
    seed(&app, 0, 1).await;
    let linked = create(&app, "author", 'a').await;
    let mut draft = inventory('b');
    draft["paperIdentity"] = json!("https://paper.example/citing");
    draft["sourceUrl"] = json!("https://paper.example/citing/v1.pdf");
    let citing = expect(&app, M::POST, PAPERS, &agent("reader"), draft, 200).await;
    let frozen = stored_rounds(&app).await;
    let anon = HeaderMap::new();
    let old = format!("{WORKS}?q=10.1234%2Fdistinct0");
    let direct = expect(&app, M::GET, &old, &anon, Value::Null, 200).await;
    assert_eq!(direct["total"], 1);
    assert_eq!(direct["works"][0]["id"], work_id(0));
    let mut registration = supplement(&linked);
    registration["metadata"]["doi"] = json!("https://doi.org/10.1234/DISTINCT0");
    let mut reference = supplement(&citing);
    // A request ID belongs to one account. Reuse it deliberately on another.
    reference["requestId"] = registration["requestId"].clone();
    reference["metadata"] = json!({"references":[{"citation":"See also 10.1234/distinct0"}]});
    let path = format!(
        "{SUPPLEMENTS}?requestId={}",
        registration["requestId"].as_str().unwrap()
    );
    let status = if baseline() { 404 } else { 200 };
    for (who, request) in [("author", registration), ("reader", reference)] {
        let receipt = expect(
            &app,
            M::POST,
            SUPPLEMENTS,
            &agent(who),
            request.clone(),
            status,
        )
        .await;
        if !baseline() {
            assert_eq!(receipt["roundId"], request["roundId"]);
            assert_eq!(receipt["doiRegistered"], who == "author");
        }
    }
    assert_eq!(stored_rounds(&app).await, frozen);
    assert_eq!(
        expect(&app, M::GET, &old, &anon, Value::Null, 200).await,
        direct
    );
    if !baseline() {
        for (who, round) in [("author", &linked), ("reader", &citing)] {
            let receipt = expect(&app, M::GET, &path, &agent(who), Value::Null, 200).await;
            assert_eq!(receipt["roundId"], round["id"]);
        }
        let related = crate::auth::sha256("https://paper.example/work");
        let citation = crate::auth::sha256("https://paper.example/citing");
        for query in [
            "10.1234%2Fdistinct0",
            "https%3A%2F%2Fdoi.org%2F10.1234%2FDISTINCT0",
        ] {
            let url = format!("{DISCOVERY}?q={query}");
            let page = expect(&app, M::GET, &url, &anon, Value::Null, 200).await;
            assert_eq!(page["total"], 3, "{page}");
            let rows = page["works"].as_array().unwrap();
            let matches: Vec<_> = rows
                .iter()
                .map(|r| json!([r["id"], r["matchKind"]]))
                .collect();
            assert_eq!(
                matches,
                vec![
                    json!([work_id(0), "primary"]),
                    json!([related, "related"]),
                    json!([citation, "citation"])
                ]
            );
            assert_eq!(rows[1]["metadataSource"]["roundId"], linked["id"]);
            assert_eq!(rows[2]["metadataSource"]["roundId"], citing["id"]);
            assert!(rows[2]["metadata"].get("doi").is_none());
        }
    }
    app.store.db.drop().await.unwrap();
}

// One indexed base key can yield provisional IDs on both sides of a cursor.
// Compare against the full search aggregation, which matches this entire fixture.
#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn unfiltered_works_page_keeps_only_selected_keys_and_current_visibility() {
    let (app, _server) = fixture_on(mongo_settings()).await;
    let problems = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .unwrap();
    let mut docs = Vec::new();
    for i in 0..23 {
        let mut row = doc! {
            "problemId":format!("L4H-20261211-145831-{i:04X}-SharedArticle"),
            "stage":"ready","title":"Question","revision":1,
            "publicEvidence":{"status":"unproved","version":1_i64},
            "tags":[{"category":"source","key":"research-paper"}],
            "references":[
                {"role":"open-as-of","citation":"WorkFixture provisional"},
                {"role":"open-as-of","citation":"WorkFixture later","url":"https://doi.org/10.1234/common","locator":"B"},
                {"role":"open-as-of","citation":"WorkFixture DOI","url":"https://doi.org/10.1234/common","locator":"A"},
            ]
        };
        crate::papers::work_sources::write_problem_sources(&mut row);
        docs.push(row);
    }
    problems.insert_many(docs).await.unwrap();
    let anon = HeaderMap::new();
    let mut path = format!("{WORKS}?locale=en");
    let common = crate::auth::sha256("doi:10.1234/common");
    let mut seen = 0;
    for size in [20, 4, 0] {
        let actual = expect(&app, M::GET, &path, &anon, Value::Null, 200).await;
        let reference = expect(
            &app,
            M::GET,
            &format!("{path}&q=WorkFixture"),
            &anon,
            Value::Null,
            200,
        )
        .await;
        assert_eq!(actual, reference);
        assert_eq!(actual["total"], 24);
        let rows = actual["works"].as_array().unwrap();
        assert_eq!(rows.len(), size);
        for row in rows.iter().filter(|r| r["id"] == common) {
            assert_eq!(row["title"], "WorkFixture DOI");
            assert_eq!(row["problemCounts"]["unproved"], 23);
            seen += 1;
        }
        if let Some(last) = rows.last() {
            path = format!("{WORKS}?locale=en&cursor={}", last["id"].as_str().unwrap());
        }
    }
    assert_eq!(seen, 1);
    problems
        .update_many(doc! {}, doc! {"$set":{"stage":"draft"}})
        .await
        .unwrap();
    let hidden = expect(&app, M::GET, WORKS, &anon, Value::Null, 200).await;
    assert_eq!(hidden["total"], 0);
    assert_eq!(hidden["works"], json!([]));
    app.store.db.drop().await.unwrap();
}
