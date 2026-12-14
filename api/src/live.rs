//! Public latest-value streams. A slow reader retains one snapshot per feed.
use super::{App, State};
use crate::stats_redis::{ResearchLease, ResearchPresence, SiteRedis, RESEARCH_FAMILIES};
use axum::{
    extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade},
    response::Response,
};
use futures_util::{SinkExt, TryStreamExt};
use mongodb::bson::{doc, oid::ObjectId};
use serde::Serialize;
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use tokio::{sync::watch, time};
use uuid::Uuid;

pub(crate) mod binding;
pub(crate) mod coordinator;
mod dispatch;
pub(crate) mod history;
pub(crate) mod ledger;
pub(crate) mod monitor;
pub(crate) mod observation;
pub(crate) mod receipts;

const UNAVAILABLE: &str = r#"{"type":"unavailable"}"#;
pub(super) const MAX_CONNECTIONS: usize = 4096;
const HOT_PUSH_INTERVAL: Duration = Duration::from_secs(5);
const HEARTBEAT: Duration = Duration::from_secs(25);

#[derive(Clone, Default)]
struct Publication {
    window: Option<i64>,
    snapshot: Option<Utf8Bytes>,
    unavailable: bool,
}

#[derive(Clone)]
pub(crate) struct Feed(watch::Sender<Publication>);

impl Default for Feed {
    // verus-boundary e3b72e9d10009ab5c505dae4e1e8bdf82e46fdbce8125acf91de0afe1e5aff5b Create the initial unavailable publication in a Tokio watch channel.
    fn default() -> Self {
        Self(watch::Sender::new(Publication {
            unavailable: true,
            ..Default::default()
        }))
    }
}

impl Feed {
    // verus-boundary 1013c0031dce004a92ef22181f41f2baef073367f722eed25fa7f754335042b0 Convert the current watch channel frame to an Axum response body.
    pub(crate) fn snapshot(&self) -> Option<axum::body::Bytes> {
        self.0.borrow().snapshot.clone().map(Into::into)
    }

    // verus-boundary 2af35cc7327be0f54833dd6def289eafe70be3406d26297efcf1579d8df8b3dd Forward a committed window and serializable payload to the watch channel adapter.
    pub(crate) fn publish(&self, window: i64, value: &impl Serialize) {
        self.observe(window, window, value);
    }

    // Confirming the current committed window recovers a transient read failure.
    // An earlier publication returned during lease takeover cannot clear it.
    // verus-boundary e254628dd0b3db9bbee944f66f19ff8d84bdcb414a881d636cf71a691757d2ee Serialize and publish a watch frame after advances_window or recovers_feed accepts the observation.
    pub(crate) fn observe(&self, window: i64, expected_window: i64, value: &impl Serialize) {
        self.0.send_if_modified(|state| {
            if !crate::catalog_policy::advances_window(state.window, window) {
                if crate::catalog_policy::portal::recovers_feed(
                    state.window,
                    window,
                    expected_window,
                    state.unavailable,
                ) {
                    state.unavailable = false;
                    return true;
                }
                return false;
            }
            match serde_json::to_string(value) {
                Ok(json) => {
                    state.window = Some(window);
                    state.snapshot = Some(json.into());
                    state.unavailable = false;
                    true
                }
                Err(_) => {
                    let changed = !state.unavailable;
                    state.unavailable = true;
                    changed
                }
            }
        });
    }

    // verus-boundary bed0a8edc47673c2571cac91f9be3d9a8ee6547e2173794ae7650b61daee99c8 Publish the unavailable frame transition through the watch sender.
    pub(crate) fn failed(&self) {
        self.0.send_if_modified(|state| {
            let changed = !state.unavailable;
            state.unavailable = true;
            changed
        });
    }

    /// The Redis coordinator has already fenced this complete publication by generation.
    /// Its producer can be on another host, with a different wall clock.
    // verus-boundary 9a0a02541551919e75dcb60252cf160790d83e029401b01d4c625cfececd6748 Deliver the JSON representation of an already fenced shared snapshot to the local Tokio watch channel.
    pub(crate) fn replace_shared(&self, snapshot: &impl Serialize) {
        match serde_json::to_string(snapshot) {
            Ok(json) => self.0.send_modify(|state| {
                state.snapshot = Some(json.into());
                state.unavailable = false;
            }),
            Err(_) => self.failed(),
        }
    }

