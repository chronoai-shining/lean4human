use super::*;
use chrono_kameo_es::projection::{MongoProjection, ProjectionStore};
use futures_util::{stream, StreamExt, TryStreamExt};
use mongodb::{
    bson::{doc, DateTime, Document},
    options::ReturnDocument,
    Collection, IndexModel,
};
use std::collections::HashMap;
use tokio::sync::Notify;

const COLLECTION: &str = "honorsAcceptedSolutions";
const REVISION: &str = "revision";
const UNAVAILABLE: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "honors_projection_unavailable",
);

#[derive(Default)]
pub(crate) struct HonorsProjection {
    reconcile: Notify,
}

// verus-boundary 87266a1cd8708140aaf90c4280c8378eee18df3612ca7a7940ab9fb7b937867a Obtain the dedicated durable MongoDB honors collection from the store.
fn collection(store: &store::Store) -> Collection<Document> {
    store.durable_collection(COLLECTION)
}

// verus-boundary 8723d81171177408e16670638b53e36cac9f69a8c82994485188c98bef9c16f7 Install the author and verification-time index in MongoDB.
pub(crate) async fn initialize_index(store: &store::Store) -> Result<()> {
    collection(store)
        .create_index(
            IndexModel::builder()
                .keys(doc! {"githubId": 1, "verifiedAt": -1, "_id": 1})
                .build(),
        )
        .await?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ProjectionStamp {
    floor: i64,
    revision: i64,
}

// verus-boundary e9d9a68924da3b6c7b7144d6fffeec545695c99dbc4c0a374f275e0aeb5527df Decode the shared MongoDB generation and validate it against the UTC reconciliation window.
pub(crate) async fn stamp(store: &store::Store) -> Result<Option<ProjectionStamp>> {
    let row = collection(store)
        .find_one(doc! {"_id": REVISION})
        .max_time(problems::MAX_TIME)
        .await?;
    Ok(row.and_then(|row| {
        let floor = row.get_i64("floor").ok()?;
        let revision = row.get_i64("value").ok()?;
        let ready = crate::catalog_policy::portal::honors_projection_ready(
            floor,
            revision,
            row.get_i64("managed").ok()?,
            row.get_i64("pending").ok()?,
            row.get_i64("window").ok()?,
            DateTime::now()
                .timestamp_millis()
                .div_euclid(snapshots::WINDOW_MS),
        );
        ready.then_some(ProjectionStamp { floor, revision })
    }))
}

// verus-boundary 0555e7581edd0701141ce6997163cef32bc6eee6e3cf68d2b8c9cb7b147c5af3 Atomically claim the MongoDB backfill generation. Only one scheduled rebuild owns a UTC window.
async fn start_rebuild(store: &store::Store, scheduled: bool) -> Result<Option<i64>> {
    let window = DateTime::now()
        .timestamp_millis()
        .div_euclid(snapshots::WINDOW_MS);
    let mut filter = doc! {"_id": REVISION};
    if scheduled {
        filter.insert(
            "$or",
            vec![
                doc! {"window": {"$exists": false}},
                doc! {"window": {"$lt": window}},
            ],
        );
    }
    let claim = collection(store)
        .find_one_and_update(filter, vec![
            doc! {"$set": {"value": {"$add": [{"$ifNull": ["$value", 0_i64]}, 1_i64]}}},
            doc! {"$set": {"floor": "$value", "managed": "$value", "pending": 1_i64, "window": window}},
        ])
        .upsert(true)
        .return_document(ReturnDocument::After)
        .await;
    match claim {
        Err(error) if scheduled && store::duplicate_key(&error) => Ok(None),
        result => Ok(Some(
            result?
                .and_then(|row| row.get_i64("floor").ok())
                .ok_or(UNAVAILABLE)?,
        )),
    }
}

// verus-boundary 0c27b7e3309fd5dc58135ab8e71bca87e05e694fdff4d9275923a53fd7c1493b Complete one write only in the MongoDB generation in which it started.
async fn finish(store: &store::Store, floor: i64) -> Result<()> {
    collection(store)
        .update_one(
            doc! {"_id": REVISION, "floor": floor, "pending": {"$gt": 0_i64}},
            doc! {"$inc": {"pending": -1_i64}},
        )
        .await?;
    Ok(())
}

// verus-boundary 411eee94542202084e4927968c7cad5de282114b59e5ccc420a8ca356b2a4f2c Write a versioned MongoProjection record and map its driver error.
async fn put(projection: &MongoProjection, id: &str, revision: i64, fields: Value) -> Result<()> {
    projection.put(id, revision, fields).await.map_err(|error| {
        tracing::warn!(event = "honors_projection_write_failed", %error, problem_id = id);
        UNAVAILABLE
    })
}

// verus-boundary 1c7b97f029558256242fc829419e071ff12c84f76fdaa938a38143444edfd785 Read and collect the optional author projection with the MongoDB driver.
async fn materialized(
    store: &store::Store,
    github_id: Option<&str>,
    floor: i64,
) -> Result<Vec<Document>> {
    let mut filter = github_id.map_or_else(
        || doc! {"githubId": {"$gt": ""}},
        |id| doc! {"githubId": id},
    );
    filter.insert("revision", doc! {"$gte": floor});
    Ok(collection(store)
        .find(filter)
        .max_time(problems::MAX_TIME)
        .await?
        .try_collect()
        .await?)
}

// verus-boundary 82378a5c3d6032615f49066fa59f4cf10f3c7fe52f3eb7018807c2f29a4c3e81 Convert materializable catalog rows into the ID-to-JSON map required by MongoProjection.
fn by_problem(rows: &[proofs::CatalogRow]) -> HashMap<&str, Value> {
    rows.iter()
        .filter_map(|row| Some((row.problem_id(), row.materialized_fields()?)))
        .collect()
}

impl HonorsProjection {
    // verus-boundary f87a0ffd77743244d7af2f26a6fd3b132e4a2f9801cd724303aa873c85bec84a Bracket the MongoDB materialized read with the published version and record the result.
    pub(crate) async fn read(
        &self,
        store: &store::Store,
        github_id: Option<&str>,
        observed: Option<ProjectionStamp>,
    ) -> Option<Vec<proofs::CatalogRow>> {
        let started = std::time::Instant::now();
        let result = async {
            let observed = observed?;
            let rows = materialized(store, github_id, observed.floor).await.ok()?;
            if stamp(store).await.ok()? != Some(observed) {
                return None;
            }
            rows.into_iter()
                .map(proofs::CatalogRow::read_materialized)
                .collect()
        }
        .await;
        let operation = if github_id.is_some() {
            "honors_projection_author"
        } else {
            "honors_projection_leaderboard"
        };
        logging::operation_timing(
            operation,
            if result.is_some() { "hit" } else { "fallback" },
            started,
        );
        result
    }

    // verus-boundary 0963fd60be70377aa8e776a89f00f0ace40bb1be8bf8255d8e19eb7632add4da Request a fresh full MongoDB reconciliation even if one ran earlier this window.
    pub(crate) async fn rebuild(&self, store: &store::Store) -> Result<usize> {
        let revision = start_rebuild(store, false).await?.ok_or(UNAVAILABLE)?;
        let mut job = crate::telemetry::job("honors", "event");
        let result = self.backfill(store, revision).await;
        job.finish(result.is_ok());
        result
    }

    // verus-boundary 3ca8ee6922e4535abb6f993a570ae196716084d0401863c277ad64efa64924aa Run the scheduled MongoDB backfill on the replica that acquired this UTC window.
    pub(crate) async fn reconcile_window(&self, store: &store::Store) -> Result<Option<usize>> {
        let Some(revision) = start_rebuild(store, true).await? else {
            return Ok(None);
        };
        let mut job = crate::telemetry::job("honors", "periodic");
        let result = self.backfill(store, revision).await;
        job.finish(result.is_ok());
        result.map(Some)
    }

    // verus-boundary 6053ec9192a078b3241313815fc355ef2257402d43a83387b4956251816fcf7f Read canonical source and BSON rows, use advance_honors_row for guarded MongoDB batches and replay conflicts through the projection store.
    async fn backfill(&self, store: &store::Store, revision: i64) -> Result<usize> {
        let projection = MongoProjection(collection(store));
        let old = proofs::flat_find(&projection.0, doc! {"githubId": {"$gt": ""}}, doc! {}).await?;
        let rows = proofs::project_catalog(store, true).await?;
        let mut updated = by_problem(&rows);
        let count = updated.len();
        let mut unchanged = HashMap::<i64, Vec<&str>>::new();
        for row in &old {
            let Ok(id) = row.get_str("_id") else { continue };
            let Some(fields) = updated.get(id) else {
                // Removed solutions still need the revision guard.
                updated.insert(id, json!({}));
                continue;
            };
            let Ok(previous) = row.get_i64("revision") else {
                continue;
            };
            let Ok(mut expected) = mongodb::bson::serialize_to_document(fields) else {
                continue;
            };
            expected.insert("_id", id);
            expected.insert("revision", previous);
            if crate::catalog_policy::portal::advance_honors_row(
                previous,
                revision,
                expected == *row,
            ) {
                unchanged.entry(previous).or_default().push(id);
            }
        }
        // A concurrent change invalidates the comparison. Replay the whole
        // conflicted batch through the ordinary version-guarded writer.
        for (previous, ids) in unchanged {
            for batch in ids.chunks(256) {
                let result = projection
                    .0
                    .update_many(
                        doc! {"_id":{"$in":batch.to_vec()}, "revision":previous},
                        doc! {"$set":{"revision":revision}},
                    )
                    .await?;
                if result.matched_count == batch.len() as u64 {
                    for id in batch {
                        updated.remove(id);
                    }
                }
            }
        }
        stream::iter(updated)
            .map(Ok)
            .try_for_each_concurrent(4, |(id, fields)| put(&projection, id, revision, fields))
            .await?;

        finish(store, revision).await?;
        Ok(count)
    }

    // verus-boundary ff57606ee035d58adf6200ba6bb847af2c981a6f1ee93be81440f796ace59aa7 Read one canonical problem projection and persist its fields at a newly allocated revision.
    pub(crate) async fn update(&self, store: &store::Store, problem_id: &str) -> Result<()> {
        // Legacy writers increment only value. The mismatch makes every new
        // reader fall back until a complete backfill establishes a new floor.
        let ticket = collection(store)
            .find_one_and_update(
                doc! {"_id": REVISION},
                doc! {"$inc": {"value": 1_i64, "managed": 1_i64, "pending": 1_i64}},
            )
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await?
            .ok_or(UNAVAILABLE)?;
        let revision = ticket.get_i64("value").map_err(|_| UNAVAILABLE)?;
        let row = proofs::project_problem(store, problem_id).await?;
        let projection = MongoProjection(collection(store));
        let fields = row
            .and_then(|row| row.materialized_fields())
            .unwrap_or_else(|| json!({}));
        put(&projection, problem_id, revision, fields).await?;
        if let Ok(floor) = ticket.get_i64("floor") {
            finish(store, floor).await?;
        }
        Ok(())
    }
}

// verus-boundary e6c4163a8d17b2f89c4636dddf1eba52c0c31e2d4e94e8ecdf9a22220c4ebc1a Notify the affected Kameo consumers after the MongoDB projection changes.
pub(crate) async fn changed(app: &App, problem_id: &str) {
    let update = app.store.honors_projection.update(&app.store, problem_id);
    match tokio::time::timeout(problems::MAX_TIME, update).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(
                event = "honors_projection_update_failed",
                problem_id,
                code = error.1
            );
            request_rebuild(app);
        }
        Err(_) => {
            tracing::warn!(event = "honors_projection_update_timeout", problem_id);
            request_rebuild(app);
        }
    }
    notify_board(app).await;
}

