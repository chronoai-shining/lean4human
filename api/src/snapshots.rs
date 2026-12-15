use super::*;
use kameo::{
    actor::WeakActorRef,
    error::{ActorStopReason, Infallible},
    message::{Context, Message},
    prelude::{DelegatedReply, ReplySender},
    Actor,
};
use mongodb::bson::DateTime;
use std::future::Future;
use tokio::task::JoinHandle;

pub(super) const WINDOW_MS: i64 = 600_000;

pub(super) trait SnapshotSource: Send + Sync + 'static {
    type Snapshot: Send + 'static;
    type Changes: Default + Send + 'static;

    // verus-boundary 74c71ca9bb796c11d2d1bee5351a2775d5b28dc55cb529936a1e2a08edcbef7f Optional publication hook for sources whose snapshot has a second reader such as the localized watch channel.
    fn installed(&self, _next: &mut Self::Snapshot, _changes: Self::Changes) {}
    const UNAVAILABLE: ApiError;
    const TIMING_OPERATION: &'static str;

    fn shared(&self) -> bool;

    fn load(&self, at: DateTime) -> impl Future<Output = Result<Self::Snapshot>> + Send;
}

// verus-boundary 9126f06253d196dc48a0cbc02c0289e7adb79cb69616217c08d493dd40a835b9 Times only local snapshot work after the window claim, preserving operation logs.
async fn load_snapshot<S: SnapshotSource>(
    source: &S,
    work: impl Future<Output = Result<S::Snapshot>>,
) -> Result<S::Snapshot> {
    let mut job = (!source.shared()).then(|| {
        let name = match S::TIMING_OPERATION {
            "snapshot_hot_problems" => "hot",
            "snapshot_contributors" => "contributors",
            "snapshot_taxonomy" => "taxonomy",
            "research_organization_board" => "organizations",
            _ => "other",
        };
        crate::telemetry::job(name, "periodic")
    });
    let result = crate::logging::timed_result(S::TIMING_OPERATION, work).await;
    if let Some(job) = job.as_mut() {
        job.finish(result.is_ok());
    }
    result
}

pub(super) struct PeriodicSnapshot<S: SnapshotSource> {
    pub(super) source: Arc<S>,
    pub(super) during_refresh: Option<S::Changes>,
    loading: Option<JoinHandle<()>>,
    waiters: Vec<ReplySender<Result<()>>>,
    #[cfg(test)]
    hold: Option<HoldRefresh>,
    snapshots: Snapshots<S::Snapshot>,
    wakeup: Option<JoinHandle<()>>,
}

struct Snapshots<T> {
    latest: Option<T>,
    attempted_window: Option<i64>,
}

impl<T> Default for Snapshots<T> {
    // verus-boundary cd1bcdaf1fde88002c48072caa17fa681b92efa68bfd1e9ed138607b6065f939 Initialize empty storage for the Kameo snapshot and its last attempted clock window.
    fn default() -> Self {
        Self {
            latest: None,
            attempted_window: None,
        }
    }
}

impl<T> Snapshots<T> {
    // verus-boundary e61b4358aec89f7606832e51d2ca91e5388366cd0e829df351336a43e439df3c Claim the window with claim_snapshot_window and install the value returned by the async source.
    async fn update(&mut self, at: DateTime, load: impl Future<Output = Result<T>>) -> Result<()> {
        let window = at.timestamp_millis().div_euclid(WINDOW_MS);
        if !crate::catalog_policy::portal::claim_snapshot_window(&mut self.attempted_window, window)
        {
            return Ok(());
        }
        self.latest = Some(load.await?);
        Ok(())
    }

    // verus-boundary a71bb5a56851e7ff9d98ced50112726aa7bee1804ad8f26c0aab1fdb1f4a8118 Convert the BSON timestamp using advances_window and window_delay for the Tokio timer.
    fn until_next(&self, now: DateTime) -> Duration {
        let millis = now.timestamp_millis();
        if crate::catalog_policy::advances_window(
            self.attempted_window,
            millis.div_euclid(WINDOW_MS),
        ) {
            return Duration::ZERO;
        }
        Duration::from_millis(crate::catalog_policy::portal::window_delay(millis))
    }
}

