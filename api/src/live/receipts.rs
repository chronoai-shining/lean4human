//! Bounded invalidation hints. Consumers always fetch evidence from the public API.
use super::{App, Feed, State, WebSocketUpgrade};
use crate::{problem_ids, problems, runtime_policy};
use axum::response::Response;
use mongodb::{bson::doc, options::ReturnDocument};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::{sync::Notify, time::timeout};
use uuid::Uuid;

const CHANGES: &str = "publicReceiptChanges";
const DEADLINE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct Changes {
    feed: Feed,
    pub(crate) wake: Notify,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    epoch: String,
    sequence: u64,
    problem_ids: Vec<String>,
}

// verus-boundary 59a8c8c1cc2a7967efc1d37c43ecded8fb42fb04eb62c8c9a6c8e29ced03f399 Check public evidence in MongoDB, append a bounded change atomically and wake local and Redis subscribers.
async fn append(app: &App, id: &str) -> crate::Result<()> {
    let mut public = problems::published_evidence();
    public.extend(doc! {
        "problemId":id, "publicEvidence.status":{"$in":["proved","disproved"]}
    });
    if app
        .store
        .problems_with_decisions()
        .find_one(public)
        .projection(doc! {"_id":1})
        .await?
        .is_none()
    {
        return Ok(());
    }
    app.store
        .db
        .collection::<Window>(CHANGES)
        .update_one(
            doc! {"_id":"latest"},
            doc! {
                "$setOnInsert":{"epoch":Uuid::new_v4().to_string()},
                "$inc":{"sequence":1_i64},
                "$push":{"problemIds":{"$each":[id],"$slice":-128}}
            },
        )
        .upsert(true)
        .await?;
    app.public_problems.receipts.wake.notify_one();
    if let Some(redis) = app.public_stats.redis() {
        if redis.receipts_changed().await.is_err() {
            summer::tracing::warn!(event = "receipt_wakeup_failed");
        }
    }
    Ok(())
}

// verus-boundary 9f3a961948f8c7a2a59574867232567489bceb9a10aec807391047a1f74b935f Bound the post-commit notification work independently of the durable receipt.
pub(crate) async fn changed(app: &App, id: &str) {
    if !matches!(timeout(DEADLINE, append(app, id)).await, Ok(Ok(()))) {
        summer::tracing::warn!(event = "receipt_notification_failed");
    }
}

// verus-boundary 0a3a46dceca29b9dc80f32247d3383aaf5862939eec502ae709fd4d7af63ad95 Decode the shared MongoDB window and check the identifiers and receipt_window before sending.
async fn latest(app: &App) -> Option<Window> {
    let windows = app.store.db.collection::<Window>(CHANGES);
    let key = doc! {"_id":"latest"};
    let value = match windows.find_one(key.clone()).await.ok()? {
        Some(window) => window,
        None => windows
            .find_one_and_update(
                key,
                doc! {"$setOnInsert":{
                    "epoch":Uuid::new_v4().to_string(),"sequence":0_i64,"problemIds":[]
                }},
            )
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await
            .ok()??,
    };
    runtime_policy::receipt_window(
        value.sequence,
        value.problem_ids.len(),
        value.problem_ids.iter().all(|id| problem_ids::valid(id))
            && Uuid::try_parse(&value.epoch)
                .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == value.epoch),
    )
    .then_some(value)
}

impl Changes {
    // verus-boundary e3a341b3897f94bb4b087c9913ea3cf0977763d771b5326c4f4826b3950863c2 Read the latest window on startup or a coalesced wake and notify the Tokio watch feed.
    pub(crate) async fn run(&self, app: &App) {
        loop {
            match timeout(DEADLINE, latest(app)).await {
                Ok(Some(window)) => self.feed.publish_distinct(&window),
                _ => self.feed.failed(),
            }
            self.wake.notified().await;
        }
    }
}

// verus-boundary 20c7244be5445f85305648ea244796c701bb902eac4f284d3cbd63f8c3ea460c Upgrade the Axum socket under the existing shared limit and request a fresh window.
pub(crate) async fn subscribe(
    State(app): State<App>,
    upgrade: WebSocketUpgrade,
) -> crate::Result<Response> {
    app.public_problems.receipts.wake.notify_one();
    app.public_problems
        .receipts
        .feed
        .upgrade(upgrade, &app.live_slots, Duration::ZERO)
}
