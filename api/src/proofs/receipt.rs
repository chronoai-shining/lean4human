#[path = "book_template.rs"]
mod book_template;
#[path = "transfer.rs"]
mod transfer;
use transfer::{check_transfer, requested_template};

use super::policy;
use super::*;
use crate::provisioning::github::RequestBuilder;
use crate::provisioning::github::{self, FailureCode, ResponseDiagnostics};
#[cfg(test)]
use crate::provisioning::ORIGINAL_EVENT_CHECKER;
use crate::provisioning::{
    paper_policy, ProofAccess, PROOF_WORKFLOW, PUBLISH_WORKFLOW, UPDATE_CHECKER,
};
use reqwest::Method;
use ring::digest::{digest, SHA256};
use serde::de::DeserializeOwned;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

pub(super) const TOPIC_SOURCE: &str = "protected_default_branch";
const TRURETURING_URL: &str = "https://github.com/the-omega-institute/trureturing";
const MAIN_REF: &str = "refs/heads/main";
const SOURCE: &str = "the-omega-institute/lean4human-prover-template";
const ORGANIZATION_SOURCE: &str = "lean4human/lean4human-proof-policy";
const PATH: &str = ".github/workflows/paper-proof-decision.yml";
const REVISION: &str = "6df31967dfebf20d8e49712febbe92b029928e78";
pub(super) const ACCEPTED_REVISIONS: [&str; 2] =
    [REVISION, "f5b1fd587d89d5092e2698ada59e0aab38637fac"];
pub(super) use crate::provisioning::CHECKER;
const SCHEMA: &str = "mathesis.paper-contribution.v1";
const MAX_ARCHIVE: usize = 8 * 1024 * 1024;
const MAX_JSON: usize = 4 * 1024 * 1024;
const MAX_LOG: usize = 8 * 1024 * 1024;
const SOURCE_PENDING: &str = "workflow_source_pending";
const SOURCE_MISMATCH: &str = "workflow_source_mismatch";
const UPLOAD_PENDING: &str = "artifact_upload_pending";
const UPLOAD_UNAVAILABLE: &str = "artifact_upload_unavailable";
const OWNER_UNVERIFIED: &str = "repository_owner_unverified";
const INVALID_UPGRADE: &str = "invalid_topic_policy_upgrade";
pub(super) use policy::{maintenance_verdict, POLICY_UPGRADE, TITLE_ERRATUM};
const TARGET_REGISTRY: &str = "lean/targets.json";
const UPLOAD_STEP: &str = "Run actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02";
const SOURCE_QUERY: &str = r#"
query($suite:ID!) {
  node(id:$suite) {
    ... on CheckSuite {
      id app { databaseId }
      commit { oid repository { databaseId nameWithOwner } }
      workflowRun {
        id databaseId runAttempt event
        workflow { databaseId resourcePath }
        file { path repositoryName repositoryFileUrl }
      }
    }
  }
}
"#;

pub(super) type Verification<T> = std::result::Result<T, &'static str>;

pub(super) use policy::retryable;

// verus-boundary 0e36a939c2a541dd0dce77b10dc05006c8a04f2d0f8e4e3e2c84451e8597eed2 Converts an HTTP StatusCode for the verified temporary_provider_status table.
pub(super) fn temporary_status(status: StatusCode) -> bool {
    policy::temporary_provider_status(status.as_u16())
}

// verus-boundary 4b17657a1f76d1728e18e5eaa58c04d6d1aad06978989c8f583bd6c860fd5e04 Maps GitHub's required workflow path and pull_request event names to capture_source.
pub(super) fn can_capture_source(path: Option<&str>, event: Option<&str>) -> bool {
    policy::capture_source(path == Some(PATH), event == Some("pull_request"))
}

// verus-boundary 1a9f21ad0196a39551256c65047703fe584c3008dcf65c1ddeac84527df9b6d5 Translates optional path/event strings from webhook JSON to possible_workflow's closed enums.
pub(super) fn can_be_proof_workflow(path: Option<&str>, event: Option<&str>) -> bool {
    let path = path.map(|path| match path {
        PATH => policy::Workflow::Independent,
        PROOF_WORKFLOW => policy::Workflow::Topic,
        _ => policy::Workflow::Other,
    });
    let event = event.map(|event| match event {
        "pull_request" => policy::Event::Pull,
        "pull_request_target" => policy::Event::PullTarget,
        _ => policy::Event::Other,
    });
    policy::possible_workflow(path, event)
}

#[derive(Deserialize)]
pub(super) struct Run {
    pub workflow_id: u64,
    id: u64,
    run_attempt: i64,
    node_id: String,
    check_suite_node_id: String,
    created_at: Option<String>,
    repository: RunRepo,
    head_repository: GithubId,
    head_branch: Option<String>,
    head_sha: String,
    path: String,
    event: String,
    status: String,
    conclusion: Option<String>,
    pull_requests: Vec<RunPull>,
}

#[derive(Deserialize)]
struct RunRepo {
    id: u64,
    full_name: String,
}

impl Run {
    // verus-boundary abb4b3378fa87feb1ea58de5fc8569b3ad41c8b50f2ce314c7dde2d1e4316a4d Reads the workflow path and trigger name from the deserialized GitHub run for topic_workflow.
    fn topic_workflow(&self) -> bool {
        policy::topic_workflow(
            self.path == PROOF_WORKFLOW,
            self.event == "pull_request_target",
        )
    }
}

#[derive(Deserialize)]
struct RunPull {
    id: u64,
    #[serde(default, deserialize_with = "optional_pr_time")]
    created_at: Option<String>,
    number: u64,
    base: PullRef,
    head: PullRef,
}

#[derive(Deserialize)]
struct PullRef {
    repo: GithubId,
    sha: String,
    #[serde(rename = "ref")]
    branch: String,
}

#[derive(Deserialize)]
struct PullAuthor {
    id: u64,
    login: Option<String>,
}

impl PullAuthor {
    // verus-boundary 95b9254ca26014bcfda124ce17ef05279463cff13186957743baff122f835fbf Fetches GitHub's collaborator permission for the contributor and supplies it to update_access.
    async fn can_update(
        &self,
        access: &ProofAccess<'_>,
        slug: &str,
        owner: &str,
    ) -> Verification<bool> {
        let first_author = self.id.to_string() == owner;
        if matches!(
            policy::update_access(first_author, None),
            policy::UpdateAccess::Allowed
        ) {
            return Ok(true);
        }
        let login = self
            .login
            .as_deref()
            .filter(|s| {
                !s.is_empty()
                    && s.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'[' | b']')
                    })
            })
            .ok_or("repository_permission_unverified")?;
        let permission: Value = json(access.request(
            Method::GET,
            &format!("repos/{slug}/collaborators/{login}/permission"),
        ))
        .await
        .map_err(|reason| {
            if retryable(reason) {
                reason
            } else {
                "repository_permission_unverified"
            }
        })?;
        let level = permission["permission"].as_str();
        let collaborator = policy::Collaborator {
            same_user: permission["user"]["id"] == self.id,
            write_access: matches!(level, Some("write" | "maintain" | "admin")),
            read_access: matches!(level, Some("none" | "read" | "triage")),
        };
        match policy::update_access(first_author, Some(collaborator)) {
            policy::UpdateAccess::Allowed => Ok(true),
            policy::UpdateAccess::Denied => Ok(false),
            _ => Err("repository_permission_unverified"),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct CanonicalPull {
    #[serde(flatten)]
    pull: RunPull,
    user: PullAuthor,
    state: Option<String>,
    merged: Option<bool>,
    merge_commit_sha: Option<String>,
    mergeable: Option<bool>,
}

pub(super) struct Attempt<'a> {
    pub registration: &'a Registration,
    pub slug: &'a str,
    pub repository: u64,
    pub run: u64,
    pub attempt: i64,
}