pub(crate) struct RefreshAt(pub(crate) DateTime);
struct Loaded<T>(Result<T>);
pub(super) struct GetSnapshot;

impl<S: SnapshotSource> Actor for PeriodicSnapshot<S> {
    type Args = S;
    type Error = Infallible;

    // verus-boundary 6c323df64f2937fb9fa6f511007b29105486afac7edbdc2a0d63b120f458c93c Initialize the Kameo actor and schedule its first snapshot read.
    async fn on_start(source: S, actor: ActorRef<Self>) -> std::result::Result<Self, Infallible> {
        let mut board = Self {
            source: Arc::new(source),
            loading: None,
            waiters: Vec::new(),
            during_refresh: None,
            #[cfg(test)]
            hold: None,
            snapshots: Snapshots::default(),
            wakeup: None,
        };
        if !board.source.shared() {
            if let Err(error) = board.refresh(DateTime::now()).await {
                tracing::warn!(
                    event = "snapshot_refresh_failed",
                    source = S::TIMING_OPERATION,
                    code = error.1
                );
            }
            board.schedule(&actor).await;
        }
        Ok(board)
    }

    // verus-boundary 2d0d3440198a48448246c3beb4bbe5a4d5363a953c61141528febb5694e77e51 Abort and join the outstanding Tokio wakeup during Kameo shutdown.
    async fn on_stop(
        &mut self,
        _: WeakActorRef<Self>,
        _: ActorStopReason,
    ) -> std::result::Result<(), Infallible> {
        for task in [self.wakeup.take(), self.loading.take()]
            .into_iter()
            .flatten()
        {
            task.abort();
            let _ = task.await;
        }
        Ok(())
    }
}

impl<S: SnapshotSource> PeriodicSnapshot<S> {
    // verus-boundary 55a7b7264c983bf733d95801a830bc7aa5eeed38e3af499225e8b75d67411d09 Store a completed source snapshot in the Kameo actor mailbox state.
    pub(super) fn replace(&mut self, snapshot: S::Snapshot) {
        self.snapshots.latest = Some(snapshot);
    }

    // verus-boundary e45b801f96df6250df73ad6aade757c2b1c32fcffd64d5c4edffb0c47a5ef6fd Borrow the actor's most recently published snapshot for a read message.
    pub(super) fn latest(&self) -> Option<&S::Snapshot> {
        self.snapshots.latest.as_ref()
    }

    // verus-boundary cd6251e274bcb9fafad438130b8eef405bf06523a36fad81ae07744e0d025f51 Lend the stored snapshot to the Kameo vote-update handler.
    pub(super) fn latest_mut(&mut self) -> Option<&mut S::Snapshot> {
        self.snapshots.latest.as_mut()
    }

    // verus-boundary 2571eeac8c75ce25e7c8091123ee346af7a5d78aa9de267b38e41132a50b7ee8 Time the async source read and forward it to the snapshot cache.
    async fn refresh(&mut self, at: DateTime) -> Result<()> {
        let source = &self.source;
        self.snapshots
            .update(at, async {
                let mut snapshot = load_snapshot(source.as_ref(), source.load(at)).await?;
                source.installed(&mut snapshot, S::Changes::default());
                Ok(snapshot)
            })
            .await
    }

    // verus-boundary 58781ce0866101d5d6003eb080842389c1a906979fdc03e6fa94f194a5b12c92 Attempt a timed refresh and schedule a wakeup using a weak Kameo reference.
    async fn schedule(&mut self, actor: &ActorRef<Self>) {
        if let Some(previous) = self.wakeup.take() {
            previous.abort();
            let _ = previous.await;
        }
        let delay = self.snapshots.until_next(DateTime::now());
        let actor = actor.downgrade();
        // A sleeping sender must release the actor when its last external owner disappears.
        self.wakeup = Some(tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if let Some(actor) = actor.upgrade() {
                let _ = actor.tell(RefreshAt(DateTime::now())).await;
            }
        }));
    }
}

impl<S: SnapshotSource> Message<RefreshAt> for PeriodicSnapshot<S> {
    type Reply = DelegatedReply<Result<()>>;

