//! Coordinate rebuildable public views. The subscriber never runs a database query:
//! each feed keeps a single pending notification while its own worker is busy.
use crate::catalog_policy::{self, PublicCatalogChange};
use crate::{
    leaderboard, problems,
    stats_redis::{Claim, FeedKind, Notice, SharedSnapshot, SiteRedis},
    votes, App, Result, Settings,
};
use mongodb::bson::DateTime;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use summer::tracing;
use tokio::{
    sync::Notify,
    time::{sleep, Instant},
};

#[derive(Clone, Default)]
pub(crate) struct PublicStats(Option<SiteRedis>);

impl PublicStats {
    // verus-boundary a95ef29f222be282c047bc7c3fcbb5d8ec4be03da127ac72d1219eefac9d24c2 Read optional Redis connection settings and construct the TLS-aware shared transport.
    pub(crate) fn new(
        env: &Settings,
        database: &str,
        organization: Option<&str>,
    ) -> std::result::Result<Self, &'static str> {
        let redis = env
            .get("REDIS_URL")
            .map(|url| {
                // MongoDB database names cannot contain NUL. This keeps a personal
                // deployment distinct from every organization sharing this Redis.
                let scoped = organization.map(|org| format!("{org}\0{database}"));
                SiteRedis::new(
                    url,
                    scoped.as_deref().unwrap_or(database),
                    env.get("REDIS_CA_FILE").map(String::as_str),
                )
            })
            .transpose()
            .map_err(|_| "public_stats_redis_config")?;
        Ok(Self(redis))
    }

    // verus-boundary 184d917636970b7fb679c41541355df7be098f7c06e2ea9464ce7701988903ca Shares the optional deployment-scoped Redis manager with the GitHub file router.
    pub(crate) fn redis(&self) -> Option<SiteRedis> {
        self.0.clone()
    }

    // verus-boundary 043127c3ca70b80fac5b34fef65f20aa3035f4bc331336aee276df8961d499e4 Expose whether this deployment configured a shared transport.
    pub(crate) fn enabled(&self) -> bool {
        self.0.is_some()
    }

    // verus-boundary a818b0c64d3f63c11427c9eea8b2a886adc710c4040e0510907ef01f3bbc5b46 Notify Redis of a durable source change and log a failed delivery.
    pub(crate) async fn changed(&self, kind: FeedKind) {
        if let Some(redis) = &self.0 {
            if redis.invalidate(kind).await.is_err() {
                tracing::warn!(event = "public_stats_notify_failed", ?kind);
            }
        }
    }

    // If the timer already won, the completed projection still needs a new read.
    // verus-boundary 3c54248ee09cba5c21e0bd1e912d338dfa12aac889d33a7cc46e46d117ddaf49 Claim the Redis calibration window on completion or notify the current feed on a late completion or transport failure.
    pub(crate) async fn honors_rebuilt(&self, window: i64) {
        if let Some(redis) = &self.0 {
            if !matches!(redis.calibrate(FeedKind::Honors, window).await, Ok(true)) {
                self.changed(FeedKind::Honors).await;
            }
        }
    }

    // verus-boundary f234bc822c9b83b4125932318bfe6f21935e511e42e322fe1fb23f1f99a26629 Send the committed vote identifier to the shared feed and log delivery failures.
    pub(crate) async fn voted(&self, problem_id: &str) {
        if let Some(redis) = &self.0 {
            if redis.invalidate_vote(problem_id).await.is_err() {
                tracing::warn!(event = "public_stats_vote_notify_failed");
            }
        }
    }

    // verus-boundary 1f4017cebe69e79397a6b4c59a7db40166604aa409a016f4fe14186d3bca3107 Dispatch public change notifications selected by the verified catalog_change_affects.
    async fn catalog_update(&self, change: PublicCatalogChange) {
        let affected = [FeedKind::Hot, FeedKind::Ledger, FeedKind::Taxonomy]
            .into_iter()
            .filter(|kind| catalog_policy::catalog_change_affects(change, *kind));
        futures_util::future::join_all(affected.map(|kind| self.changed(kind))).await;
    }

    // verus-boundary f9dc40f9d68af4c3479ada0a41b9a91eeda78d7379f212732272a9a041de4130 Forward a durable membership transition to the catalog change publisher.
    pub(crate) async fn catalog_changed(&self) {
        self.catalog_update(PublicCatalogChange::Membership).await;
    }

    // verus-boundary 7527b2495b3a8fabeef350176bb107dd3bbe2e348fd9b132fe90e258948371d9 Forward a durable metadata transition to the catalog change publisher.
    pub(crate) async fn metadata_changed(&self) {
        self.catalog_update(PublicCatalogChange::Metadata).await;
    }

    // verus-boundary 71d9e8913bf25e32db2f0f1f274e7ec77b8e28a7f048aede517de740b75242d5 Forward a confirmed verdict to the catalog change publisher.
    pub(crate) async fn settled(&self) {
        self.catalog_update(PublicCatalogChange::Verdict).await;
    }
}