impl Attempt<'_> {
    // verus-boundary 6e7b739e60cd750f08cc4b5ab668387cf9aef8f5f2abfc749ae828d727f95a73 Formats the MongoDB inbox key from installation, repository, run ID and attempt.
    pub fn key(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.registration.installation_id, self.repository, self.run, self.attempt
        )
    }

    // verus-boundary 015ce5ff44286dae370bda894695ed8f8bbf5860f42b6344eb3afb0018ab3e0d Appends the stored problem ID, run ID and attempt to the registration BSON filter.
    pub fn inbox_binding(&self) -> Document {
        let mut binding = self.registration.proof_filter();
        binding.insert("problemId", &self.registration.problem_id);
        binding.extend(doc! {
            "runId": self.run.to_string(),
            "runAttempt": self.attempt,
        });
        binding
    }

    // verus-boundary cc195bc210174ce9c448256632b2d06a0329e49896d0903e18dd971f574bff81 Reads the exact GitHub Actions attempt and requires its recorded successful completion.
    pub async fn fetch_run(&self, access: &ProofAccess<'_>) -> Verification<Run> {
        let run = self
            .fetch(access, &format!("/attempts/{}", self.attempt))
            .await?;
        policy::run_completion(
            run.status == "completed",
            matches!(
                run.status.as_str(),
                "requested" | "queued" | "pending" | "waiting" | "in_progress"
            ),
            run.conclusion.as_deref().map(|value| value == "success"),
        )?;
        Ok(run)
    }

    // verus-boundary 55cc9f613bf90ba603967ac63e4c3adec6e3db33fe12dae8a3c3760207cfb5d0 Reads and deserializes the GitHub Actions run, then applies exact_attempt to the observed identities.
    async fn fetch(&self, access: &ProofAccess<'_>, suffix: &str) -> Verification<Run> {
        let run: Run = json(access.request(
            Method::GET,
            &format!("repos/{}/actions/runs/{}{suffix}", self.slug, self.run),
        ))
        .await?;
        if !policy::exact_attempt(
            policy::RunIdentity {
                repository: self.repository,
                run: self.run,
                attempt: self.attempt,
            },
            policy::RunIdentity {
                repository: run.repository.id,
                run: run.id,
                attempt: run.run_attempt,
            },
            run.workflow_id,
            run.repository.full_name == self.slug,
        ) {
            return Err("run_identity_mismatch");
        }
        Ok(run)
    }

    // verus-boundary 5c07f50872460a226b98381ba6671dd602c81c5279d0bc1f408d4c044df2fb23 Serializes the frozen binding, repository name, signed workflow ID and verified suite in a stable order for SHA-256.
    fn source_confirmation(&self, workflow: u64, source: &Document) -> Result<String> {
        let bytes = mongodb::bson::serialize_to_vec(&doc! {
            "registration": self.inbox_binding(),
            "repository": self.slug,
            "workflowId": workflow.to_string(),
            "source": source,
        })
        .map_err(|_| BAD_REGISTRY)?;
        Ok(hash(&bytes))
    }

    // verus-boundary 5560f9807c1bfa29d4a9ee1c68876b09597d2904bfb49770a231b241a107d44b Reads a small projection of an unexpired or archived attempt and compares its stored source to the confirmation written after verification.
    async fn confirmed_source(&self, app: &App, workflow: u64, head: Option<&str>) -> Result<bool> {
        let mut filter = self.inbox_binding();
        filter.extend(doc! {
            "_id": self.key(),
            "workflowId": workflow.to_string(),
            "workflowSourceConfirmation": {"$type": "string"},
            "workflowSource.workflowRun.event": "pull_request",
            "$or": [
                {"expiresAt": {"$gt": DateTime::now()}},
                {
                    "expiresAt": {"$exists": false},
                    "verifiedReceipt.citation.runId": self.run.to_string(),
                    "verifiedReceipt.citation.runAttempt": self.attempt,
                    "verifiedReceipt.archive": {"$type": "binData"}
                }
            ]
        });
        if let Some(head) = head {
            filter.insert("workflowSource.commit.oid", head);
        }
        let Some(saved) = app
            .store
            .proof_attempts()
            .await?
            .find_one(filter)
            .projection(doc! {"_id": 0, "workflowSource": 1, "workflowSourceConfirmation": 1})
            .await?
        else {
            return Ok(false);
        };
        let Ok(source) = saved.get_document("workflowSource") else {
            return Ok(false);
        };
        let Some(Bson::String(confirmation)) = saved.get("workflowSourceConfirmation") else {
            return Ok(false);
        };
        Ok(policy::confirmed_source(
            confirmation,
            &self.source_confirmation(workflow, source)?,
        ))
    }

    // verus-boundary 1c808ef6b1ab12cbf63d9db5e324061f09f7d725a90cc01cd9b35b448a9e534d Retrieves the signed workflow and GraphQL check suite before persisting its source snapshot.
    pub async fn capture_source(
        &self,
        app: &App,
        signed_workflow: u64,
        head: Option<&str>,
    ) -> Result<StatusCode> {
        if self.confirmed_source(app, signed_workflow, head).await? {
            return Ok(StatusCode::ACCEPTED);
        }
        let Ok(access) = app
            .problem_provisioner
            .proof_access(&self.registration.installation_id, self.repository)
            .await
        else {
            return Ok(StatusCode::NO_CONTENT);
        };
        // The unsuffixed REST endpoint and GraphQL must both see the signed
        // attempt as current. A stale in-progress delivery cannot seed replay.
        let Ok(run) = self.fetch(&access, "").await else {
            return Ok(StatusCode::NO_CONTENT);
        };
        if run.workflow_id != signed_workflow
            || !can_capture_source(Some(&run.path), Some(&run.event))
            || !matches!(run.status.as_str(), "in_progress" | "completed")
            || !sha(&run.head_sha)
        {
            return Ok(StatusCode::NO_CONTENT);
        }
        let Ok(suite) = fetch_source(&access, &run).await else {
            return Ok(StatusCode::NO_CONTENT);
        };
        if self.check_source(&run, &suite).is_err() {
            return Ok(StatusCode::NO_CONTENT);
        }
        store_attempt(app, self, signed_workflow, false).await?;
        Ok(if self.persist_source(app, &run, &suite).await? {
            StatusCode::ACCEPTED
        } else {
            StatusCode::NO_CONTENT
        })
    }

    // verus-boundary 32acb7fe1e0e2ae39607d9709beaa0399daa99f4ef83f67a0e9d99daecc52f0d Writes an exact source binding to the MongoDB attempt document after validating the returned suite.
    async fn persist_source(&self, app: &App, run: &Run, suite: &Suite) -> Result<bool> {
        let source = serialize_to_document(suite).map_err(|_| BAD_REGISTRY)?;
        let mut filter = self.inbox_binding();
        filter.extend(doc! {
            "_id": self.key(),
            "workflowId": run.workflow_id.to_string(),
            "expiresAt": {"$gt": DateTime::now()},
            "$or": [
                {"workflowSource": {"$exists": false}},
                {"workflowSource": &source},
            ],
        });
        let mut update = Document::new();
        if can_capture_source(Some(&run.path), Some(&run.event)) {
            update.insert(
                "workflowSourceConfirmation",
                self.source_confirmation(run.workflow_id, &source)?,
            );
        }
        update.insert("workflowSource", source);
        let saved = app
            .store
            .proof_attempts()
            .await?
            .update_one(filter, doc! { "$set": update })
            .await?;
        Ok(saved.matched_count == 1)
    }

    // verus-boundary 3a417d8fd8806a41c9e88313bce982ab3f0f0ca684da2e8d8f806e2ce3963443 Retrieves GitHub run, source, upload and archive data to assemble and verify the original receipt.
    pub async fn verify(
        &self,
        app: &App,
        access: &ProofAccess<'_>,
        run: &Run,
        saved: &Document,
    ) -> Result<Verification<(Document, Vec<u8>)>> {
        if !can_be_proof_workflow(Some(&run.path), Some(&run.event)) {
            return Ok(Err("independent_workflow_unavailable"));
        }
        let suite = match fetch_source(access, run).await {
            Ok(suite) => suite,
            Err(reason) => return Ok(Err(reason)),
        };
        let needs_capture = match self.verify_source(run, &suite, saved) {
            Ok(needs_capture) => needs_capture,
            Err(reason) => return Ok(Err(reason)),
        };
        if needs_capture && !self.persist_source(app, run, &suite).await? {
            return Ok(Err(SOURCE_MISMATCH));
        }
        Ok(self.verify_receipt(app, access, run).await)
    }

    // verus-boundary dfb62856366fb284c9fd48b6da25b036f4e3ad851d89469109dfd45e73393e44 Fetches the frozen registry by numeric repository ID and full Git SHA, validating bounded raw JSON before sharing the bytes.
    async fn frozen_registry(&self, access: &ProofAccess<'_>) -> Verification<Registry> {
        let revision = &self.registration.baseline_sha;
        let mut decoded = None;
        let fetch = async {
            let request = access
                .raw(&format!(
                    "repositories/{}/contents/{TARGET_REGISTRY}",
                    self.repository
                ))
                .query(&[("ref", revision)]);
            let response = provider_response(request, StatusCode::OK, "github_unavailable").await?;
            let diagnostic =
                ResponseDiagnostics::new(FailureCode::TargetReadUnavailable, &response);
            let (registry, bytes) = decode_provider_json(response, &diagnostic, None).await?;
            decoded = Some(registry);
            Ok(bytes)
        };
        let shared = access
            .pinned_file(self.repository, revision, TARGET_REGISTRY, async {
                fetch.await.map_err(github::Failure::proof_read)
            })
            .await
            .map_err(|error| {
                policy::registry_read_reason(error.proof_read_reason().unwrap_or(""))
            })?;
        match decoded {
            Some(registry) => Ok(registry),
            None => serde_json::from_slice(&shared).map_err(|_| "invalid_github_response"),
        }
    }

    // verus-boundary 916d1e039c4dfaf2f9e1df62707f8e2977abee1c7e3b88dc2e0dca1d59343dc2 Downloads the named artifact and reads its archive, then assembles BSON citations for the verified target.
    async fn verify_receipt(
        &self,
        app: &App,
        access: &ProofAccess<'_>,
        run: &Run,
    ) -> Verification<(Document, Vec<u8>)> {
        let pull = self.check_pull(run)?;
        let (upload, artifacts, registry) = tokio::try_join!(
            self.upload_step(access, run),
            self.artifacts(access),
            Box::pin(self.frozen_registry(access))
        )?;
        let artifact = artifacts.original(self, run, &upload)?;
        let bytes = download(access, &app.http, self.slug, artifact).await?;
        if upload.policy_upgrade {
            let (bytes, parsed) = decode_artifact(bytes, read_upgrade_entries).await?;
            let identity = check_upgrade_archive(self, run, pull, &registry, parsed)?;
            artifacts.check_name(artifact, identity.pull_request, self.attempt, true)?;
            let (topic, _) = self
                .check_topic(access, run, pull, &identity, &upload)
                .await?;
            let requested = requested_template(&topic.head_branch);
            let (next_checker, book_release, erratum) = if let Some(revision) = requested {
                // The signed maintenance attempt checks the current topic's original target.
                // The portal also binds the entire proposed engineering overlay to official main.
                let next = book_template::latest(
                    access,
                    self.slug,
                    &identity.base,
                    &identity.head,
                    revision,
                )
                .await?;
                (next, Some(revision.to_owned()), None)
            } else {
                self.check_policy_change(app, access, &identity).await?
            };
            let verdict = if erratum.is_some() {
                TITLE_ERRATUM
            } else {
                POLICY_UPGRADE
            };
            let mut citation = doc! {
                "verdict": verdict,
                "proofSha": &identity.head,
                "runId": self.run.to_string(),
                "runAttempt": self.attempt,
                "pullRequestNumber": identity.pull_request.to_string(),
                "author": {"githubId": identity.contributor_id.to_string()},
                "receiptEvidence": {
                    "workflowKind": TOPIC_SOURCE,
                    "workflowRevision": &identity.base,
                    "checkerRevision": &identity.harness_revision,
                    "nextCheckerRevision": next_checker,
                    "artifactId": artifact.id.to_string(),
                    "artifactDigest": artifact.digest.as_deref(),
                },
                "topicProof": serialize_to_document(&topic).map_err(|_| INVALID_UPGRADE)?,
            };
            if let Some(signed) = erratum {
                citation.insert("titleErratum", signed);
            }
            if let Some(revision) = book_release {
                citation
                    .get_document_mut("receiptEvidence")
                    .map_err(|_| INVALID_UPGRADE)?
                    .insert("bookTemplateRevision", revision);
            }
            if let Some(revision) = requested {
                citation.insert("officialTemplateRevision", revision);
            }
            return Ok((citation, bytes));
        }
        let (bytes, parsed) = decode_artifact(bytes, read_proof_entries).await?;
        let (evidence, verdict) = check_archive(self, run, pull, registry, parsed)?;
        let number = evidence.identity.pull_request;
        artifacts.check_name(artifact, number, self.attempt, run.topic_workflow())?;
        let (topic, created_at) = if run.topic_workflow() {
            let (topic, time) = self
                .check_topic(access, run, pull, &evidence.identity, &upload)
                .await?;
            (Some(topic), time)
        } else if let Some(original) = pull {
            (None, original.created_at.clone())
        } else {
            let canonical = self.fetch_pull(access, number).await?;
            self.check_canonical_pull(run, &evidence.identity, &canonical)?;
            (None, canonical.pull.created_at)
        };
        let mut citation = doc! {
                "verdict": verdict.as_str(),
                "proofSha": &run.head_sha,
                "runId": self.run.to_string(),
                "runAttempt": self.attempt,
                "pullRequestNumber": number.to_string(),
                "author": {"githubId": evidence.identity.contributor_id.to_string(), "login": evidence.identity.contributor},
                "receiptEvidence": {
                    "workflowRevision": if topic.is_some() { &evidence.identity.base } else { REVISION },
                    "checkerRevision": &evidence.identity.harness_revision,
                    "checkSuiteNodeId": &run.check_suite_node_id,
                    "artifactId": artifact.id.to_string(),
                    "artifactDigest": artifact.digest.as_deref(),
                    "inputDigest": evidence.input_digest,
                    "kernelLogSha256": evidence.comparison.report_digest,
                }
        };
        if let Some(created_at) = created_at {
            citation.insert("pullRequestCreatedAt", created_at);
        }
        cite_upstream(
            &mut citation,
            evidence.upstream_revision.as_deref(),
            evidence.receipt.library_use.as_ref(),
        )?;
        if let Some(topic) = topic {
            citation
                .get_document_mut("receiptEvidence")
                .map_err(|_| "invalid_topic_binding")?
                .insert("workflowKind", TOPIC_SOURCE);
            citation.insert(
                "topicProof",
                serialize_to_document(&topic).map_err(|_| "invalid_topic_binding")?,
            );
        }
        Ok((citation, bytes))
    }

    // verus-boundary 99284f6ab86a3af9f4a1b639521a98b1b179102f5962858467e97e0b0f6334fa Fetches the pinned target registry and original topic files and validates them against the exact run.
    async fn check_topic(
        &self,
        access: &ProofAccess<'_>,
        run: &Run,
        pull: Option<&RunPull>,
        identity: &Identity,
        upload: &UploadWindow,
    ) -> Verification<(TopicProof, Option<String>)> {
        let canonical = self.fetch_pull(access, identity.pull_request).await?;
        self.check_canonical_pull(run, identity, &canonical)?;
        if pull.is_some_and(|original| original.id != canonical.pull.id) {
            return Err("canonical_pull_request_mismatch");
        }
        self.check_topic_source(access, run, identity, upload)
            .await?;
        Ok((
            TopicProof {
                pull_id: canonical.pull.id.to_string(),
                head_repository: run.head_repository.id.to_string(),
                head_branch: canonical.pull.head.branch,
                author_id: canonical.user.id.to_string(),
                base_sha: Some(identity.base.clone()),
            },
            canonical.pull.created_at,
        ))
    }

    // verus-boundary ad835d6c346f470a0d20dd7ab8ae03505e55d00c1ab408062c3481b0e3ecd2fd Compares GitHub pull ownership and collaborator access against the first recorded solution.
    async fn check_proof_author(
        &self,
        app: &App,
        access: &ProofAccess<'_>,
        base: &str,
        policy_upgrade: bool,
        current: &CanonicalPull,
    ) -> Verification<()> {
        let template = policy_upgrade && requested_template(&current.pull.head.branch).is_some();
        if !template && base == self.registration.baseline_sha {
            return Ok(());
        }
        let inbox = app
            .store
            .proof_attempts()
            .await
            .map_err(|_| OWNER_UNVERIFIED)?;
        if let Some(owner) = self
            .registration
            .repository_owner(access, self.slug, inbox, base, policy_upgrade)
            .await?
        {
            if template
                && check_transfer(access, self.slug, self.repository, &owner, current).await?
            {
                return Ok(());
            }
            if !current.user.can_update(access, self.slug, &owner).await? {
                return Err("proof_author_or_write_access_required");
            }
        } else if template {
            return Err("accepted_solution_required");
        }
        Ok(())
    }

    // verus-boundary 14d29b66adfa4395392c56bf1cddd50cb09e7049d6b86a74d62c8e9217803c72 Reads the fixed Git trees, workflows and registries and passes their facts to the registered maintenance change checks.
    async fn check_policy_change(
        &self,
        app: &App,
        access: &ProofAccess<'_>,
        identity: &Identity,
    ) -> Verification<(&'static str, Option<String>, Option<Document>)> {
        let prefix = format!("repos/{}", self.slug);
        let base = &identity.base;
        let head = &identity.head;
        let (comparison, tree, original, candidate) = tokio::try_join!(
            json::<Value>(access.request(
                Method::GET,
                &format!("{prefix}/compare/{base}...{head}?per_page=1"),
            )),
            json::<Value>(access.request(
                Method::GET,
                &format!("{prefix}/git/trees/{head}?recursive=1"),
            )),
            raw_file(access, &prefix, TARGET_REGISTRY, base),
            raw_file(access, &prefix, TARGET_REGISTRY, head),
        )?;
        if comparison["files"]
            .as_array()
            .is_some_and(|files| files.iter().any(|file| file["filename"] == "README.md"))
            && original != candidate
        {
            let checker = paper_policy(&identity.harness_revision)
                .ok_or(INVALID_UPGRADE)?
                .checker;
            check_upgrade_paths(&comparison, &tree, base, &["README.md", TARGET_REGISTRY])?;
            let signed = self
                .check_title_erratum(app, access, identity, &original, &candidate)
                .await?;
            return Ok((checker, None, Some(signed)));
        }
        let checker = migration_checker(&identity.harness_revision);
        if original == candidate && policy::managed_template_checker(checker) {
            let paper = paper_policy(&identity.harness_revision).ok_or(INVALID_UPGRADE)?;
            let publication = matches!(checker, policy::Checker::Publication);
            if comparison["base_commit"]["sha"] != *base
                || comparison["merge_base_commit"]["sha"] != *base
                || serde_json::from_slice::<Registry>(&original)
                    .map_err(|_| INVALID_UPGRADE)?
                    .harness_revision
                    != paper.checker
            {
                return Err(INVALID_UPGRADE);
            }
            let tree_at = |source: &str, revision: &str| {
                json::<Value>(access.request(
                    Method::GET,
                    &format!("repos/{source}/git/trees/{revision}?recursive=1"),
                ))
            };
            if matches!(checker, policy::Checker::SixHourProof) {
                let release = book_template::SIX_HOUR_TEMPLATE;
                let (topic_base, official) =
                    tokio::try_join!(tree_at(self.slug, base), tree_at(SOURCE, release),)?;
                book_template::verify(checker, &topic_base, &tree, &official, &official, false)?;
                return Ok((paper.checker, Some(release.to_owned()), None));
            }
            let (topic_base, old_manifest, new_manifest) = tokio::try_join!(
                tree_at(self.slug, base),
                raw_file(access, &prefix, "template-manifest.json", base),
                raw_file(access, &prefix, "template-manifest.json", head),
            )?;
            let (old_version, new_version) =
                book_template::manifest_delta(&old_manifest, &new_manifest, publication)?;
            let (old_config, new_config) = tokio::try_join!(
                raw_file(access, &prefix, "template.toml", base),
                raw_file(access, &prefix, "template.toml", head),
            )?;
            book_template::version_edit(&old_config, &new_config, &old_version, &new_version)?;
            let filemaps = if publication {
                let (publish_workflow, old, new) = tokio::try_join!(
                    raw_file(access, &prefix, PUBLISH_WORKFLOW, base),
                    raw_file(access, &prefix, book_template::FILEMAP, base),
                    raw_file(access, &prefix, book_template::FILEMAP, head),
                )?;
                if hash(&publish_workflow) != paper.publish_digest {
                    return Err(INVALID_UPGRADE);
                }
                Some((old, new))
            } else {
                None
            };
            let release = book_template::resolve(
                access,
                checker,
                &topic_base,
                &tree,
                filemaps
                    .as_ref()
                    .map(|(old, new)| (old.as_slice(), new.as_slice())),
            )
            .await?;
            return Ok((paper.checker, Some(release), None));
        }
        let next = check_upgrade_registry(&original, &candidate, &identity.harness_revision)?;
        let paths: &[_] = if identity.harness_revision == next {
            &[TARGET_REGISTRY]
        } else {
            &[TARGET_REGISTRY, PROOF_WORKFLOW, PUBLISH_WORKFLOW]
        };
        check_upgrade_paths(&comparison, &tree, base, paths)?;
        let policy = paper_policy(next).ok_or(INVALID_UPGRADE)?;
        let (proof_workflow, publish_workflow) = tokio::try_join!(
            raw_file(access, &prefix, PROOF_WORKFLOW, head),
            raw_file(access, &prefix, PUBLISH_WORKFLOW, head),
        )?;
        if hash(&proof_workflow) != policy.proof_digest
            || hash(&publish_workflow) != policy.publish_digest
        {
            return Err(INVALID_UPGRADE);
        }
        Ok((next, None, None))
    }

    // verus-boundary a74691d49365cf557194941b3940d1cc354feaca0b7df0a0b913bc3a3adbcfd5 Reads the signed MongoDB snapshot and fixed GitHub Markdown and registry blobs, passing their normalized header and byte comparisons to title_files_match.
    async fn check_title_erratum(
        &self,
        app: &App,
        access: &ProofAccess<'_>,
        identity: &Identity,
        original: &[u8],
        candidate: &[u8],
    ) -> Verification<Document> {
        let mut filter = problems::ready();
        filter.extend(doc!{
            "problemId": &self.registration.problem_id,
            "repository.id": &self.registration.repository_id,
            "repository.installationId": &self.registration.installation_id,
            "target.id": &self.registration.target_id,
            "target.digest": &self.registration.target_digest,
            "target.baselineSha": &self.registration.baseline_sha,
            "signedTitleErratum.baseSha": &identity.base,
            "signedTitleErratum.headSha": &identity.head,
            "signedTitleErratum.pullRequest": i64::try_from(identity.pull_request).map_err(|_| INVALID_UPGRADE)?,
        });
        let problems = app.store.problems().await.map_err(|_| OWNER_UNVERIFIED)?;
        let saved = problems
            .find_one(filter)
            .projection(doc! {"signedTitleErratum": 1})
            .await
            .map_err(|_| OWNER_UNVERIFIED)?
            .ok_or("reviewed_title_erratum_required")?;
        let signed = saved
            .get_document("signedTitleErratum")
            .map_err(|_| INVALID_UPGRADE)?;
        let en = signed.get_str("en").map_err(|_| INVALID_UPGRADE)?;
        let zh = signed.get_str("zh").map_err(|_| INVALID_UPGRADE)?;
        let prefix = format!("repos/{}", self.slug);
        let (base_readme, head_readme) = tokio::try_join!(
            raw_file(access, &prefix, "README.md", &identity.base),
            raw_file(access, &prefix, "README.md", &identity.head),
        )?;
        let mut registry: Value = serde_json::from_slice(original).map_err(|_| INVALID_UPGRADE)?;
        let proposed: Value = serde_json::from_slice(candidate).map_err(|_| INVALID_UPGRADE)?;
        let target = &mut registry["targets"][&self.registration.target_id];
        if target["source"]["revision"].as_str() != signed.get_str("sourceRevision").ok()
            || target["target_digest"].as_str() != Some(self.registration.target_digest.as_str())
        {
            return Err(INVALID_UPGRADE);
        }
        for (locale, title) in [("en", en), ("zh", zh)] {
            let old = target["reading"][locale]
                .get_mut("title")
                .ok_or(INVALID_UPGRADE)?;
            if !old.is_string() {
                return Err(INVALID_UPGRADE);
            }
            *old = Value::String(title.to_owned());
        }
        let original_text = std::str::from_utf8(&base_readme).map_err(|_| INVALID_UPGRADE)?;
        let corrected = corrected_readme_titles(original_text, en, zh).ok_or(INVALID_UPGRADE)?;
        if !crate::repository_policy::title_files_match(
            registry == proposed,
            corrected.as_bytes() == head_readme,
            signed.get_str("manuscriptDigest").ok() == Some(hash(&head_readme).as_str()),
        ) {
            return Err("invalid_title_erratum");
        }
        Ok(signed.clone())
    }

    // verus-boundary bac7ed65571ac6bb5e9ca7c38f8dae2502e68a25d267ed630c0c5970e3a4b902 Retrieves the numbered GitHub pull and decodes its canonical metadata.
    pub(super) async fn fetch_pull(
        &self,
        access: &ProofAccess<'_>,
        number: u64,
    ) -> Verification<CanonicalPull> {
        json(access.request(Method::GET, &format!("repos/{}/pulls/{number}", self.slug))).await
    }

    // verus-boundary 7c38ccdd4f83d5110a2aa6d7bad0a1affc95b1711bca0ab510e89164b3dae7f2 Reads the protected branch's recorded workflow files, history and pinned digests for this topic.
    async fn check_topic_source(
        &self,
        access: &ProofAccess<'_>,
        run: &Run,
        identity: &Identity,
        upload: &UploadWindow,
    ) -> Verification<()> {
        let base = &identity.base;
        let policy =
            paper_policy(&identity.harness_revision).ok_or("topic_workflow_pin_mismatch")?;
        upload.check_topic_step(policy)?;
        let created = stamp(run.created_at.as_deref()).ok_or("run_creation_time_unavailable")?;
        let prefix = format!("repos/{}", self.slug);
        let (activity, workflow, _) = tokio::try_join!(
            json::<Vec<MainActivity>>(
                access
                    .request(Method::GET, &format!("{prefix}/activity"))
                    .query(&[
                        ("ref", MAIN_REF),
                        ("direction", "desc"),
                        ("per_page", "100")
                    ])
            ),
            raw_file(access, &prefix, PROOF_WORKFLOW, base),
            protected_main(access, self.slug, self.repository),
        )?;
        check_main_activity(&activity, base, created)?;
        if hash(&workflow) != policy.proof_digest {
            return Err("topic_workflow_pin_mismatch");
        }
        Ok(())
    }

    // verus-boundary 9d79086f552725954059bc26d605b5fd91090de84f31c18afbdcaf98a2bd021d Writes the merge-evidence status to GitHub for this exact run and commit.
    pub async fn publish_merge_status(
        &self,
        app: &App,
        access: &ProofAccess<'_>,
        citation: &Document,
        previously_approved: Option<&str>,
    ) -> Verification<String> {
        let evidence = self.merge_evidence(citation)?;
        let pull = self.fetch_pull(access, evidence.number).await?;
        let merge = self
            .current_merge_candidate(
                app,
                access,
                &evidence,
                &pull,
                citation
                    .get_str("verdict")
                    .ok()
                    .and_then(maintenance_verdict)
                    .is_some(),
            )
            .await?
            .sha;
        if previously_approved == Some(merge.as_str()) {
            return Ok(merge);
        }
        let prefix = format!("repos/{}", self.slug);
        let url = format!(
            "https://github.com/{}/actions/runs/{}/attempts/{}",
            self.slug, self.run, self.attempt
        );
        access
            .proof_status(
                &self.registration.installation_id,
                self.repository,
                &format!("{prefix}/statuses/{merge}"),
                &url,
            )
            .await
            .map_err(|error| {
                if error.is_transport_unavailable()
                    || error.http_status().is_some_and(temporary_status)
                {
                    "github_temporarily_unavailable"
                } else {
                    "merge_status_unavailable"
                }
            })?;
        Ok(merge)
    }

    // verus-boundary a85be99eea57b85d640aae386c23da06a900e584863a93c12b92dee4c8a43416 Decodes a MongoDB topic citation and validates its pull, head and base identifiers.
    pub(super) fn merge_evidence(&self, citation: &Document) -> Verification<MergeEvidence> {
        let topic: TopicProof = mongodb::bson::deserialize_from_document(
            citation
                .get_document("topicProof")
                .map_err(|_| "invalid_topic_binding")?
                .clone(),
        )
        .map_err(|_| "invalid_topic_binding")?;
        let number = citation
            .get_str("pullRequestNumber")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value > 0)
            .ok_or("invalid_topic_binding")?;
        let head = citation
            .get_str("proofSha")
            .ok()
            .filter(|value| sha(value))
            .ok_or("invalid_topic_binding")?;
        // Earlier archived receipts could only be verified at the admission base.
        let base = topic
            .base_sha
            .clone()
            .unwrap_or_else(|| self.registration.baseline_sha.clone());
        if !sha(&base) {
            return Err("invalid_topic_binding");
        }
        Ok(MergeEvidence {
            topic,
            number,
            head: head.to_owned(),
            base,
        })
    }

    // verus-boundary 7557e4430e0e47161498e4ee0e146b6fa452b007bfaf5430c57a3a2e041cbe8c Reads the current pull, main ref and candidate commit from GitHub and validates their checked tree.
    pub(super) async fn current_merge_candidate(
        &self,
        app: &App,
        access: &ProofAccess<'_>,
        evidence: &MergeEvidence,
        pull: &CanonicalPull,
        policy_upgrade: bool,
    ) -> Verification<CheckedMerge> {
        let MergeEvidence {
            topic,
            number,
            head,
            base,
        } = evidence;
        let (number, head, base) = (*number, head.as_str(), base.as_str());
        topic.check(pull, self, number, base, head)?;
        let merge = pull.test_merge_sha()?;
        if merge == head || merge == base {
            return Err("merge_candidate_mismatch");
        }
        let prefix = format!("repos/{}", self.slug);
        let (candidate, head_commit) = tokio::try_join!(
            json::<Value>(access.request(Method::GET, &format!("{prefix}/git/commits/{merge}"))),
            json::<Value>(access.request(Method::GET, &format!("{prefix}/git/commits/{head}"))),
        )?;
        check_candidate(&candidate, &head_commit, base, head, merge)?;
        // A parent edge on the authenticated head proves ancestry. Otherwise
        // use GitHub's merge-base decision for indirect or missing history.
        let parents = head_commit["parents"].as_array();
        if !policy::direct_merge_ancestry(
            head_commit["sha"] == head,
            parents.is_some_and(|rows| rows.iter().any(|parent| parent["sha"] == base)),
        ) {
            let comparison: Value = json(access.request(
                Method::GET,
                &format!("{prefix}/compare/{base}...{head}?per_page=1"),
            ))
            .await?;
            if comparison["base_commit"]["sha"] != base
                || comparison["merge_base_commit"]["sha"] != base
            {
                return Err("merge_head_behind_base");
            }
        }
        let (main, current) = tokio::try_join!(
            protected_main(access, self.slug, self.repository),
            self.fetch_pull(access, number)
        )?;
        if main != base {
            return Err("topic_main_mismatch");
        }
        topic.check(&current, self, number, base, head)?;
        self.check_proof_author(app, access, base, policy_upgrade, &current)
            .await?;
        if current.test_merge_sha()? != merge {
            return Err("merge_candidate_pending");
        }
        Ok(CheckedMerge {
            sha: merge.to_owned(),
            repository: self.repository,
            candidate,
            head: head_commit,
        })
    }

    // verus-boundary 382007816da74d432ed5ad71bc3c07cad0c8a5aedceaf2b7555596532f6f22b7 Retrieves GitHub merge and ancestry records and checks the candidate against the captured base and head.
    pub(super) async fn landed_merge(
        &self,
        access: &ProofAccess<'_>,
        evidence: &MergeEvidence,
        canonical: &CanonicalPull,
        checked: Option<CheckedMerge>,
    ) -> Verification<Option<String>> {
        if canonical.merged != Some(true) {
            return Ok(None);
        }
        evidence
            .topic
            .check_identity(canonical, self, evidence.number, &evidence.head)?;
        let landed = canonical
            .merge_commit_sha
            .as_deref()
            .filter(|value| sha(value))
            .ok_or("merge_candidate_mismatch")?;
        if !policy::landed_candidate(
            canonical.state.as_deref() == Some("closed"),
            landed != evidence.base,
            landed != evidence.head,
        ) {
            return Err("merge_candidate_mismatch");
        }
        let prefix = format!("repos/{}", self.slug);
        let observed_repository = checked.as_ref().map(|commits| commits.repository);
        let (candidate, head) = checked.map_or((None, None), |commits| {
            (Some(commits.candidate), Some(commits.head))
        });
        let read_commit = async |revision: &str, saved: Option<Value>| -> Verification<Value> {
            if let Some(commit) = saved.filter(|commit| {
                policy::reuse_merge_commit(
                    self.repository,
                    observed_repository,
                    commit["sha"] == revision,
                )
            }) {
                return Ok(commit);
            }
            json(access.request(Method::GET, &format!("{prefix}/git/commits/{revision}"))).await
        };
        let (commit, head, main) = tokio::try_join!(
            read_commit(landed, candidate),
            read_commit(&evidence.head, head),
            protected_main(access, self.slug, self.repository),
        )?;
        check_candidate(&commit, &head, &evidence.base, &evidence.head, landed)?;
        if main != landed {
            let comparison: Value = json(access.request(
                Method::GET,
                &format!("{prefix}/compare/{landed}...{main}?per_page=1"),
            ))
            .await?;
            if comparison["base_commit"]["sha"] != landed
                || comparison["merge_base_commit"]["sha"] != landed
            {
                return Err("merge_candidate_mismatch");
            }
        }
        Ok(Some(landed.to_owned()))
    }

    // verus-boundary 99b1d233332cd036213fdb7373dc0f690a501f398af54a7b9702f92c5afe7705 Prepares GitHub's guarded merge request with the installation, repository, pull and expected commit IDs.
    pub(super) async fn prepare_merge(
        &self,
        access: &ProofAccess<'_>,
        evidence: &MergeEvidence,
        official_upgrade: bool,
    ) -> Verification<RequestBuilder> {
        let url = format!(
            "https://github.com/{}/actions/runs/{}/attempts/{}",
            self.slug, self.run, self.attempt
        );
        access
            .prepare_guarded_merge(
                &self.registration.installation_id,
                (self.repository, self.slug),
                evidence.number,
                (&evidence.base, &evidence.head),
                &url,
                official_upgrade,
            )
            .await
            .map_err(|error| {
                if error.is_transport_unavailable()
                    || error.http_status().is_some_and(temporary_status)
                {
                    "github_temporarily_unavailable"
                } else {
                    "proof_merge_provider_unavailable"
                }
            })
    }
}