    // verus-boundary f920ccbddb927808ba4cfebb3805f5055b63dd0a94284d7bea7fb0e441542ef4 Delegate the timed source read to an owned task and return its completion through the actor.
    async fn handle(
        &mut self,
        RefreshAt(at): RefreshAt,
        ctx: &mut Context<Self, Self::Reply>,
    ) -> Self::Reply {
        let (deferred, reply) = ctx.reply_sender();
        if self.loading.is_some() {
            self.waiters.extend(reply);
            return deferred;
        }
        let window = at.timestamp_millis().div_euclid(WINDOW_MS);
        if !crate::catalog_policy::portal::claim_snapshot_window(
            &mut self.snapshots.attempted_window,
            window,
        ) {
            if let Some(reply) = reply {
                reply.send(Ok(()));
            } else if !self.source.shared() {
                // A wall-clock correction can move a timer back into an attempted window.
                self.schedule(ctx.actor_ref()).await;
            }
            return deferred;
        }
        self.waiters.extend(reply);
        self.during_refresh = Some(S::Changes::default());
        let actor = ctx.actor_ref().downgrade();
        let source = self.source.clone();
        #[cfg(test)]
        let hold = self.hold.take();
        self.loading = Some(tokio::spawn(async move {
            let load = source.load(at);
            #[cfg(test)]
            let load = async {
                let result = load.await;
                if let Some(hold) = hold {
                    hold.wait().await;
                }
                result
            };
            let result = load_snapshot(source.as_ref(), load).await;
            if let Some(actor) = actor.upgrade() {
                let _ = actor.tell(Loaded(result)).await;
            }
        }));
        deferred
    }
}

impl<S: SnapshotSource> Message<Loaded<S::Snapshot>> for PeriodicSnapshot<S> {
    type Reply = ();

    // verus-boundary 883bcc30c2d72c099f5282db7216dec0d8b404341a72500a5071e04b580053fb Install the completed read, acknowledge refresh callers and schedule the next clock window.
    async fn handle(&mut self, Loaded(result): Loaded<S::Snapshot>, ctx: &mut Context<Self, ()>) {
        if let Some(task) = self.loading.take() {
            let _ = task.await;
        }
        let changes = self.during_refresh.take().unwrap_or_default();
        let result = result.map(|mut next| {
            self.source.installed(&mut next, changes);
            self.replace(next);
        });
        if let Err(error) = result {
            tracing::warn!(
                event = "snapshot_refresh_failed",
                source = S::TIMING_OPERATION,
                code = error.1
            );
        }
        for waiter in self.waiters.drain(..) {
            waiter.send(result);
        }
        if !self.source.shared() {
            self.schedule(ctx.actor_ref()).await;
        }
    }
}

impl<S: SnapshotSource> Message<GetSnapshot> for PeriodicSnapshot<S>
where
    S::Snapshot: Clone,
{
    type Reply = Result<S::Snapshot>;

    // verus-boundary 3d0b449f062a1bdf51d24ab39e575e49bdfd52f40fac37332839607d6f2da7ec Clone the last value or return the wire error for an unavailable Kameo source.
    async fn handle(&mut self, _: GetSnapshot, _: &mut Context<Self, Self::Reply>) -> Self::Reply {
        self.latest().cloned().ok_or(S::UNAVAILABLE)
    }
}

/// Suspend the next source result before commit to exercise reads and writes against an older view.
#[cfg(test)]
pub(crate) struct HoldRefresh {
    ready: tokio::sync::oneshot::Sender<()>,
    release: tokio::sync::oneshot::Receiver<()>,
}

#[cfg(test)]
impl HoldRefresh {
    pub(crate) fn new() -> (
        Self,
        tokio::sync::oneshot::Receiver<()>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        let (ready, waiting) = tokio::sync::oneshot::channel();
        let (resume, release) = tokio::sync::oneshot::channel();
        (Self { ready, release }, waiting, resume)
    }

    async fn wait(self) {
        let _ = self.ready.send(());
        let _ = self.release.await;
    }
}