#[derive(Default)]
struct Wake {
    event: Notify,
    reconnect: AtomicBool,
}

impl Wake {
    // verus-boundary 8122744713b54abd16caf1f43e56c6b18e4fdb2f9bb08c5f9805ab5d618dc279 Coalesce a subscriber connection signal using an atomic marker and Tokio Notify.
    fn connected(&self) {
        self.reconnect.store(true, Ordering::Release);
        self.event.notify_one();
    }
}

// verus-boundary a474138c1ac33829b3989e723c2075cf0b64392dc5fee437895c4bd72c2b7730 Read the MongoDB-backed source corresponding to the requested shared feed.
async fn build(app: &App, kind: FeedKind, votes: Option<(&[u8], &[String])>) -> Result<Vec<u8>> {
    // Full invalidations and calibration share a queue. Only a vote batch
    // identifies the trigger after coalescing.
    let mut job = match kind {
        FeedKind::Hot if votes.is_some() => crate::telemetry::job("hot", "event"),
        FeedKind::Hot => crate::telemetry::job("hot", "unknown"),
        FeedKind::Honors => crate::telemetry::job("honors", "unknown"),
        FeedKind::Ledger => crate::telemetry::job("ledger", "unknown"),
        FeedKind::Taxonomy => unreachable!("taxonomy is local"),
    };
    let result = match kind {
        FeedKind::Hot => votes::build_shared(app, votes).await,
        FeedKind::Honors => leaderboard::build_shared(app).await,
        FeedKind::Ledger => app.catalog_overview.build_shared().await,
        FeedKind::Taxonomy => unreachable!("taxonomy is local"),
    };
    job.finish(result.is_ok());
    result
}

// verus-boundary 6daeb3c459f92269a6739a215974a26549ad2edffc763f02b59779eab63189ce Apply the Redis payload to its Kameo actor or the ledger WebSocket feed.
async fn install(app: &App, kind: FeedKind, bytes: &[u8]) -> Result<()> {
    match kind {
        FeedKind::Hot => votes::apply_shared(app, bytes).await,
        FeedKind::Honors => leaderboard::apply_shared(app, bytes).await,
        FeedKind::Ledger => app.catalog_overview.apply_shared(bytes),
        FeedKind::Taxonomy => unreachable!("taxonomy is local"),
    }
}

#[derive(Default)]
struct Replica {
    installed: Option<(String, u64)>,
    fallback_window: Option<i64>,
}

impl Replica {
    // verus-boundary ebc8863526326233f0e7728a768decbba7f7c9668b59067c770e61cfe7bab1b1 Propagate a failed source read through the watch channel used by this snapshot's websocket clients.
    fn failed(app: &App, kind: FeedKind) {
        match kind {
            FeedKind::Ledger => app.catalog_overview.feed.failed(),
            FeedKind::Honors => app.leaderboard_feed.failed(),
            FeedKind::Hot | FeedKind::Taxonomy => (),
        }
    }

    // verus-boundary dfdf3af7d4497b24b5c7a2e076c2aab6d4787ccb75b9fee927e4610092782d07 Apply an immutable Redis result when the verified public_snapshot_fresh admits its version.
    async fn receive(
        &mut self,
        app: &App,
        kind: FeedKind,
        snapshot: &SharedSnapshot,
    ) -> Result<()> {
        let current = self.installed.as_ref();
        let failed =
            catalog_policy::public_snapshot_failed(snapshot.failed_revision, snapshot.revision);
        let same_version = current.is_some_and(|(epoch, revision)| {
            epoch == &snapshot.epoch && *revision == snapshot.revision
        });
        if crate::catalog_policy::public_snapshot_fresh(
            current.is_some_and(|(epoch, _)| epoch == &snapshot.epoch),
            current.map_or(0, |(_, revision)| *revision),
            snapshot.revision,
        ) {
            install(app, kind, &snapshot.bytes).await?;
            self.installed = Some((snapshot.epoch.clone(), snapshot.revision));
        } else if !same_version {
            return Ok(());
        }
        if failed {
            Self::failed(app, kind);
        }
        Ok(())
    }