// verus-boundary 5ff6ca8a28eef94f9f4e37b6dfd5a05f6f17cf6f8cfd19c0e7af0577878476d3 Sends the prepared GitHub merge request and decodes its HTTP status, merge flag and reported commit.
pub(super) async fn send_merge(request: RequestBuilder) -> MergeRequest {
    let code = FailureCode::ProofRulesetUnavailable;
    let Ok(response) = github::send_proof_request(request, code).await else {
        return MergeRequest::Unknown;
    };
    match github::expect_status(response, StatusCode::OK, code).await {
        Ok(response) => {
            let diagnostic = ResponseDiagnostics::new(code, &response);
            if let Ok((result, _)) =
                decode_provider_json::<Value>(response, &diagnostic, None).await
            {
                if result["merged"] == true {
                    if let Some(sha) = result["sha"].as_str().filter(|value| sha(value)) {
                        return MergeRequest::Reported(sha.to_owned());
                    }
                }
                diagnostic.log(
                    StatusCode::OK,
                    None,
                    "merge_unconfirmed",
                    github::github_reason(&result),
                );
            }
            MergeRequest::Unknown
        }
        Err(error) => match error.http_status() {
            Some(StatusCode::METHOD_NOT_ALLOWED) => {
                MergeRequest::Rejected("proof_merge_checks_pending")
            }
            Some(
                StatusCode::BAD_REQUEST
                | StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND
                | StatusCode::CONFLICT
                | StatusCode::UNPROCESSABLE_ENTITY,
            ) => MergeRequest::Rejected("proof_merge_rejected"),
            _ => MergeRequest::Unknown,
        },
    }
}

// verus-boundary aa01ed53e94a4c140ad567524af4983526b47c5521ec93a1b646c1c968f30772 Reads GitHub's repository and branch endpoints and returns the validated protected public main commit.
pub(super) async fn protected_main(
    access: &ProofAccess<'_>,
    slug: &str,
    repository: u64,
) -> Verification<String> {
    let prefix = format!("repos/{slug}");
    let (repo, main) = tokio::try_join!(
        json::<Value>(access.request(Method::GET, &prefix)),
        json::<Value>(access.request(Method::GET, &format!("{prefix}/branches/main"))),
    )?;
    if repo["id"] != repository
        || repo["full_name"] != slug
        || repo["default_branch"] != "main"
        || repo["private"] != false
        || main["name"] != "main"
        || main["protected"] != true
    {
        return Err("topic_main_mismatch");
    }
    main["commit"]["sha"]
        .as_str()
        .filter(|value| sha(value))
        .map(str::to_owned)
        .ok_or("topic_main_mismatch")
}

impl Registration {
    // verus-boundary 3e1cd13ff42dc502110ef03c7b9ce3ca6cdd81f09ca77c25201652f9887d4b8f Collects unresolved GitHub pull numbers across all pages using listed_owner_pull before requesting live details or closure.
    pub(super) async fn close_ineligible_pulls(
        &self,
        access: &ProofAccess<'_>,
        slug: &str,
        repository: u64,
        owner: &str,
        selected: Option<&[u64]>,
    ) -> Verification<()> {
        let path = format!("repos/{slug}/pulls");
        let mut numbers = Vec::new();
        if let Some(selected) = selected {
            numbers.extend_from_slice(selected);
        } else {
            #[derive(Deserialize)]
            struct ListedPull {
                number: u64,
                #[serde(default)]
                head: Value,
                #[serde(default)]
                state: Value,
                #[serde(default)]
                base: Value,
                #[serde(default)]
                user: Value,
            }
            // An owner match requires the repository, ref and author from the same list entry.
            let owner_id = owner
                .parse::<u64>()
                .ok()
                .filter(|id| id.to_string() == owner)
                .unwrap_or(0);
            // Finish pagination before closing anything so our writes cannot shift a page.
            for page in 1_u64.. {
                let request = access
                    .request(Method::GET, &path)
                    .query(&[
                        ("state", "open"),
                        ("base", "main"),
                        ("sort", "created"),
                        ("direction", "asc"),
                    ])
                    .query(&[("per_page", 100), ("page", page)]);
                let response =
                    provider_response(request, StatusCode::OK, "github_unavailable").await?;
                let next =
                    github::has_next_page(response.headers()).ok_or("invalid_github_response")?;
                let pulls: Vec<ListedPull> = json_body(response).await?;
                for pull in pulls {
                    if pull.head["ref"]
                        .as_str()
                        .is_some_and(transfer::fork_request)
                        || !policy::listed_owner_pull(
                            pull.number,
                            pull.base["repo"]["id"].as_u64() == Some(repository),
                            pull.state == "open" && pull.base["ref"] == "main",
                            pull.user["id"].as_u64().unwrap_or(0),
                            owner_id,
                        )
                    {
                        numbers.push(pull.number);
                    }
                }
                if !next {
                    break;
                }
            }
        }
        let mut result = Ok(());
        for number in numbers {
            if let Err(error) = self
                .close_ineligible_pull(access, repository, slug, number, owner)
                .await
            {
                // One unavailable PR or permission lookup must not strand other contributors' PRs.
                result = Err(error);
            }
        }
        result
    }

    // verus-boundary 26a5c0b2fa62e9cbdafb7f7c3f920bcc24385dd07a1977c6bca745ff92b019aa Reads the live pull and contributor permissions before updating its state through GitHub.
    async fn close_ineligible_pull(
        &self,
        access: &ProofAccess<'_>,
        repository: u64,
        slug: &str,
        number: u64,
        owner: &str,
    ) -> Verification<()> {
        #[derive(Deserialize)]
        struct OpenPull {
            number: u64,
            base: PullRef,
            #[serde(default)]
            head: Option<Value>,
            draft: Option<bool>,
            state: String,
            user: PullAuthor,
        }
        let pull: OpenPull =
            json(access.request(Method::GET, &format!("repos/{slug}/pulls/{number}"))).await?;
        if pull.number != number || pull.base.repo.id != repository || pull.user.id == 0 {
            return Err("canonical_pull_request_mismatch");
        }
        if pull.state != "open" || pull.base.branch != "main" {
            return Ok(());
        }
        let branch = pull
            .head
            .as_ref()
            .and_then(|h| h["ref"].as_str())
            .unwrap_or("");
        if transfer::app_pull(&pull.user, branch)
            && pull
                .head
                .as_ref()
                .is_some_and(|h| h["repo"]["id"] == repository)
        {
            // The source PR and the original author's rights are checked again at merge.
            return Ok(());
        }
        if !pull.user.can_update(access, slug, owner).await? {
            access
                .close_pull(&self.installation_id, repository, slug, number)
                .await
                .map_err(|_| "pull_closure_unconfirmed")?;
        } else if pull.draft == Some(false) && transfer::fork_request(branch) {
            let head: PullRef = serde_json::from_value(pull.head.unwrap_or_default())
                .map_err(|_| "canonical_pull_request_mismatch")?;
            if head.repo.id != repository && head.repo.id != 0 {
                if let Err(reason) = transfer::forward(
                    self,
                    access,
                    slug,
                    repository,
                    number,
                    &pull.base.sha,
                    &head,
                )
                .await
                {
                    // A new source commit requires a fresh PR observation, not a retry of this one.
                    if matches!(
                        reason,
                        INVALID_UPGRADE
                            | "invalid_managed_template_update"
                            | "official_template_revision_changed"
                            | "topic_main_mismatch"
                    ) {
                        tracing::warn!(
                            event = "template_transfer_rejected",
                            repository,
                            number,
                            reason
                        );
                    } else {
                        return Err(reason);
                    }
                }
            }
        }
        Ok(())
    }

