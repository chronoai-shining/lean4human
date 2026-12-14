use summer::tracing;
pub(crate) mod file_reads;
pub(crate) mod github;
mod quota;
mod target;
pub(crate) use target::FailedReviewEvidence;
pub(crate) use target::{complete_review_packets, publication_manuscript};

use crate::{problem_ids, publishing::Frozen};
use futures_util::TryStreamExt;
use github::{
    Failure, FailureCode, GitHub, ReadSession, Repository, Session, TemplatePin, WorkflowHook,
};
use kameo::{
    actor::{ActorRef, Spawn},
    error::Infallible,
    message::{Context, Message},
    Actor,
};
use mongodb::{
    bson::{doc, oid::ObjectId, serialize_to_document, DateTime, Document},
    options::{CollectionOptions, IndexOptions, ReturnDocument, WriteConcern},
    Collection, Database, IndexModel,
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, time::Duration};
use tokio::sync::{Notify, OnceCell};
use tokio::time::Instant;
use url::Url;

pub use github::ConfigError;
#[cfg(test)]
pub(crate) use github::PROOF_GATE_CONTEXT;
pub(crate) use github::{repository_owner, ProofAccess};
const CREATION_PREFIX: &str = "Lean4Human publication ";
const SOURCE_REVIEW_MERGE_AUTHORIZED: &str = "sourceReviewMergeAuthorized";
pub(crate) const SOURCE_CORRECTION_WRITING: &str = "sourceCorrection.writing";
pub(crate) const PROBLEM_INPUT_WORKFLOW: &str =
    ".github/workflows/layer-lean4human-problem-input.yml";

const PUBLISHER_WORKER: &str = "publication-completion";
const PUBLISHER_LEASE_MS: i64 = 120_000;
const PUBLISHER_RENEW_INTERVAL: Duration = Duration::from_secs(30);
const PUBLISHER_LEASE_GUARD: Duration = Duration::from_secs(90);
// Most template roots become readable within six seconds (#673).
const INITIAL_TREE_FIRST_DELAY_MS: i64 = 6_100;
const INITIAL_TREE_RETRY_MS: i64 = 15_000;
const PUBLISHER_RECOVERY_INTERVAL: Duration = Duration::from_secs(60);
const PUBLISHER_DEFERRAL_RETRY: Duration = Duration::from_secs(5);

pub struct ProblemProvisioner {
    pub(crate) public_stats: crate::stats::PublicStats,
    problems: Collection<Publication>,
    github: Option<GitHub>,
    publisher_wakeup: Notify,
    pending_publisher_index: OnceCell<()>,
    publisher_workers: Collection<Document>,
}

#[derive(Clone, Copy)]
enum PublicationWork<'a> {
    Start,
    Resume,
    ConfirmedAbsent(&'a str),
    PaperDelivery,
    DueRoot(i64),
}

pub(crate) struct PublisherWorker {
    app: crate::App,
    owner: ObjectId,
    pending_reset: Option<DateTime>,
}

pub(crate) struct VerifyPublisherInbox;

impl Actor for PublisherWorker {
    type Args = crate::App;
    type Error = Infallible;

    // verus-boundary 481e59be042faeab7bbdd4cb6a61e28351d9d04ce0167400a19f92509784c604 Allocates the MongoDB lease owner identifier when Kameo starts this process's publisher worker.
    async fn on_start(app: Self::Args, _: ActorRef<Self>) -> Result<Self, Infallible> {
        Ok(Self {
            app,
            owner: ObjectId::new(),
            pending_reset: None,
        })
    }
}

impl Message<VerifyPublisherInbox> for PublisherWorker {
    type Reply = Result<Option<Duration>, ResumeError>;

    // verus-boundary 08dec23ee41ca430f779096bf1caf06c40dcc17ccbd5a50c306739c345f6d40a Runs the elected publisher against MongoDB and races the inbox work with lease renewal in Tokio.
    async fn handle(
        &mut self,
        _: VerifyPublisherInbox,
        _: &mut Context<Self, Self::Reply>,
    ) -> Self::Reply {
        let start = Instant::now();
        let app = self.app.clone();
        let provisioner = &app.problem_provisioner;
        let claim = tokio::time::timeout_at(
            start + PUBLISHER_LEASE_GUARD,
            provisioner.claim_publisher_worker(self.owner),
        )
        .await
        .map_err(|_| ResumeError::Database)
        .flatten();
        // A failed write must not let this actor submit another provider request.
        // Claiming first keeps the lease alive between retries on a healthy MongoDB.
        if self.pending_reset.is_some() {
            return Ok(Some(self.persist_reset().await));
        }
        let (acquired, row) = claim?;
        if !acquired {
            let delay = row
                .get_datetime("deferredUntil")
                .ok()
                .map_or(PUBLISHER_RECOVERY_INTERVAL, |until| until_reset(*until));
            return Ok(Some(delay));
        }
        publisher_retry_key()
            .scope(Cell::new(None), async {
                let execution = async {
                    provisioner.process_pending_publishers(&app).await?;
                    if publisher_retry_at().is_none() {
                        provisioner.process_due_initial_trees().await?;
                    }
                    if publisher_retry_at().is_none() {
                        crate::papers::execution::deliver_pending(&app)
                            .await
                            .map_err(|error| {
                                tracing::error!(
                                    event = "paper_plan_delivery_failed",
                                    code = error.1
                                );
                                ResumeError::Database
                            })?;
                    }
                    Ok(())
                };
                let renew = provisioner.maintain_publisher_lease(self.owner, start);
                let result = tokio::select! {
                    biased;
                    error = renew => Err(error),
                    result = execution => result,
                };
                if let Some(reset) = publisher_retry_at() {
                    let until = DateTime::from_millis(reset.saturating_mul(1000));
                    // The provider's deadline belongs to the installation. A response can be
                    // recorded by its observer even if that observer no longer holds the lease.
                    self.pending_reset = Some(until);
                    return Ok(Some(self.persist_reset().await));
                }
                result?;
                Ok(None)
            })
            .await
    }
}

impl PublisherWorker {
    // verus-boundary 266ca3721bd207ba0cc974f60be6b0e10d16a78eb3fa5d881358a3a06eecd996 Records the pending GitHub deadline in MongoDB and waits using the verified publisher delay.
    async fn persist_reset(&mut self) -> Duration {
        let until = self.pending_reset.expect("observed provider reset");
        for _ in 0..2 {
            let saved = tokio::time::timeout(
                PUBLISHER_DEFERRAL_RETRY,
                self.app.problem_provisioner.defer_publisher_work(until),
            )
            .await;
            if matches!(saved, Ok(Ok(()))) {
                self.pending_reset = None;
                return until_reset(until);
            }
            tracing::warn!(event = "publisher_completion_deferral_pending",
                rate_limit_reset = until.timestamp_millis() / 1000, outcome = ?saved);
        }
        PUBLISHER_DEFERRAL_RETRY
    }
}

// verus-boundary bac903d45f8fb53eb329ca6c450cf0c1e83a2d163a865ab0be1aa9936c88de81 Declares and returns the Tokio task-local key shared by publisher retry observations.
fn publisher_retry_key() -> &'static tokio::task::LocalKey<Cell<Option<i64>>> {
    tokio::task_local! { static PUBLISHER_RETRY_AT: Cell<Option<i64>>; }
    &PUBLISHER_RETRY_AT
}

// verus-boundary aa1f84d12db670b0d1a56c2be00bfe98c41e3abdf514af9134278c2a2eb73afe Reads the current Tokio task's observed GitHub retry deadline.
pub(crate) fn publisher_retry_at() -> Option<i64> {
    publisher_retry_key().try_with(Cell::get).ok().flatten()
}

// verus-boundary 705e6d2f917d6cd087fc1f86bcdccb6bb4a4534a319a534dcdd622f5c86f411a Scopes the external future and its captured quota observation to the same Tokio task-local cell.
pub(crate) async fn with_rate_limit<F: std::future::Future>(work: F) -> (F::Output, Option<i64>) {
    publisher_retry_key()
        .scope(Cell::new(None), async {
            let output = work.await;
            (output, publisher_retry_at())
        })
        .await
}

// verus-boundary 266c7b1b64c7fdc03d7ce92f15a6874bb00cc0992e2264c7db3c220bfffc4d45 Updates the task-local retry cell using the proved monotonic latest_reset.
fn note_publisher_rate_limit(until: i64) {
    let _ = publisher_retry_key().try_with(|deadline| {
        deadline.set(Some(crate::repository_policy::latest_reset(
            deadline.get(),
            until,
        )));
    });
}

// verus-boundary 94947d87645705e227d8502dc44f27db017a979f7b8a72eac7a8caad0300c965 Converts BSON times to milliseconds and maps publisher_wait_ms to a Tokio duration.
fn until_reset(until: DateTime) -> Duration {
    Duration::from_millis(crate::repository_policy::publisher_wait_ms(
        until.timestamp_millis(),
        DateTime::now().timestamp_millis(),
    ))
}

#[derive(Debug)]
pub enum ResumeError {
    Database,
    NotPublished,
    Changed,
}