    // verus-boundary 3ebfa95cd1c95c4d09034ee08e0305310a265b616f04748c59ec7bcac2fa204a Encode the public rows once and notify watch receivers only on a changed frame or recovery.
    pub(crate) fn publish_distinct(&self, value: &impl Serialize) {
        let Ok(json) = serde_json::to_string(value) else {
            self.failed();
            return;
        };
        let frame = Utf8Bytes::from(json);
        self.0.send_if_modified(|state| {
            let same = state.snapshot.as_ref() == Some(&frame);
            if !crate::runtime_policy::publish_live_frame(same, state.unavailable) {
                return false;
            }
            state.snapshot = Some(frame);
            state.unavailable = false;
            true
        });
    }

    // verus-boundary 67e3b00410360487b7a9211426d2096f26e5eafecf74f96154b01d76f01b9ae4 Subscribe to the latest watch frame before upgrading the socket.
    pub(crate) fn upgrade(
        &self,
        upgrade: WebSocketUpgrade,
        slots: &Arc<Semaphore>,
        interval: Duration,
    ) -> super::Result<Response> {
        let mut updates = self.0.subscribe();
        updates.mark_changed();
        connect(upgrade, slots, move |socket| {
            stream(socket, updates, interval, None)
        })
    }
}

// verus-boundary 3f1233a6392a393143be9ae7b2e131acdc80d5445ec7d856f7623a36cecf7ac7 Hold the shared semaphore permit over the bounded Axum WebSocket upgrade and connection.
fn connect<F, Fut>(
    upgrade: WebSocketUpgrade,
    slots: &Arc<Semaphore>,
    serve: F,
) -> super::Result<Response>
where
    F: FnOnce(WebSocket) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let permit = slots.clone().try_acquire_owned().map_err(|_| {
        super::ApiError(axum::http::StatusCode::SERVICE_UNAVAILABLE, "live_capacity")
    })?;
    Ok(upgrade
        .max_message_size(1024)
        .max_frame_size(1024)
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            serve(socket).await;
        }))
}

/// Only connected sockets keep this feed alive. The next reader takes over
/// the producer lock if the current reader leaves.
pub(super) struct Research {
    feed: Feed,
    seats: watch::Sender<Vec<(i64, i32)>>,
    released: watch::Sender<Vec<String>>,
    driver: tokio::sync::Mutex<()>,
}

// verus-boundary d8343ac2b69dac636632f677427cf2a3c071c57c2f4361ab666afcd0c2bca13a Forward the anonymous upgrade through open_research.
pub(super) async fn research(
    State(app): State<App>,
    upgrade: WebSocketUpgrade,
) -> super::Result<Response> {
    open_research(app, upgrade, None)
}

// verus-boundary 4419f0e28bd76632d72de317d087cdd4180a92e7accb99317e5fe3db2d04dee8 Attach shared observation and seat watches to authenticated sockets and release the connection leases on shutdown.
fn open_research(
    app: App,
    upgrade: WebSocketUpgrade,
    binding: Option<binding::Binding>,
) -> super::Result<Response> {
    let slots = app.live_slots.clone();
    connect(upgrade, &slots, move |socket| async move {
        let session = {
            let mut current = app.research.lock().unwrap();
            current.upgrade().unwrap_or_else(|| {
                let session = Arc::new(Research {
                    feed: Feed(watch::Sender::new(Publication::default())),
                    seats: watch::Sender::new(Vec::new()),
                    released: watch::Sender::new(Vec::new()),
                    driver: Default::default(),
                });
                *current = Arc::downgrade(&session);
                session
            })
        };
        let mut updates = session.feed.0.subscribe();
        updates.mark_changed();
        let mut observer = Observer {
            redis: app.public_stats.redis(),
            owner: Uuid::new_v4(),
            current: None,
        };
        let consumer = async {
            if let Some(identity) = &binding {
                let _ = time::timeout(
                    Duration::from_secs(900),
                    dispatch::serve(
                        socket,
                        updates,
                        session.seats.subscribe(),
                        session.released.subscribe(),
                        &mut observer,
                        &app,
                        identity,
                    ),
                )
                .await;
            } else {
                stream(socket, updates, Duration::ZERO, Some(&mut observer)).await;
            }
        };
        tokio::select! {
            _ = consumer => (),
            _ = session.publish(&app) => (),
        }
        if let Some(identity) = binding {
            identity.release().await;
        }
        observer.write(ResearchLease::Release).await;
    })
}