#[cfg(test)]
impl<S: SnapshotSource> Message<HoldRefresh> for PeriodicSnapshot<S> {
    type Reply = ();
    async fn handle(&mut self, gate: HoldRefresh, _: &mut Context<Self, ()>) {
        self.hold = Some(gate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAD_DATA: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "test_unavailable");

    fn at(hour: i64, minute: i64, second: i64) -> DateTime {
        DateTime::from_millis(((hour * 60 + minute) * 60 + second) * 1_000)
    }

    #[tokio::test]
    async fn refreshes_on_the_clock_and_keeps_the_last_success_after_a_failed_window() {
        let mut snapshots = Snapshots::default();
        assert_eq!(snapshots.until_next(at(12, 7, 0)), Duration::ZERO);
        snapshots
            .update(at(12, 7, 0), async { Ok(at(12, 7, 0)) })
            .await
            .unwrap();
        assert_eq!(snapshots.until_next(at(12, 7, 0)), Duration::from_secs(180));
        snapshots
            .update(at(12, 9, 59), async { panic!("early refresh") })
            .await
            .unwrap();
        assert_eq!(snapshots.until_next(at(12, 10, 3)), Duration::ZERO);
        assert!(snapshots
            .update(at(12, 10, 3), async { Err(BAD_DATA) })
            .await
            .is_err());
        snapshots
            .update(at(12, 11, 0), async { panic!("retried a failed window") })
            .await
            .unwrap();
        assert_eq!(snapshots.latest, Some(at(12, 7, 0)));
        assert_eq!(
            snapshots.until_next(at(12, 10, 3)),
            Duration::from_secs(597)
        );
        snapshots
            .update(at(12, 50, 0), async { Ok(at(12, 50, 0)) })
            .await
            .unwrap();
        assert_eq!(snapshots.until_next(at(12, 59, 59)), Duration::from_secs(1));
        assert_eq!(snapshots.until_next(at(13, 0, 0)), Duration::ZERO);
    }

    struct TestSource {
        fail_at: Option<DateTime>,
    }

    impl SnapshotSource for TestSource {
        type Snapshot = DateTime;
        type Changes = ();
        const UNAVAILABLE: ApiError = BAD_DATA;
        const TIMING_OPERATION: &'static str = "snapshot_test";

        fn shared(&self) -> bool {
            false
        }

        async fn load(&self, at: DateTime) -> Result<DateTime> {
            if Some(at) == self.fail_at {
                return Err(BAD_DATA);
            }
            Ok(at)
        }
    }

    #[tokio::test]
    async fn only_actual_snapshot_loads_produce_timing_samples() {
        let failed_window = at(12, 10, 0);
        let mut board = PeriodicSnapshot {
            source: Arc::new(TestSource {
                fail_at: Some(failed_window),
            }),
            during_refresh: None,
            loading: None,
            waiters: Vec::new(),
            #[cfg(test)]
            hold: None,
            snapshots: Snapshots::default(),
            wakeup: None,
        };
        let ((), records) = crate::logging::tests::capture(async {
            board.refresh(at(12, 0, 0)).await.unwrap();
            board.refresh(at(12, 9, 0)).await.unwrap();
            assert!(board.refresh(failed_window).await.is_err());
            board.refresh(at(12, 11, 0)).await.unwrap();
        })
        .await;
        assert_eq!(board.latest(), Some(&at(12, 0, 0)));
        let outcomes: Vec<_> = records
            .iter()
            .map(|record| &record["fields"])
            .filter(|fields| fields["event"] == "operation_timing")
            .map(|fields| {
                assert_eq!(fields["operation"], "snapshot_test");
                assert!(fields["duration_ms"].as_f64().unwrap() >= 0.0);
                fields["outcome"].as_str().unwrap()
            })
            .collect();
        assert_eq!(outcomes, ["ok", "error"]);
    }

    #[tokio::test]
    async fn startup_publishes_and_the_wakeup_does_not_keep_the_actor_alive() {
        let actor = PeriodicSnapshot::spawn(TestSource { fail_at: None });
        let first = actor.ask(GetSnapshot).await.unwrap();
        let next = DateTime::from_millis(first.timestamp_millis() + WINDOW_MS);
        actor.ask(RefreshAt(next)).await.unwrap();
        assert_eq!(actor.ask(GetSnapshot).await.unwrap(), next);

        let lifetime = actor.downgrade();
        drop(actor);
        tokio::time::timeout(Duration::from_secs(1), lifetime.wait_for_shutdown())
            .await
            .expect("wakeup task held the actor alive");
    }
}