// verus-boundary 8e7b18590855a70d4a55079cfc82d89c4d2e900230e6231b949fb866e381c260 Wake the configured shared or process-local publisher after a change to the MongoDB honors projection.
async fn notify_board(app: &App) {
    if app.public_stats.enabled() {
        app.public_stats
            .changed(crate::stats_redis::FeedKind::Honors)
            .await;
    } else {
        let _ = app.leaderboard.tell(leaderboard::HonorsChanged).await;
    }
}

// verus-boundary 8a5deae0929079c2d933ae2c84bb6e6f8faadfdb4b603f9f0a2f96afe82a7f89 Wake the reconciliation task through its Tokio notification handle.
pub(crate) fn request_rebuild(app: &App) {
    app.store.honors_projection.reconcile.notify_one();
}

// verus-boundary 73cac131b42eab1dbd95e7be75f9ffdd896d2df545eba567797ae7d0489e9286 Drive MongoDB rebuilds and wake leaderboard readers through Redis or Kameo.
pub(crate) async fn run(app: &App) {
    let project = &app.store.honors_projection;
    let mut requested = false;
    loop {
        let started_at = DateTime::now().timestamp_millis();
        let next_boundary = tokio::time::Instant::now()
            + Duration::from_millis(crate::catalog_policy::portal::window_delay(started_at));
        let result = if requested {
            project.rebuild(&app.store).await.map(Some)
        } else {
            project.reconcile_window(&app.store).await
        };
        match result {
            Ok(Some(count)) => {
                tracing::info!(event = "honors_projection_rebuilt", count);
                if requested || !app.public_stats.enabled() {
                    notify_board(app).await;
                } else {
                    app.public_stats
                        .honors_rebuilt(started_at.div_euclid(snapshots::WINDOW_MS))
                        .await;
                }
            }
            Err(error) => {
                tracing::warn!(event = "honors_projection_rebuild_failed", code = error.1)
            }
            Ok(None) => {}
        }
        requested = tokio::select! {
            () = project.reconcile.notified() => true,
            () = tokio::time::sleep_until(next_boundary) => false,
        };
    }
}