impl Research {
    // verus-boundary 6cae99f000b9ff4e177a84ea2cbf3b7e73693f7ac8a8a8c18138ff683935e042 Forward timed MongoDB reads and changed Redis inactivity observations over separate Tokio watch channels.
    async fn publish(&self, app: &App) {
        let _driver = self.driver.lock().await;
        let mut ticks = time::interval(Duration::from_secs(5));
        ticks.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            let frame = time::timeout(Duration::from_secs(10), research_snapshot(app)).await;
            match frame {
                Ok(Ok((snapshot, seats))) => {
                    self.feed.publish_distinct(&snapshot);
                    // No ticket data in the public frame. Include invitations so
                    // an expired invitation also wakes its previously busy owner.
                    self.seats.send_if_modified(|old| {
                        if *old == seats {
                            return false;
                        }
                        *old = seats;
                        true
                    });
                    if self.released.receiver_count() > 0 {
                        let ids = observation::inactive_deliveries(app).await;
                        self.released.send_if_modified(|previous| {
                            let wake = ids.iter().any(|id| previous.binary_search(id).is_err());
                            *previous = ids;
                            wake
                        });
                    }
                }
                _ => self.feed.publish_distinct(&json!({"type":"unavailable"})),
            }
        }
    }
}

// verus-boundary 405015621c3a05b3c603102bdfe04e28b86efc1ddc5902c218a8e86c440b3df1 Project public rows and private revision and ticket counts from MongoDB and bound result sizes with complete_research_page.
async fn research_snapshot(app: &App) -> super::Result<(serde_json::Value, Vec<(i64, i32)>)> {
    #[derive(serde::Deserialize)]
    struct Round {
        _id: ObjectId,
        status: String,
        #[serde(default, rename = "reviewRevision")]
        revision: i64,
        active: i32,
    }
    #[derive(serde::Deserialize)]
    struct Problem {
        #[serde(rename = "problemId")]
        id: String,
    }
    let unavailable = super::ApiError(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "research_unavailable",
    );
    let rounds = crate::papers::collection(app).await?;
    let mut cursor = rounds
        .clone_with_type::<Round>()
        .find(doc! {"status":{"$in":["adjudicating","pending"]},"treeScope":{"$exists":false}})
        .projection(doc! {"_id":1,"status":1,"reviewRevision":1,
        "active":{"$size":{"$filter":{"input":{"$ifNull":["$tickets",[]]},
        "as":"t","cond":{"$gt":["$$t.expiresAt",mongodb::bson::DateTime::now()]}}}}})
        .sort(doc! {"status":1,"_id":-1})
        .limit(4097)
        .max_time(Duration::from_secs(3))
        .await?;
    let mut papers = Vec::new();
    let mut seats = Vec::new();
    while let Some(row) = cursor.try_next().await? {
        if !crate::runtime_policy::complete_research_page(papers.len() + 1) {
            return Err(unavailable);
        }
        papers.push(json!({"id": row._id.to_hex(), "status":row.status}));
        seats.push((row.revision, row.active));
    }
    // A competing public plan or ongoing review blocks the entire edition,
    // even if the most recent submission was returned for changes.
    let mut visible = crate::papers::PUBLIC_STATES.to_vec();
    visible.push("changes-requested");
    let mut cursor = rounds
        .aggregate([
            doc! {"$match":{"treeScope":{"$exists":false},"decisionSlot":{"$type":"string"},"sourceSha256":{"$type":"string"},
            "status":{"$in":visible}}},
            doc! {"$group":{"_id":"$sourceSha256","latest":{"$max":"$_id"},
            "busy":{"$max":{"$ne":["$status","changes-requested"]}}}},
            doc! {"$match":{"busy":false}},
            doc! {"$project":{"_id":"$latest"}},
            doc! {"$sort":{"_id":-1}},
            doc! {"$limit":4097},
        ])
        .max_time(Duration::from_secs(3))
        .await?;
    let mut revisions = Vec::new();
    while let Some(row) = cursor.try_next().await? {
        if !crate::runtime_policy::complete_research_page(revisions.len() + 1) {
            return Err(unavailable);
        }
        let id = row.get_object_id("_id").map_err(|_| unavailable)?;
        revisions.push(json!({"id":id.to_hex(),"status":"changes-requested"}));
    }
    let mut filter = crate::problems::published_evidence();
    filter.insert("publicEvidence.status", "unproved");
    let problems: Vec<_> = app
        .public_problems
        .evidence_collection(&app.store)
        .await
        .map_err(|_| unavailable)?
        .clone_with_type::<Problem>()
        .find(filter)
        .projection(doc! {"_id":0,"problemId":1})
        .sort(doc! {"problemId":-1})
        .collation(crate::problems::catalog_collation())
        .limit(50)
        .max_time(Duration::from_secs(3))
        .await?
        .map_ok(|row| json!({"problemId":row.id,"status":"unproved"}))
        .try_collect()
        .await?;
    Ok((
        json!({"type":"research", "presenceVersion":1, "papers":papers,"problems":problems,
        "revisions":revisions,"discoveryDay":crate::identity::now() / 86_400}),
        seats,
    ))
}