    // verus-boundary eaf79da6dd3071229b598536837f0946fa48df760bb3d7ca7e7b579cfd20b2f7 Resolves the first protected-history solution to obtain its stable GitHub owner ID.
    pub(super) async fn repository_owner(
        &self,
        access: &ProofAccess<'_>,
        slug: &str,
        inbox: &Collection<Document>,
        base: &str,
        policy_upgrade: bool,
    ) -> Verification<Option<String>> {
        Ok(self
            .first_solution(access, slug, inbox, base, policy_upgrade, None)
            .await?
            .map(|solution| solution.owner))
    }

    // verus-boundary bd0993762d5353dd3a0d5e3e9cf50f97562a635c8943b0346e489695c39c97f0 Traverses paginated first-parent GitHub history and joins each merged pull to its frozen MongoDB receipt and policy migration.
    pub(super) async fn first_solution(
        &self,
        access: &ProofAccess<'_>,
        slug: &str,
        inbox: &Collection<Document>,
        base: &str,
        policy_upgrade: bool,
        legacy_records: Option<&Collection<Document>>,
    ) -> Verification<Option<FirstSolution>> {
        let admission = self.baseline_sha.as_str();
        if base == admission {
            return Ok(None);
        }
        let prefix = format!("repos/{slug}");
        let mut history = BTreeMap::new();
        let mut page = 1;
        loop {
            let comparison: MainComparison = json(access.request(
                Method::GET,
                &format!("{prefix}/compare/{admission}...{base}?per_page=100&page={page}"),
            ))
            .await?;
            if comparison.merge_base_commit.sha != admission || comparison.commits.is_empty() {
                return Err(OWNER_UNVERIFIED);
            }
            for commit in comparison.commits {
                if !sha(&commit.sha) || history.insert(commit.sha, commit.parents).is_some() {
                    return Err(OWNER_UNVERIFIED);
                }
            }
            if history.len() == comparison.total_commits {
                break;
            }
            if history.len() > comparison.total_commits {
                return Err(OWNER_UNVERIFIED);
            }
            page += 1;
        }
        // Follow the protected branch's parents. Merges inside a contributor's
        // branch also appear in the comparison but cannot establish ownership.
        let mut current = base.to_owned();
        let mut merges = Vec::new();
        loop {
            let parents = history.remove(&current).ok_or(OWNER_UNVERIFIED)?;
            let [previous, proof] = parents.as_slice() else {
                return Err(OWNER_UNVERIFIED);
            };
            merges.push((current, previous.sha.clone(), proof.sha.clone()));
            if previous.sha == admission {
                break;
            }
            current = previous.sha.clone();
        }
        let mut prior_upgrade = None;
        for (merge, previous, head) in merges.into_iter().rev() {
            if !sha(&head) {
                return Err(OWNER_UNVERIFIED);
            }
            let mut proof = self.proof_filter();
            proof.extend(doc! {
                "problemId": &self.problem_id,
                "verifiedReceipt.citation.proofSha": &head,
                "verifiedReceipt.citation.receiptEvidence.workflowKind": TOPIC_SOURCE,
                "verifiedReceipt.citation.receiptEvidence.workflowRevision": &previous,
                "verifiedReceipt.citation.verdict": {"$in": ["proved", "disproved", POLICY_UPGRADE, TITLE_ERRATUM]},
            });
            let pull = self
                .merged_pull(access, &prefix, &merge, inbox, &proof)
                .await?;
            let owner = pull.user.id.to_string();
            let solution = FirstSolution {
                owner: owner.clone(),
                number: pull.number,
                head: head.clone(),
                merge,
            };
            proof.extend(doc! {
                "verifiedReceipt.citation.pullRequestNumber": pull.number.to_string(),
                "verifiedReceipt.citation.author.githubId": &owner,
            });
            let evidence = inbox
                .find_one(proof)
                .projection(doc! {"verifiedReceipt.citation.verdict": 1, "verifiedReceipt.citation.receiptEvidence.checkerRevision": 1, "verifiedReceipt.citation.receiptEvidence.nextCheckerRevision": 1, "verifiedReceipt.citation.receiptEvidence.bookTemplateRevision": 1})
                .await
                .map_err(|_| OWNER_UNVERIFIED)?;
            let Some(evidence) = evidence else {
                // Early verified receipts can predate the attempt archive. The canonical merged
                // PR must still match their target, exact head, PR number and stable author.
                if let Some(records) = legacy_records.filter(|_| prior_upgrade != Some(CHECKER)) {
                    if self
                        .solution_record(records, &solution)
                        .await
                        .map_err(|_| OWNER_UNVERIFIED)?
                        .is_some()
                    {
                        return Ok(Some(solution));
                    }
                }
                return Err(OWNER_UNVERIFIED);
            };
            let citation = evidence
                .get_document("verifiedReceipt")
                .and_then(|row| row.get_document("citation"))
                .map_err(|_| OWNER_UNVERIFIED)?;
            let verdict = citation.get_str("verdict").map_err(|_| OWNER_UNVERIFIED)?;
            match verdict {
                "proved" | "disproved" if prior_upgrade == Some(CHECKER) => {
                    return Err(OWNER_UNVERIFIED);
                }
                "proved" | "disproved" => return Ok(Some(solution)),
                TITLE_ERRATUM => {}
                POLICY_UPGRADE => {
                    let evidence = citation
                        .get_document("receiptEvidence")
                        .map_err(|_| OWNER_UNVERIFIED)?;
                    prior_upgrade = Some(next_policy_upgrade(prior_upgrade, evidence)?);
                }
                _ => return Err(OWNER_UNVERIFIED),
            }
        }
        if prior_upgrade == Some(CHECKER) && !policy_upgrade {
            return Err("topic_policy_upgrade_pending");
        }
        Ok(None)
    }

    // verus-boundary ddf53d84b5b896f396da57ca23f60b7c25265b9619f4339c26be1250fdefd84b Reads GitHub's commit associations and uses receipt_pull_matches to verify a direct GitHub lookup from a unique MongoDB receipt when empty.
    async fn merged_pull(
        &self,
        access: &ProofAccess<'_>,
        prefix: &str,
        merge: &str,
        inbox: &Collection<Document>,
        proof: &Document,
    ) -> Verification<MergedPull> {
        let mut associated: Vec<MergedPull> = json(access.request(
            Method::GET,
            &format!("{prefix}/commits/{merge}/pulls?per_page=100"),
        ))
        .await?;
        // The commit association can lag the protected branch. A receipt locates
        // the canonical PR only when the provider returned no associations at all.
        if associated.is_empty() {
            let mut rows = inbox
                .find(proof.clone())
                .projection(doc! {"verifiedReceipt.citation.pullRequestNumber": 1})
                .limit(2)
                .await
                .map_err(|_| OWNER_UNVERIFIED)?;
            let row = rows
                .try_next()
                .await
                .map_err(|_| OWNER_UNVERIFIED)?
                .ok_or(OWNER_UNVERIFIED)?;
            if rows
                .try_next()
                .await
                .map_err(|_| OWNER_UNVERIFIED)?
                .is_some()
            {
                return Err(OWNER_UNVERIFIED);
            }
            let number = row
                .get_document("verifiedReceipt")
                .and_then(|r| r.get_document("citation"))
                .and_then(|r| r.get_str("pullRequestNumber"))
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|number| *number > 0)
                .ok_or(OWNER_UNVERIFIED)?;
            let direct: DirectMerge =
                json(access.request(Method::GET, &format!("{prefix}/pulls/{number}"))).await?;
            if !policy::receipt_pull_matches(
                number,
                direct.pull.number,
                direct.merged && direct.state == "closed",
                proof
                    .get_str("verifiedReceipt.citation.receiptEvidence.workflowRevision")
                    .ok()
                    == Some(direct.pull.base.sha.as_str()),
                proof.get_str("verifiedReceipt.citation.proofSha").ok()
                    == Some(direct.head.sha.as_str()),
            ) {
                return Err(OWNER_UNVERIFIED);
            }
            associated.push(direct.pull);
        }
        let mut matching = associated.into_iter().filter(|pull| {
            pull.number > 0
                && pull.user.id > 0
                && pull.base.repo.id.to_string() == self.repository_id
                && pull.base.branch == "main"
                && pull.merge_commit_sha.as_deref() == Some(merge)
                && stamp(pull.merged_at.as_deref()).is_some()
        });
        let Some(pull) = matching.next() else {
            return Err(OWNER_UNVERIFIED);
        };
        if matching.next().is_some() {
            return Err(OWNER_UNVERIFIED);
        }
        Ok(pull)
    }
}

impl Attempt<'_> {
    // verus-boundary 244028a821f9159fb7d09ab3f76ff1575d14878e6aef8d317d77cb1fa419bdf9 Reads the captured origin from BSON and compares it with the GraphQL suite's source_binding.
    fn verify_source(&self, run: &Run, suite: &Suite, saved: &Document) -> Verification<bool> {
        let mut captured_source = None;
        if saved
            .get_datetime("expiresAt")
            .is_ok_and(|expires| *expires > DateTime::now())
            && saved.contains_key("workflowSource")
        {
            let captured = saved
                .get_document("workflowSource")
                .map_err(|_| SOURCE_MISMATCH)?;
            let captured: Suite = mongodb::bson::deserialize_from_document(captured.clone())
                .map_err(|_| SOURCE_MISMATCH)?;
            captured_source = Some(
                self.check_source(run, &captured)
                    .map_err(|_| SOURCE_MISMATCH)?,
            );
        }
        match (
            self.source_binding(run, suite, captured_source)?,
            captured_source,
        ) {
            (_, Some(_)) => Ok(false),
            (SourceBinding::Exact(_), None) => Ok(true),
            (SourceBinding::CurrentPartial, None) => Err(SOURCE_PENDING),
            (SourceBinding::Later, None) => Err("workflow_source_unavailable"),
        }
    }

    // verus-boundary a744de2456ac841776e306e7d37d5111230f7a1965a8b709bbf6d0d9037ae549 Converts the GitHub suite's source_binding result to an exact source or a pending error.
    fn check_source(&self, run: &Run, suite: &Suite) -> Verification<&'static str> {
        match self.source_binding(run, suite, None)? {
            SourceBinding::Exact(source) => Ok(source),
            SourceBinding::CurrentPartial => Err(SOURCE_PENDING),
            SourceBinding::Later => Err(SOURCE_MISMATCH),
        }
    }

    // verus-boundary 82fa37f1b15f1a10df0d7879313744a8894d1b7cc5c4ac9199380a6019043791 Normalizes GraphQL check suite, workflow, repository and file fields for source_evidence.
    fn source_binding(
        &self,
        run: &Run,
        suite: &Suite,
        captured_source: Option<&str>,
    ) -> Verification<SourceBinding> {
        let commit = suite.commit.as_ref();
        let repository = commit.and_then(|commit| commit.repository.as_ref());
        let workflow_run = suite.workflow_run.as_ref();
        let workflow = workflow_run.and_then(|run| run.workflow.as_ref());
        let file = workflow_run.and_then(|run| run.file.as_ref());
        let resource_path = workflow.and_then(|workflow| workflow.resource_path.as_deref());
        let attempt = workflow_run.and_then(|run| run.run_attempt);
        let current = attempt == Some(self.attempt);
        let identity = [
            suite.id.as_deref().map(|id| id == run.check_suite_node_id),
            suite
                .app
                .as_ref()
                .and_then(|app| app.database_id)
                .map(|id| id == 15368),
            commit
                .and_then(|commit| commit.oid.as_deref())
                .map(|oid| oid == run.head_sha),
            repository
                .and_then(|repo| repo.database_id)
                .map(|id| id == self.repository),
            repository
                .and_then(|repo| repo.name_with_owner.as_deref())
                .map(|name| name == self.slug),
            workflow_run
                .and_then(|run| run.id.as_deref())
                .map(|id| id == run.node_id),
            workflow_run
                .and_then(|run| run.database_id)
                .map(|id| id == self.run),
            workflow_run
                .and_then(|run| run.event.as_deref())
                .map(|event| event == run.event),
            workflow
                .and_then(|workflow| workflow.database_id)
                .map(|id| id == run.workflow_id),
            attempt.map(|attempt| attempt >= self.attempt),
        ];
        let topic = run.topic_workflow();
        // A required workflow's file and path must identify the same approved source.
        // The topic workflow instead executes from the protected default branch.
        let source = if topic {
            (captured_source.is_none_or(|name| name == TOPIC_SOURCE)
                && resource_path.is_none_or(|path| {
                    path == format!("/{}/actions/workflows/paper-proof.yml", self.slug)
                }))
            .then_some(TOPIC_SOURCE)
        } else {
            [SOURCE, ORGANIZATION_SOURCE].into_iter().find(|source| {
                captured_source.is_none_or(|captured| captured == *source)
                    && resource_path.is_none_or(|path| {
                        path == format!("/{}/actions/workflows/required/{source}/{PATH}", self.slug)
                    })
                    && file.is_none_or(|file| file.agrees_with(source, !current))
            })
        };
        let file_complete = file.is_some_and(|file| {
            file.path.is_some()
                && file.repository_name.is_some()
                && file.repository_file_url.is_some()
        });
        match policy::source_evidence(
            topic,
            current,
            !identity.contains(&None) && resource_path.is_some(),
            file_complete,
            identity.contains(&Some(false)) || source.is_none(),
        ) {
            policy::SourceEvidence::Conflict => Err(SOURCE_MISMATCH),
            policy::SourceEvidence::Exact => {
                source.map(SourceBinding::Exact).ok_or(SOURCE_MISMATCH)
            }
            policy::SourceEvidence::Later => Ok(SourceBinding::Later),
            policy::SourceEvidence::Partial => Ok(SourceBinding::CurrentPartial),
            policy::SourceEvidence::Pending => Err(SOURCE_PENDING),
        }
    }

    // verus-boundary 1be7fa1e17806325073f70ec3dc4dfadab422937e0f87e09299e6d1a6ff512bc Reads the run's pull list and compares its GitHub base and head repository, refs, and commit with the attempt.
    fn check_pull<'a>(&self, run: &'a Run) -> Verification<Option<&'a RunPull>> {
        if run.head_repository.id == 0 || !sha(&run.head_sha) {
            return Err("original_pull_request_mismatch");
        }
        let pull = match run.pull_requests.as_slice() {
            [] => return Ok(None),
            [pull] => pull,
            _ => return Err("original_pull_request_unavailable"),
        };
        if pull.id == 0
            || pull.number == 0
            || pull.base.repo.id != self.repository
            || pull.head.repo.id != run.head_repository.id
            || pull.base.branch != "main"
            || !sha(&pull.base.sha)
            || pull.head.sha != run.head_sha
            || run
                .head_branch
                .as_ref()
                .is_some_and(|branch| *branch != pull.head.branch)
        {
            return Err("original_pull_request_mismatch");
        }
        Ok(Some(pull))
    }

    // verus-boundary 9fbfb07b0ca44618645f72c27eea5a914218d918da489f11026c4450671572a7 Compares the fetched pull's GitHub metadata with the run's captured repository, refs and commits.
    fn check_canonical_pull(
        &self,
        run: &Run,
        original: &Identity,
        canonical: &CanonicalPull,
    ) -> Verification<()> {
        let pull = &canonical.pull;
        // The pinned workflow binds the original commits. This lookup still
        // works after the PR closes, either branch advances, or the author changes login.
        if pull.id == 0
            || pull.number != original.pull_request
            || pull.base.repo.id != self.repository
            || pull.base.branch != "main"
            || pull.head.repo.id != run.head_repository.id
            || pull.head.branch.is_empty()
            || run.head_branch.as_deref() != Some(pull.head.branch.as_str())
            || canonical.user.id != original.contributor_id
        {
            return Err("canonical_pull_request_mismatch");
        }
        Ok(())
    }

    // verus-boundary 81393531db47bdfb7af8bf1a7fef90a0245b9b2855cd6ca4d6e687785ab82c38 Retrieves the original attempt's jobs from GitHub and reads the corresponding upload step.
    async fn upload_step(&self, access: &ProofAccess<'_>, run: &Run) -> Verification<UploadWindow> {
        let jobs: Jobs = json(access.request(
            Method::GET,
            &format!(
                "repos/{}/actions/runs/{}/attempts/{}/jobs",
                self.slug, self.run, self.attempt
            ),
        ))
        .await?;
        self.check_upload(run, &jobs)
    }

    // verus-boundary d6b951755de40aab1bc4015b3d77d868ad98f02a6d7da17749f9564f7183c33b Reads GitHub job and step reports, RFC3339 timestamps and the pinned upload identity, applying topic_job to proof and maintenance outcomes.
    fn check_upload(&self, run: &Run, jobs: &Jobs) -> Verification<UploadWindow> {
        let stock = run.topic_workflow();
        if jobs.jobs.len() > jobs.total_count || !stock && jobs.total_count > 1 {
            return Err(UPLOAD_UNAVAILABLE);
        }
        if jobs.jobs.len() < jobs.total_count {
            return Err(UPLOAD_PENDING);
        }
        let mut jobs = jobs
            .jobs
            .iter()
            .filter(|job| !stock || job.name.as_deref() == Some("Paper contribution checks"));
        let job = jobs.next().ok_or(UPLOAD_PENDING)?;
        if jobs.next().is_some() {
            return Err(UPLOAD_UNAVAILABLE);
        }
        if job.run_id != self.run
            || job.run_attempt != self.attempt
            || job.head_sha != run.head_sha
            || job
                .conclusion
                .as_deref()
                .is_some_and(|value| value != "success")
        {
            return Err(UPLOAD_UNAVAILABLE);
        }
        let steps = job.steps.as_deref().unwrap_or_default();
        let policy_upgrade = if stock {
            let proof = steps
                .iter()
                .find(|step| step.name == "Check the exact proof in the offline sandbox")
                .ok_or(UPLOAD_PENDING)?;
            let step = match proof.conclusion.as_deref() {
                Some("success") => policy::ProofStep::Successful,
                Some("skipped") => policy::ProofStep::Skipped,
                None => policy::ProofStep::Pending,
                _ => policy::ProofStep::Failed,
            };
            let elaborated = steps.iter().any(|s| {
                s.name == "Extract target statements for maintenance validation"
                    && s.conclusion.as_deref() == Some("success")
            });
            match policy::topic_job(step, elaborated) {
                policy::ReceiptJob::Proof => false,
                policy::ReceiptJob::Maintenance => true,
                policy::ReceiptJob::Wait => return Err(UPLOAD_PENDING),
                policy::ReceiptJob::Reject => return Err("stock_proof_step_not_successful"),
            }
        } else {
            false
        };
        // A topic's pinned workflow revision is in its original receipt. Select the
        // unique upload by name here and verify its position against that pin below.
        let upload_name = |step: &Step| {
            step.name == UPLOAD_STEP || stock && step.name == "Preserve actual inputs and receipts"
        };
        let mut uploads = steps.iter().filter(|step| upload_name(step));
        let step = uploads.next().ok_or_else(|| {
            if stock && !steps.is_empty() && job.conclusion.is_some()
                || !stock && steps.iter().any(|step| step.number == 10)
            {
                UPLOAD_UNAVAILABLE
            } else {
                UPLOAD_PENDING
            }
        })?;
        if uploads.next().is_some()
            || steps
                .iter()
                .filter(|other| other.number == step.number)
                .count()
                != 1
            || !stock && step.number != 10
            || step
                .conclusion
                .as_deref()
                .is_some_and(|value| value != "success")
        {
            return Err(UPLOAD_UNAVAILABLE);
        }
        let timestamp = |value: Option<&str>| {
            value
                .map(|value| stamp(Some(value)).ok_or(UPLOAD_UNAVAILABLE))
                .transpose()
        };
        let started = timestamp(step.started_at.as_deref())?;
        let completed = timestamp(step.completed_at.as_deref())?;
        let (Some(started), Some(completed)) = (started, completed) else {
            return Err(UPLOAD_PENDING);
        };
        if completed < started {
            return Err(UPLOAD_UNAVAILABLE);
        }
        if job.conclusion.is_none() || step.conclusion.is_none() {
            return Err(UPLOAD_PENDING);
        }
        Ok(UploadWindow {
            number: step.number,
            started,
            completed,
            policy_upgrade,
        })
    }

    // verus-boundary dcc79fea676c159c878f3b67234d07b3a6c6bdd66f8e0b2d9a982e110ddd8520 Reads the run's GitHub artifact listing and requires the response to contain the entire reported count.
    async fn artifacts(&self, access: &ProofAccess<'_>) -> Verification<Artifacts> {
        let result: Artifacts = json(access.request(
            Method::GET,
            &format!(
                "repos/{}/actions/runs/{}/artifacts?per_page=100",
                self.slug, self.run
            ),
        ))
        .await?;
        if result.total_count != result.artifacts.len() {
            return Err("artifact_list_incomplete");
        }
        Ok(result)
    }
}