    // verus-boundary aed613520049feda5acc84eb2b691f3f32d6f9d16acd3ebbb01bf8d88d39a177 Refresh local data on Redis failure under the verified advances_window rule.
    async fn disconnected(&mut self, app: &App, kind: FeedKind) -> Result<()> {
        let window = DateTime::now()
            .timestamp_millis()
            .div_euclid(crate::snapshots::WINDOW_MS);
        if !catalog_policy::advances_window(self.fallback_window, window) {
            return Ok(());
        }
        // The Mongo ledger already elects one writer and exposes its latest publication.
        if kind == FeedKind::Ledger {
            app.catalog_overview.refresh(DateTime::now()).await?;
        } else {
            let bytes = build(app, kind, None).await?;
            install(app, kind, &bytes).await?;
        }
        self.fallback_window = Some(window);
        self.installed = None;
        Ok(())
    }

    // verus-boundary d4fffbc8c3ca517d3bedea672190c995dbe856397f3c662d1d9758485d6b6323 Claim or observe a Redis snapshot, run its authoritative source read under lease renewal, and install the committed publication.
    async fn sync(
        &mut self,
        app: &App,
        redis: &SiteRedis,
        kind: FeedKind,
    ) -> Result<Option<Duration>> {
        match redis.claim(kind).await {
            Ok(Claim::Current(snapshot)) => {
                if let Err(error) = self.receive(app, kind, &snapshot).await {
                    // A decoded Redis hash can still contain an incompatible payload.
                    let _ = redis.invalidate(kind).await;
                    return Err(error);
                }
                Ok(None)
            }
            Ok(Claim::Busy(remaining, failed)) => {
                // The lease covers the next build. The last completed publication
                // may already be newer than this replica's installed version.
                match redis.latest(kind).await {
                    Ok(Some(snapshot)) => self.receive(app, kind, &snapshot).await?,
                    Ok(None) if failed => Self::failed(app, kind),
                    _ => (),
                }
                Ok(Some(remaining.max(Duration::from_millis(100))))
            }
            Ok(Claim::Build(ticket)) => {
                if let Some(previous) = &ticket.previous {
                    // A bad previous payload must let the owner rebuild current facts.
                    let _ = self.receive(app, kind, previous).await;
                }
                let changes = ticket
                    .previous
                    .as_ref()
                    .zip(ticket.vote_ids.as_deref())
                    .map(|(previous, ids)| (previous.bytes.as_slice(), ids));
                let started = std::time::Instant::now();
                let result = tokio::select! {
                    result = build(app, kind, changes) => result,
                    () = redis.until_lease_lost(&ticket) => return Ok(Some(Duration::ZERO)),
                };
                tracing::info!(
                    event = "public_stats_build",
                    ?kind,
                    incremental = changes.is_some(),
                    success = result.is_ok(),
                    duration_ms = started.elapsed().as_millis() as u64
                );
                let bytes = match result {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        // All replicas observe the same cooldown after a failed query.
                        if matches!(redis.failed(&ticket).await, Ok(true)) {
                            Self::failed(app, kind);
                        }
                        return Err(error);
                    }
                };
                if redis.publish(&ticket, &bytes).await.is_err() {
                    tracing::warn!(event = "public_stats_publish_failed", ?kind);
                }
                // Read what actually won, including when another writer took over.
                Ok(Some(Duration::from_millis(100)))
            }
            Err(_) => {
                if let Err(error) = self.disconnected(app, kind).await {
                    Self::failed(app, kind);
                    return Err(error);
                }
                Ok(None)
            }
        }
    }
}