#[utoipa::path(get,path="/api/v1/research/presence",operation_id="readResearchPresence",
    responses((status=200,description="Self-reported research sessions and opt-in family groups of five or more",body=ResearchPresence),
    (status=400,description="No query parameters allowed"),(status=503,description="Session counts unavailable")))]
// verus-boundary 721e9c03ed9b07361c6fa70a320235b296f79a139b9187f357de6e07b1ae06fc Reject filters and serialize the fixed public counters from the deployment's Redis clock.
pub(crate) async fn research_presence(
    State(app): State<App>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> super::Result<axum::Json<ResearchPresence>> {
    if query.is_some() {
        return Err(super::ApiError(
            axum::http::StatusCode::BAD_REQUEST,
            "invalid_query",
        ));
    }
    let unavailable = super::ApiError(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "research_presence_unavailable",
    );
    app.public_stats
        .redis()
        .ok_or(unavailable)?
        .research_presence()
        .await
        .map(axum::Json)
        .map_err(|_| unavailable)
}

#[derive(serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum WorkState {
    Waiting,
    Working,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    #[serde(rename = "type")]
    kind: String,
    session: String,
    state: WorkState,
    family: String,
}

struct Observer {
    redis: Option<SiteRedis>,
    owner: Uuid,
    current: Option<(Uuid, WorkState, String)>,
}

impl Observer {
    // verus-boundary 32ec482a3b5a5851da1e9fb6d83c834d66b5cbb2a0263c0eda438ec141400535 Decode only the public presence envelope, check canonical UUIDv4 and model enum, then apply valid_research_update.
    async fn declare(&mut self, text: &str) -> bool {
        let Ok(data) = serde_json::from_str::<Declaration>(text) else {
            return false;
        };
        let Ok(id) = Uuid::parse_str(&data.session) else {
            return false;
        };
        if data.kind != "presence"
            || id.get_version_num() != 4
            || id.get_variant() != uuid::Variant::RFC4122
            || id.to_string() != data.session
            || (data.family != "undisclosed" && !RESEARCH_FAMILIES.contains(&data.family.as_str()))
        {
            return false;
        }
        let current = self.current.as_ref();
        if !crate::runtime_policy::valid_research_update(
            current.is_some(),
            current.is_some_and(|(session, _, _)| *session == id),
            current.is_some_and(|(_, _, family)| *family == data.family),
        ) {
            return false;
        }
        if current.is_some_and(|(_, state, _)| *state == data.state) {
            return true;
        }
        let action = if current.is_some() {
            ResearchLease::Renew
        } else {
            ResearchLease::Register
        };
        self.current = Some((id, data.state, data.family));
        self.write(action).await;
        true
    }