pub(crate) enum CorrectionOutcome {
    Cancelled,
    Pending,
    Published(String),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Publication {
    #[serde(rename = "_id")]
    id: ObjectId,
    problem_id: String,
    provisioning: Option<Status>,
    repository: Option<VerifiedRepository>,
    frozen: Option<Frozen>,
    source_review: Option<crate::publishing::SourceReview>,
}

impl Publication {
    // verus-boundary 2cc450d9e5c92367f4ae500f0f8bb8706f2a8bc9622e84ff65180049efb4bcef Extracts the valid problem identifier and binds its exact value to the MongoDB update predicate.
    fn repository_name(&self, filter: &mut Document) -> Option<String> {
        if !problem_ids::valid(&self.problem_id) {
            return None;
        }
        filter.insert("problemId", &self.problem_id);
        Some(self.problem_id.clone())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReviewWait {
    submission_digest: String,
    repository_id: String,
    pull: i64,
    base: String,
    head: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_event: Option<String>,
}

impl ReviewWait {
    // verus-boundary 31009ec91e9b67ff9b3c60aedfb40e8f40724739e1a4c003ae62bf82c43741e8 Supplies the frozen review and repository observations to review_wait_registration.
    fn registered(
        &self,
        review: Option<&crate::publishing::SourceReview>,
        repository: Option<&str>,
    ) -> bool {
        crate::repository_policy::review_wait_registration(
            review.is_some_and(|review| review.submission_digest == self.submission_digest),
            repository == Some(self.repository_id.as_str()),
        )
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Status {
    revision: i64,
    #[serde(
        rename = "reviewWait",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    review_wait: Option<ReviewWait>,
    #[serde(flatten)]
    checkpoint: Checkpoint,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Failure>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(
    tag = "step",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum Checkpoint {
    Preparing,
    CreatingRepository {
        intent: Intent,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generation_failure: Option<Failure>,
    },
    VerifyingInitialTree {
        intent: Intent,
        repository_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        probe: Option<InitialTreeProbe>,
    },
    ConfiguringWorkflowHook {
        intent: Intent,
        verified: Box<VerifiedRepository>,
        url: Url,
    },
    AwaitingTarget {
        intent: Intent,
        workflow_hook_id: Option<String>,
    },
    Ready {
        intent: Intent,
        workflow_hook_id: String,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct InitialTreeProbe {
    due_at: DateTime,
    conflicts: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_conflict: Option<Failure>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Intent {
    owner_id: String,
    template: TemplatePin,
    description: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct VerifiedRepository {
    id: String,
    installation_id: String,
    url: String,
    default_branch: String,
    initial_commit_sha: String,
    initial_tree_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    publication_commit_sha: Option<String>,
}

pub(crate) use target::{
    lean_file, paper_policy, publication_url, register_publication, review_material_urls,
    PaperPolicy, PublisherRun, CHECKER, PAPER_POLICIES, PROOF_WORKFLOW, PUBLISH_WORKFLOW,
    TARGET_LEAN, UPDATE_CHECKER,
};

#[cfg(test)]
pub(crate) use target::{
    DIAGNOSTICS_CHECKER, FORK_CHECKER, INDEX_COVERAGE_CHECKER, MODULE_CACHE_CHECKER,
    ORIGINAL_EVENT_CHECKER, PUBLICATION_CHECKER, RECEIPT_INDEX_CHECKER, RUN_UPSTREAM_CHECKER,
    SHARED_IMAGE_CHECKER, SITE_REVIEW_CHECKER, SIX_HOUR_PROOF_CHECKER, VERIFIED_FORK_CHECKER,
};

impl ProblemProvisioner {
    // verus-boundary 58631941c4565bb37b9bd1a1c13664f167bdd17b1a928fd8bb15b4677cf3ddcc Obtains a repository-scoped proof access session from the configured GitHub installation.
    pub(crate) async fn proof_access(
        &self,
        installation: &str,
        repository: u64,
    ) -> Result<ProofAccess<'_>, Failure> {
        self.github
            .as_ref()
            .ok_or(FailureCode::GithubAppNotConfigured)?
            .proof_access(installation, repository)
            .await
    }

    // verus-boundary 0e9e14d50f6134d371def2ea164ac2a14a2865fda8136e1d61fd84dae266f998 Registers MongoDB discovery and actor networking for pinned GitHub file reads.
    pub(crate) fn configure_file_routes(
        &mut self,
        directory: Collection<Document>,
        network: crate::actor_network::ActorNetwork,
    ) {
        if let Some(github) = self.github.as_mut() {
            github.configure_file_routes(directory, network, self.public_stats.redis());
        }
    }

    // verus-boundary b6e4f584d97aae7ae10c7eab0680811d0d216145b8872d1ca70a721dee44f60c Stops the provisioner's GitHub-owned file routing and quota actors.
    pub(crate) async fn shutdown(&self) -> Result<(), ()> {
        if let Some(github) = &self.github {
            github.shutdown().await?;
        }
        Ok(())
    }

    // verus-boundary 00cd538549b7f03a456b2c0d9e2082762006de4bd24b92c05ca4548f839e3615 Exposes whether an installation client was built from the deployment settings.
    pub(crate) fn configured(&self) -> bool {
        self.github.is_some()
    }

    // verus-boundary 5bb4c13b27b2419befc2df8a81f759052331518baacd48d385ab658afd320176 Opens the journaled MongoDB publication and worker collections and initializes the GitHub client.
    pub fn new(db: &Database, settings: &crate::Settings) -> Result<Self, ConfigError> {
        let options = CollectionOptions::builder()
            .write_concern(
                WriteConcern::builder()
                    .w(mongodb::options::Acknowledgment::Majority)
                    .journal(true)
                    .build(),
            )
            .build();
        Ok(Self {
            public_stats: Default::default(),
            problems: db.collection_with_options("proofProblems", options.clone()),
            github: GitHub::new(settings)?
                .map(|github| github.with_quota(db))
                .transpose()?,
            publisher_wakeup: Notify::new(),
            pending_publisher_index: OnceCell::new(),
            publisher_workers: db.collection_with_options("problemPublicationWorkers", options),
        })
    }

    /// Resume old topic subscriptions once on startup. Save completion only after
    /// the hook is live and open PRs from before the subscription were reconciled.
    // verus-boundary ecedbe606b6ee593bb4bcf3bc9a3b65a93ea3b5ac79fa6fd4fe547504729bd87 Repairs existing webhook subscriptions and saves the reconciled marker against their MongoDB snapshot.
    pub(crate) async fn migrate_proof_hooks(&self, app: &crate::App) {
        let Some(github) = self.github.as_ref() else {
            return;
        };
        let documents = self.problems.clone_with_type::<Document>();
        let mut pending = crate::problems::ready();
        pending.insert("provisioning.step", "ready");
        pending.insert("provisioning.pullRequestsReconciled", doc! {"$ne": true});
        let result: mongodb::error::Result<()> = async {
            let mut topics = documents.find(pending.clone()).projection(doc!{
                "problemId":1, "repository":1, "target":1, "provisioning":1
            }).await?;
            while let Some(topic) = topics.try_next().await? {
                let name = topic.get_str("problemId").unwrap_or("unknown");
                let prepare = async {
                    let registration: Publication = mongodb::bson::deserialize_from_document(topic.clone())
                        .map_err(|_| Failure::from(FailureCode::WorkflowHookConflict))?;
                    let Some(Status { revision, checkpoint: Checkpoint::Ready { intent, workflow_hook_id }, .. }) = registration.provisioning
                        else { return Err(FailureCode::WorkflowHookConflict.into()); };
                    let verified = registration.repository.ok_or(FailureCode::RepositoryConflict)?;
                    github.ensure_proof_hook_events(&verified, &workflow_hook_id, &intent).await?;
                    let mut snapshot = pending.clone();
                    snapshot.extend(doc! {"_id": registration.id, "problemId": name,
                        "provisioning.revision": revision, "provisioning.workflowHookId": workflow_hook_id,
                        "repository.id": verified.id, "repository.installationId": verified.installation_id});
                    Ok::<_, Failure>(snapshot)
                }.await;
                let snapshot = match prepare {
                    Ok(snapshot) => snapshot,
                    Err(error) => {
                        tracing::warn!(event = "proof_webhook_migration_pending", code = ?error.code);
                        continue;
                    }
                };
                if let Err(error) = crate::proofs::reconcile_open_proof_pulls(app, &topic).await {
                    tracing::warn!(event = "proof_pull_reconciliation_pending", code = error.1);
                    continue;
                }
                documents.update_one(snapshot, doc!{"$set":{"provisioning.pullRequestsReconciled":true}}).await?;
            }
            Ok(())
        }.await;
        if result.is_err() {
            tracing::error!(
                event = "proof_webhook_migration_failed",
                code = "database_unavailable"
            );
        }
    }

    /// Start only while no provider checkpoint has been recorded. A retry of an intake
    /// interrupted before its first step may race the original caller.
    // verus-boundary 6526912fc89d54001be2c3a2dd422c8560b4fb9fc34dd6395085bc26964e4b55 Starts the MongoDB publication workflow with its only-unstarted condition.
    pub(crate) async fn start(&self, id: ObjectId) -> Result<Status, ResumeError> {
        self.run_publication(id, PublicationWork::Start).await
    }

    /// An explicit retry resumes the persisted step for that same MongoDB object.
    // verus-boundary 21d9eb3787bebcee7c3ec1307aa36c4a69823cd21f97a3c530caa3448b8be4fb Reenters the workflow with the persisted publication checkpoint for the same ObjectId.
    pub async fn resume(&self, id: ObjectId) -> Result<Status, ResumeError> {
        self.run_publication(id, PublicationWork::Resume).await
    }

    // verus-boundary 9665e9d70978a8e10591b24980834d1b3c72e055f6ae26f42e2a9ef44ecea1ab Forwards the administrator's reconciled lookup to the same publication worker.
    pub(crate) async fn resume_absent(
        &self,
        id: ObjectId,
        lookup: &str,
    ) -> Result<Status, ResumeError> {
        self.run_publication(id, PublicationWork::ConfirmedAbsent(lookup))
            .await
    }

    // verus-boundary acb3c4fb335170940f353cd4e2605619e4d12f5c6676e4653e798cff9f952d54 Resumes paper delivery without rearming a terminal root check.
    pub(crate) async fn resume_paper(&self, id: ObjectId) -> Result<Status, ResumeError> {
        self.run_publication(id, PublicationWork::PaperDelivery)
            .await
    }

    // verus-boundary 560f1a4c85e11b048870c5ca09f3bb0049b81e1c322bbf1c05018ea450a61473 Loads a filtered MongoDB snapshot, constructs the checkpoint attempt and persists its provider outcome.
    async fn run_publication(
        &self,
        id: ObjectId,
        work: PublicationWork<'_>,
    ) -> Result<Status, ResumeError> {
        let mut filter = problem_ids::assigned_filter();
        filter.extend(doc! {
            "_id": id,
            "stage": {"$in": ["queued", "provisioning", "failed"]},
        });
        filter.extend(crate::publishing::source_correction_idle());
        if let PublicationWork::DueRoot(revision) = work {
            filter.extend(doc! {
                "stage": "provisioning", "provisioning.step": "verifying_initial_tree",
                "provisioning.revision": revision, "provisioning.probe.dueAt": {"$lte": DateTime::now()}
            });
        }
        let mut read = filter.clone();
        if let PublicationWork::ConfirmedAbsent(lookup) = work {
            read.extend(doc! {
                "stage":"failed", "repository":null, "frozen":{"$type":"object"},
                "provisioning.step":"creating_repository",
                "provisioning.error.code":"creation_unconfirmed",
                "provisioning.error.httpStatus":404,
                "provisioning.error.requestId":lookup,
                "provisioning.generationFailure.httpStatus":{"$ne":201},
            });
            // Failed reads may change the lookup without advancing the revision.
            filter.insert("provisioning.error.requestId", lookup);
        }
        let publication = self
            .problems
            .find_one(read)
            .projection(doc! {"problemId": 1, "provisioning": 1, "repository": 1, "frozen": 1, "sourceReview": 1})
            .await
            .map_err(|_| ResumeError::Database)?
            .ok_or(ResumeError::NotPublished)?;
        filter.remove("provisioning.probe.dueAt");
        filter.remove("provisioning.step");
        let name = publication
            .repository_name(&mut filter)
            .ok_or(ResumeError::NotPublished)?;
        let status = match publication.provisioning {
            Some(_) if matches!(work, PublicationWork::Start) => return Err(ResumeError::Changed),
            Some(status) => {
                if let Some(wait) = &status.review_wait {
                    let current = wait.registered(
                        publication.source_review.as_ref(),
                        publication.repository.as_ref().map(|repo| repo.id.as_str()),
                    );
                    if crate::repository_policy::hold_review_wait(
                        matches!(work, PublicationWork::PaperDelivery),
                        current,
                    ) {
                        return Ok(status);
                    }
                }
                if let Checkpoint::VerifyingInitialTree { probe, .. } = &status.checkpoint {
                    if crate::repository_policy::hold_initial_probe(
                        probe.is_some(),
                        status.error.is_some(),
                        matches!(work, PublicationWork::PaperDelivery),
                        probe.as_ref().map_or(0, |p| p.due_at.timestamp_millis()),
                        DateTime::now().timestamp_millis(),
                    ) {
                        return Ok(status);
                    }
                }
                filter.insert("provisioning.revision", status.revision);
                status
            }
            None => {
                filter.insert("provisioning", doc! {"$exists": false});
                Status {
                    revision: 0,
                    review_wait: None,
                    checkpoint: Checkpoint::Preparing,
                    error: None,
                }
            }
        };
        let mut attempt = Attempt {
            service: self,
            name,
            filter,
            status,
            frozen: publication.frozen,
            source_review: publication.source_review,
        };
        match attempt
            .run(
                publication.repository,
                matches!(work, PublicationWork::ConfirmedAbsent(_)),
            )
            .await
        {
            Ok(status) => Ok(status),
            Err(AttemptError::State(error)) => Err(error),
            Err(AttemptError::GitHub(error)) => {
                if let Some(reset) = error.retry_at.or_else(publisher_retry_at) {
                    if let Checkpoint::VerifyingInitialTree {
                        probe: Some(mut scheduled),
                        intent,
                        repository_id,
                    } = attempt.status.checkpoint.clone()
                    {
                        scheduled.due_at = DateTime::from_millis(reset.saturating_mul(1_000));
                        return attempt.save_probe(intent, repository_id, scheduled).await;
                    }
                }
                attempt.record_failure(error).await
            }
        }
    }

    // verus-boundary 951d685cdad46d59bea22158ccc392fd555c7b1cb011c3fd20bf12f0f124b816 Recovers due MongoDB checkpoints through the revision-guarded publication workflow.
    async fn process_due_initial_trees(&self) -> Result<(), ResumeError> {
        let mut due = self
            .problems
            .clone_with_type::<Document>()
            .find(
                doc! {"stage":"provisioning", "provisioning.step":"verifying_initial_tree",
                "provisioning.probe.dueAt":{"$lte": DateTime::now()}},
            )
            .sort(doc! {"provisioning.probe.dueAt":1})
            .projection(doc! {"provisioning.revision":1})
            .await
            .map_err(|_| ResumeError::Database)?;
        while let Some(row) = due.try_next().await.map_err(|_| ResumeError::Database)? {
            let id = row
                .get_object_id("_id")
                .map_err(|_| ResumeError::Database)?;
            let revision = row
                .get_document("provisioning")
                .and_then(|status| status.get_i64("revision"))
                .map_err(|_| ResumeError::Database)?;
            match Box::pin(self.run_publication(id, PublicationWork::DueRoot(revision))).await {
                Ok(_) | Err(ResumeError::Changed | ResumeError::NotPublished) => {}
                Err(error) => return Err(error),
            }
            if publisher_retry_at().is_some() {
                break;
            }
        }
        Ok(())
    }

    // verus-boundary c29b73fa22d6228790d21291f17ef0172059ab7b2e2817a9e210faa12ace7d23 Persists the authenticated GitHub publisher or input event against the current MongoDB checkpoint before acknowledging.
    pub(crate) async fn publisher_completed(
        &self,
        repository_id: u64,
        installation_id: Option<u64>,
        run: PublisherRun<'_>,
        review_branch: Option<&str>,
        skipped_review: bool,
    ) -> Result<bool, ResumeError> {
        if !self.configured() {
            return Ok(false);
        }
        if run.event == "push" {
            return self
                .problem_input_completed(repository_id, installation_id, run)
                .await;
        }
        let mut filter = publisher_filter();
        filter.insert("repository.id", repository_id.to_string());
        if let Some(installation_id) = installation_id {
            filter.insert("repository.installationId", installation_id.to_string());
        }
        let Some(publisher) = self.publisher_attempt(filter).await? else {
            return Ok(false);
        };
        if let Some(branch) = review_branch {
            let Some(review) = publisher.attempt.source_review.as_ref() else {
                return Ok(false);
            };
            if target::source_review_branch(review).map_err(|_| ResumeError::Database)? != branch {
                return Ok(false);
            }
        }
        let pending = serialize_to_document(&PendingPublisher {
            name: publisher.attempt.name,
            revision: publisher.attempt.status.revision,
            repository_id: repository_id.to_string(),
            installation_id: publisher.verified.installation_id,
            publication_commit_sha: publisher
                .verified
                .publication_commit_sha
                .ok_or(ResumeError::Database)?,
            workflow_hook_id: publisher.hook_id,
            run_id: run.id.to_string(),
            run_attempt: run.attempt,
            workflow_id: run.workflow.to_string(),
            head: run.head.to_owned(),
            event: run.event.to_owned(),
            skipped_review,
        })
        .map_err(|_| ResumeError::Database)?;
        let result = self
            .problems
            .update_one(
                publisher.attempt.filter,
                doc! {"$addToSet": {"pendingPublisherRuns": pending}},
            )
            .await
            .map_err(|_| ResumeError::Database)?;
        if result.matched_count == 1 {
            if result.modified_count == 1 {
                self.publisher_wakeup.notify_one();
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }

    // A generated manuscript doesn't exist yet when the input push arrives. A correction
    // also has an older manuscript, so neither path can bind to publicationCommitSha.
    // verus-boundary b1f15885ea59111ca325dbea849baa7389ec14f9ec4e6ba145c73e3df266c361 Matches the registered repository and installation and atomically enqueues one signed attempt on the pending input document in MongoDB.
    async fn problem_input_completed(
        &self,
        repository_id: u64,
        installation_id: Option<u64>,
        run: PublisherRun<'_>,
    ) -> Result<bool, ResumeError> {
        let mut filter = problem_ids::assigned_filter();
        filter.extend(doc! {
            "repository.id":repository_id.to_string(),
            "problemInput":{"$type":"object"}
        });
        if let Some(id) = installation_id {
            filter.insert("repository.installationId", id.to_string());
        }
        let mut rows = self
            .problems
            .clone_with_type::<Document>()
            .find(filter.clone())
            .projection(doc! {"repository.installationId":1,"problemInput":1})
            .limit(2)
            .await
            .map_err(|_| ResumeError::Database)?;
        let Some(row) = rows.try_next().await.map_err(|_| ResumeError::Database)? else {
            return Ok(false);
        };
        if rows
            .try_next()
            .await
            .map_err(|_| ResumeError::Database)?
            .is_some()
        {
            return Err(ResumeError::Database);
        }
        let installation = row
            .get_document("repository")
            .and_then(|r| r.get_str("installationId"))
            .map_err(|_| ResumeError::Database)?;
        let input = row
            .get_document("problemInput")
            .map_err(|_| ResumeError::Database)?;
        let pending = doc! {
            "event":run.event,"repositoryId":repository_id.to_string(),"installationId":installation,
            "runId":run.id.to_string(),"runAttempt":run.attempt,"workflowId":run.workflow.to_string(),
            "head":run.head,
            "base":input.get_str("base").map_err(|_| ResumeError::Database)?,
            "blob":input.get_str("blob").map_err(|_| ResumeError::Database)?,
            "correction":input.get_bool("correction").map_err(|_| ResumeError::Database)?,
        };
        filter.extend(doc! {
            "_id":row.get_object_id("_id").map_err(|_| ResumeError::Database)?,
            "repository.installationId":installation,"problemInput":input,
        });
        let result = self
            .problems
            .update_one(filter, doc! {"$addToSet":{"pendingPublisherRuns":pending}})
            .await
            .map_err(|_| ResumeError::Database)?;
        if result.modified_count == 1 {
            self.publisher_wakeup.notify_one();
        }
        Ok(result.matched_count == 1)
    }

    // verus-boundary 6d46fa23da1ad459b035d463fa8fbfc33e314604930f334d762a326132cd07eb Uses MongoDB server time and an atomic update to claim an expired worker lease.
    async fn claim_publisher_worker(
        &self,
        owner: ObjectId,
    ) -> Result<(bool, Document), ResumeError> {
        let claim = ObjectId::new();
        let eligible = doc! {"$and": [
            {"$lte": [{"$ifNull": ["$deferredUntil", null]}, "$$NOW"]},
            {"$or": [
                {"$eq": ["$owner", owner]},
                {"$lte": [{"$ifNull": ["$leaseUntil", null]}, "$$NOW"]}
            ]}
        ]};
        let lease = doc! {"owner": owner, "claim": claim, "deferredUntil": null,
        "leaseUntil": {"$add": ["$$NOW", PUBLISHER_LEASE_MS]}};
        let row = self
            .publisher_workers
            .find_one_and_update(
                doc! {"_id": PUBLISHER_WORKER},
                vec![doc! {"$replaceWith": {"$cond": [eligible,
                    {"$mergeObjects": ["$$ROOT", lease]},
                    "$$ROOT"
                ]}}],
            )
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| ResumeError::Database)?
            .ok_or(ResumeError::Database)?;
        Ok((row.get_object_id("claim").ok() == Some(claim), row))
    }

    // verus-boundary 3a71a2a289fbe040ee412721797ce921c79ad5fdb229556b176ac192097ff3a5 Renews the elected worker's MongoDB lease with a Tokio timeout.
    async fn maintain_publisher_lease(&self, owner: ObjectId, mut renewed: Instant) -> ResumeError {
        loop {
            tokio::time::sleep_until(renewed + PUBLISHER_RENEW_INTERVAL).await;
            let deadline = renewed + PUBLISHER_LEASE_GUARD;
            renewed = Instant::now();
            let renewal = self.publisher_workers.update_one(
                doc! {"_id": PUBLISHER_WORKER, "owner": owner,
                "$expr": {"$gt": ["$leaseUntil", "$$NOW"]}},
                vec![doc! {"$set": {"leaseUntil": {"$add": ["$$NOW", PUBLISHER_LEASE_MS]}}}],
            );
            match tokio::time::timeout_at(deadline, renewal).await {
                Ok(Ok(reply)) if reply.matched_count == 1 => {}
                Ok(Ok(_)) => return ResumeError::Changed,
                _ => return ResumeError::Database,
            }
        }
    }

    // verus-boundary e7ab86e9ac48d1c6dee0e82129682cd17d86353029edd489ef447ad2bca26dc8 Extends the installation's durable MongoDB retry deadline using the server's maximum update.
    async fn defer_publisher_work(&self, until: DateTime) -> Result<(), ResumeError> {
        let result = self
            .publisher_workers
            .update_one(
                doc! {"_id": PUBLISHER_WORKER},
                doc! {"$max": {"deferredUntil": until}},
            )
            .await
            .map_err(|_| ResumeError::Database)?;
        if result.matched_count != 1 {
            return Err(ResumeError::Changed);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn publisher_actor_cycle(app: &crate::App) -> Option<Duration> {
        let actor = PublisherWorker::spawn(app.clone());
        let result = actor.ask(VerifyPublisherInbox).await.unwrap();
        actor.stop_gracefully().await.unwrap();
        actor.wait_for_shutdown().await;
        result
    }

    /// Run one elected publisher actor across API replicas.
    // verus-boundary d6745c0eb737dad924c52a9fe3bd1982d527aa9eda6483444e72c756185fef7a Drives the Kameo worker through Tokio inbox notifications and quota delays.
    pub(crate) async fn run_pending_publishers(app: &crate::App) {
        let provisioner = &app.problem_provisioner;
        if !provisioner.configured() {
            std::future::pending::<()>().await;
        }
        let actor = PublisherWorker::prepare();
        let worker = actor.actor_ref().clone();
        let drive = async {
            loop {
                match worker.ask(VerifyPublisherInbox).await {
                    Ok(Some(delay)) => {
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        tracing::error!(event = "publisher_completion_recovery_failed", code = ?error);
                    }
                }
                tokio::select! {
                    _ = provisioner.publisher_wakeup.notified() => {},
                    _ = tokio::time::sleep(PUBLISHER_RECOVERY_INTERVAL) => {},
                }
            }
        };
        tokio::select! {
            result = actor.run(app.clone()) => {
                tracing::error!(event = "publisher_completion_actor_stopped", success = result.is_ok());
            }
            _ = drive => unreachable!(),
        }
        std::future::pending::<()>().await;
    }

    #[cfg(test)]
    pub(crate) async fn verify_pending_publishers(
        &self,
        app: &crate::App,
    ) -> Result<Option<i64>, ResumeError> {
        publisher_retry_key()
            .scope(Cell::new(None), async {
                self.process_pending_publishers(app).await?;
                Ok(publisher_retry_at())
            })
            .await
    }

    // verus-boundary 11a9b99581a965441b33cf25c03a370fd8c199c441f61f12c03b64aace720abe Scans the sparse MongoDB inbox index and removes a saved event after GitHub readback finishes.
    async fn process_pending_publishers(&self, app: &crate::App) -> Result<(), ResumeError> {
        let Some(github) = &self.github else {
            return Ok(());
        };
        // Most publications have no pending event. Recover only indexed inbox entries.
        self.pending_publisher_index
            .get_or_try_init(|| async {
                self.problems
                    .create_indexes(
                        ["pendingPublisherRuns.runId", "provisioning.probe.dueAt"].map(|path| {
                            IndexModel::builder()
                                .keys(doc! {path: 1})
                                .options(IndexOptions::builder().sparse(true).build())
                                .build()
                        }),
                    )
                    .await
                    .map(|_| ())
                    .map_err(|_| ResumeError::Database)
            })
            .await?;
        let mut pending = self
            .problems
            .clone_with_type::<PendingPublication>()
            .find(doc! {"pendingPublisherRuns.runId": {"$exists": true}})
            .projection(doc! {"pendingPublisherRuns": 1})
            .await
            .map_err(|_| ResumeError::Database)?;
        while let Some(publication) = pending
            .try_next()
            .await
            .map_err(|_| ResumeError::Database)?
        {
            for saved in publication.runs {
                if saved.get_str("event").ok() == Some("push") {
                    self.process_problem_input(app, publication.id, &saved)
                        .await?;
                    if publisher_retry_at().is_some() {
                        return Ok(());
                    }
                    continue;
                }
                let snapshot: PendingPublisher =
                    mongodb::bson::deserialize_from_document(saved.clone())
                        .map_err(|_| ResumeError::Database)?;
                let mut filter = publisher_filter();
                filter.extend(doc! {
                    "_id": publication.id,
                    "provisioning.revision": snapshot.revision,
                    "provisioning.workflowHookId": &snapshot.workflow_hook_id,
                    "repository.id": &snapshot.repository_id,
                    "repository.installationId": &snapshot.installation_id,
                    "repository.publicationCommitSha": &snapshot.publication_commit_sha,
                    "pendingPublisherRuns": &saved,
                });
                if let Some(publisher) = self
                    .publisher_attempt(filter)
                    .await?
                    .filter(|publisher| publisher.attempt.name == snapshot.name)
                {
                    let event_key = format!(
                        "{}/{}/{}",
                        snapshot.run_id, snapshot.run_attempt, snapshot.skipped_review
                    );
                    let review_event = snapshot.event == "pull_request_target";
                    let bound = publisher
                        .attempt
                        .status
                        .review_wait
                        .as_ref()
                        .filter(|wait| {
                            wait.registered(
                                publisher.attempt.source_review.as_ref(),
                                Some(&snapshot.repository_id),
                            )
                        });
                    let skip = crate::repository_policy::skip_review_event(
                        review_event,
                        bound.is_some(),
                        bound.is_some_and(|wait| wait.head == snapshot.head),
                        bound.is_some_and(|wait| {
                            wait.last_event.as_deref() == Some(event_key.as_str())
                        }),
                    );
                    let (retry, checked) = if skip {
                        (false, None)
                    } else if snapshot.skipped_review {
                        publisher.wake_skipped_review(github, &snapshot).await
                    } else {
                        (false, publisher.verify(github, &snapshot).await?)
                    };
                    if publisher_retry_at().is_some() {
                        // Keep the original signed event for verification after the reset.
                        return Ok(());
                    }
                    if retry {
                        continue;
                    }
                    if let Some(wait) = checked.filter(|wait| {
                        wait.head == snapshot.head && wait.repository_id == snapshot.repository_id
                    }) {
                        // A later delivery may have already replaced the review; only mark the bound candidate.
                        self.problems.update_one(doc! {
                            "_id":publication.id, "provisioning.revision":snapshot.revision,
                            "repository.id": &snapshot.repository_id, "pendingPublisherRuns": &saved,
                            "provisioning.reviewWait.head": &wait.head, "provisioning.reviewWait.base": &wait.base,
                            "provisioning.reviewWait.pull": wait.pull, "provisioning.reviewWait.repositoryId": &wait.repository_id,
                            "provisioning.reviewWait.submissionDigest": &wait.submission_digest,
                            "sourceReview.submissionDigest": &wait.submission_digest, "provisioning.error":{"$exists":false}
                        }, doc! {"$set":{"provisioning.reviewWait.lastEvent":event_key}}).await.map_err(|_|ResumeError::Database)?;
                    }
                }
                // Keep the snapshot until the read finishes. Cancellation or a database
                // failure before this write leaves it available for recovery.
                self.problems
                    .update_one(
                        doc! {"_id": publication.id},
                        doc! {"$pull": {"pendingPublisherRuns": saved}},
                    )
                    .await
                    .map_err(|_| ResumeError::Database)?;
            }
        }
        Ok(())
    }

    // verus-boundary 62ff580d80a6f420f518bfc068fcfc46b1e3fef38bdfec0d93c0eed209b6c650 Loads the original input from MongoDB, verifies the signed run, and records provider errors according to retry_problem_input.
    async fn process_problem_input(
        &self,
        app: &crate::App,
        id: ObjectId,
        saved: &Document,
    ) -> Result<(), ResumeError> {
        let text = |key: &str| saved.get_str(key).map_err(|_| ResumeError::Database);
        let filter = doc! {
            "_id":id, "pendingPublisherRuns":saved,
            "repository.id":text("repositoryId")?,
            "repository.installationId":text("installationId")?,
            "problemInput.base":text("base")?,
            "problemInput.blob":text("blob")?,
            "problemInput.correction":saved.get_bool("correction").map_err(|_| ResumeError::Database)?,
        };
        let current = self
            .problems
            .clone_with_type::<Document>()
            .find_one(filter.clone())
            .projection(doc! {"problemInput.failure.event":1})
            .await
            .map_err(|_| ResumeError::Database)?;
        if let Some(current) = current {
            let run = PublisherRun {
                id: text("runId")?.parse().map_err(|_| ResumeError::Database)?,
                attempt: saved
                    .get_i64("runAttempt")
                    .map_err(|_| ResumeError::Database)?,
                workflow: text("workflowId")?
                    .parse()
                    .map_err(|_| ResumeError::Database)?,
                head: text("head")?,
                event: "push",
            };
            if let Err(error) = self.complete_problem_input(app, id, run).await {
                tracing::warn!(
                    event = "problem_input_verification_failed",
                    run_id = text("runId")?,
                    error_code = ?error.code,
                    github_request_id = error.request_id(),
                );
                if let Some(reset) = error.retry_at {
                    note_publisher_rate_limit(reset);
                }
                if publisher_retry_at().is_some() {
                    return Ok(());
                }
                let repeated = current
                    .get_document("problemInput")
                    .and_then(|input| input.get_document("failure"))
                    .and_then(|failure| failure.get_document("event"))
                    .ok()
                    == Some(saved);
                let retry = crate::proofs::retry_problem_input(
                    repeated,
                    error.is_transport_unavailable(),
                    error.http_status().is_some_and(|s| s.is_server_error()),
                    error.code == FailureCode::TargetReadUnavailable,
                );
                let failure = serialize_to_document(&error).map_err(|_| ResumeError::Database)?;
                let mut update =
                    doc! {"$set":{"problemInput.failure":{"event":saved,"error":failure}}};
                if !retry {
                    update.insert("$pull", doc! {"pendingPublisherRuns":saved});
                }
                self.problems
                    .update_one(filter, update)
                    .await
                    .map_err(|_| ResumeError::Database)?;
                return Ok(());
            }
        }
        self.problems
            .update_one(
                doc! {"_id":id},
                doc! {"$pull":{"pendingPublisherRuns":saved}},
            )
            .await
            .map_err(|_| ResumeError::Database)?;
        Ok(())
    }

    // verus-boundary d846265f36f20117e99068d6cb74fe1e4fe9f94169c99b16a33279add46a6c7a Checks replacement_review_allowed on the frozen record before validating the review through the scoped GitHub reader.
    pub(crate) async fn validate_review(
        &self,
        id: ObjectId,
        review: &mut crate::publishing::SourceReview,
        administrator: bool,
    ) -> Result<(), crate::JsonError> {
        let mut filter = publisher_filter();
        filter.insert("_id", id);
        let pending = self
            .publisher_attempt(filter)
            .await
            .map_err(|_| crate::publishing::BAD_DATA)?
            .ok_or(crate::ApiError(
                reqwest::StatusCode::CONFLICT,
                "problem_not_awaiting_review",
            ))?;
        let replacement = pending.frozen.target_replacement.as_ref().map(|r| {
            (
                r.source_revision == review.source_revision,
                r.target_digest == review.target_digest,
                r.subject == review.reviewer_subject,
            )
        });
        if !crate::repository_policy::replacement_review_allowed(
            replacement,
            administrator,
            review.replacement_attestation.is_some(),
        ) {
            return Err(crate::ApiError(
                reqwest::StatusCode::CONFLICT,
                "target_replacement_review_conflict",
            )
            .into());
        }
        let github = self.github.as_ref().ok_or(crate::ApiError(
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            "github_app_not_configured",
        ))?;
        let repo_id = pending
            .verified
            .id
            .parse()
            .map_err(|_| crate::publishing::BAD_DATA)?;
        let unavailable = crate::ApiError(
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            "review_repository_unavailable",
        );
        let reader = github
            .target_access(&pending.verified.installation_id, repo_id)
            .await
            .map_err(|_| unavailable)?;
        let repository = pending
            .attempt
            .read_repository(&reader, &pending.intent, &pending.verified)
            .await
            .map_err(|_| unavailable)?;
        target::validate_review(
            &reader,
            &repository,
            &pending.verified,
            &pending.frozen,
            review,
        )
        .await
    }

    // verus-boundary def5314ecc8ba520a87985ae6fc88865e8b12f2134607be371afecd2ce0e4fae Resolves the exact pending workspace and delegates the correction to the read-only provider check.
    pub(crate) async fn check_source_correction(
        &self,
        filter: Document,
    ) -> crate::Result<Option<FailedReviewEvidence>> {
        let pending = self
            .publisher_attempt(filter)
            .await
            .map_err(|_| crate::publishing::BAD_DATA)?
            .ok_or(crate::publishing::SOURCE_CORRECTION_CONFLICT)?;
        let github = self.github.as_ref().ok_or(crate::ApiError(
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            "github_app_not_configured",
        ))?;
        let unavailable = crate::ApiError(
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            "review_repository_unavailable",
        );
        let repo_id = pending
            .verified
            .id
            .parse()
            .map_err(|_| crate::publishing::BAD_DATA)?;
        let review = pending.attempt.source_review.as_ref();
        let reader = if review.is_some() {
            github
                .evidence_access(&pending.verified.installation_id, repo_id)
                .await
        } else {
            github
                .target_access(&pending.verified.installation_id, repo_id)
                .await
        }
        .map_err(|_| unavailable)?;
        let repository = pending
            .attempt
            .read_repository(&reader, &pending.intent, &pending.verified)
            .await
            .map_err(|_| unavailable)?;
        target::check_source_correction(
            &reader,
            &repository,
            &pending.verified,
            &pending.frozen,
            review,
        )
        .await
        .map_err(|failure| match failure.code {
            FailureCode::TargetReadUnavailable => unavailable,
            _ => crate::publishing::SOURCE_CORRECTION_CONFLICT,
        })
    }

    // verus-boundary b4c8edda163e4ec217306be7f8956b1ecf15daf417b32f9f8ea9c783a59416ba Routes a reserved correction to the scoped input writer or the original signed commit operation.
    pub(crate) async fn apply_source_correction(
        &self,
        filter: Document,
        corrected: &Frozen,
        digest: &str,
        evidence: Option<&FailedReviewEvidence>,
        armed: bool,
    ) -> Result<CorrectionOutcome, Failure> {
        let pending = self
            .publisher_attempt(filter.clone())
            .await
            .map_err(|_| FailureCode::TargetReadUnavailable)?
            .ok_or(FailureCode::TargetWorkspaceConflict)?;
        let github = self
            .github
            .as_ref()
            .ok_or(FailureCode::GithubAppNotConfigured)?;
        let session = github.installation().await?;
        if !crate::repository_policy::installation_scope(
            session.owner_id == pending.intent.owner_id,
            session.installation_id == pending.verified.installation_id,
        ) {
            return Err(FailureCode::InstallationScope.into());
        }
        let repository = pending
            .attempt
            .read_repository(&session.reader, &pending.intent, &pending.verified)
            .await?;
        if let Some(evidence) = evidence {
            let review = pending
                .attempt
                .source_review
                .as_ref()
                .ok_or(FailureCode::TargetWorkspaceConflict)?;
            let reader = github
                .evidence_access(&pending.verified.installation_id, repository.id)
                .await?;
            if !target::settle_failed_correction(
                &session,
                &reader,
                &repository,
                review,
                evidence,
                digest,
                armed,
            )
            .await?
            {
                return Ok(CorrectionOutcome::Cancelled);
            }
            // A cancellation that observed an unarmed request competes with this
            // write on the same MongoDB document, before any GitHub mutation.
            let result = self
                .problems
                .update_one(
                    filter.clone(),
                    doc! {"$set": {SOURCE_CORRECTION_WRITING: true}},
                )
                .await
                .map_err(|_| FailureCode::TargetReadUnavailable)?;
            if result.matched_count != 1 {
                return Err(FailureCode::TargetWorkspaceConflict.into());
            }
        }
        if target::problem_input::supported(&session.reader, &repository, &pending.verified).await?
        {
            self.write_problem_input(filter, &session, &repository, &pending.verified, corrected)
                .await?;
            return Ok(CorrectionOutcome::Pending);
        }
        target::apply_source_correction(
            &session,
            &repository,
            &pending.verified,
            &pending.frozen,
            corrected,
            digest,
            evidence.map(|e| e.base.as_str()),
        )
        .await
        .map(CorrectionOutcome::Published)
    }

    // verus-boundary c46450be2bdac27f69203123e5cccd99217455fc15fdb24a59aa17e747ed27a8 Reads at most two MongoDB records for the saved event and reconstructs the awaiting-target attempt.
    async fn publisher_attempt(
        &self,
        mut filter: Document,
    ) -> Result<Option<PublisherAttempt<'_>>, ResumeError> {
        let mut matches = self
            .problems
            .find(filter.clone())
            .limit(2)
            .projection(doc! {"problemId": 1, "provisioning": 1, "repository": 1, "frozen": 1, "sourceReview": 1})
            .await
            .map_err(|_| ResumeError::Database)?;
        let Some(publication) = matches
            .try_next()
            .await
            .map_err(|_| ResumeError::Database)?
        else {
            return Ok(None);
        };
        if matches
            .try_next()
            .await
            .map_err(|_| ResumeError::Database)?
            .is_some()
        {
            return Err(ResumeError::Database);
        }
        let Some(name) = publication.repository_name(&mut filter) else {
            return Ok(None);
        };
        let Publication {
            id,
            provisioning: Some(status),
            repository: Some(verified),
            frozen: Some(frozen),
            ..
        } = publication
        else {
            return Ok(None);
        };
        let Checkpoint::AwaitingTarget {
            intent,
            workflow_hook_id: Some(hook_id),
        } = status.checkpoint.clone()
        else {
            return Ok(None);
        };
        if hook_id.parse::<u64>().ok().filter(|id| *id > 0).is_none()
            || frozen.lean_statement.trim().is_empty()
        {
            return Ok(None);
        }
        filter.insert("_id", id);
        filter.insert("provisioning.revision", status.revision);
        filter.insert(
            "repository.installationId",
            verified.installation_id.clone(),
        );
        filter.insert(
            "repository.publicationCommitSha",
            verified.publication_commit_sha.as_deref(),
        );
        filter.insert("provisioning.workflowHookId", hook_id.clone());
        let attempt = Attempt {
            service: self,
            name,
            filter,
            status,
            frozen: None,
            source_review: publication.source_review,
        };
        Ok(Some(PublisherAttempt {
            attempt,
            verified,
            frozen,
            intent,
            hook_id,
        }))
    }
}

// verus-boundary 0026e0c345bc7ec5ccbedf826eb2f2c3c4d2ee50a99235a02902be9ca687c4e4 Encodes the MongoDB eligibility filter for publications with a pending target.
fn awaiting_target_filter() -> Document {
    let mut filter = problem_ids::assigned_filter();
    filter.extend(doc! {
        "stage": {"$in": ["provisioning", "failed"]},
        "provisioning.step": "awaiting_target",
        "provisioning.workflowHookId": {"$type": "string"},
        "repository.publicationCommitSha": {"$type": "string"},
    });
    filter
}

// verus-boundary 6bf64140ee046e6048c4f4f5edb5f8b1bbcf5123508585839e68efe7c944ee6a Extends the awaiting-target BSON selector with the publisher's active correction constraints.
fn publisher_filter() -> Document {
    let mut filter = awaiting_target_filter();
    filter.extend(crate::publishing::source_correction_idle());
    filter
}

// verus-boundary c18eb43396b6917e4f4e1ce257e506c9945fd9be9b4c59cdce45ffa0e6084de8 Encodes the MongoDB constraints that reserve source corrections before a persisted review.
pub(crate) fn source_correction_filter(after_review: bool) -> Document {
    let mut filter = awaiting_target_filter();
    filter.extend(doc! {
        "paperPreReview": {"$exists": false},
        "sourceReview": {"$exists": after_review},
        "target": {"$exists": false},
    });
    if after_review {
        filter.extend(doc! {
            "stage": "failed",
            "provisioning.error.code": "target_admission_conflict",
            SOURCE_REVIEW_MERGE_AUTHORIZED: {"$exists": false},
        });
    }
    filter
}

#[derive(Deserialize)]
struct PendingPublication {
    #[serde(rename = "_id")]
    id: ObjectId,
    #[serde(rename = "pendingPublisherRuns")]
    runs: Vec<Document>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PendingPublisher {
    name: String,
    revision: i64,
    repository_id: String,
    installation_id: String,
    publication_commit_sha: String,
    workflow_hook_id: String,
    run_id: String,
    run_attempt: i64,
    workflow_id: String,
    head: String,
    event: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    skipped_review: bool,
}

struct PublisherAttempt<'a> {
    attempt: Attempt<'a>,
    verified: VerifiedRepository,
    frozen: Frozen,
    intent: Intent,
    hook_id: String,
}

impl PublisherAttempt<'_> {
    // verus-boundary 28c133764645b865261aa34c3beee6dcd271a225015ec7565f1b633d00cfe0bf Resolves the saved repository and review and forwards their GitHub readback outcome to the inbox worker.
    async fn wake_skipped_review(
        mut self,
        github: &GitHub,
        saved: &PendingPublisher,
    ) -> (bool, Option<ReviewWait>) {
        let Some(review) = self.attempt.source_review.clone() else {
            return (false, None);
        };
        let wake = async {
            let session = github.installation().await?;
            let repository = self
                .attempt
                .verified_repository(&session, &self.intent, &self.verified)
                .await?;
            let reader = github
                .evidence_access(&self.verified.installation_id, repository.id)
                .await?;
            let workspace =
                target::read_review_workspace(&reader, &repository, &self.verified).await?;
            let retry = target::deliver_source_review(
                &session,
                &reader,
                &repository,
                &workspace,
                &review,
                Some(&saved.head),
                self.attempt.authorize_source_review_merge(&review),
            )
            .await?;
            let pending = matches!(retry, target::ReviewDelivery::AwaitingPull);
            self.attempt
                .save_review_wait(retry, &review, &self.verified)
                .await?;
            Ok::<_, Failure>(pending)
        };
        match wake.await {
            Ok(true) => (true, None),
            Ok(false) => (false, self.attempt.status.review_wait),
            Err(error) => {
                self.log_failure(saved, &error);
                (false, None)
            }
        }
    }

    // verus-boundary 886ef4fbc862f7df4e058c0887339589f59a598438ee93211eb48d81c8d0e40e Logs the saved GitHub run and matching publication checkpoint using structured tracing fields.
    fn log_failure(&self, saved: &PendingPublisher, error: &Failure) {
        let reset = publisher_retry_at();
        tracing::warn!(
            event = "publisher_completion_verification_failed",
            problem_id = self.attempt.name,
            run_id = saved.run_id,
            run_attempt = saved.run_attempt,
            error_code = ?error.code,
            http_status = error.http_status().map(|status| status.as_u16()),
            github_request_id = error.request_id(),
            rate_limit_reset = reset,
        );
    }

    // verus-boundary cf7b0db6fa83755bb2fa3241ee3aee54fb37edee557af211628ae812934ef426 Reconciles the saved provider run, proof hooks and ruleset before updating the MongoDB target.
    async fn verify(
        self,
        github: &GitHub,
        saved: &PendingPublisher,
    ) -> Result<Option<ReviewWait>, ResumeError> {
        // Older inboxes contain successful ordinary PR checks. Admission uses
        // paper-proof.yml on pull_request_target, so these entries need no GitHub read.
        if saved.event == "pull_request" {
            return Ok(None);
        }
        // Delivery independently checks the exact PR, head and successful jobs from GitHub.
        if saved.event == "pull_request_target" {
            if self.attempt.source_review.is_some() {
                let id = self
                    .attempt
                    .filter
                    .get_object_id("_id")
                    .map_err(|_| ResumeError::Database)?;
                let status = self.attempt.service.resume(id).await?;
                if let Some(error) = status.error.as_ref() {
                    self.log_failure(saved, error);
                } else {
                    return Ok(status.review_wait);
                }
            }
            return Ok(None);
        }
        let repository_id = saved
            .repository_id
            .parse::<u64>()
            .map_err(|_| ResumeError::Database)?;
        let run = PublisherRun {
            id: saved.run_id.parse().map_err(|_| ResumeError::Database)?,
            attempt: saved.run_attempt,
            workflow: saved
                .workflow_id
                .parse()
                .map_err(|_| ResumeError::Database)?,
            head: &saved.head,
            event: &saved.event,
        };
        // An incoming run can only read an already initialized publication.
        let read = async {
            let reader = github
                .evidence_access(&self.verified.installation_id, repository_id)
                .await?;
            let repository = self
                .attempt
                .read_repository(&reader, &self.intent, &self.verified)
                .await?;
            let lean = target::lean_file(&self.frozen);
            let target = target::read_after_publisher(
                &reader,
                &repository,
                &self.verified,
                &run,
                &self.frozen,
                &lean,
                self.attempt.source_review.as_ref(),
            )
            .await?;
            Ok::<_, Failure>((repository, target))
        };
        let (repository, mut target) = match read.await {
            Ok((repository, Some(target))) => (repository, target),
            Ok((_, None)) => return Ok(None),
            Err(error) => {
                self.log_failure(saved, &error);
                return Ok(None);
            }
        };
        let ruleset = async {
            github
                .ensure_proof_hook_events(&self.verified, &self.hook_id, &self.intent)
                .await?;
            github
                .ensure_proof_ruleset(
                    &self.verified.installation_id,
                    &repository,
                    &target.baseline_sha,
                )
                .await
        }
        .await;
        match ruleset {
            Ok(id) => target.proof_ruleset_id = Some(id.to_string()),
            Err(error) => {
                self.log_failure(saved, &error);
                return match self.attempt.record_failure(error).await {
                    Ok(_) | Err(ResumeError::Changed) => Ok(None),
                    Err(error) => Err(error),
                };
            }
        }
        match self
            .attempt
            .mark_ready(self.intent, self.hook_id, target)
            .await
        {
            Ok(_) | Err(ResumeError::Changed) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

struct Attempt<'a> {
    service: &'a ProblemProvisioner,
    name: String,
    filter: mongodb::bson::Document,
    status: Status,
    frozen: Option<Frozen>,
    source_review: Option<crate::publishing::SourceReview>,
}

enum AttemptError {
    State(ResumeError),
    GitHub(Failure),
}

impl From<ResumeError> for AttemptError {
    // verus-boundary 26b754603bdd935f2894fb5e999bbc34356b3912557bde78312c3ea4f02bf6df Preserves a state-store error in the publication attempt's error representation.
    fn from(error: ResumeError) -> Self {
        Self::State(error)
    }
}

impl From<Failure> for AttemptError {
    // verus-boundary 00379cac34fdb238567445e4cdabc8aa4105da093a9befabd4f1c1e8df01ce54 Wraps a GitHub response failure in the publisher attempt's provider error.
    fn from(error: Failure) -> Self {
        Self::GitHub(error)
    }
}

impl From<FailureCode> for AttemptError {
    // verus-boundary a2c340ec2a3cdcb2a243c840ea1d954ab0332572d407437615a78fb9a76b3998 Converts a bare provider failure code to the error returned by this publication attempt.
    fn from(error: FailureCode) -> Self {
        Self::GitHub(error.into())
    }
}

impl Attempt<'_> {
    // verus-boundary 4b146fbe904dc61f4e35f5c169ac937c3df7e0ff27de2e6c291b26fa09d2fb7d Executes the persisted checkpoint through GitHub, verifies initial_commit and records progress in MongoDB.
    async fn run(
        &mut self,
        saved_repository: Option<VerifiedRepository>,
        confirmed_absent: bool,
    ) -> Result<Status, AttemptError> {
        if let Checkpoint::VerifyingInitialTree {
            intent,
            repository_id,
            probe,
        } = self.status.checkpoint.clone()
        {
            // A terminal failure is eligible for a new budget only on explicit recovery.
            let previous = probe.filter(|_| self.status.error.is_none());
            self.claim_probe(intent, repository_id, previous.as_ref())
                .await?;
        }
        let github = self
            .service
            .github
            .as_ref()
            .ok_or(FailureCode::GithubAppNotConfigured)?;
        let hook = github
            .workflow_hook
            .as_ref()
            .ok_or(FailureCode::WorkflowHookNotConfigured)?;
        let session = github.installation().await?;
        let (intent, repository, expected_id) = match self.status.checkpoint.clone() {
            Checkpoint::Preparing => {
                if session.reader.repository(&self.name).await?.is_some() {
                    return Err(FailureCode::RepositoryConflict.into());
                }
                let template = session.reader.template_pin().await?;
                let mut random = [0_u8; 16];
                SystemRandom::new()
                    .fill(&mut random)
                    .map_err(|_| FailureCode::CreationIdentityUnavailable)?;
                let description = format!(
                    "{CREATION_PREFIX}{}",
                    base64::Engine::encode(
                        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                        random
                    )
                );
                let intent = Intent {
                    owner_id: session.owner_id.clone(),
                    template,
                    description,
                };
                (intent, None, None)
            }
            Checkpoint::CreatingRepository { mut intent, .. } => {
                if session.owner_id != intent.owner_id {
                    return Err(FailureCode::InstallationScope.into());
                }
                match session
                    .reader
                    .existing_repository(&self.name, FailureCode::CreationUnconfirmed)
                    .await
                {
                    Ok(repository) => (intent, Some(repository), None),
                    Err(error)
                        if confirmed_absent
                            && error.http_status() == Some(reqwest::StatusCode::NOT_FOUND) =>
                    {
                        let template = session.reader.template_pin().await?;
                        if !crate::publication_policy::reissue_generation(
                            confirmed_absent,
                            error.code == FailureCode::CreationUnconfirmed,
                            template.id == intent.template.id,
                        ) {
                            return Err(FailureCode::RepositoryConflict.into());
                        }
                        intent.template = template;
                        (intent, None, None)
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            Checkpoint::VerifyingInitialTree {
                intent,
                repository_id,
                ..
            } => {
                if session.owner_id != intent.owner_id {
                    return Err(FailureCode::InstallationScope.into());
                }
                let repository = session
                    .reader
                    .existing_repository(&self.name, FailureCode::RepositoryUnavailable)
                    .await?;
                (intent, Some(repository), Some(repository_id))
            }
            Checkpoint::ConfiguringWorkflowHook {
                intent,
                verified,
                url,
            } => {
                if Self::hook_url(hook, &intent)? != url {
                    return Err(FailureCode::WorkflowHookConflict.into());
                }
                let repository = self
                    .verified_repository(&session, &intent, &verified)
                    .await?;
                return self
                    .finish_workflow_hook(&session, &repository, *verified, intent, &url, hook)
                    .await;
            }
            Checkpoint::AwaitingTarget {
                intent,
                workflow_hook_id,
            } => {
                // A publication created before hook provisioning already has initial-tree evidence.
                let verified = saved_repository.ok_or(FailureCode::RepositoryUnavailable)?;
                let repository = self
                    .verified_repository(&session, &intent, &verified)
                    .await?;
                if let Some(hook_id) = workflow_hook_id {
                    return Box::pin(self.finish_target(
                        &session,
                        &repository,
                        &verified,
                        intent,
                        hook_id,
                    ))
                    .await;
                }
                return self
                    .start_workflow_hook(&session, &repository, verified, intent, hook)
                    .await;
            }
            Checkpoint::Ready { .. } => return Err(ResumeError::NotPublished.into()),
        };

        let repository = match repository {
            Some(repository) => repository,
            None => {
                // Only the writer of the durable intent may submit this creation request.
                self.advance(Checkpoint::CreatingRepository {
                    intent: intent.clone(),
                    generation_failure: None,
                })
                .await?;
                match session.generate(&self.name, &intent.description).await {
                    Ok(repository) => repository,
                    Err(error) if error.definitely_rejected() => {
                        return self
                            .persist(
                                self.transition(Checkpoint::Preparing, Some(error))?,
                                None,
                                None,
                            )
                            .await
                            .map_err(Into::into);
                    }
                    Err(error) => {
                        // Advance the revision so an earlier recovery read cannot overwrite this evidence.
                        return self
                            .persist(
                                self.transition(
                                    Checkpoint::CreatingRepository {
                                        intent,
                                        generation_failure: Some(error.clone()),
                                    },
                                    Some(error),
                                )?,
                                None,
                                None,
                            )
                            .await
                            .map_err(Into::into);
                    }
                }
            }
        };
        self.check_identity(&repository, &intent, expected_id.as_deref())?;
        let repository_id = repository.id.to_string();
        if expected_id.is_none() {
            let due_at = DateTime::from_millis(
                DateTime::now()
                    .timestamp_millis()
                    .saturating_add(INITIAL_TREE_FIRST_DELAY_MS),
            );
            self.save_probe(
                intent.clone(),
                repository_id.clone(),
                InitialTreeProbe {
                    due_at,
                    conflicts: 0,
                    last_conflict: None,
                },
            )
            .await?;
            // The original caller can finish the ordinary fast path with its existing token.
            // If it disconnects, the elected worker resumes the same due checkpoint.
            tokio::time::sleep_until(Instant::now() + until_reset(due_at)).await;
            self.claim_probe(intent.clone(), repository_id.clone(), None)
                .await?;
        }
        let Checkpoint::VerifyingInitialTree {
            probe: Some(probe), ..
        } = &self.status.checkpoint
        else {
            return Err(ResumeError::Database.into());
        };
        let observation = session
            .reader
            .initial_commit_after_creation(&repository)
            .await;
        tracing::info!(
            event = "initial_tree_probe_result",
            repository_id,
            problem_id = self.name,
            previous_conflicts = probe.conflicts,
            received_commit = observation.is_ok(),
            failure_status = observation
                .as_ref()
                .err()
                .and_then(Failure::http_status)
                .map(|s| s.as_u16())
        );
        let commit = match observation {
            Ok(commit) => commit,
            Err(error) => {
                if let Some(conflicts) = crate::repository_policy::next_initial_probe(
                    error.http_status().map(|s| s.as_u16()),
                    probe.conflicts,
                ) {
                    let due_at = DateTime::from_millis(
                        DateTime::now()
                            .timestamp_millis()
                            .saturating_add(INITIAL_TREE_RETRY_MS),
                    );
                    return self
                        .save_probe(
                            intent,
                            repository_id,
                            InitialTreeProbe {
                                due_at,
                                conflicts,
                                last_conflict: Some(error),
                            },
                        )
                        .await
                        .map_err(Into::into);
                }
                return Err(error.into());
            }
        };
        if !crate::publication_policy::initial_commit(
            commit.parents.len(),
            commit.commit.tree.sha == intent.template.tree_sha,
        ) {
            return Err(FailureCode::InitialTreeMismatch.into());
        }
        let verified = VerifiedRepository {
            id: repository_id,
            installation_id: session.installation_id.clone(),
            url: format!("https://github.com/{}/{}", repository_owner(), self.name),
            default_branch: repository.default_branch.clone(),
            initial_commit_sha: commit.sha,
            initial_tree_sha: intent.template.tree_sha.clone(),
            publication_commit_sha: None,
        };
        self.start_workflow_hook(&session, &repository, verified, intent, hook)
            .await
    }

    // verus-boundary 69b1bceb7328bc67ea8bb8ac948bc34551036d33e5df9c439a5e8634fbe584ae Extracts the stored creation identifier and appends it to the configured webhook URL.
    fn hook_url(hook: &WorkflowHook, intent: &Intent) -> Result<Url, FailureCode> {
        // The existing random creation identifier keeps each managed hook URL distinct.
        let publication = intent
            .description
            .strip_prefix(CREATION_PREFIX)
            .filter(|value| !value.is_empty())
            .ok_or(FailureCode::CreationIdentityUnavailable)?;
        Ok(hook.url(publication))
    }

    // verus-boundary 583ce90b8148fca2a45682fb5f474eda295715a2794055b63c26e51739937ecd Binds GitHub owner and installation through installation_scope before obtaining the repository.
    async fn verified_repository(
        &self,
        session: &Session<'_>,
        intent: &Intent,
        verified: &VerifiedRepository,
    ) -> Result<Repository, Failure> {
        if !crate::repository_policy::installation_scope(
            session.owner_id == intent.owner_id,
            session.installation_id == verified.installation_id,
        ) {
            return Err(FailureCode::InstallationScope.into());
        }
        self.read_repository(&session.reader, intent, verified)
            .await
    }

    // verus-boundary ba98881df34b47628ed5eccb804ad85cf7d73d641640c7c9c0ecc446fd445ed1 Rereads the repository by name and applies check_identity to its provider response.
    async fn read_repository(
        &self,
        reader: &ReadSession<'_>,
        intent: &Intent,
        verified: &VerifiedRepository,
    ) -> Result<Repository, Failure> {
        let repository = reader
            .existing_repository(&self.name, FailureCode::RepositoryUnavailable)
            .await?;
        self.check_identity(&repository, intent, Some(&verified.id))?;
        Ok(repository)
    }

    // verus-boundary fa3b32b45e6070eb8f52c06e88021afef21bebba8b91a75dd984967f95ed321e Persists the webhook configuration checkpoint before sending GitHub the webhook request.
    async fn start_workflow_hook(
        &mut self,
        session: &Session<'_>,
        repository: &Repository,
        verified: VerifiedRepository,
        intent: Intent,
        hook: &WorkflowHook,
    ) -> Result<Status, AttemptError> {
        let url = Self::hook_url(hook, &intent)?;
        self.advance(Checkpoint::ConfiguringWorkflowHook {
            intent: intent.clone(),
            verified: Box::new(verified.clone()),
            url: url.clone(),
        })
        .await?;
        self.finish_workflow_hook(session, repository, verified, intent, &url, hook)
            .await
    }

    // verus-boundary f77231f70a64419a41bd96fbb84cbeaf8e405121f34197f42982de4a9c040aff Reads back the expected webhook and saves its id and the verified repository against the checkpoint.
    async fn finish_workflow_hook(
        &mut self,
        session: &Session<'_>,
        repository: &Repository,
        verified: VerifiedRepository,
        intent: Intent,
        url: &Url,
        hook: &WorkflowHook,
    ) -> Result<Status, AttemptError> {
        let hook_id = session
            .ensure_workflow_hook(repository, url, hook)
            .await?
            .to_string();
        self.status = self
            .persist(
                self.transition(
                    Checkpoint::AwaitingTarget {
                        intent: intent.clone(),
                        workflow_hook_id: Some(hook_id.clone()),
                    },
                    None,
                )?,
                Some(&verified),
                None,
            )
            .await?;
        self.filter
            .insert("provisioning.revision", self.status.revision);
        Box::pin(self.finish_target(session, repository, &verified, intent, hook_id)).await
    }

    // verus-boundary d7796183d9f235ed8f4425609e40f08703a3f6f65b643a772c118927e115f89d Inspects the immutable template tree before handing off publication to the designated writer.
    async fn finish_target(
        &mut self,
        session: &Session<'_>,
        repository: &Repository,
        verified: &VerifiedRepository,
        intent: Intent,
        workflow_hook_id: String,
    ) -> Result<Status, AttemptError> {
        let frozen = self
            .frozen
            .as_ref()
            .filter(|frozen| !frozen.lean_statement.trim().is_empty())
            .ok_or(FailureCode::TargetFrozenInputUnavailable)?;
        let lean = target::lean_file(frozen).into_owned();
        let initial_tree = if verified.publication_commit_sha.is_none() {
            // The initialization push can start the template's Pages deployment.
            session.ensure_workflow_pages(repository).await?;
            let tree =
                target::git_tree(&session.reader, repository, &verified.initial_tree_sha).await?;
            if target::problem_input::supports_input(&tree)? {
                self.service
                    .write_problem_input(self.filter.clone(), session, repository, verified, frozen)
                    .await?;
                return self.waiting_target_status().await;
            }
            Some(tree)
        } else {
            None
        };
        let workspace =
            target::initialize(session, repository, verified, frozen, &lean, initial_tree).await?;
        let awaiting = Checkpoint::AwaitingTarget {
            intent: intent.clone(),
            workflow_hook_id: Some(workflow_hook_id.clone()),
        };
        if verified.publication_commit_sha.is_none() {
            let mut verified = verified.clone();
            verified.publication_commit_sha = Some(workspace.publication_commit.clone());
            self.status = self
                .persist(
                    self.transition(awaiting.clone(), None)?,
                    Some(&verified),
                    None,
                )
                .await?;
            self.filter
                .insert("provisioning.revision", self.status.revision);
        }

        let workspace =
            target::register(session, repository, verified, workspace, frozen, &lean).await?;
        let github = self
            .service
            .github
            .as_ref()
            .ok_or(FailureCode::GithubAppNotConfigured)?;
        if self.source_review.is_none() && target::ready_target(&workspace.registry)?.is_none() {
            return self.waiting_target_status().await;
        }
        let reader = github
            .evidence_access(&verified.installation_id, repository.id)
            .await?;
        if let Some(review) = self.source_review.clone() {
            let delivery = target::deliver_source_review(
                session,
                &reader,
                repository,
                &workspace,
                &review,
                None,
                self.authorize_source_review_merge(&review),
            )
            .await?;
            self.save_review_wait(delivery, &review, verified).await?;
        }
        let Some(mut target) = target::read_ready(
            &reader,
            repository,
            verified,
            workspace,
            &lean,
            self.source_review.as_ref(),
        )
        .await?
        else {
            return self.waiting_target_status().await;
        };
        github
            .ensure_proof_hook_events(verified, &workflow_hook_id, &intent)
            .await?;
        target.proof_ruleset_id = Some(
            github
                .ensure_proof_ruleset(&verified.installation_id, repository, &target.baseline_sha)
                .await?
                .to_string(),
        );
        self.mark_ready(intent, workflow_hook_id, target)
            .await
            .map_err(Into::into)
    }

    // verus-boundary 17cc32aa89b8060fccc5a8f41c1ebcd23dfa1fb7113af4f7d321f727f0802797 Clears a previous provisioning error in MongoDB when the verified workspace still awaits a target.
    async fn waiting_target_status(&self) -> Result<Status, AttemptError> {
        if self.status.error.is_none() {
            return Ok(self.status.clone());
        }
        self.persist(
            Status {
                error: None,
                ..self.status.clone()
            },
            None,
            None,
        )
        .await
        .map_err(Into::into)
    }

    // verus-boundary b25f8bfd94348ad091bf966b292f69b4d88f66f98ece703140f96a6ea92d488f Stores the checked PR and deadlines against the exact repository, submitted review and active provisioning revision.
    async fn save_review_wait(
        &mut self,
        outcome: target::ReviewDelivery,
        review: &crate::publishing::SourceReview,
        verified: &VerifiedRepository,
    ) -> Result<(), Failure> {
        let target::ReviewDelivery::AwaitingMaintenance { number, base, head } = outcome else {
            return Ok(());
        };
        let pull = i64::try_from(number).map_err(|_| FailureCode::TargetAdmissionConflict)?;
        if self.status.review_wait.as_ref().is_some_and(|wait| {
            crate::repository_policy::review_wait_candidate(
                wait.registered(Some(review), Some(&verified.id)),
                wait.pull,
                pull,
                wait.base == base,
                wait.head == head,
            )
        }) {
            return Ok(());
        }
        let wait = ReviewWait {
            submission_digest: review.submission_digest.clone(),
            repository_id: verified.id.clone(),
            pull,
            base,
            head,
            last_event: None,
        };
        let mut filter = self.filter.clone();
        filter.extend(crate::publishing::source_correction_idle());
        filter.extend(doc! { "repository.id": &verified.id, "sourceReview.submissionDigest": &review.submission_digest,
            "repository.publicationCommitSha": &review.source_revision, "target": {"$exists":false} });
        let saved = serialize_to_document(&wait).map_err(|_| FailureCode::TargetReadUnavailable)?;
        let result = self
            .service
            .problems
            .update_one(filter, doc! {"$set":{"provisioning.reviewWait":saved}})
            .await
            .map_err(|_| FailureCode::TargetReadUnavailable)?;
        if result.matched_count == 1 {
            self.status.review_wait = Some(wait);
        }
        Ok(())
    }

    // verus-boundary edc17b952e6059a8eed70af4fffb00567d555dd35b938619e29c8ad171a1a428 Atomically records the checked review's merge authorization against the same provisioning revision and idle correction predicate.
    async fn authorize_source_review_merge(
        &self,
        review: &crate::publishing::SourceReview,
    ) -> Result<(), Failure> {
        let mut filter = self.filter.clone();
        filter.extend(crate::publishing::source_correction_idle());
        filter.extend(doc! {
            "sourceReview.submissionDigest": &review.submission_digest,
            "repository.publicationCommitSha": &review.source_revision,
            "target": {"$exists": false},
        });
        let result = self
            .service
            .problems
            .update_one(
                filter,
                doc! {"$set": {SOURCE_REVIEW_MERGE_AUTHORIZED: true}},
            )
            .await
            .map_err(|_| FailureCode::TargetReadUnavailable)?;
        if result.matched_count == 1 {
            Ok(())
        } else {
            Err(FailureCode::TargetAdmissionConflict.into())
        }
    }

    // verus-boundary 023ac749f0fc4d93be1ba2dec3e338bfd3f06ebffd59472ceddab2af2a57b529 Serializes the target, intent and webhook id into the final MongoDB checkpoint.
    async fn mark_ready(
        &self,
        intent: Intent,
        workflow_hook_id: String,
        target: target::Target,
    ) -> Result<Status, ResumeError> {
        self.persist(
            self.transition(
                Checkpoint::Ready {
                    intent,
                    workflow_hook_id,
                },
                None,
            )?,
            None,
            Some(target),
        )
        .await
    }

    // verus-boundary 6bf28c6271fe24cf0e8687d3f9d9c1e4678ec3d3a6cb37049bee5245a8a9544a Maps GitHub repository metadata and the persisted intent to the verified own_repository decision.
    fn check_identity(
        &self,
        repository: &Repository,
        intent: &Intent,
        expected_id: Option<&str>,
    ) -> Result<(), Failure> {
        let observed = crate::publication_policy::Repository {
            id: repository.id,
            owner: repository.owner.id.to_string() == intent.owner_id
                && repository.owner.login == repository_owner(),
            name: repository.full_name == format!("{}/{}", repository_owner(), self.name),
            public: !repository.private
                && repository
                    .visibility
                    .as_deref()
                    .is_none_or(|value| value == "public"),
            template: repository
                .template_repository
                .as_ref()
                .is_none_or(|template| template.id.to_string() == intent.template.id),
            saved_id_matches: expected_id.map(|id| repository.id.to_string() == id),
            marker_matches: repository.description.as_deref() == Some(intent.description.as_str()),
        };
        if crate::publication_policy::own_repository(observed) {
            Ok(())
        } else {
            Err(FailureCode::RepositoryConflict.into())
        }
    }

    // verus-boundary 45f515930eb147e1f62a9433c647137f6053ceced7f0eabcb2f2c3915e056cd1 Saves the next root-read deadline and diagnostic with the checked repository identity at the current MongoDB revision.
    async fn save_probe(
        &mut self,
        intent: Intent,
        repository_id: String,
        probe: InitialTreeProbe,
    ) -> Result<Status, ResumeError> {
        self.advance(Checkpoint::VerifyingInitialTree {
            intent,
            repository_id,
            probe: Some(probe),
        })
        .await?;
        Ok(self.status.clone())
    }

    // verus-boundary f77490f1b5b3e4053ee4e52f51e1a6c0a04b660716bffb3262458b89b9b2b230 Claims a bounded recovery lease by persisting the next eligible time under the original MongoDB revision.
    async fn claim_probe(
        &mut self,
        intent: Intent,
        repository_id: String,
        previous: Option<&InitialTreeProbe>,
    ) -> Result<(), ResumeError> {
        self.save_probe(
            intent,
            repository_id,
            InitialTreeProbe {
                due_at: DateTime::from_millis(
                    DateTime::now()
                        .timestamp_millis()
                        .saturating_add(PUBLISHER_LEASE_MS),
                ),
                conflicts: previous.map_or(0, |p| p.conflicts),
                last_conflict: previous.and_then(|p| p.last_conflict.clone()),
            },
        )
        .await
        .map(|_| ())
    }

    // verus-boundary 28935e533986b638fabfa3bc2f41df69b6c10c12371ab46015eb7376c9011017 Updates the MongoDB record and replaces the optimistic-concurrency filter with its new revision.
    async fn advance(&mut self, checkpoint: Checkpoint) -> Result<(), ResumeError> {
        self.status = self
            .persist(self.transition(checkpoint, None)?, None, None)
            .await?;
        self.filter.remove("provisioning");
        self.filter.remove("provisioning.error.requestId");
        self.filter
            .insert("provisioning.revision", self.status.revision);
        Ok(())
    }

    // verus-boundary 9fee50f1e89c538718a09ef523a5851e39c58bbc786bcbb30e52352a719d37d9 Uses next_revision to construct a serializable checkpoint or report exhausted revisions.
    fn transition(
        &self,
        checkpoint: Checkpoint,
        error: Option<Failure>,
    ) -> Result<Status, ResumeError> {
        Ok(Status {
            revision: crate::repository_policy::next_revision(self.status.revision)
                .ok_or(ResumeError::Database)?,
            checkpoint,
            review_wait: None,
            error,
        })
    }

    // verus-boundary 329c2dd3016f265c1075bccb69c7066fd68d97bb84538c08ff4efc224c3e29e0 Persists a provider error against the same revision and checkpoint via a conditional MongoDB update.
    async fn record_failure(&self, error: Failure) -> Result<Status, ResumeError> {
        // A failed read on another replica must leave a concurrent successful transition valid.
        self.persist(
            Status {
                revision: self.status.revision,
                checkpoint: self.status.checkpoint.clone(),
                review_wait: self.status.review_wait.clone(),
                error: Some(error),
            },
            None,
            None,
        )
        .await
    }

    // verus-boundary 35b0a3c1da9275fc57279c0781ba24cf42ae783a4b82c7f8bdb39603fa0e6ce9 Translates the verified persist decision into BSON fields and performs the conditional MongoDB write.
    async fn persist(
        &self,
        status: Status,
        repository: Option<&VerifiedRepository>,
        target: Option<target::Target>,
    ) -> Result<Status, ResumeError> {
        use crate::publication_policy::{persist, Persist};
        let stage = match persist(target.is_some(), status.error.is_some()) {
            Persist::Ready => "ready",
            Persist::Failed => "failed",
            Persist::Provisioning => "provisioning",
        };
        let mut fields = doc! {
            "stage": stage,
            "provisioning": serialize_to_document(&status).map_err(|_| ResumeError::Database)?,
        };
        let checkpoint = fields
            .get_document("provisioning")
            .and_then(|value| value.get_str("step"))
            .ok()
            .map(str::to_owned);
        if let Some(repository) = repository {
            fields.insert(
                "repository",
                serialize_to_document(repository).map_err(|_| ResumeError::Database)?,
            );
        }
        if let Some(target) = &target {
            fields
                .get_document_mut("provisioning")
                .map_err(|_| ResumeError::Database)?
                .insert("pullRequestsReconciled", true);
            fields.insert(
                "target",
                serialize_to_document(target).map_err(|_| ResumeError::Database)?,
            );
        }
        let mut update = doc! {"$set": fields};
        if stage == "ready" {
            update.insert("$unset", doc! {"pendingPublisherRuns": ""});
        }
        let matched = if stage == "ready" {
            let collection = self.service.problems.clone_with_type::<Document>();
            let before = crate::problems::public_evidence::publish(
                &collection,
                self.filter.clone(),
                update,
                mongodb::options::ReturnDocument::Before,
            )
            .await
            .map_err(|_| ResumeError::Database)?;
            if before
                .as_ref()
                .is_some_and(|row| row.get_str("stage").ok() != Some("ready"))
            {
                self.service.public_stats.catalog_changed().await;
            }
            before.is_some()
        } else {
            self.service
                .problems
                .update_one(self.filter.clone(), update)
                .await
                .map_err(|_| ResumeError::Database)?
                .matched_count
                == 1
        };
        if matched {
            if let Some(error) = &status.error {
                tracing::warn!(
                    event = "problem_provisioning_failed",
                    problem_id = self.name,
                    checkpoint = checkpoint.as_deref(),
                    request_id = crate::logging::http_request_id().try_get().ok().map(tracing::field::display),
                    revision = status.revision,
                    error_code = ?error.code,
                    http_status = error.http_status().map(|value| value.as_u16()),
                    github_request_id = error.request_id(),
                );
            } else if let Some(target) = target {
                tracing::info!(
                    event = "problem_provisioning_ready",
                    problem_id = self.name,
                    revision = status.revision,
                    baseline_sha = target.baseline_sha,
                );
            }
            Ok(status)
        } else {
            Err(ResumeError::Changed)
        }
    }
}

#[cfg(test)]
#[path = "../tests/provisioning.rs"]
pub(crate) mod tests;