// verus-boundary 320c8e68add87cadecf210aaeb7acf7cb2c4c74ddc08dd0e09027858906167b1 Merge Tokio notifications and schedule lease or error recovery for this replica and feed.
async fn worker(app: &App, redis: &SiteRedis, kind: FeedKind, wake: &Wake) {
    let mut state = Replica::default();
    let mut retry = None;
    loop {
        if let Some(delay) = retry.take() {
            tokio::select! { _ = sleep(delay) => {}, _ = wake.event.notified() => {} }
        } else {
            wake.event.notified().await;
        }
        // Coalesce the whole incoming burst; a queued later write remains visible
        // in Redis even if its single wake permit is consumed here.
        sleep(Duration::from_millis(120)).await;
        if wake.reconnect.swap(false, Ordering::AcqRel)
            && catalog_policy::shared_stats_payload(kind)
        {
            // A restarted service can reconnect to a Redis instance whose last
            // snapshot predates durable writes made while every subscriber was down.
            let _ = redis.invalidate(kind).await;
        }
        let result = if !catalog_policy::shared_stats_payload(kind) {
            let mut job = crate::telemetry::job("taxonomy", "unknown");
            let refresh = problems::refresh_taxonomy(app).await;
            job.finish(refresh.is_ok());
            refresh.map(|_| None)
        } else {
            state.sync(app, redis, kind).await
        };
        match result {
            Ok(delay) => retry = delay,
            Err(error) => {
                tracing::warn!(event = "public_stats_refresh_failed", ?kind, code = error.1);
                // Protect MongoDB while retaining the dirty generation and the last
                // successful result. Further writes cannot shorten this backoff.
                sleep(Duration::from_secs(15)).await;
                retry = Some(Duration::ZERO);
            }
        }
    }
}

// Cold starts and notifications remain immediate. Honors normally starts
// when the projection finishes. The timer covers failed or late rebuilds.
// verus-boundary e6418fc94ed7b81b45f0a0115c0d3e84f0e6bd0b90da25dacac9e0e8cc4dbf56 Convert the verified calibration_delay for a feed to a Tokio timer duration.
fn next_calibration(kind: FeedKind, now: i64) -> Duration {
    Duration::from_millis(crate::catalog_policy::portal::calibration_delay(now, kind))
}

// verus-boundary c16f833ad4db9b3f5460a5843eba677f6abe232ef94e30c0888cd74ffa318c67 Schedule each feed with the verified calibration_delay and publish its UTC window via Redis.
async fn calibrate(redis: &SiteRedis, kind: FeedKind, wake: &Wake) {
    loop {
        let now = DateTime::now().timestamp_millis();
        let next = Instant::now() + next_calibration(kind, now);
        let window = now.div_euclid(crate::snapshots::WINDOW_MS);
        if redis.calibrate(kind, window).await.is_err() {
            wake.event.notify_one();
        }
        tokio::time::sleep_until(next).await;
    }
}

// verus-boundary 5babbc7b4fbac687560a65b6572e644ece581c223711f99a73d0cf778b535e64 Run the listener and per-feed calibration timers and workers under the shutdown future.
pub(crate) async fn run(app: &App) {
    let Some(redis) = app.public_stats.0.as_ref() else {
        tokio::join!(
            app.catalog_overview.run(),
            app.public_problems.receipts.run(app)
        );
        return;
    };
    use FeedKind::*;
    let feeds = [Hot, Honors, Ledger, Taxonomy].map(|kind| (kind, Wake::default()));
    for (_, entry) in &feeds {
        entry.event.notify_one();
    }
    let listen = redis.listen(|notice| match notice {
        Notice::Connected => {
            app.public_problems.receipts.wake.notify_one();
            feeds.iter().for_each(|(_, wake)| wake.connected());
        }
        Notice::Receipts => app.public_problems.receipts.wake.notify_one(),
        Notice::Invalidated(kind) | Notice::Published(kind) => {
            if let Some((_, wake)) = feeds.iter().find(|(k, _)| *k == kind) {
                wake.event.notify_one();
            }
        }
    });
    tokio::join!(
        listen,
        app.public_problems.receipts.run(app),
        futures_util::future::join_all(
            feeds
                .iter()
                .map(|(kind, wake)| calibrate(redis, *kind, wake))
        ),
        worker(app, redis, Hot, &feeds[0].1),
        worker(app, redis, Honors, &feeds[1].1),
        worker(app, redis, Ledger, &feeds[2].1),
        worker(app, redis, Taxonomy, &feeds[3].1),
    );
}

