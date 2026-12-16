//! Bounded invalidation hints. Consumers always fetch evidence from the public API.
use super::{App, Feed, State, WebSocketUpgrade};
use crate::{problem_ids, problems, runtime_policy};
use axum::response::Response;
use mongodb::{bson::doc, options::ReturnDocument};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::{
    sync::{watch, Notify},
    time::{timeout, Instant},
};
use uuid::Uuid;

const CHANGES: &str = "publicReceiptChanges";
const NOTIFY_DEADLINE: Duration = Duration::from_secs(1);
const FIRST_FRAME_DEADLINE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(crate) struct Changes {
    feed: Feed,
    refreshed: watch::Sender<Option<Instant>>,
    pub(crate) wake: Notify,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Window {
    pub(crate) epoch: String,
    pub(crate) sequence: u64,
    pub(crate) problem_ids: Vec<String>,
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

// verus-boundary 051f1c030162abc73734fac0e380d218c0b3694d63edd55988bd32a61115e1c8 Bound the post-commit notification work independently of the durable receipt.
pub(crate) async fn changed(app: &App, id: &str) {
    if !matches!(timeout(NOTIFY_DEADLINE, append(app, id)).await, Ok(Ok(()))) {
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
    // verus-boundary 39e44df81510903a0bfa636e9f3df0b4fd090d7e578587347ed93092b6039d88 Bound the shared database read by the socket deadline and send its validated window or an unavailable frame to the watch channel.
    async fn refresh(&self, read: impl std::future::Future<Output = Option<Window>>) {
        let started = Instant::now();
        match timeout(FIRST_FRAME_DEADLINE, read).await {
            Ok(Some(window)) => self.feed.publish_distinct(&window),
            _ => self
                .feed
                .publish_distinct(&serde_json::json!({"type":"unavailable"})),
        }
        self.refreshed.send_replace(Some(started));
    }

    /// Internal subscribers share the existing socket feed and its recovery reads.
    // verus-boundary 3fa624ce5b889d58cb928ec0ed615aff85637f5d7f8dc5d9a4bdd874f0eccefd Subscribe to the existing watch channel and decode shared receipt notifications.
    pub(crate) fn windows(&self) -> impl futures_util::Stream<Item = Option<Window>> {
        let mut receiver = self.feed.0.subscribe();
        if receiver.borrow().snapshot.is_some() {
            receiver.mark_changed();
        }
        self.wake.notify_one();
        futures_util::stream::unfold(receiver, |mut rx| async move {
            rx.changed().await.ok()?;
            let next = rx
                .borrow_and_update()
                .snapshot
                .as_ref()
                .and_then(|frame| serde_json::from_str(frame.as_str()).ok());
            Some((next, rx))
        })
    }

    // verus-boundary d826f20075912b5f4e6cacbfcd2cd387f3baf01834a536e48e991250c35daaec Read the window on a wake or one quiet heartbeat for active sockets and acknowledge the shared read.
    pub(crate) async fn run(&self, app: &App) {
        loop {
            tokio::select! {
                _ = self.wake.notified() => (),
                _ = tokio::time::sleep(super::HEARTBEAT), if self.feed.0.receiver_count() > 0 => (),
            }
            if self.feed.0.receiver_count() == 0 {
                continue;
            }
            self.refresh(latest(app)).await;
        }
    }
}

// verus-boundary 4ed241ee3b18f8290522f126b7f3528c945151fe2fea76af283f1a41b332f4c0 Upgrade the Axum socket under the existing shared limit and request a fresh window.
pub(crate) async fn subscribe(
    State(app): State<App>,
    upgrade: WebSocketUpgrade,
) -> crate::Result<Response> {
    let slots = app.live_slots.clone();
    super::connect(upgrade, &slots, move |socket| async move {
        let changes = &app.public_problems.receipts;
        let mut updates = changes.feed.0.subscribe();
        let mut refreshed = changes.refreshed.subscribe();
        // A cached frame can belong to a different epoch. Join the next shared read.
        let opened = Instant::now();
        changes.wake.notify_one();
        let next = refreshed.wait_for(|start| start.is_some_and(|t| t >= opened));
        if matches!(timeout(FIRST_FRAME_DEADLINE, next).await, Ok(Ok(_))) {
            updates.mark_changed();
            super::stream(socket, updates, Duration::ZERO).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn shared_read_survives_election_and_stops_at_first_frame_deadline() {
        let changes = Changes::default();
        let updates = changes.feed.0.subscribe();
        let epoch = Uuid::new_v4().to_string();
        changes
            .refresh(async {
                tokio::time::sleep(Duration::from_secs(2)).await;
                Some(Window {
                    epoch: epoch.clone(),
                    sequence: 0,
                    problem_ids: Vec::new(),
                })
            })
            .await;
        let frame = || {
            let state = updates.borrow();
            serde_json::from_str::<serde_json::Value>(state.snapshot.as_ref().unwrap().as_str())
                .unwrap()
        };
        assert_eq!(frame()["epoch"], epoch);
        let start = Instant::now();
        changes.refresh(std::future::pending()).await;
        assert_eq!(start.elapsed(), Duration::from_secs(3));
        assert_eq!(frame(), serde_json::json!({"type":"unavailable"}));
    }
}