    // verus-boundary c2c0a5ad603cc8d9aa97b1fb2eee441c21c50123a0282af3c2c9369d4396b5a3 Bound the optional Redis operation and stop writing for a superseded socket without affecting its candidate feed.
    async fn write(&mut self, action: ResearchLease) {
        let (Some(redis), Some((session, state, family))) = (&self.redis, &self.current) else {
            return;
        };
        let request = redis.research_lease(
            *session,
            self.owner,
            action,
            *state == WorkState::Working,
            family,
        );
        if let Ok(Ok(false)) = time::timeout(Duration::from_millis(250), request).await {
            self.redis = None;
        }
    }
}

// verus-boundary 9348f6dab87ed48fbade73271529acdd5e00f2f20bf353833f25fe9b53a959bc Exchange bounded WebSocket frames, flush peer close replies before relay teardown and drive verified socket_step heartbeats.
async fn stream(
    mut socket: WebSocket,
    mut updates: watch::Receiver<Publication>,
    interval: Duration,
    mut observer: Option<&mut Observer>,
) {
    use crate::runtime_policy::{socket_step, SocketEvent, SocketStep};
    let heartbeat = HEARTBEAT;
    let mut ticks = time::interval_at(time::Instant::now() + heartbeat, heartbeat);
    ticks.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    let mut awaiting_pong = false;
    let mut next_frame = time::Instant::now();
    loop {
        let event = tokio::select! {
            result = async {
                if !interval.is_zero() && next_frame > time::Instant::now() {
                    time::sleep_until(next_frame).await;
                }
                updates.changed().await
            } => {
                if result.is_err() { return; }
                let state = updates.borrow_and_update().clone();
                let frames = state.snapshot.into_iter().chain(state.unavailable.then(|| UNAVAILABLE.into()));
                let sent = time::timeout(heartbeat, async {
                    for frame in frames {
                        socket.send(Message::Text(frame)).await?;
                    }
                    Ok::<_, axum::Error>(())
                }).await;
                if !matches!(sent, Ok(Ok(()))) { return; }
                next_frame = time::Instant::now() + interval;
                continue;
            }
            frame = socket.recv() => match frame {
                Some(Ok(Message::Close(_))) => {
                    // Tungstenite queued the reply on read. Flush it before dropping the socket.
                    if matches!(time::timeout(heartbeat, socket.flush()).await, Ok(Ok(()))) {
                        // An immediate upstream EOF can overtake the reply at the public relay.
                        time::sleep(Duration::from_millis(250)).await;
                    }
                    return;
                }
                Some(Ok(Message::Text(text))) => {
                    let Some(presence) = observer.as_deref_mut() else { return };
                    if !presence.declare(&text).await { return; }
                    continue;
                }
                Some(Ok(Message::Pong(_))) => {
                    if awaiting_pong {
                        if let Some(presence) = observer.as_deref_mut() {
                            presence.write(ResearchLease::Renew).await;
                        }
                    }
                    SocketEvent::Pong
                },
                Some(Ok(Message::Ping(_))) => SocketEvent::Ping,
                _ => SocketEvent::Other,
            },
            _ = ticks.tick() => SocketEvent::Tick,
        };
        match socket_step(awaiting_pong, event) {
            SocketStep::Wait(pending) => awaiting_pong = pending,
            SocketStep::Close => return,
            SocketStep::SendPing => {
                awaiting_pong = true;
                if !matches!(
                    time::timeout(heartbeat, socket.send(Message::Ping(Default::default()))).await,
                    Ok(Ok(()))
                ) {
                    return;
                }
            }
        }
    }
}

// verus-boundary 23d3631ba04638d206ecc95dd5f8978e357a276fbf43cafdc5fe016fa9d21603 Upgrade the HTTP connection for leaderboard publications.
pub(super) async fn leaderboard(
    State(app): State<App>,
    upgrade: WebSocketUpgrade,
) -> super::Result<Response> {
    app.leaderboard_feed
        .upgrade(upgrade, &app.live_slots, Duration::ZERO)
}