#[cfg(test)]
mod namespace_tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn periodic_honors_fallback_leaves_time_for_projection_before_hot_refresh() {
        use FeedKind::*;
        for (now, boundary) in [
            (599_999, 600_000),
            (600_000, 1_200_000),
            (605_000, 1_200_000),
            (1_205_015, 1_800_000),
        ] {
            for kind in [Ledger, Taxonomy] {
                assert_eq!(
                    now + next_calibration(kind, now).as_millis() as i64,
                    boundary
                );
            }
            assert_eq!(
                now + next_calibration(Honors, now).as_millis() as i64,
                boundary + 4_000
            );
            assert_eq!(
                now + next_calibration(Hot, now).as_millis() as i64,
                boundary + 5_000
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn honors_completion_coalesces_with_the_timer_and_repairs_a_late_projection() {
        let mut env = Settings::default();
        env.insert("REDIS_URL".into(), std::env::var("TEST_REDIS_URL").unwrap());
        let db = Uuid::new_v4().to_string();
        let stats = PublicStats::new(&env, &db, None).unwrap();
        let peer = PublicStats::new(&env, &db, None).unwrap().redis().unwrap();
        let kind = FeedKind::Honors;
        stats.honors_rebuilt(1).await;
        let Claim::Build(initial) = peer.claim(kind).await.unwrap() else {
            panic!("completion must prompt a build")
        };
        assert!(peer.publish(&initial, b"fresh").await.unwrap());
        assert!(!peer.calibrate(kind, 1).await.unwrap());
        assert!(matches!(peer.claim(kind).await.unwrap(), Claim::Current(_)));

        assert!(peer.calibrate(kind, 2).await.unwrap());
        let Claim::Build(fallback) = peer.claim(kind).await.unwrap() else {
            panic!("a missing completion must not block calibration")
        };
        assert!(peer.publish(&fallback, b"fallback").await.unwrap());
        stats.honors_rebuilt(2).await;
        let Claim::Build(repair) = peer.claim(kind).await.unwrap() else {
            panic!("a late completion must refresh the fallback")
        };
        assert!(peer.publish(&repair, b"repaired").await.unwrap());
        stats.changed(kind).await;
        assert!(matches!(peer.claim(kind).await.unwrap(), Claim::Build(_)));
        peer.clear_fixture(kind).await;
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
    async fn hot_query_failure_retains_the_board_until_shared_retry() {
        use crate::auth::tests::{defaults, mongo_fixture};
        use crate::test_http::public_stats::{enable_redis, hot_read, Replica as Server};
        use axum::http::{HeaderMap, Method};
        use mongodb::bson::{doc, Document};
        use serde_json::Value;

        let (mut env, db) = mongo_fixture().await;
        enable_redis(&mut env);
        let app = crate::Application::new(defaults(), &env).await.unwrap();
        let redis = app.public_stats.redis().unwrap();
        let kind = FeedKind::Hot;
        let catalog = db.collection::<Document>("proofProblems");
        let id = "L4H-20261207-120000-ABCD-Retained";
        let problem = doc! {"problemId":id,"stage":"ready","title":"Retained",
        "publicEvidence": {"version": 1_i64, "status": "unproved"}};
        catalog.insert_one(problem.clone()).await.unwrap();
        let mut owner = Replica::default();
        owner.sync(&app, &redis, kind).await.unwrap();
        owner.sync(&app, &redis, kind).await.unwrap();

        // Fail the actual aggregation, leaving the previously published revision intact.
        catalog.drop().await.unwrap();
        db.collection::<Document>("badSource")
            .insert_one(doc! {"broken":123})
            .await
            .unwrap();
        db.run_command(doc! {"create":"proofProblems", "viewOn":"badSource",
        "pipeline":[{"$replaceWith":"$broken"}]})
            .await
            .unwrap();
        redis.invalidate(kind).await.unwrap();
        assert_eq!(
            owner.sync(&app, &redis, kind).await.unwrap_err().1,
            "database_unavailable"
        );
        assert!(matches!(
            redis.claim(kind).await.unwrap(),
            Claim::Busy(_, true)
        ));

        let server = Server::start(app).await;
        let path = "/api/v1/problems/hot";
        let guest = HeaderMap::new();
        let before = server
            .request(Method::GET, path, &guest, Value::Null, 200)
            .await;
        assert_eq!(before["problems"][0]["problemId"], id);
        let mut socket = server.subscribe("/api/v1/problems/hot/live").await;
        let initial = hot_read(&mut socket, |rows| rows.len() == 1).await;
        assert_eq!(initial[0]["problemId"], id);

        catalog.drop().await.unwrap();
        catalog
            .insert_many([
                problem,
                doc! {"problemId":"L4H-20261207-120001-ABCD-Recovered",
                "stage":"ready","title":"Recovered",
                "publicEvidence": {"version": 1_i64, "status": "unproved"}},
            ])
            .await
            .unwrap();
        // No explicit invalidation: only the running worker can recover this change.
        let updated = tokio::time::timeout(
            Duration::from_secs(30),
            hot_read(&mut socket, |rows| rows.len() == 2),
        )
        .await
        .unwrap();
        let after = server
            .request(Method::GET, path, &guest, Value::Null, 200)
            .await;
        assert_eq!(after["problems"].as_array().unwrap(), &updated);
        socket.close(None).await.unwrap();
        server.stop().await;
        redis.clear_fixture(kind).await;
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI and TEST_REDIS_URL"]
    async fn busy_reader_installs_previous_publication_before_next_lease_releases() {
        use crate::auth::tests::{browser, defaults, mongo_fixture};
        use crate::test_http::{expect, public_stats::enable_redis};
        use axum::http::{HeaderMap, Method};
        use mongodb::bson::{doc, Document};
        use serde_json::Value;

        let (mut env, db) = mongo_fixture().await;
        enable_redis(&mut env);
        let app = crate::Application::new(defaults(), &env).await.unwrap();
        let redis = app.public_stats.redis().unwrap();
        let mut reader = Replica::default();
        let kind = FeedKind::Hot;
        let catalog = db.collection::<Document>("proofProblems");
        let id = "L4H-20261202-120105-ABCD-LiveLease";
        let path = "/api/v1/problems/hot";
        let guest = HeaderMap::new();

        catalog
            .insert_one(
                doc! {"problemId": id, "stage":"ready", "title":"Published problem",
                "tags":[], "subjects":[]},
            )
            .await
            .unwrap();
        reader.sync(&app, &redis, kind).await.unwrap();
        reader.sync(&app, &redis, kind).await.unwrap();
        let first = redis.latest(kind).await.unwrap().unwrap();
        assert_eq!(
            expect(&app, Method::GET, path, &guest, Value::Null, 200).await["problems"][0]
                ["voteCount"],
            0
        );

        let voter = browser(&app, "voter-during-lease", None);
        expect(
            &app,
            Method::PUT,
            &format!("/api/v1/problems/{id}/vote"),
            &voter,
            Value::Null,
            204,
        )
        .await;
        let Claim::Build(next) = redis.claim(kind).await.unwrap() else {
            panic!("expected second build lease")
        };
        let rows = votes::build_shared(&app, None).await.unwrap();
        assert!(redis.publish(&next, &rows).await.unwrap());
        redis.invalidate(kind).await.unwrap();
        let Claim::Build(held) = redis.claim(kind).await.unwrap() else {
            panic!("expected third build lease")
        };
        reader.sync(&app, &redis, kind).await.unwrap();
        assert!(redis.renew(&held).await.unwrap());
        let second = expect(&app, Method::GET, path, &guest, Value::Null, 200).await;
        assert_eq!(second["problems"][0]["problemId"], id);
        assert_eq!(second["problems"][0]["voteCount"], 1);
        reader.receive(&app, kind, &first).await.unwrap();
        assert_eq!(
            expect(&app, Method::GET, path, &guest, Value::Null, 200).await,
            second
        );
        redis.clear_fixture(kind).await;
        db.drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL"]
    async fn organizations_with_same_database_cannot_read_each_others_snapshots() {
        let mut env = Settings::default();
        env.insert("REDIS_URL".into(), std::env::var("TEST_REDIS_URL").unwrap());
        let db = Uuid::new_v4().to_string();
        let owner = PublicStats::new(&env, &db, Some("organization-a")).unwrap();
        let peer = PublicStats::new(&env, &db, Some("organization-a")).unwrap();
        let other = PublicStats::new(&env, &db, Some("organization-b")).unwrap();
        let personal = PublicStats::new(&env, &db, None).unwrap();
        let redis = owner.0.as_ref().unwrap();
        let Claim::Build(ticket) = redis.claim(FeedKind::Hot).await.unwrap() else {
            panic!("cold feed should grant the build lease")
        };
        assert!(redis.publish(&ticket, b"public-in-a").await.unwrap());
        assert_eq!(
            peer.redis()
                .unwrap()
                .latest(FeedKind::Hot)
                .await
                .unwrap()
                .as_ref()
                .map(|s| s.bytes.as_slice()),
            Some(b"public-in-a".as_slice())
        );
        assert!(other
            .redis()
            .unwrap()
            .latest(FeedKind::Hot)
            .await
            .unwrap()
            .is_none());
        assert!(personal
            .redis()
            .unwrap()
            .latest(FeedKind::Hot)
            .await
            .unwrap()
            .is_none());
        redis.clear_fixture(FeedKind::Hot).await;
    }
}