#[derive(Deserialize)]
struct MainActivity {
    #[serde(rename = "ref")]
    reference: String,
    before: String,
    after: String,
    timestamp: String,
}

// verus-boundary 2b2ad5b7faf7a19b4410615e68c8ddf3fbeb586f999f9af60e389599ba451fcc Reads timestamped GitHub ref changes against the workflow creation time to locate the protected base.
fn check_main_activity(
    activity: &[MainActivity],
    baseline: &str,
    created: OffsetDateTime,
) -> Verification<()> {
    if activity.is_empty() {
        return Err("main_activity_pending");
    }
    // GitHub returns ref updates newest first. Read only the history needed to
    // establish which revision was current at the original event.
    for row in activity {
        let time = stamp(Some(&row.timestamp)).ok_or("main_activity_mismatch")?;
        if row.reference != MAIN_REF || !sha(&row.before) || !sha(&row.after) || time == created {
            return Err("main_activity_mismatch");
        }
        if time < created {
            return if row.after == baseline {
                Ok(())
            } else {
                Err("main_activity_mismatch")
            };
        }
    }
    Err("main_activity_mismatch")
}

// verus-boundary 3b55e611da1c8fd9e0a2c9126a6351025e72616d7f3aa57628f9a1d23083cf6e Requests raw GitHub contents at a fixed ref and bounds response bytes.
async fn raw_file(
    access: &ProofAccess<'_>,
    prefix: &str,
    path: &str,
    revision: &str,
) -> Verification<Vec<u8>> {
    let request = access
        .raw(&format!("{prefix}/contents/{path}"))
        .query(&[("ref", revision)]);
    let response = provider_response(request, StatusCode::OK, "topic_workflow_unavailable").await?;
    bounded(response, MAX_JSON).await
}

/// Immutable Git objects from preflight, owned by this merge invocation.
pub(super) struct CheckedMerge {
    sha: String,
    repository: u64,
    candidate: Value,
    head: Value,
}

pub(super) struct MergeEvidence {
    topic: TopicProof,
    pub number: u64,
    pub head: String,
    pub base: String,
}