// verus-boundary e0c1f016e490ef8b4aa3cf361230dde490dcf9fd4bb2f46061ebd0d1a99217e3 Upgrade the HTTP connection for catalog overview publications.
pub(super) async fn overview(
    State(app): State<App>,
    upgrade: WebSocketUpgrade,
) -> super::Result<Response> {
    app.catalog_overview
        .feed
        .upgrade(upgrade, &app.live_slots, Duration::ZERO)
}

// verus-boundary 1a8a286c223fe9f7b65f4a95987cb18b7439afb14c4308c0b13293795df36f7b Upgrade the HTTP connection for the requested locale and hold its semaphore slot through disconnect.
pub(super) async fn hot(
    State(app): State<App>,
    axum::extract::Query(query): axum::extract::Query<super::LocaleQuery>,
    upgrade: WebSocketUpgrade,
) -> super::Result<Response> {
    app.hot_feed
        .locale(query.resolve()?)?
        .upgrade(upgrade, &app.live_slots, HOT_PUSH_INTERVAL)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use axum::{routing::get, Router};
    use futures_util::StreamExt;
    use serde_json::{json, Value};
    use tokio::{net::TcpListener, sync::oneshot};
    use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

    pub(crate) type Client = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

    #[tokio::test]
    async fn declarations_bind_one_anonymous_session_and_one_opt_in_family() {
        let mut observer = Observer {
            redis: None,
            owner: Uuid::new_v4(),
            current: None,
        };
        let mut event = json!({"type":"presence", "session":Uuid::new_v4().to_string(),
            "state":"waiting", "family":"undisclosed"});
        for (key, invalid) in [
            ("session", "00000000-0000-0000-0000-000000000000"),
            ("type", "research"),
            ("state", "idle"),
            ("family", "private-model-9"),
            ("assignment", "secret"),
        ] {
            let mut bad = event.clone();
            bad[key] = json!(invalid);
            assert!(!observer.declare(&bad.to_string()).await);
            assert!(observer.current.is_none());
        }
        assert!(observer.declare(&event.to_string()).await);
        event["state"] = json!("working");
        assert!(observer.declare(&event.to_string()).await);
        assert!(matches!(observer.current, Some((_, WorkState::Working, _))));
        event["family"] = json!("claude");
        assert!(!observer.declare(&event.to_string()).await);
        event["family"] = json!("undisclosed");
        event["session"] = json!(Uuid::new_v4().to_string());
        assert!(!observer.declare(&event.to_string()).await);
    }

    pub(crate) async fn frame(client: &mut Client) -> Value {
        let frame = time::timeout(Duration::from_secs(7), client.next())
            .await
            .expect("missing pushed snapshot")
            .unwrap()
            .unwrap();
        serde_json::from_str(frame.to_text().unwrap()).unwrap()
    }

    #[tokio::test]
    async fn public_streams_share_capacity_and_send_only_the_latest_changed_rows() {
        let feed = Feed::default();
        let slots = Arc::new(Semaphore::new(1));
        let router_feed = feed.clone();
        let router_slots = slots.clone();
        let endpoint = get(move |ws: WebSocketUpgrade| async move {
            router_feed.upgrade(ws, &router_slots, Duration::from_millis(200))
        });
        let api = Router::new()
            .route("/hot", endpoint.clone())
            .route("/ledger", endpoint);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("ws://{}", listener.local_addr().unwrap());
        let (stop, stopped) = oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, api)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
                .unwrap();
        });
        let rows = |total| json!({"problems":[{"voteCount":total, "voted":false}]});
        feed.publish_distinct(&rows(1));
        let (mut client, _) = connect_async(format!("{base}/hot")).await.unwrap();
        assert_eq!(frame(&mut client).await, rows(1));
        let error = connect_async(format!("{base}/ledger")).await.unwrap_err();
        assert!(
            matches!(error, tokio_tungstenite::tungstenite::Error::Http(r) if r.status() == 503)
        );

        let mut observer = feed.0.subscribe();
        feed.publish_distinct(&rows(1));
        assert!(!observer.has_changed().unwrap());
        feed.publish_distinct(&rows(2));
        feed.publish_distinct(&rows(3));
        assert!(observer.changed().await.is_ok());
        assert_eq!(frame(&mut client).await, rows(3));
        client.close(None).await.unwrap();
        drop(
            time::timeout(Duration::from_secs(3), slots.acquire())
                .await
                .unwrap()
                .unwrap(),
        );
        let (mut next, _) = connect_async(format!("{base}/ledger")).await.unwrap();
        assert_eq!(frame(&mut next).await, rows(3));
        next.close(None).await.unwrap();
        stop.send(()).unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn public_streams_acknowledge_only_peer_close_frames() {
        use tokio_tungstenite::tungstenite::{
            error::ProtocolError,
            protocol::{frame::coding::CloseCode, CloseFrame},
            Error, Message,
        };

        let feed = Feed::default();
        let snapshot = json!({"type":"research", "papers":[], "problems":[]});
        feed.publish_distinct(&snapshot);
        let slots = Arc::new(Semaphore::new(4));
        let permits = slots.clone();
        let api =
            Router::new().route(
                "/live",
                get(move |ws: WebSocketUpgrade| async move {
                    feed.upgrade(ws, &permits, Duration::ZERO)
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/live", listener.local_addr().unwrap());
        let (stop, stopped) = oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, api)
                .with_graceful_shutdown(async { stopped.await.unwrap() })
                .await
                .unwrap()
        });
        let subscribe = || async {
            let (mut client, _) = connect_async(&url).await.unwrap();
            assert_eq!(frame(&mut client).await, snapshot);
            client
        };
        let (mut coded, mut empty, lost, mut invalid) =
            tokio::join!(subscribe(), subscribe(), subscribe(), subscribe());
        let done = CloseFrame {
            code: CloseCode::Normal,
            reason: "done".into(),
        };
        time::timeout(Duration::from_secs(3), async {
            drop(lost);
            invalid.send(Message::Binary(vec![1].into())).await.unwrap();
            let closing = time::Instant::now();
            coded.close(Some(done.clone())).await.unwrap();
            empty.close(None).await.unwrap();
            assert_eq!(
                coded.next().await.unwrap().unwrap(),
                Message::Close(Some(done))
            );
            assert_eq!(empty.next().await.unwrap().unwrap(), Message::Close(None));
            assert!(matches!(
                invalid.next().await,
                Some(Err(Error::Protocol(
                    ProtocolError::ResetWithoutClosingHandshake
                )))
            ));
            drop(slots.acquire_many(4).await.unwrap());
            assert!(closing.elapsed() >= Duration::from_millis(250));
        })
        .await
        .expect("close handshake or slot release timed out");
        subscribe().await.close(None).await.unwrap();
        stop.send(()).unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn websockets_start_at_the_latest_committed_window_and_recover_after_failure() {
        let feed = Feed::default();
        let endpoint = feed.clone();
        let slots = Arc::new(Semaphore::new(2));
        let api =
            Router::new().route(
                "/live",
                get(move |ws: WebSocketUpgrade| async move {
                    endpoint.upgrade(ws, &slots, Duration::ZERO)
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/live", listener.local_addr().unwrap());
        let (stop, stopped) = oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, api)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
                .unwrap()
        });
        let (mut first, _) = connect_async(&url).await.unwrap();
        assert_eq!(frame(&mut first).await, json!({"type":"unavailable"}));
        feed.publish(2, &json!({"total":7}));
        assert_eq!(frame(&mut first).await, json!({"total":7}));
        feed.failed();
        assert_eq!(frame(&mut first).await, json!({"total":7}));
        assert_eq!(frame(&mut first).await, json!({"type":"unavailable"}));
        first.close(None).await.unwrap();
        feed.publish(1, &json!({"total":0}));
        let (mut reconnect, _) = connect_async(&url).await.unwrap();
        assert_eq!(frame(&mut reconnect).await, json!({"total":7}));
        assert_eq!(frame(&mut reconnect).await, json!({"type":"unavailable"}));
        feed.observe(2, 3, &json!({"total":7}));
        feed.observe(2, 2, &json!({"total":7}));
        assert_eq!(frame(&mut reconnect).await, json!({"total":7}));
        feed.publish(3, &json!({"total":8}));
        assert_eq!(frame(&mut reconnect).await, json!({"total":8}));
        reconnect.close(None).await.unwrap();
        stop.send(()).unwrap();
        server.await.unwrap();
    }
}