pub(super) enum MergeRequest {
    Reported(String),
    Rejected(&'static str),
    Unknown,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct TopicProof {
    pull_id: String,
    head_repository: String,
    head_branch: String,
    author_id: String,
    #[serde(default)]
    base_sha: Option<String>,
}

impl TopicProof {
    // verus-boundary 2e8960d99e3a6e7f1bf311d106fe92b64c20e5242e4911a308a884c0c26d7fae Maps the fetched canonical pull state and base SHA into open_at_base, then checks its receipt identity.
    fn check(
        &self,
        canonical: &CanonicalPull,
        attempt: &Attempt<'_>,
        number: u64,
        base: &str,
        head: &str,
    ) -> Verification<()> {
        if !policy::open_at_base(
            canonical.state.as_deref() == Some("open"),
            canonical.pull.base.sha == base,
        ) {
            return Err("merge_candidate_stale");
        }
        self.check_identity(canonical, attempt, number, head)
    }

    // verus-boundary 8d2e096b3f147ab79515cc9705ee1e18403ae5e6bdae99146c9386f69fb99dc9 Converts the canonical pull's repository, refs, number, owner and commit into bound_pull input.
    fn check_identity(
        &self,
        canonical: &CanonicalPull,
        attempt: &Attempt<'_>,
        number: u64,
        head: &str,
    ) -> Verification<()> {
        let pull = &canonical.pull;
        if !policy::bound_pull(policy::PullIdentity {
            pull: pull.number == number && pull.id.to_string() == self.pull_id,
            target: pull.base.repo.id == attempt.repository && pull.base.branch == "main",
            source: pull.head.repo.id.to_string() == self.head_repository
                && pull.head.branch == self.head_branch
                && pull.head.sha == head,
            author: canonical.user.id.to_string() == self.author_id,
        }) {
            return Err("merge_candidate_stale");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct MainComparison {
    merge_base_commit: CommitRef,
    total_commits: usize,
    commits: Vec<ComparedCommit>,
}

#[derive(Deserialize)]
struct CommitRef {
    sha: String,
}

#[derive(Deserialize)]
struct ComparedCommit {
    sha: String,
    parents: Vec<CommitRef>,
}

#[derive(Deserialize)]
struct MergedPull {
    number: u64,
    base: PullRef,
    user: GithubId,
    merged_at: Option<String>,
    merge_commit_sha: Option<String>,
}

#[derive(Deserialize)]
struct DirectMerge {
    #[serde(flatten)]
    pull: MergedPull,
    head: CommitRef,
    state: String,
    merged: bool,
}

pub(super) struct FirstSolution {
    pub(super) owner: String,
    pub(super) number: u64,
    pub(super) head: String,
    pub(super) merge: String,
}

impl CanonicalPull {
    // verus-boundary 552260c6ae3bfa6cb3ba125f3e63d725a6bea1393ceeaba414da89dbcce1ab98 Reads GitHub's tri-state mergeability and validates the associated test merge commit ID.
    fn test_merge_sha(&self) -> Verification<&str> {
        // For an open mergeable PR, GitHub documents this as the test merge commit.
        match self.mergeable {
            Some(true) => self
                .merge_commit_sha
                .as_deref()
                .filter(|sha_value| sha(sha_value))
                .ok_or("merge_candidate_pending"),
            Some(false) => Err("merge_candidate_conflicts"),
            None => Err("merge_candidate_pending"),
        }
    }
}

// verus-boundary 90d6524cef5489c2205cdc1d9835d0b93dd8c70605cd8131fb405dcbc35d0eff Converts GitHub commit and parent JSON into checked_tree's merge-identity facts.
fn check_candidate(
    candidate: &Value,
    head_commit: &Value,
    base: &str,
    head: &str,
    merge: &str,
) -> Verification<()> {
    let tree = head_commit["tree"]["sha"].as_str().filter(|tree| sha(tree));
    let parents = candidate["parents"].as_array().map(Vec::as_slice);
    if !policy::checked_tree(policy::MergeTree {
        candidate_identity: candidate["sha"] == merge,
        base_and_head_parents: matches!(parents, Some([first, second]) if first["sha"] == base && second["sha"] == head),
        head_identity: head_commit["sha"] == head,
        valid_head_tree: tree.is_some(),
        same_tree: candidate["tree"]["sha"].as_str() == tree,
    }) {
        return Err("merge_candidate_mismatch");
    }
    Ok(())
}

// verus-boundary 3494d94b992232f00fd50f48bb400611b2242fbb76f7bdc92f0d5607815b247b Issues the check-suite GraphQL query and decodes the workflow source node.
async fn fetch_source(access: &ProofAccess<'_>, run: &Run) -> Verification<Suite> {
    let source = access.request(Method::POST, "graphql").json(&json!({
        "query": SOURCE_QUERY,
        "variables": {"suite": run.check_suite_node_id}
    }));
    let result: Graphql<SourceData> = graphql(
        source,
        "workflowSource",
        |result: &Graphql<SourceData>| {
            (!result.errors.is_empty()).then_some(result.errors.as_slice())
        },
        "workflow_source_unavailable",
    )
    .await?;
    result.data.and_then(|data| data.node).ok_or(SOURCE_PENDING)
}

enum SourceBinding {
    Exact(&'static str),
    CurrentPartial,
    Later,
}

#[derive(Deserialize)]
struct Graphql<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<Value>,
}
#[derive(Deserialize)]
struct SourceData {
    node: Option<Suite>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Suite {
    id: Option<String>,
    app: Option<DatabaseId>,
    commit: Option<SourceCommit>,
    workflow_run: Option<SourceRun>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DatabaseId {
    database_id: Option<u64>,
}
#[derive(Deserialize, Serialize)]
struct SourceCommit {
    oid: Option<String>,
    repository: Option<SourceRepo>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceRepo {
    database_id: Option<u64>,
    name_with_owner: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceRun {
    id: Option<String>,
    database_id: Option<u64>,
    run_attempt: Option<i64>,
    event: Option<String>,
    workflow: Option<Workflow>,
    file: Option<SourceFile>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Workflow {
    database_id: Option<u64>,
    resource_path: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceFile {
    path: Option<String>,
    repository_name: Option<String>,
    repository_file_url: Option<String>,
}

impl SourceFile {
    // verus-boundary 4f7c269114b9c71681ea8306c1ce2a850d69777619e5c4ff5484e4583adb0f0d Extracts a revision from GitHub's repository file URL and passes path, repository and pin observations to source_file.
    fn agrees_with(&self, source: &str, allow_unpinned_ref: bool) -> bool {
        let url = self.repository_file_url.as_deref();
        let reference = url
            .and_then(|u| u.strip_prefix(&format!("https://github.com/{source}/blob/")))
            .and_then(|p| p.strip_suffix(&format!("/{PATH}")));
        policy::source_file(
            self.path.as_deref().is_none_or(|p| p == PATH),
            self.repository_name.as_deref().is_none_or(|n| n == source),
            url.is_none(),
            reference == Some(REVISION),
            allow_unpinned_ref,
            reference.is_some_and(|r| !r.is_empty()),
        )
    }
}

#[derive(Deserialize)]
struct Jobs {
    total_count: usize,
    jobs: Vec<Job>,
}
#[derive(Deserialize)]
struct Job {
    name: Option<String>,
    run_id: u64,
    run_attempt: i64,
    head_sha: String,
    conclusion: Option<String>,
    steps: Option<Vec<Step>>,
}
#[derive(Deserialize)]
struct Step {
    number: u64,
    name: String,
    conclusion: Option<String>,
    started_at: Option<String>,
    completed_at: Option<String>,
}
struct UploadWindow {
    number: u64,
    started: OffsetDateTime,
    completed: OffsetDateTime,
    policy_upgrade: bool,
}

impl UploadWindow {
    // verus-boundary 9247129db3c0d65d49fcaab7dc437f85a21a9b38b2c254d71e7331e112c22e7f Maps the observed GitHub step number and installed policy's receipt step to upload_position.
    fn check_topic_step(&self, policy: &crate::provisioning::PaperPolicy) -> Verification<()> {
        if !policy::upload_position(self.number, policy.receipt_upload_step) {
            return Err(UPLOAD_UNAVAILABLE);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Artifacts {
    total_count: usize,
    artifacts: Vec<Artifact>,
}
#[derive(Deserialize)]
struct Artifact {
    id: u64,
    name: String,
    digest: Option<String>,
    size_in_bytes: usize,
    expired: bool,
    created_at: String,
    workflow_run: Option<ArtifactRun>,
}
#[derive(Deserialize)]
struct ArtifactRun {
    id: u64,
    repository_id: u64,
    head_repository_id: u64,
    head_sha: String,
}

impl Artifacts {
    // verus-boundary f76c566c6b7a5ce5d97762f79b29092170a8d2111fbeaf02b73449c99fa53f55 Parses creation times from GitHub's artifact listing and supplies its upload-window observations to original_artifact.
    fn original(
        &self,
        attempt: &Attempt<'_>,
        run: &Run,
        upload: &UploadWindow,
    ) -> Verification<&Artifact> {
        let mut in_window = false;
        let mut original = None;
        for item in &self.artifacts {
            let created = stamp(Some(&item.created_at)).ok_or("artifact_binding_mismatch")?;
            if created < upload.started
                || created > upload.completed
                || run.topic_workflow() && !item.name.starts_with("paper-proof-")
            {
                continue;
            }
            in_window = true;
            if item.compatible(attempt, run) && original.replace(item).is_some() {
                return Err("artifact_binding_mismatch");
            }
        }
        let digest = original.is_some_and(|item| item.digest.is_some());
        let run_bound = original.is_some_and(|item| item.workflow_run.is_some());
        let unique_name =
            (!digest || !run_bound) && original.is_some_and(|item| self.name_is_unique(&item.name));
        match policy::original_artifact(
            original.is_some(),
            digest,
            run_bound,
            unique_name,
            in_window,
        ) {
            policy::ArtifactEvidence::Original => original.ok_or("artifact_binding_mismatch"),
            policy::ArtifactEvidence::Unavailable => Err("artifact_unavailable"),
            policy::ArtifactEvidence::Mismatch => Err("artifact_binding_mismatch"),
        }
    }

    // verus-boundary 0c6f5d9b0d1469bc7fdd2d2288f43b8df9babf5d7df73920a41d7b7d6a2800a7 Formats the protocol name from pull and attempt IDs, then verifies that name and uniqueness with artifact_name.
    fn check_name(
        &self,
        artifact: &Artifact,
        number: u64,
        attempt: i64,
        stock: bool,
    ) -> Verification<()> {
        let prefix = if stock {
            "paper-proof"
        } else {
            "mathesis-proof-decision"
        };
        let expected = format!("{prefix}-{number}-{attempt}");
        if !policy::artifact_name(artifact.name == expected, self.name_is_unique(&expected)) {
            return Err("artifact_binding_mismatch");
        }
        Ok(())
    }

    // verus-boundary 57eaa2f856e4fae424302899f36fc2f2a4040f647a7bd6352a89dee5b20c11b7 Counts matching names in GitHub's artifact listing for unique_artifact.
    fn name_is_unique(&self, name: &str) -> bool {
        policy::unique_artifact(
            self.artifacts
                .iter()
                .filter(|item| item.name == name)
                .count(),
        )
    }
}

impl Artifact {
    // verus-boundary 3ac75ae2bd885f20bf3f2b8fb6799514104808e43b468032c671c6d8dfc3cf1e Decodes artifact digests and run bindings into artifact_compatible inputs.
    fn compatible(&self, attempt: &Attempt<'_>, run: &Run) -> bool {
        policy::artifact_compatible(
            self.id,
            self.expired,
            self.size_in_bytes,
            MAX_ARCHIVE,
            self.digest
                .as_deref()
                .map(|s| s.strip_prefix("sha256:").is_some_and(sha256)),
            self.workflow_run.as_ref().map(|bound| {
                bound.id == attempt.run
                    && bound.repository_id == attempt.repository
                    && bound.head_repository_id == run.head_repository.id
                    && bound.head_sha == run.head_sha
            }),
        )
    }
}

// verus-boundary 8c302845b4d31a2fc61edcd7492e2d1b93e60179f2b1c57d73df6d83b038f83e Parses the provider's optional RFC3339 timestamp using the time crate.
pub(super) fn stamp(value: Option<&str>) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(value?, &Rfc3339).ok()
}

// verus-boundary c6a9e0a5f427515b44224f631145da7bbf573e6ea29645a6d1635e99d0215a9c Fetches an HTTP 200 response and deserializes the requested GitHub response type.
async fn json<T: DeserializeOwned>(request: RequestBuilder) -> Verification<T> {
    let response = provider_response(request, StatusCode::OK, "github_unavailable").await?;
    json_body(response).await
}

// verus-boundary f6db0739029a2339c48069e8c7ba6d8e7c3cf7bb71a35f39cc3e347f4a359f9c Decodes the provider response body through the shared JSON diagnostics.
async fn json_body<T: DeserializeOwned>(response: reqwest::Response) -> Verification<T> {
    let diagnostic = ResponseDiagnostics::new(FailureCode::TargetReadUnavailable, &response);
    let (value, _) = decode_provider_json(response, &diagnostic, None).await?;
    Ok(value)
}

// verus-boundary 3e80038d3cf5c3591036c47e2e09cdc1479e8c64c3555268073e50d515fa149e Reads a GraphQL response and its operation-specific error envelope before returning typed data.
async fn graphql<T: DeserializeOwned>(
    request: RequestBuilder,
    operation: &'static str,
    errors: fn(&T) -> Option<&[Value]>,
    error_reason: &'static str,
) -> Verification<T> {
    let response = provider_response_for(
        request,
        StatusCode::OK,
        "github_unavailable",
        Some(operation),
    )
    .await?;
    let mut diagnostic = ResponseDiagnostics::new(FailureCode::TargetReadUnavailable, &response);
    let (result, _) = decode_provider_json(response, &diagnostic, Some(operation)).await?;
    if let Some(errors) = errors(&result) {
        diagnostic
            .note_reported_rate_limit(errors.iter().find_map(github::github_reason))
            .await;
        diagnostic.log(
            StatusCode::OK,
            Some(operation),
            "graphql_error",
            errors.iter().find_map(github::github_reason),
        );
        return Err(error_reason);
    }
    Ok(result)
}

// verus-boundary bdb59ada88d4367ca29dac95c16d7b0ee25b48ccc56fbe891c4f7f0dc551ef16 Reads bounded response bytes, invokes Serde and records GitHub response diagnostics on failure.
async fn decode_provider_json<T: DeserializeOwned>(
    response: reqwest::Response,
    diagnostic: &ResponseDiagnostics,
    operation: Option<&str>,
) -> Verification<(T, Vec<u8>)> {
    let bytes = read_bounded(response, MAX_JSON)
        .await
        .inspect_err(|failure| {
            diagnostic.log(StatusCode::OK, operation, failure, None);
        })?;
    let value = serde_json::from_slice(&bytes).map_err(|_| {
        diagnostic.log(StatusCode::OK, operation, "decode_failed", None);
        "invalid_github_response"
    })?;
    Ok((value, bytes))
}

// verus-boundary 2b090e4db20cfde8fe1332518b9b8202b8e8764b0b017acd98a1e148d3cbf0e9 Forwards a GitHub request with the expected status to provider_response_for.
async fn provider_response(
    request: RequestBuilder,
    expected: StatusCode,
    reason: &'static str,
) -> Verification<reqwest::Response> {
    provider_response_for(request, expected, reason, None).await
}

// verus-boundary 54fbb29c8fa4c2bad09c55685ed965f08cc469b5bdb91064e92407e4c7fd65bf Executes the HTTP request, retains endpoint diagnostics and translates status with read_status.
async fn provider_response_for(
    request: RequestBuilder,
    expected: StatusCode,
    reason: &'static str,
    operation: Option<&str>,
) -> Verification<reqwest::Response> {
    let code = FailureCode::TargetReadUnavailable;
    let response = github::send_proof_request(request, code).await;
    let response = match response {
        Ok(response) => github::expect_status_for(response, expected, code, operation).await,
        Err(error) => Err(error),
    };
    response.map_err(|error| {
        if error.is_transport_unavailable() {
            "github_temporarily_unavailable"
        } else {
            error
                .http_status()
                .map_or(reason, |status| read_status(status, reason))
        }
    })
}

// verus-boundary 915750cee438ec6503e32a0e84156a4e31494d4551e973eee8c44ddd1840569a Maps GitHub's HTTP status through the verified temporary-status table to the external diagnostic string.
fn read_status(status: StatusCode, reason: &'static str) -> &'static str {
    if temporary_status(status) {
        "github_temporarily_unavailable"
    } else {
        reason
    }
}

// verus-boundary 3f5123631acb43cd7642da104fd54dc39c3fe842de1b6106b8acba5b2f49da35 Adds GitHub diagnostics to the bounded response reader.
async fn bounded(response: reqwest::Response, limit: usize) -> Verification<Vec<u8>> {
    let diagnostic = ResponseDiagnostics::new(FailureCode::TargetReadUnavailable, &response);
    read_bounded(response, limit).await.inspect_err(|reason| {
        diagnostic.log(StatusCode::OK, None, reason, None);
    })
}

// verus-boundary 9847bb89206067fb7ed596075d2922260eccb240f3d71c6989257eaaf149e7e4 Streams reqwest chunks under the declared size cap and evaluates chunk_fits before extending the buffer.
async fn read_bounded(mut response: reqwest::Response, limit: usize) -> Verification<Vec<u8>> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err("github_response_too_large");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "github_temporarily_unavailable")?
    {
        if !policy::chunk_fits(bytes.len(), chunk.len(), limit) {
            return Err("github_response_too_large");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

// verus-boundary 8b4ec90a035513fbb6b7a7703e32aedaa6306c6214b8545744febbf95a1be2ba Fetches the artifact download redirect, validates the storage origin and reads the bounded archive.
async fn download(
    access: &ProofAccess<'_>,
    http: &reqwest::Client,
    slug: &str,
    artifact: &Artifact,
) -> Verification<Vec<u8>> {
    let request = access.request(
        Method::GET,
        &format!("repos/{slug}/actions/artifacts/{}/zip", artifact.id),
    );
    let response =
        provider_response(request, StatusCode::FOUND, "artifact_download_failed").await?;
    let url = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| url::Url::parse(value.to_str().ok()?).ok())
        .filter(|url| {
            #[cfg(test)]
            if access.is_test_origin(url) {
                return true;
            }
            download_host(url)
        });
    let Some(url) = url else {
        ResponseDiagnostics::new(FailureCode::TargetReadUnavailable, &response).log(
            StatusCode::FOUND,
            None,
            "invalid_download_redirect",
            None,
        );
        return Err("artifact_download_origin_mismatch");
    };
    // The artifact redirect is signed by GitHub. The storage request carries no App token.
    let response = provider_response(
        RequestBuilder::external(http.get(url)),
        StatusCode::OK,
        "artifact_download_failed",
    )
    .await?;
    let bytes = bounded(response, MAX_ARCHIVE).await?;
    if bytes.len() != artifact.size_in_bytes
        || artifact.digest.as_deref() != Some(&format!("sha256:{}", hash(&bytes)))
    {
        return Err("artifact_digest_mismatch");
    }
    Ok(bytes)
}

// verus-boundary dfde1af8853a9f8fe595f4de8f3427577127099dd4b9d2348b96c6e0288d800b Normalizes URL origin, credentials, fragment and storage domain for the verified artifact_host rule.
fn download_host(url: &url::Url) -> bool {
    policy::artifact_host(
        url.scheme() == "https",
        url.port_or_known_default(),
        !url.username().is_empty() || url.password().is_some(),
        url.fragment().is_some(),
        url.domain().is_some_and(|host| {
            host.ends_with(".blob.core.windows.net")
                || host.ends_with(".actions.githubusercontent.com")
        }),
    )
}

#[derive(Deserialize)]
struct Registry {
    schema: String,
    repository: String,
    branch: String,
    harness_revision: String,
    environment: Value,
    targets: BTreeMap<String, Target>,
}
#[derive(Deserialize)]
struct Plan {
    schema: String,
    identity: Identity,
    branch: String,
    maintenance: bool,
    shards: Vec<Shard>,
}
#[derive(Deserialize, PartialEq)]
struct Identity {
    repository: String,
    pull_request: u64,
    contributor: String,
    contributor_id: u64,
    base: String,
    head: String,
    harness_revision: String,
}
#[derive(Deserialize)]
struct Shard {
    upstream_mode: Option<String>,
    upstream: Option<Upstream>,
    id: String,
    target: Target,
    environment: Value,
    environment_files: BTreeMap<String, String>,
    input_digest: String,
    verification: VerificationInput,
}
#[derive(Deserialize)]
struct Upstream {
    revision: String,
    modules: Vec<String>,
    module_packages: BTreeMap<String, String>,
    packages: Vec<PackagePin>,
}
#[derive(Deserialize)]
struct PackagePin {
    name: String,
    url: String,
    revision: String,
}
#[derive(Deserialize, PartialEq)]
struct Target {
    kind: String,
    state: String,
    target_digest: String,
    source: Value,
}
#[derive(Deserialize)]
struct VerificationInput {
    target_digest: String,
    toolchain: String,
}
#[derive(Deserialize)]
struct Receipt {
    upstream_revision: Option<String>,
    schema: String,
    identity: Identity,
    target: String,
    kind: String,
    source: Value,
    input_digest: String,
    receipt: Verdict,
    comparison: Comparison,
}
#[derive(Deserialize)]
struct Verdict {
    library_use: Option<mathesis_verifier::LibraryUse>,
    verdict: String,
    target_digest: String,
    solution_digest: String,
    toolchain: String,
}
#[derive(Deserialize)]
struct Comparison {
    backend: String,
    sandboxed: bool,
    lean_kernel: bool,
    nanoda: bool,
    target_digest: String,
    solution_digest: String,
    toolchain: String,
    report_digest: String,
}

// check_archive has bound the report's libraries to the selected pins, so readers can
// follow a proof to the library declarations it used.
// verus-boundary 5a55bb78c05063483285eb9122903cce19365c0a782894d24d92181706c6c001 Copies the selected upstream commit and the receipt's compiler library report into the BSON citation.
fn cite_upstream(
    citation: &mut Document,
    revision: Option<&str>,
    used: Option<&mathesis_verifier::LibraryUse>,
) -> Verification<()> {
    let Some(revision) = revision else {
        return Ok(());
    };
    citation.insert("trureturingRevision", revision);
    if let Some(used) = used {
        citation.insert(
            "libraryUse",
            serialize_to_document(used).map_err(|_| "invalid_original_artifact")?,
        );
    }
    Ok(())
}

// verus-boundary 123041c79346f41aa4b5e1007830cf9ad39a04feda3c67beccee6745e7d62764 Computes the artifact's SHA-256 with ring and hex-encodes the result.
pub(super) fn hash(bytes: &[u8]) -> String {
    digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// verus-boundary 32e3154d750da8fc720133803bd1a567aad34b16c59e8013a29a6c098e24e1e5 Dispatches an archive digest string to the verified SHA-256 evidence identifier parser.
fn sha256(value: &str) -> bool {
    policy::evidence_id(policy::EvidenceId::Digest, value)
}

// verus-boundary bc88c33e541b3ed0b5c486539381c61b5a0fc915a4559fc7a8f28cb92d7e6697 Looks up a pinned checker in the deployment's paper policy registry and extracts its migration enum.
fn migration_checker(revision: &str) -> policy::Checker {
    paper_policy(revision)
        .and_then(|policy| policy.migration)
        .unwrap_or(policy::Checker::Unknown)
}

// verus-boundary e175aec655ad60afa1f30b03e99c5ade21f22165dc3d34065ef389d3165ae0ce Runs bounded ZIP decompression and JSON decoding on Tokio's blocking pool and returns the same owned archive for receipt persistence.
async fn decode_artifact<T: Send + 'static>(
    bytes: Vec<u8>,
    decode: impl FnOnce(&[u8]) -> Verification<T> + Send + 'static,
) -> Verification<(Vec<u8>, T)> {
    tokio::task::spawn_blocking(move || {
        let parsed = decode(&bytes)?;
        Ok((bytes, parsed))
    })
    .await
    .map_err(|_| "artifact_unavailable")?
}

// verus-boundary 98ed645b05fb7ef6cc2ae025709495d55a68e0ac1e8b16fb5bad3283e62eadc5 Reads bounded maintenance ZIP entries and decodes the plan and elaboration JSON.
fn read_upgrade_entries(bytes: &[u8]) -> Verification<(Plan, Value)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID_UPGRADE)?;
    if !policy::receipt_archive_members(true, zip.len())
        || zip.has_overlapping_files().map_err(|_| INVALID_UPGRADE)?
    {
        return Err(INVALID_UPGRADE);
    }
    let plan: Plan = serde_json::from_slice(&entry(&mut zip, "plan.json", MAX_JSON)?)
        .map_err(|_| INVALID_UPGRADE)?;
    let elaboration: Value =
        serde_json::from_slice(&entry(&mut zip, "proof-output/elaboration.json", MAX_JSON)?)
            .map_err(|_| INVALID_UPGRADE)?;
    Ok((plan, elaboration))
}

// verus-boundary 229156d3eb164180a00c0824248c37bd77b412431edb05f2d308d935d247ce98 Binds the decoded maintenance plan and elaboration to the installed checker and registration.
fn check_upgrade_archive(
    attempt: &Attempt<'_>,
    run: &Run,
    pull: Option<&RunPull>,
    registry: &Registry,
    entries: (Plan, Value),
) -> Verification<Identity> {
    let (plan, elaboration) = entries;
    let identity = plan.identity;
    let id = &attempt.registration.target_id;
    let target_digest = &attempt.registration.target_digest;
    let valid_hash = |value: &Value| value.as_str().is_some_and(sha256);
    let requested = run
        .head_branch
        .as_deref()
        .and_then(requested_template)
        .is_some();
    let approved = |pin: &str| {
        policy::maintenance_source(
            paper_policy(pin).is_some(),
            policy::upgrade_base(migration_checker(pin)),
            requested,
        )
    };
    if !run.topic_workflow()
        || run.head_repository.id != attempt.repository
        || plan.schema != SCHEMA
        || plan.branch != "main"
        || !plan.maintenance
        || !plan.shards.is_empty()
        || identity.repository != attempt.slug
        || identity.head != run.head_sha
        || !sha(&identity.base)
        || !approved(&identity.harness_revision)
        || identity.base == attempt.registration.baseline_sha
            && identity.harness_revision != registry.harness_revision
        || identity.contributor_id == 0
        || identity.contributor.is_empty()
        || identity.pull_request == 0
        || pull.is_some_and(|pull| {
            pull.number != identity.pull_request || pull.base.sha != identity.base
        })
        || registry.schema != "mathesis.paper-targets.v1"
        || registry.repository != attempt.slug
        || registry.branch != "main"
        || !approved(&registry.harness_revision)
        || registry.targets.len() != 1
        || !registry
            .targets
            .get(id)
            .is_some_and(|target| target.state == "ready" && &target.target_digest == target_digest)
        || !registry.environment.is_object()
        || elaboration["schema"] != "mathesis.target-elaboration.v1"
        || elaboration["closed_prop_guard"] != true
        || elaboration["environment"] != registry.environment
        || elaboration["targets"] != json!({id: target_digest})
        || stamp(elaboration["checked_at"].as_str()).is_none()
        || !["lake-manifest.json", "lakefile.toml", "lean-toolchain"]
            .into_iter()
            .all(|key| valid_hash(&elaboration["environment_files"][key]))
    {
        return Err(INVALID_UPGRADE);
    }
    Ok(identity)
}

/// Render a title-only correction of the bilingual publication manuscript.
// verus-boundary bc4560ac7144a0866c2b3b302d175d8efb06ccf550f40b8147888b050fad8d8a Decodes the two supported Markdown section layouts and forwards validated UTF-8 sections to render_title_erratum.
fn corrected_readme_titles(original: &str, en: &str, zh: &str) -> Option<String> {
    const STATEMENT: &str = "\n## 中文题面\n\n";
    const TITLE: &str = "\n## 中文题名\n\n";
    if [en, zh].iter().any(|title| {
        title.trim().is_empty()
            || !crate::repository_policy::publishable_text(
                title.len(),
                320,
                title.chars().any(char::is_control),
            )
    }) {
        return None;
    }
    let (heading, rest) = original.split_once('\n')?;
    heading.strip_prefix("# ")?;
    let (preamble, body) = rest.split_once(STATEMENT)?;
    if body.contains(STATEMENT) || body.contains(TITLE) {
        return None;
    }
    let before_title = if let Some((before, old_title)) = preamble.split_once(TITLE) {
        if old_title.strip_suffix('\n')?.contains('\n') {
            return None;
        }
        before
    } else {
        preamble
    };
    String::from_utf8(crate::repository_policy::render_title_erratum(
        en.as_bytes(),
        before_title.as_bytes(),
        zh.as_bytes(),
        body.as_bytes(),
    ))
    .ok()
}

// verus-boundary f2500ac5bdf65e0859e94f7fe9d860eac00bffde06a7d0165b935c26a40388a9 Normalizes GitHub comparison and tree JSON for upgrade_trees and upgrade_paths.
fn check_upgrade_paths(
    comparison: &Value,
    tree: &Value,
    base: &str,
    paths: &[&str],
) -> Verification<()> {
    if !policy::upgrade_trees(
        comparison["base_commit"]["sha"] == base,
        comparison["merge_base_commit"]["sha"] == base,
        tree["truncated"] == false,
    ) {
        return Err(INVALID_UPGRADE);
    }
    let changes = comparison["files"].as_array().ok_or(INVALID_UPGRADE)?;
    let files = tree["tree"].as_array().ok_or(INVALID_UPGRADE)?;
    if !policy::upgrade_paths(
        changes.len(),
        paths.len(),
        paths.iter().all(|path| {
            changes
                .iter()
                .any(|file| file["filename"] == *path && file["status"] == "modified")
                && files.iter().any(|file| {
                    file["path"] == *path && file["type"] == "blob" && file["mode"] == "100644"
                })
        }),
    ) {
        return Err(INVALID_UPGRADE);
    }
    Ok(())
}

// verus-boundary 3aa3ed30d988dc5de7d3ef0024305e330b0b67337c52803fd23e4ed8e4b51a0c Reads the stored checker and official release from BSON and uses the verified maintenance and migration decisions to resolve the active policy.
fn next_policy_upgrade(prior: Option<&str>, evidence: &Document) -> Verification<&'static str> {
    let checker = evidence
        .get_str("checkerRevision")
        .map_err(|_| OWNER_UNVERIFIED)?;
    // Older verified migration receipts only stored the checker at the PR base.
    let next = evidence
        .get("nextCheckerRevision")
        .map(|value| value.as_str().ok_or(OWNER_UNVERIFIED))
        .transpose()?;
    if let Some(release) = evidence.get("bookTemplateRevision") {
        let paper = paper_policy(checker).ok_or(OWNER_UNVERIFIED)?;
        let version = migration_checker(checker);
        let release_valid = match version {
            policy::Checker::SixHourProof => {
                release.as_str() == Some(book_template::SIX_HOUR_TEMPLATE)
            }
            _ => release.as_str().is_some_and(sha),
        };
        return policy::managed_template_receipt(
            version,
            release_valid,
            next == Some(checker),
            prior.is_none_or(|pin| pin == checker),
        )
        .then_some(paper.checker)
        .ok_or(OWNER_UNVERIFIED);
    }
    let accepted = policy::migration(
        prior.map(migration_checker),
        migration_checker(checker),
        next.map(migration_checker),
    )
    .ok_or(OWNER_UNVERIFIED)?;
    crate::provisioning::PAPER_POLICIES
        .iter()
        .find(|policy| policy.migration == Some(accepted))
        .map(|policy| policy.checker)
        .ok_or(OWNER_UNVERIFIED)
}

// verus-boundary 525cf6992cdf6c0a4f0d25e9e9beed14bca6c67f009fbfc1e86aeb0b7b8989b8 Parses both registry JSON documents and checks that the only edit is the policy-selected checker migration or solution-update flag.
fn check_upgrade_registry(
    original: &[u8],
    candidate: &[u8],
    checker: &str,
) -> Verification<&'static str> {
    let mut expected: Value = serde_json::from_slice(original).map_err(|_| INVALID_UPGRADE)?;
    let candidate: Value = serde_json::from_slice(candidate).map_err(|_| INVALID_UPGRADE)?;
    let expected_registry = expected.as_object_mut().ok_or(INVALID_UPGRADE)?;
    if expected_registry
        .get("harness_revision")
        .and_then(Value::as_str)
        != Some(checker)
    {
        return Err(INVALID_UPGRADE);
    }
    let base = migration_checker(checker);
    let next_policy = candidate
        .get("harness_revision")
        .and_then(Value::as_str)
        .and_then(paper_policy);
    let next_revision = next_policy.and_then(|policy| policy.migration);
    let admitted =
        next_revision.is_some() && policy::migration(None, base, next_revision) == next_revision;
    let updates = expected_registry.get("allow_solution_updates");
    let next = match policy::registry_change(
        base,
        updates.is_none(),
        updates == Some(&Value::Bool(false)),
        updates == Some(&Value::Bool(true)),
        admitted,
    ) {
        policy::RegistryChange::Advance => {
            let pin = if checker == CHECKER {
                UPDATE_CHECKER
            } else {
                next_policy.ok_or(INVALID_UPGRADE)?.checker
            };
            expected_registry.insert("harness_revision".into(), json!(pin));
            pin
        }
        policy::RegistryChange::EnableUpdates => {
            expected_registry.insert("allow_solution_updates".into(), json!(true));
            UPDATE_CHECKER
        }
        policy::RegistryChange::Reject => return Err(INVALID_UPGRADE),
    };
    if candidate != expected {
        return Err(INVALID_UPGRADE);
    }
    Ok(next)
}

// The admitted proposition uses a fixed Mathlib base. A proof run can extend
// that exact base with the upstream commit compiled for this attempt.
// verus-boundary ffe359a8f6b902c6495159782bc5b07247156b5f2628a19d65a2db601d18bd1a Reads the prepared environment and trureturing library report and submits revision and compilation facts to proof_environment.
fn proof_environment_matches(
    admitted: &Value,
    prepared: &Value,
    used: Option<&mathesis_verifier::LibraryUse>,
    resolve_upstream: bool,
    mode: Option<&str>,
    selected: Option<&Upstream>,
    recorded: Option<&str>,
) -> bool {
    let upstream = match (resolve_upstream, mode, selected, recorded) {
        (false, None, None, None) => policy::ProofUpstream::Absent,
        (true, Some("disabled"), None, None)
            if used.is_none() && admitted.get("libraries").is_none() =>
        {
            policy::ProofUpstream::Absent
        }
        (true, Some("trureturing"), Some(upstream), Some(revision)) => {
            policy::ProofUpstream::Selected(policy::UpstreamSelection {
                revision_bound: upstream.revision == revision
                    && revision.len() == 40
                    && sha(revision)
                    && admitted.get("libraries").is_none()
                    && upstream.modules.iter().eq(upstream.module_packages.keys()),
                imports_library: !upstream.modules.is_empty(),
                has_library_report: used.is_some(),
                compiled_library_bound: used.is_some_and(|usage| {
                    compiled_library_matches(admitted, prepared, usage, upstream)
                }),
            })
        }
        _ => policy::ProofUpstream::Incomplete,
    };
    policy::proof_environment(resolve_upstream, admitted == prepared, upstream)
}

// verus-boundary b4fa9b31e9887b9f8500f31e344a6e994ce51e38a08c674a1f7ee3b75346c970 Joins the mathesis library-use report with package pins and checks its JSON library names, URLs, revisions and module roots.
fn compiled_library_matches(
    admitted: &Value,
    prepared: &Value,
    used: &mathesis_verifier::LibraryUse,
    upstream: &Upstream,
) -> bool {
    let Some(libraries) = prepared["libraries"].as_array() else {
        return false;
    };
    let mut origins =
        BTreeMap::from([("trureturing", (TRURETURING_URL, upstream.revision.as_str()))]);
    for pin in &upstream.packages {
        if !sha(&pin.revision)
            || pin.revision.len() != 40
            || origins
                .insert(&pin.name, (pin.url.trim_end_matches(".git"), &pin.revision))
                .is_some()
        {
            return false;
        }
    }
    let mut roots_by_package = BTreeMap::<&str, BTreeSet<&str>>::new();
    for (module, package) in &upstream.module_packages {
        roots_by_package
            .entry(package)
            .or_default()
            .insert(module.split('.').next().unwrap_or_default());
    }
    let mut expected = admitted.clone();
    expected["libraries"] = prepared["libraries"].clone();
    if expected != *prepared || libraries.len() != roots_by_package.len() {
        return false;
    }
    let direct_matches = roots_by_package.iter().all(|(name, roots)| {
        let Some(&(url, revision)) = origins.get(name) else {
            return false;
        };
        libraries.iter().any(|lib| {
            lib["name"] == *name
                && lib["url"] == url
                && lib["revision"] == revision
                && lib["roots"] == json!(roots)
        })
    });
    // References to re-exported declarations can add a locked library to the
    // compiler report even when the proof only imports its parent package.
    let cited: BTreeSet<_> = roots_by_package
        .keys()
        .copied()
        .chain(used.declarations.iter().map(|decl| decl.library.as_str()))
        .collect();
    direct_matches
        && used.libraries.len() == cited.len()
        && cited.into_iter().all(|name| {
            let Some(&(url, revision)) = origins.get(name) else {
                return false;
            };
            used.libraries.iter().any(|pin| {
                pin.name == name && pin.url.as_deref() == Some(url) && pin.revision == revision
            })
        })
}

// verus-boundary 2e857be60ddd8a80d8b7a45c897db5552f55ddf8b16dc681e2453b0a4c85b528 Reads bounded proof ZIP entries, decodes the plan and receipt, and hashes the decompressed kernel log.
fn read_proof_entries(bytes: &[u8]) -> Verification<(Plan, Receipt, String)> {
    let invalid = "invalid_original_artifact";
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid)?;
    if !policy::receipt_archive_members(false, zip.len())
        || zip.has_overlapping_files().map_err(|_| invalid)?
    {
        return Err(invalid);
    }
    let plan: Plan =
        serde_json::from_slice(&entry(&mut zip, "plan.json", MAX_JSON)?).map_err(|_| invalid)?;
    let receipt: Receipt =
        serde_json::from_slice(&entry(&mut zip, "proof-output/receipt.json", MAX_JSON)?)
            .map_err(|_| invalid)?;
    let log = entry(&mut zip, "proof-output/kernel.log", MAX_LOG)?;
    Ok((plan, receipt, hash(&log)))
}

// verus-boundary 4365bf8550eaa3a64ddb9b2c40913988c42eed12e46b94daf4a9248704c787e9 Binds the decoded plan, hashed kernel log and comparison evidence to the registered target and applies kernel_evidence.
fn check_archive(
    attempt: &Attempt<'_>,
    run: &Run,
    pull: Option<&RunPull>,
    registry: Registry,
    entries: (Plan, Receipt, String),
) -> Verification<(Receipt, ProofVerdict)> {
    let (plan, receipt, log_digest) = entries;
    let [shard] = plan.shards.as_slice() else {
        return Err("target_binding_mismatch");
    };
    let registered = attempt.registration;
    if registry.schema != "mathesis.paper-targets.v1"
        || registry.repository != attempt.slug
        || registry.branch != "main"
        || paper_policy(&registry.harness_revision).is_none()
        || registry.targets.len() != 1
        || registry.targets.get(&registered.target_id) != Some(&shard.target)
        || plan.schema != SCHEMA
        || plan.branch != "main"
        || plan.maintenance
        || shard.id != registered.target_id
        || shard.target.target_digest != registered.target_digest
        || !matches!(
            shard.target.kind.as_str(),
            "open-question" | "written-result"
        )
        || shard.target.state != "ready"
        || !sha256(&shard.target.target_digest)
        || shard.verification.target_digest != registered.target_digest
        || !registry.environment.is_object()
        || !proof_environment_matches(
            &registry.environment,
            &shard.environment,
            receipt.receipt.library_use.as_ref(),
            paper_policy(&plan.identity.harness_revision)
                .is_some_and(|policy| policy.resolve_upstream)
                && run.topic_workflow(),
            shard.upstream_mode.as_deref(),
            shard.upstream.as_ref(),
            receipt.upstream_revision.as_deref(),
        )
        || shard.environment_files.is_empty()
        || !shard.environment_files.values().all(|value| sha256(value))
        || !sha256(&shard.input_digest)
    {
        return Err("target_binding_mismatch");
    }
    let identity = &plan.identity;
    if identity.repository != attempt.slug
        || identity.pull_request == 0
        || pull.is_some_and(|pull| {
            identity.pull_request != pull.number || identity.base != pull.base.sha
        })
        || !sha(&identity.base)
        || identity.head != run.head_sha
        || !policy::checker_allowed(
            run.topic_workflow(),
            identity.base == registered.baseline_sha,
            paper_policy(&identity.harness_revision).is_some(),
            identity.harness_revision == CHECKER,
            registry.harness_revision == CHECKER,
        )
        || identity.contributor_id == 0
        || identity.contributor.is_empty()
        || receipt.identity != *identity
    {
        return Err("receipt_identity_mismatch");
    }
    let verdict = &receipt.receipt;
    let comparison = &receipt.comparison;
    if receipt.schema != SCHEMA
        || !policy::kernel_evidence(policy::KernelReceipt {
            target_bound: receipt.target == shard.id
                && receipt.kind == shard.target.kind
                && receipt.source == shard.target.source
                && receipt.input_digest == shard.input_digest
                && verdict.target_digest == registered.target_digest
                && comparison.target_digest == registered.target_digest,
            solution_bound: sha256(&verdict.solution_digest)
                && comparison.solution_digest == verdict.solution_digest,
            toolchain_bound: !verdict.toolchain.is_empty()
                && verdict.toolchain == shard.verification.toolchain
                && comparison.toolchain == verdict.toolchain,
            comparator_bound: comparison.backend == "lean-lake-comparator.v1",
            sandboxed: comparison.sandboxed,
            lean_kernel: comparison.lean_kernel,
            nanoda: comparison.nanoda,
            log_bound: comparison.report_digest == log_digest,
        })
    {
        return Err("receipt_evidence_mismatch");
    }
    // Mathesis aggregates a written result's disproof as source-conflict.
    // The verified raw receipt carries the mathematical verdict for the fixed proposition.
    let verdict = policy::parse_verdict(&verdict.verdict).ok_or("unknown_receipt_verdict")?;
    Ok((receipt, verdict))
}

// verus-boundary e5bae5f05e073841187da1eada9566a3cb7d6290944d5991f09d8534a94fe98e Reads the named ZIP entry with its declared size and enforces the byte-read cap.
fn entry(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
    limit: usize,
) -> Verification<Vec<u8>> {
    let invalid = "invalid_original_artifact";
    let file = zip.by_name(name).map_err(|_| invalid)?;
    if !policy::receipt_entry_allowed(file.is_file(), file.is_symlink(), file.size(), limit as u64)
    {
        return Err(invalid);
    }
    let size = file.size() as usize;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid)?;
    if bytes.len() != size {
        return Err(invalid);
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "../../tests/proof_receipts.rs"]
mod tests;

#[cfg(test)]
mod availability_tests {
    use super::*;

    fn with_attempt(test: impl FnOnce(&Attempt<'_>, &Run, &Value)) {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/proof-receipt-provider.json"
        ))
        .unwrap();
        let run: Run = serde_json::from_value(fixture["attempt"].clone()).unwrap();
        let registration = Registration::read(&doc! {
            "problemId": "L4H-20261203-000000-ABCD-Fixed-Proposition",
            "target": {
                "id": "fixed-proposition",
                "digest": hash(b"fixed proposition"),
                "baselineSha": &run.pull_requests[0].base.sha,
            },
            "repository": {"id": run.repository.id.to_string(), "installationId": "20"},
        })
        .unwrap();
        let attempt = Attempt {
            registration: &registration,
            slug: &run.repository.full_name,
            repository: run.repository.id,
            run: run.id,
            attempt: run.run_attempt,
        };
        test(&attempt, &run, &fixture);
    }

    #[test]
    fn missing_source_file_is_pending_only_when_present_fields_agree() {
        with_attempt(|attempt, run, fixture| {
            let node = &fixture["source"]["data"]["node"];
            let check = |node: &Value| {
                attempt.check_source(run, &serde_json::from_value(node.clone()).unwrap())
            };
            for (missing, contradicted, wrong_value) in [
                (
                    "/workflowRun/file",
                    "/workflowRun/workflow/resourcePath",
                    json!("/wrong/path"),
                ),
                ("/workflowRun", "/commit/repository/databaseId", json!(123)),
                ("/commit", "/workflowRun/runAttempt", json!(0)),
                (
                    "/app/databaseId",
                    "/workflowRun/file/repositoryFileUrl",
                    json!("https://example.com"),
                ),
                (
                    "/workflowRun/file/path",
                    "/workflowRun/file/repositoryName",
                    json!(ORGANIZATION_SOURCE),
                ),
            ] {
                let mut partial = node.clone();
                *partial.pointer_mut(missing).unwrap() = Value::Null;
                assert_eq!(check(&partial), Err(SOURCE_PENDING), "{missing}");
                *partial.pointer_mut(contradicted).unwrap() = wrong_value;
                assert_eq!(check(&partial), Err(SOURCE_MISMATCH), "{contradicted}");
            }
        });
    }

    #[test]
    fn uses_captured_source_only_for_matching_exact_or_historical_attempt() {
        with_attempt(|attempt, run, fixture| {
            let node = &fixture["source"]["data"]["node"];
            let capture_needed = |node: &Value, saved: &Document| {
                attempt.verify_source(run, &serde_json::from_value(node.clone()).unwrap(), saved)
            };
            let check = |node: &Value, saved: &Document| capture_needed(node, saved).map(|_| ());
            let captured: Suite = serde_json::from_value(node.clone()).unwrap();
            let mut saved = doc! {
                "expiresAt": DateTime::from_millis(DateTime::now().timestamp_millis() + 60_000),
                "workflowSource": serialize_to_document(&captured).unwrap(),
            };
            assert_eq!(capture_needed(node, &doc! {}), Ok(true));
            assert_eq!(capture_needed(node, &saved), Ok(false));
            let mut live = node.clone();
            live["workflowRun"]["file"] = Value::Null;
            assert_eq!(check(&live, &doc! {}), Err(SOURCE_PENDING));
            assert_eq!(check(&live, &saved), Ok(()));

            let mut wrong_path = live.clone();
            wrong_path["workflowRun"]["workflow"]["resourcePath"] = json!(format!(
                "/{}/actions/workflows/required/{ORGANIZATION_SOURCE}/{PATH}",
                attempt.slug
            ));
            assert_eq!(check(&wrong_path, &saved), Err(SOURCE_MISMATCH));
            let mut missing_identity = live.clone();
            missing_identity["workflowRun"]["workflow"]["resourcePath"] = Value::Null;
            assert_eq!(check(&missing_identity, &doc! {}), Err(SOURCE_PENDING));
            assert_eq!(check(&missing_identity, &saved), Ok(()));
            missing_identity["workflowRun"]["file"] =
                json!({"repositoryName": ORGANIZATION_SOURCE});
            assert_eq!(check(&missing_identity, &saved), Err(SOURCE_MISMATCH));

            let mut rerun = node.clone();
            rerun["workflowRun"]["runAttempt"] = json!(attempt.attempt + 1);
            rerun["workflowRun"]["file"]["repositoryFileUrl"] =
                json!(format!("https://github.com/{SOURCE}/blob/main/{PATH}"));
            assert_eq!(check(&rerun, &saved), Ok(()));
            assert_eq!(check(&rerun, &doc! {}), Err("workflow_source_unavailable"));
            rerun["workflowRun"]["runAttempt"] = Value::Null;
            assert_eq!(check(&rerun, &saved), Err(SOURCE_PENDING));
            rerun["workflowRun"]["file"]["path"] = json!("wrong");
            assert_eq!(check(&rerun, &saved), Err(SOURCE_MISMATCH));
            rerun["workflowRun"]["file"]["path"] = json!(PATH);
            rerun["workflowRun"]["runAttempt"] = json!(attempt.attempt);
            assert_eq!(check(&rerun, &saved), Err(SOURCE_MISMATCH));

            let mut wrong_capture = node.clone();
            wrong_capture["workflowRun"]["runAttempt"] = json!(attempt.attempt + 1);
            saved.insert(
                "workflowSource",
                serialize_to_document(&wrong_capture).unwrap(),
            );
            assert_eq!(check(&live, &saved), Err(SOURCE_MISMATCH));
            assert_eq!(check(node, &saved), Err(SOURCE_MISMATCH));
            saved.insert("expiresAt", DateTime::from_millis(0));
            assert_eq!(check(&live, &saved), Err(SOURCE_PENDING));
        });
    }

    #[test]
    fn pending_upload_fields_do_not_mask_contradictions() {
        with_attempt(|attempt, run, fixture| {
            let jobs = &fixture["jobs"];
            let check = |jobs: &Value| {
                attempt
                    .check_upload(run, &serde_json::from_value(jobs.clone()).unwrap())
                    .map(|_| ())
            };
            assert_eq!(check(jobs), Ok(()));
            for count in [0, 1] {
                assert_eq!(
                    check(&json!({"total_count": count, "jobs": []})),
                    Err(UPLOAD_PENDING)
                );
            }
            for field in [
                "/jobs/0/conclusion",
                "/jobs/0/steps",
                "/jobs/0/steps/0/conclusion",
                "/jobs/0/steps/0/started_at",
                "/jobs/0/steps/0/completed_at",
            ] {
                let mut partial = jobs.clone();
                *partial.pointer_mut(field).unwrap() = Value::Null;
                assert_eq!(check(&partial), Err(UPLOAD_PENDING), "{field}");
                partial["jobs"][0]["run_attempt"] = json!(attempt.attempt + 1);
                assert_eq!(check(&partial), Err(UPLOAD_UNAVAILABLE), "{field}");
            }
            for (field, value) in [
                ("/total_count", json!(2)),
                ("/jobs/0/steps/0/name", json!("wrong")),
                ("/jobs/0/steps/0/number", json!(11)),
                ("/jobs/0/steps/0/conclusion", json!("failure")),
                ("/jobs/0/steps/0/completed_at", json!("malformed")),
                (
                    "/jobs/0/steps/0/completed_at",
                    json!("2026-12-01T23:47:10Z"),
                ),
            ] {
                let mut contradicted = jobs.clone();
                contradicted["jobs"][0]["conclusion"] = Value::Null;
                *contradicted.pointer_mut(field).unwrap() = value;
                assert_eq!(check(&contradicted), Err(UPLOAD_UNAVAILABLE), "{field}");
            }
        });
    }

    #[test]
    fn topic_upload_uses_the_position_in_the_proof_workflow_pin() {
        with_attempt(|attempt, _, fixture| {
            let mut topic = fixture["attempt"].clone();
            topic["path"] = json!(PROOF_WORKFLOW);
            topic["event"] = json!("pull_request_target");
            let run = serde_json::from_value(topic).unwrap();
            let mut jobs = fixture["jobs"].clone();
            let job = &mut jobs["jobs"][0];
            job["name"] = json!("Paper contribution checks");
            job["steps"][0]["name"] = json!("Preserve actual inputs and receipts");
            job["steps"][0]["number"] = json!(18);
            job["steps"].as_array_mut().unwrap().extend([
                json!({"number":16,"name":"Check the exact proof in the offline sandbox","conclusion":"success"}),
                json!({"number":19,"name":"Clean disposable sources and build scratch","conclusion":"success"}),
            ]);
            let check = |jobs: &Value, checker: &str| {
                let jobs = serde_json::from_value(jobs.clone()).unwrap();
                let upload = attempt.check_upload(&run, &jobs)?;
                upload.check_topic_step(paper_policy(checker).unwrap())
            };
            let current = "e23bd358a985e46c85333ec5d51cdba90b7c58e2";
            assert_eq!(check(&jobs, current), Ok(()));
            assert_eq!(check(&jobs, CHECKER), Err(UPLOAD_UNAVAILABLE));
            let mut duplicate = jobs.clone();
            duplicate["jobs"][0]["steps"][2]["name"] = json!(UPLOAD_STEP);
            assert_eq!(check(&duplicate, current), Err(UPLOAD_UNAVAILABLE));
            duplicate["jobs"][0]["steps"][2]["name"] = json!("other");
            duplicate["jobs"][0]["steps"][2]["number"] = json!(18);
            assert_eq!(check(&duplicate, current), Err(UPLOAD_UNAVAILABLE));
            jobs["jobs"][0]["steps"][0]["number"] = json!(19);
            jobs["jobs"][0]["steps"][2]["number"] = json!(20);
            assert_eq!(check(&jobs, CHECKER), Ok(()));
            assert_eq!(check(&jobs, current), Err(UPLOAD_UNAVAILABLE));
        });
    }

    #[test]
    fn absent_or_incomplete_artifacts_are_pending_without_conflicting_metadata() {
        with_attempt(|attempt, run, fixture| {
            let mut item = fixture["artifact"].clone();
            item["size_in_bytes"] = json!(1000);
            item["digest"] = json!(format!("sha256:{}", hash(b"archive")));
            let upload = UploadWindow {
                number: 10,
                started: stamp(Some("2026-12-01T23:47:11Z")).unwrap(),
                completed: stamp(Some("2026-12-01T23:47:13Z")).unwrap(),
                policy_upgrade: false,
            };
            let check = |items: Vec<Value>| {
                let artifacts: Artifacts =
                    serde_json::from_value(json!({"total_count": items.len(), "artifacts": items}))
                        .unwrap();
                artifacts
                    .original(attempt, run, &upload)
                    .map(|item| item.id)
            };
            let mut earlier = item.clone();
            earlier["created_at"] = json!("2026-12-01T23:47:10Z");
            earlier["name"] = json!("mathesis-proof-decision-4-2");
            assert_eq!(check(vec![]), Err("artifact_unavailable"));
            assert_eq!(check(vec![earlier.clone()]), Err("artifact_unavailable"));
            assert_eq!(check(vec![earlier, item.clone()]), Ok(123456));
            assert_eq!(
                check(vec![item.clone(), item.clone()]),
                Err("artifact_binding_mismatch")
            );
            for field in ["digest", "workflow_run"] {
                let mut partial = item.clone();
                partial[field] = Value::Null;
                assert_eq!(check(vec![partial.clone()]), Err("artifact_unavailable"));
                assert_eq!(
                    check(vec![item.clone(), partial.clone()]),
                    Err("artifact_binding_mismatch")
                );
                let mut duplicate_name = item.clone();
                duplicate_name["created_at"] = json!("2026-12-01T23:47:10Z");
                assert_eq!(
                    check(vec![duplicate_name, partial.clone()]),
                    Err("artifact_binding_mismatch")
                );
                partial["expired"] = json!(true);
                assert_eq!(check(vec![partial]), Err("artifact_binding_mismatch"));
            }
            let mut wrong_digest = item.clone();
            wrong_digest["digest"] = json!("sha256:invalid");
            wrong_digest["workflow_run"] = Value::Null;
            assert_eq!(check(vec![wrong_digest]), Err("artifact_binding_mismatch"));
            item["workflow_run"]["head_sha"] = json!("wrong");
            item["digest"] = Value::Null;
            assert_eq!(check(vec![item.clone()]), Err("artifact_binding_mismatch"));
            item["created_at"] = json!("malformed");
            assert_eq!(check(vec![item]), Err("artifact_binding_mismatch"));
        });
    }
}

#[cfg(test)]
mod kind_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn raw_receipt_decides_the_same_baseline_target_for_both_kinds() {
        for kind in ["open-question", "written-result"] {
            for verdict in ["proved", "disproved"] {
                assert_eq!(
                    verify_kind(kind, kind, kind, verdict),
                    Ok(verdict.to_owned()),
                    "{kind} {verdict}"
                );
            }
        }
    }

    #[test]
    fn rejects_mismatched_kinds_and_nonmathematical_outcomes() {
        assert_eq!(
            verify_kind(
                "open-question",
                "written-result",
                "written-result",
                "proved"
            ),
            Err("target_binding_mismatch")
        );
        assert_eq!(
            verify_kind(
                "written-result",
                "written-result",
                "open-question",
                "disproved"
            ),
            Err("receipt_evidence_mismatch")
        );
        assert_eq!(
            verify_kind("unsupported", "unsupported", "unsupported", "proved"),
            Err("target_binding_mismatch")
        );
        for verdict in ["source-conflict", "failed"] {
            assert_eq!(
                verify_kind(
                    "written-result",
                    "written-result",
                    "written-result",
                    verdict
                ),
                Err("unknown_receipt_verdict")
            );
        }
    }

    fn verify_kind(
        baseline_kind: &str,
        plan_kind: &str,
        receipt_kind: &str,
        verdict: &str,
    ) -> Verification<String> {
        const PROBLEM_ID: &str = "L4H-20261203-000000-ABCD-Fixed-Proposition";
        const TARGET_ID: &str = "fixed-proposition";
        let fixture: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/proof-receipt-provider.json"
        ))
        .unwrap();
        let run: Run = serde_json::from_value(fixture["attempt"].clone()).unwrap();
        let pull = &run.pull_requests[0];
        let slug = run.repository.full_name.as_str();
        let log = b"original kernel result";
        let target_digest = hash(b"fixed Lean proposition");
        let solution_digest = hash(b"submitted Lean solution");
        let input_digest = hash(b"prepared inputs");
        let toolchain = "leanprover/lean4:v4.35.0";
        let registration = Registration::read(&doc! {
            "problemId": PROBLEM_ID,
            "target": {"id": TARGET_ID, "digest": &target_digest, "baselineSha": &pull.base.sha},
            "repository": {"id": run.repository.id.to_string(), "installationId": "20"},
        })
        .unwrap();
        let attempt = Attempt {
            registration: &registration,
            slug,
            repository: run.repository.id,
            run: run.id,
            attempt: run.run_attempt,
        };
        let identity = json!({
            "repository": slug, "pull_request": pull.number, "contributor": "fixture-author",
            "contributor_id": 234, "base": pull.base.sha, "head": run.head_sha,
            "harness_revision": CHECKER,
        });
        let environment = &fixture["registry"]["environment"];
        let source = json!({"locator": "fixture", "path": "source.md"});
        let target = |kind| {
            json!({
                "kind": kind, "state": "ready", "target_digest": target_digest, "source": source,
            })
        };
        let registry = serde_json::from_value(json!({
            "schema": "mathesis.paper-targets.v1", "repository": slug, "branch": "main",
            "harness_revision": CHECKER, "environment": environment,
            "targets": {TARGET_ID: target(baseline_kind)},
        }))
        .unwrap();
        let plan = json!({
            "schema": SCHEMA, "identity": identity, "branch": "main", "maintenance": false,
            "shards": [{
                "id": TARGET_ID, "target": target(plan_kind), "environment": environment,
                "input_digest": input_digest, "environment_files": {"lean-toolchain": hash(toolchain.as_bytes())},
                "verification": {"target_digest": target_digest, "toolchain": toolchain},
            }],
        });
        let receipt = json!({
            "schema": SCHEMA, "identity": identity, "target": TARGET_ID, "kind": receipt_kind,
            "source": source, "input_digest": input_digest,
            "receipt": {"verdict": verdict, "target_digest": target_digest, "solution_digest": solution_digest, "toolchain": toolchain},
            "comparison": {
                "backend": "lean-lake-comparator.v1", "sandboxed": true, "lean_kernel": true, "nanoda": true,
                "target_digest": target_digest, "solution_digest": solution_digest, "toolchain": toolchain,
                "report_digest": hash(log),
            },
        });
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (path, contents) in [
            ("plan.json", serde_json::to_vec(&plan).unwrap()),
            (
                "proof-output/receipt.json",
                serde_json::to_vec(&receipt).unwrap(),
            ),
            ("proof-output/kernel.log", log.to_vec()),
        ] {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&contents).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        check_archive(
            &attempt,
            &run,
            Some(pull),
            registry,
            read_proof_entries(&bytes)?,
        )
        .map(|(_, verdict)| verdict.as_str().to_owned())
    }
}
