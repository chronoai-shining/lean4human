pub(crate) mod delegate;

use super::file_reads::{FileKey, ReadScope};
use super::quota::{Bucket, Gate, Pause, Quota};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use kameo::actor::ActorRef;
use reqwest::{header::HeaderMap, Method, Response, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use summer::tracing;
use tokio::sync::OnceCell;
use tokio::time::Instant;
use url::Url;

// A deployment has one topic repository owner, including readers that have no App credentials.
static REPOSITORY_OWNER: std::sync::OnceLock<String> = std::sync::OnceLock::new();

// verus-boundary 6ad0e9d791ee0fee46ee87ccbc26930aa3c8ef7777797c7aa8ab30dee2c822ff Validates the deployment owner via valid_repository_owner and initializes its process-wide configuration.
pub(crate) fn configure_repository_owner(owner: Option<&str>) -> Result<(), ConfigError> {
    if let Some(owner) = owner {
        if !crate::publication_policy::valid_repository_owner(owner.as_bytes()) {
            return Err(ConfigError);
        }
        REPOSITORY_OWNER
            .set(owner.to_owned())
            .map_err(|_| ConfigError)?;
    }
    Ok(())
}

// verus-boundary 04c0882505a73241c19c5bdc16277744c3ca76b6d169cf7f1b01f7c34946dd70 Reads the configured GitHub owner from OnceLock or the application's default.
pub(crate) fn repository_owner() -> &'static str {
    REPOSITORY_OWNER.get().map_or("lean4human", String::as_str)
}

pub(super) const TEMPLATE: &str = "the-omega-institute/lean4human-prover-template";
const STAGING_TEMPLATE: &str = "the-omega-institute/lean4human-prover-template-staging";

// verus-boundary 48bc042cf95c36c48e281048ba3ebfeb6824e599cb05e5cfc4795d5a36ca95cc Maps the configured GitHub organization to its canonical template repository and numeric ID.
fn template_source(owner: &str) -> (&'static str, u64) {
    if owner.eq_ignore_ascii_case("lean4human-staging") {
        (STAGING_TEMPLATE, 1_494_331_159)
    } else {
        (TEMPLATE, 1_479_728_351)
    }
}

#[test]
fn template_source_tracks_the_topic_owner() {
    assert_eq!(template_source("lean4human"), (TEMPLATE, 1479728351));
    for owner in ["lean4human-staging", "Lean4Human-Staging"] {
        assert_eq!(template_source(owner), (STAGING_TEMPLATE, 1494331159));
    }
}
pub(crate) const PROOF_GATE_CONTEXT: &str = "Lean4Human proof-only merge";
const PROOF_RULESET: &str = "Lean4Human proof-only main";
const PROOF_UPDATE_RULESET: &str = "Lean4Human App-only topic merges";
const HOOK_EVENTS: [&str; 2] = ["workflow_run", "pull_request"];
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const ERROR_BODY_LIMIT: usize = 8 * 1024;
const ERROR_BODY_TIMEOUT: Duration = Duration::from_millis(250);
// Recursive Git trees have a documented GitHub limit of 7 MB.
const REST_JSON_LIMIT: usize = 16 * 1024 * 1024;

// One process-local cache belongs to one authenticated App installation.
const ANCESTOR_LIMIT: usize = 256;
const ANCESTOR_LIFETIME: Duration = Duration::from_secs(300);

struct Comparison {
    repository: u64,
    scope: ReadScope,
    grant: Option<String>,
    from: String,
    to: String,
    expires: Instant,
    result: Arc<OnceCell<bool>>,
}

// The client belongs to exactly one App and installation. Each slot covers one exact scope.
type TokenSlot = Arc<OnceCell<Result<GrantedToken, Failure>>>;
type TokenSlots = Mutex<HashMap<(Option<u64>, String), TokenSlot>>;
const TOKEN_CACHE_LIMIT: usize = 256;

struct GrantedToken {
    secret: String,
    expires_at: Option<i64>,
    fingerprint: ring::digest::Digest,
}

// Response diagnostics carry only the fingerprint of the credential that GitHub rejected.
#[derive(Clone)]
struct SentToken {
    slots: std::sync::Weak<TokenSlots>,
    fingerprint: ring::digest::Digest,
}

impl SentToken {
    // verus-boundary 4e54af098fddf7c00a550b01d4171f11c3f5539286eedbcdd2bf2634ec882ec9 Removes only completed grants for the credential GitHub actually rejected.
    fn invalidate(&self) {
        if let Some(slots) = self.slots.upgrade() {
            slots.lock().unwrap().retain(|_, slot| {
                !matches!(slot.get(), Some(Ok(grant)) if grant.fingerprint.as_ref() == self.fingerprint.as_ref())
            });
        }
    }
}

pub struct GitHub {
    tokens: Arc<TokenSlots>,
    comparisons: Mutex<VecDeque<Comparison>>,
    quota: Option<ActorRef<Quota>>,
    pub(super) origin: Url,
    http: reqwest::Client,
    app_id: String,
    installation_id: String,
    key: EncodingKey,
    pub(super) file_routes: Option<Arc<crate::file_routing::FileRoutes>>,
    pub(super) workflow_hook: Option<WorkflowHook>,
}

#[derive(Debug)]
pub struct ConfigError;

impl std::fmt::Display for ConfigError {
    // verus-boundary cb6ea43b348b97a490be89a5a5e86f9f28fc9d4e76ad86572a7b716b48bc1d90 Writes the stable GitHub provisioning configuration error to the Rust formatter.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid GitHub App settings for problem provisioning")
    }
}
impl std::error::Error for ConfigError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    GithubAppNotConfigured,
    InstallationUnavailable,
    InstallationScope,
    InstallationTokenUnavailable,
    TemplateUnavailable,
    TemplateNotEnabled,
    RepositoryUnavailable,
    RepositoryConflict,
    CreationIdentityUnavailable,
    CreationRejected,
    CreationUnconfirmed,
    InitialTreeUnavailable,
    InitialTreeMismatch,
    WorkflowHookNotConfigured,
    WorkflowHookScope,
    WorkflowHookTokenUnavailable,
    WorkflowHookUnavailable,
    WorkflowHookConflict,
    WorkflowHookUnconfirmed,
    PagesConfigurationUnavailable,
    TargetWorkspaceConflict,
    TargetFrozenInputUnavailable,
    TargetWriteTokenUnavailable,
    TargetInitializationUnconfirmed,
    TargetReadUnavailable,
    TargetAdmissionConflict,
    TargetPropositionMismatch,
    ProofRulesetUnavailable,
    ProofRulesetConflict,
    UserAuthorizationFailed,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum TransportReason {
    Timeout,
    Connect,
    Request,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub code: FailureCode,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) retry_at: Option<i64>,
    #[serde(skip)]
    transport_unavailable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transport_reason: Option<TransportReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proof_read_reason: Option<String>,
}

impl From<FailureCode> for Failure {
    // verus-boundary d5634a0fb68a0be3197c2a7206e24965503124700505b8e16eda0602a90c3eb4 Constructs a serializable provider failure before an HTTP response exists.
    fn from(code: FailureCode) -> Self {
        Self {
            code,
            http_status: None,
            request_id: None,
            retry_at: None,
            transport_unavailable: false,
            transport_reason: None,
            proof_read_reason: None,
        }
    }
}

impl Failure {
    // verus-boundary 3256563cf8ded972136518b0c9d0de4ac93faa1f2c97e015a8e4a556136eb206 Carries the proof provider's bounded diagnostic and task-local quota deadline in the file mailbox reply.
    pub(crate) fn proof_read(reason: &'static str) -> Self {
        Self {
            proof_read_reason: Some(reason.to_owned()),
            retry_at: super::publisher_retry_at(),
            ..FailureCode::TargetReadUnavailable.into()
        }
    }

    // verus-boundary a5de922357ced44da37075d82e99159cebab606c7fb381aed96c05c189700954 Borrows the provider's original receipt diagnostic when the failed file arrived through a remote mailbox.
    pub(crate) fn proof_read_reason(&self) -> Option<&str> {
        self.proof_read_reason.as_deref()
    }

    // verus-boundary 3c4633a4150c97180c94e35dcc0414eddc2ea3e70914f9459090f7a29f3f9f33 Converts the stored numeric response status to reqwest's HTTP status type.
    pub(crate) fn http_status(&self) -> Option<StatusCode> {
        self.http_status
            .and_then(|status| StatusCode::from_u16(status).ok())
    }

    // verus-boundary bbe7fbf238876a1597644644129bbe40723b0344967ede57c274cffab15b936c Projects the transport diagnostic recorded by the provider client.
    pub(crate) fn is_transport_unavailable(&self) -> bool {
        self.transport_unavailable
    }

    // verus-boundary 723ea4cb6df37594efab0a8b3152d51e8d61677cd9295084408cb59c07a64e63 Borrows the sanitized GitHub request identifier for structured logging.
    pub(super) fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    // verus-boundary 19bad0b76214a424090487050c56f2cd2fa94f1c4b2785a9ba6b6e630cc181d4 Classifies a reqwest transport failure using its connectivity and timeout observations.
    fn with_transport_error(mut self, error: reqwest::Error) -> Self {
        let reason = if error.is_timeout() {
            TransportReason::Timeout
        } else if error.is_connect() {
            TransportReason::Connect
        } else {
            TransportReason::Request
        };
        self.transport_unavailable =
            matches!(reason, TransportReason::Timeout | TransportReason::Connect);
        self.transport_reason = Some(reason);
        self
    }

    // verus-boundary 35c74b0f3cbb5d7fc3e46ba38b06ab891e054b7f2982b8aaa4e131cd76a51a5e Captures the HTTP status, sanitized request identifier and quota extension from a reqwest response.
    pub(super) fn response(code: FailureCode, response: &Response) -> Self {
        let request_id = response
            .headers()
            .get("x-github-request-id")
            .and_then(|value| value.to_str().ok())
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 128
                    && value.bytes().all(|b| b.is_ascii_hexdigit() || b == b':')
            })
            .map(str::to_owned);
        Self {
            code,
            http_status: Some(response.status().as_u16()),
            request_id,
            retry_at: response
                .extensions()
                .get::<Pause>()
                .map(|pause| pause.until),
            transport_unavailable: false,
            transport_reason: None,
            proof_read_reason: None,
        }
    }

    // verus-boundary 05f039910e79420ff0b7cf8cbe241e8fe09109dc61e09e15c9bd49db582ba76e Projects the provider's definite creation-rejection code for checkpoint recovery.
    pub fn definitely_rejected(&self) -> bool {
        self.code == FailureCode::CreationRejected
    }
}

#[derive(Deserialize)]
struct Installation {
    id: u64,
    app_id: u64,
    account: InstallationAccount,
    repository_selection: String,
    permissions: Permissions,
    suspended_at: Option<String>,
}

#[derive(Deserialize)]
struct InstallationAccount {
    #[serde(flatten)]
    owner: Owner,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct Permissions {
    metadata: Option<String>,
    contents: Option<String>,
    repository_creation: Option<String>,
    repository_hooks: Option<String>,
}

#[derive(Deserialize)]
struct Token {
    token: String,
    expires_at: Option<String>,
}

pub(super) struct WorkflowHook {
    endpoint: Url,
    secret: String,
}

impl WorkflowHook {
    // verus-boundary 34e80b69b865e7ccb59f8e61d4d3a4298620352cdc21b227df29480d6ddf8f72 Parses the deployment URL and webhook secret into a configured callback endpoint.
    fn from_settings(settings: &crate::Settings) -> Option<Self> {
        let mut endpoint =
            crate::identity::endpoint(settings.get("PUBLIC_BASE_URL")?, false).ok()?;
        let secret = settings.get("GITHUB_REPOSITORY_WEBHOOK_SECRET")?;
        if endpoint.path() != "/" || secret.trim().is_empty() {
            return None;
        }
        endpoint.set_path("/api/github/webhook");
        Some(Self {
            endpoint,
            secret: secret.clone(),
        })
    }

    // verus-boundary 36a0b8d25374a3ba8e3831aca8967b8ba131e45cb27891cb2c5ee8da6519c3d8 Adds the publication creation identity to the configured webhook URL.
    pub(super) fn url(&self, publication: &str) -> Url {
        let mut url = self.endpoint.clone();
        url.query_pairs_mut()
            .append_pair("publication", publication);
        url
    }
}

#[derive(Deserialize)]
struct Hook {
    id: u64,
    name: String,
    active: bool,
    events: Vec<String>,
    config: HookConfig,
}

impl Hook {
    // verus-boundary d72de9520dabe7bf133d23ddb4c3a8a7ce443381a6cd764d7942def78a3209aa Supplies the managed-hook decision and event counts to complete_webhook.
    fn matches(&self, url: &Url) -> bool {
        crate::repository_policy::complete_webhook(
            self.managed(url),
            self.events.len(),
            HOOK_EVENTS.len(),
        )
    }

    // verus-boundary 194025a647843985a83d80ae2c54f37ae56c67d01d1ace096061cb077dd878bc Maps the GitHub webhook document and expected event set to managed_hook.
    fn managed(&self, url: &Url) -> bool {
        crate::publication_policy::managed_hook(
            self.id,
            self.name == "web",
            self.active,
            self.config.matches(url),
            self.events == ["workflow_run"],
            self.events.len() == HOOK_EVENTS.len()
                && HOOK_EVENTS
                    .iter()
                    .all(|event| self.events.iter().any(|value| value == event)),
        )
    }
}

#[derive(Deserialize)]
struct HookConfig {
    url: Option<String>,
    content_type: Option<String>,
    insecure_ssl: Option<serde_json::Value>,
}

impl HookConfig {
    // verus-boundary 955c8980622f40aa03c81c1fa9a9fb3e3d06cb695f064e902f776e99428468c6 Maps GitHub's JSON URL, content type and TLS settings to webhook_config.
    fn matches(&self, url: &Url) -> bool {
        crate::repository_policy::webhook_config(
            self.url.as_deref() == Some(url.as_str()),
            self.content_type.as_deref() == Some("json"),
            self.insecure_ssl
                .as_ref()
                .is_none_or(|value| value.as_str() == Some("0") || value.as_u64() == Some(0)),
        )
    }
}

#[derive(Deserialize)]
pub struct Owner {
    pub id: u64,
    pub login: String,
}

#[derive(Deserialize)]
pub struct Repository {
    pub id: u64,
    pub owner: Owner,
    pub private: bool,
    pub full_name: String,
    pub default_branch: String,
    pub description: Option<String>,
    homepage: Option<String>,
    pub visibility: Option<String>,
    pub template_repository: Option<TemplateRepository>,
    #[serde(default)]
    is_template: bool,
}

#[derive(Deserialize)]
pub struct TemplateRepository {
    pub id: u64,
}

#[derive(Deserialize, Serialize)]
pub struct Commit {
    pub sha: String,
    pub commit: CommitPayload,
    pub parents: Vec<Parent>,
}

#[derive(Deserialize, Serialize)]
pub struct CommitPayload {
    pub tree: Tree,
}

#[derive(Deserialize, Serialize)]
pub struct Tree {
    pub sha: String,
}

#[derive(Deserialize, Serialize)]
pub struct Parent {
    #[serde(rename = "sha")]
    _sha: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplatePin {
    pub id: String,
    pub commit_sha: String,
    pub tree_sha: String,
}

#[derive(Serialize)]
struct Claims<'a> {
    iat: u64,
    exp: u64,
    iss: &'a str,
}

pub struct Session<'a> {
    pub(super) reader: ReadSession<'a>,
    pub owner_id: String,
    pub installation_id: String,
}

// Shared only by reads within one authorized operation. Dropped with its token.
type FileRead = Arc<OnceCell<Vec<u8>>>;

pub(super) struct ReadSession<'a> {
    github: &'a GitHub,
    token: String,
    scope: ReadScope,
    files: Mutex<HashMap<(u64, String, String), FileRead>>,
}

pub(crate) struct ProofAccess<'a> {
    repository: u64,
    github: &'a GitHub,
    token: String,
}

#[derive(Deserialize)]
struct ArchiveState {
    #[serde(flatten)]
    repo: Repository,
    archived: bool,
}

pub(crate) struct Archive<'a> {
    access: ProofAccess<'a>,
    installation: String,
    name: String,
    admission: Option<u64>,
    review_branch: Option<String>,
    archived: bool,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TemplateFailure {
    pub(crate) pull_request: u64,
    pub(crate) head_sha: String,
    pub(crate) run_id: String,
    pub(crate) run_attempt: u32,
}

impl super::ProblemProvisioner {
    // verus-boundary 3521948c95929b9dbec9585f6a82114696e6cd5c0d2b16f148eea57f8b60c32d Checks the saved installation and GitHub repository against own_repository, including the original name and numeric ID.
    pub(crate) async fn archive_access(
        &self,
        row: &mongodb::bson::Document,
        admission: Option<u64>,
        resuming: bool,
    ) -> Result<Archive<'_>, Failure> {
        let conflict = FailureCode::RepositoryConflict;
        let saved: super::Publication =
            mongodb::bson::deserialize_from_document(row.clone()).map_err(|_| conflict)?;
        let intent = match saved.provisioning.ok_or(conflict)?.checkpoint {
            super::Checkpoint::Ready { intent, .. } if admission.is_some() => intent,
            super::Checkpoint::AwaitingTarget { intent, .. } if admission.is_none() => intent,
            _ => return Err(conflict.into()),
        };
        let old = saved.repository.ok_or(conflict)?;
        if !valid_id(&old.id)
            || !valid_sha(&old.initial_tree_sha)
            || old.initial_tree_sha != intent.template.tree_sha
            || old.default_branch != "main"
        {
            return Err(conflict.into());
        }
        let github = self
            .github
            .as_ref()
            .ok_or(FailureCode::GithubAppNotConfigured)?;
        let session = github.installation().await?;
        if session.owner_id != intent.owner_id || session.installation_id != old.installation_id {
            return Err(FailureCode::InstallationScope.into());
        }
        let id = old.id.parse().map_err(|_| conflict)?;
        let access = github.proof_access(&old.installation_id, id).await?;
        let state: ArchiveState = read(
            access.request(Method::GET, &format!("repositories/{id}")),
            StatusCode::OK,
            FailureCode::RepositoryUnavailable,
        )
        .await?;
        let repo = state.repo;
        if state.archived && !resuming
            || repo.default_branch != "main"
            || !crate::publication_policy::own_repository(crate::publication_policy::Repository {
                id: repo.id,
                owner: repo.owner.id.to_string() == intent.owner_id
                    && repo.owner.login == repository_owner(),
                name: repo.full_name == format!("{}/{}", repository_owner(), saved.problem_id),
                public: !repo.private && repo.visibility.as_deref() == Some("public"),
                template: repo
                    .template_repository
                    .as_ref()
                    .is_none_or(|t| t.id.to_string() == intent.template.id),
                saved_id_matches: Some(repo.id == id),
                marker_matches: repo.description.as_deref() == Some(&intent.description),
            })
        {
            return Err(conflict.into());
        }
        Ok(Archive {
            access,
            installation: old.installation_id,
            name: saved.problem_id,
            admission,
            review_branch: if admission.is_none() {
                saved
                    .source_review
                    .as_ref()
                    .map(super::target::source_review_branch)
                    .transpose()?
            } else {
                None
            },
            archived: state.archived,
        })
    }
}

impl Archive<'_> {
    // verus-boundary 9270481e54c434c011e23e2644576f52dc27efea088083500ecc49736f9be845 Reads the latest GitHub attempt and all PR pages, and binds repository, workflow and head identities for template_blocked.
    pub(crate) async fn can_retire(
        &self,
        failure: Option<&TemplateFailure>,
    ) -> Result<bool, Failure> {
        let Some(failure) = failure else {
            return self.only_admission().await;
        };
        if !valid_id(&failure.run_id)
            || !valid_sha(&failure.head_sha)
            || failure.pull_request == 0
            || failure.run_attempt == 0
        {
            return Ok(false);
        }
        let id = self.access.repository;
        let error = FailureCode::RepositoryUnavailable;
        let path = format!("repositories/{id}/actions/workflows/paper-proof.yml/runs?head_sha={}&event=pull_request_target&per_page=100",failure.head_sha);
        let listing: Value = read(
            self.access.request(Method::GET, &path),
            StatusCode::OK,
            error,
        )
        .await?;
        let runs = listing["workflow_runs"].as_array().ok_or(error)?;
        if listing["total_count"] != runs.len()
            || runs
                .iter()
                .any(|r| r["status"] != "completed" || r["conclusion"] != "failure")
        {
            return Ok(false);
        }
        let Some(run) = runs.iter().max_by_key(|r| r["id"].as_u64()) else {
            return Ok(false);
        };
        let current = run["id"].as_u64().map(|id| id.to_string()).as_ref() == Some(&failure.run_id)
            && run["repository"]["id"] == id
            && run["run_attempt"] == failure.run_attempt
            && run["status"] == "completed"
            && run["conclusion"] == "failure"
            && run["path"] == super::target::PROOF_WORKFLOW
            && run["event"] == "pull_request_target"
            && run["head_sha"] == failure.head_sha
            && run["pull_requests"].as_array().is_some_and(|pulls| {
                pulls.is_empty()
                    || matches!(pulls.as_slice(),[pull] if pull["number"] == failure.pull_request)
            });
        let mut base = self.review_branch.is_some();
        let mut failed = false;
        let mut competing = false;
        let mut page = 1;
        loop {
            let path = format!("repositories/{id}/pulls?state=all&per_page=100&page={page}");
            let response = send(self.access.request(Method::GET, &path), error).await?;
            let more = has_next_page(response.headers()).ok_or(error)?;
            let pulls: Vec<Value> = decode(response, StatusCode::OK, error).await?;
            if pulls.is_empty() {
                return Ok(false);
            }
            for pull in pulls {
                let Some(number) = pull["number"].as_u64() else {
                    return Ok(false);
                };
                let same = pull["base"]["repo"]["id"] == id && pull["base"]["ref"] == "main";
                let unmerged = pull.get("merged_at").is_some_and(Value::is_null);
                if Some(number) == self.admission {
                    base = same && pull["state"] == "closed" && pull["merged_at"].is_string();
                } else if number == failure.pull_request {
                    let head = &pull["head"];
                    failed = same
                        && unmerged
                        && matches!(pull["state"].as_str(), Some("open" | "closed"))
                        && head["sha"] == failure.head_sha
                        && head["repo"]["id"].is_u64()
                        && head["repo"]["id"] == run["head_repository"]["id"]
                        && head["ref"].is_string()
                        && head["ref"] == run["head_branch"]
                        && self.review_branch.as_ref().is_none_or(|branch| {
                            head["repo"]["id"] == id && head["ref"] == *branch
                        });
                } else if !unmerged || pull["state"] != "closed" {
                    competing = true;
                }
            }
            if !more {
                break;
            }
            page += 1;
        }
        Ok(crate::repository_policy::template_blocked(
            base, failed, current, competing,
        ))
    }

    // verus-boundary 5dcd6e468993fd26b5bd1b189b523818f9f41dada020179ff38987a352cec642 Decodes the complete GitHub PR list and applies only_admission to the registered admission.
    pub(crate) async fn only_admission(&self) -> Result<bool, Failure> {
        let id = self.access.repository;
        let path = format!("repositories/{id}/pulls?state=all&per_page=2");
        let error = FailureCode::RepositoryUnavailable;
        let response = send(self.access.request(Method::GET, &path), error).await?;
        let more = has_next_page(response.headers()).ok_or(error)?;
        let pulls: Vec<Value> = decode(response, StatusCode::OK, error).await?;
        let Some(admission) = self.admission else {
            return Ok(!more && pulls.is_empty());
        };
        let [pull] = pulls.as_slice() else {
            return if pulls.is_empty() {
                Err(error.into())
            } else {
                Ok(false)
            };
        };
        Ok(crate::repository_policy::only_admission(
            admission,
            pull["number"].as_u64().ok_or(error)?,
            pull["state"] == "closed" && pull["merged_at"].is_string(),
            pull["base"]["repo"]["id"] == id && pull["base"]["ref"] == "main",
            more,
        ))
    }

    // verus-boundary 5fe335ef34228905a0129648909a6b90a5839e78c65cd0676d38fafb7e7351d5 Sends an ID-scoped administration PATCH and checks the returned repository identity and archive state.
    pub(crate) async fn set_archived(&self, archived: bool) -> Result<(), Failure> {
        if self.archived == archived {
            return Ok(());
        }
        let github = self.access.github;
        let id = self.access.repository;
        let token = github
            .repository_token(&self.installation, id, json!({"administration":"write"}))
            .await?;
        let state: ArchiveState = read(
            github
                .request(Method::PATCH, &format!("repositories/{id}"))
                .bearer_auth(token)
                .json(&json!({"archived":archived})),
            StatusCode::OK,
            FailureCode::RepositoryUnavailable,
        )
        .await?;
        if state.repo.id != id
            || state.repo.full_name != format!("{}/{}", repository_owner(), self.name)
            || state.archived != archived
        {
            return Err(FailureCode::RepositoryConflict.into());
        }
        Ok(())
    }
}

impl ProofAccess<'_> {
    // verus-boundary bfb67c9dbeb7c3d8c2e3ea6e985098a866f11ecf53f3f3775a4fedb83357f2d3 Reads the configured owner's official template identity and its default branch with the same resolver as topic creation.
    pub(crate) async fn official_template(&self) -> Result<TemplatePin, Failure> {
        ReadSession {
            github: self.github,
            token: self.token.clone(),
            scope: ReadScope::Proof(self.repository),
            files: Mutex::default(),
        }
        .template_pin()
        .await
    }

    // verus-boundary 9389e2fda254fce6a8c51cd808c1a177869dd2d739c39a5c8978abce4ecfc952 Requests an installation token scoped to one topic after verifying the official template delta.
    pub(crate) async fn template_writer(
        &self,
        installation: &str,
    ) -> Result<ProofAccess<'_>, Failure> {
        let token = self
            .github
            .repository_token(
                installation,
                self.repository,
                json!({"contents":"write", "workflows":"write", "pull_requests":"write"}),
            )
            .await?;
        Ok(ProofAccess {
            repository: self.repository,
            github: self.github,
            token,
        })
    }

    // verus-boundary 7534895187cf1ab7bd131905b4a4277592efc3f9774c7afb26d5aed26d4e32d4 Routes the authorized fixed raw GET through the file mailbox after checking its repository binding and Git object ID.
    pub(crate) async fn pinned_file(
        &self,
        repository: u64,
        revision: &str,
        path: &str,
        fetch: impl std::future::Future<Output = Result<Vec<u8>, Failure>>,
    ) -> Result<Vec<u8>, Failure> {
        if !crate::proofs::pinned_registry(self.repository, repository, revision) {
            return Err(Failure::proof_read("github_unavailable"));
        }
        let Some(routes) = &self.github.file_routes else {
            return fetch.await;
        };
        let key = FileKey {
            app: self.github.app_id.clone(),
            installation: self.github.installation_id.clone(),
            scope: ReadScope::Proof(self.repository),
            repository,
            revision: revision.into(),
            path: path.into(),
        };
        Box::pin(routes.read(key, fetch)).await
    }

    // verus-boundary 4f9da43115cc312886f0031d462f9b16a8616db8d0520d049f2252ce80d2753d Builds a GitHub REST request with the scoped proof access token.
    pub(crate) fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.github.request(method, path).bearer_auth(&self.token)
    }

    // verus-boundary 3013a94b0cc69e0e3a7724e320a25860161553cf8ba452a1be5e6218b436dd98 Builds the authenticated raw-media GET used to read pinned proof bytes.
    pub(crate) fn raw(&self, path: &str) -> RequestBuilder {
        let url = self
            .github
            .origin
            .join(path)
            .expect("fixed GitHub API path");
        self.github
            .request_url(Method::GET, url, "application/vnd.github.raw+json")
            .bearer_auth(&self.token)
    }

    // verus-boundary cae9d052e1119a618da085d21c19fc77f2534ef7099ef4be90581d175a4583c6 Obtains the scoped write token, closes the GitHub pull request and checks the returned resource.
    pub(crate) async fn close_pull(
        &self,
        installation: &str,
        repository: u64,
        slug: &str,
        number: u64,
    ) -> Result<(), Failure> {
        self.github
            .close_pull(installation, repository, slug, number)
            .await
    }

    // verus-boundary 51c64d30df8c636f730fe2c428add20872331d06de40b9efd0e3dcd0f5dc264f Posts the proof status to the checked commit and requires the created response.
    pub(crate) async fn proof_status(
        &self,
        installation: &str,
        repository: u64,
        path: &str,
        url: &str,
    ) -> Result<reqwest::Response, Failure> {
        let token = self
            .github
            .repository_token(installation, repository, json!({"statuses": "write"}))
            .await?;
        let request = self
            .github
            .request(Method::POST, path)
            .bearer_auth(token)
            .json(&json!({
                "state": "success",
                "context": PROOF_GATE_CONTEXT,
                "description": "Verified Mathesis receipt for this merge candidate",
                "target_url": url
            }));
        let code = FailureCode::ProofRulesetUnavailable;
        let response = send_proof_request(request, code).await?;
        expect_status(response, StatusCode::CREATED, code).await
    }

    // verus-boundary 9c9071593105236b15b4328ac2d8fa0fc7a3af68beb37ed39a112732e040c25e Rechecks the live rulesets before constructing the merge request pinned to its expected proof head.
    pub(crate) async fn prepare_guarded_merge(
        &self,
        installation: &str,
        topic: (u64, &str),
        number: u64,
        revisions: (&str, &str),
        status_url: &str,
        official_upgrade: bool,
    ) -> Result<RequestBuilder, Failure> {
        let (repository, slug) = topic;
        let (base, head) = revisions;
        let conflict = FailureCode::ProofRulesetConflict;
        let unavailable = FailureCode::ProofRulesetUnavailable;
        if number == 0
            || !valid_sha(base)
            || !valid_sha(head)
            || !slug.split_once('/').is_some_and(|(owner, name)| {
                owner == repository_owner()
                    && !name.is_empty()
                    && name.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                    })
                    && name != "."
                    && name != ".."
            })
        {
            return Err(conflict.into());
        }
        self.check_merge_rules(installation, repository, slug)
            .await?;
        let prefix = format!("repos/{slug}");
        let pull_path = format!("{prefix}/pulls/{number}");
        self.proof_status(
            installation,
            repository,
            &format!("{prefix}/statuses/{head}"),
            status_url,
        )
        .await?;
        let permissions = if official_upgrade {
            json!({"contents":"write","workflows":"write"})
        } else {
            json!({"contents":"write"})
        };
        let token = self
            .github
            .repository_token(installation, repository, permissions)
            .await?;
        let pull: Value = read(
            self.request(Method::GET, &pull_path),
            StatusCode::OK,
            unavailable,
        )
        .await?;
        if pull["number"] != number
            || pull["base"]["repo"]["id"] != repository
            || pull["base"]["ref"] != "main"
            || pull["base"]["sha"] != base
            || pull["state"] != "open"
            || pull["head"]["sha"] != head
        {
            return Err(conflict.into());
        }
        Ok(self
            .github
            .request(Method::PUT, &format!("{pull_path}/merge"))
            .bearer_auth(token)
            .json(&json!({"sha": head, "merge_method": "merge"})))
    }

    // verus-boundary 13163f93c8ac84f5252206a24ea7a5c4f32d0df530472547c8e69ebd346606e4 Fetches configured and effective main rulesets and compares them with matches_proof_ruleset and ruleset_effective.
    async fn check_merge_rules(
        &self,
        installation: &str,
        repository: u64,
        slug: &str,
    ) -> Result<(), Failure> {
        let conflict = FailureCode::ProofRulesetConflict;
        let unavailable = FailureCode::ProofRulesetUnavailable;
        let app_id = self.github.app_id.parse::<u64>().map_err(|_| conflict)?;
        // GitHub omits bypass actors when the credential cannot edit the ruleset.
        let admin = self
            .github
            .repository_token(installation, repository, json!({"administration": "write"}))
            .await?;
        let prefix = format!("repos/{slug}");
        let rulesets = format!("{prefix}/rulesets");
        let (repo, list, effective): (Value, Vec<Value>, Vec<Value>) = tokio::try_join!(
            read(
                self.request(Method::GET, &prefix),
                StatusCode::OK,
                unavailable
            ),
            read(
                self.github
                    .request(Method::GET, &rulesets)
                    .bearer_auth(&admin)
                    .query(&[("includes_parents", "false"), ("per_page", "100")]),
                StatusCode::OK,
                unavailable,
            ),
            read(
                self.request(
                    Method::GET,
                    &format!("{prefix}/rules/branches/main?per_page=100")
                ),
                StatusCode::OK,
                unavailable,
            ),
        )?;
        if repo["id"] != repository
            || repo["full_name"] != slug
            || repo["private"] != false
            || repo["default_branch"] != "main"
            || list.len() >= 100
            || effective.len() >= 100
        {
            return Err(conflict.into());
        }
        let verify = |expected: Value| {
            let (list, effective, rulesets, admin) = (&list, &effective, &rulesets, &admin);
            async move {
                let mut candidates = list.iter().filter(|row| row["name"] == expected["name"]);
                let id = candidates
                    .next()
                    .and_then(|row| row["id"].as_u64())
                    .filter(|id| *id > 0)
                    .ok_or(conflict)?;
                if candidates.next().is_some() {
                    return Err(conflict.into());
                }
                let actual: Value = read(
                    self.github
                        .request(Method::GET, &format!("{rulesets}/{id}"))
                        .bearer_auth(admin),
                    StatusCode::OK,
                    unavailable,
                )
                .await?;
                if actual["id"] != id
                    || !matches_proof_ruleset(&actual, &expected)
                    || !ruleset_effective(effective, id, &expected)
                {
                    return Err(conflict.into());
                }
                Ok::<_, Failure>(())
            }
        };
        tokio::try_join!(
            verify(proof_ruleset(app_id)),
            verify(proof_update_ruleset(app_id))
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn is_test_origin(&self, url: &Url) -> bool {
        self.github.origin.scheme() == "http" && self.github.origin.origin() == url.origin()
    }
}

// verus-boundary a6cbcf5790585ac7ce514bdaccb1f2fa9a9788b3df2bbb3a4fe0635c6ec9d7fd Serializes the GitHub branch ruleset for the proof gate bound to the configured App id.
fn proof_ruleset(app_id: u64) -> Value {
    json!({
        "name": PROOF_RULESET,
        "target": "branch",
        "enforcement": "active",
        "bypass_actors": [],
        "conditions": {"ref_name": {"include": ["refs/heads/main"], "exclude": []}},
        "rules": [
            {"type": "deletion"},
            {"type": "non_fast_forward"},
            {"type": "pull_request", "parameters": {
                "required_approving_review_count": 0,
                "dismiss_stale_reviews_on_push": false,
                "require_code_owner_review": false,
                "require_last_push_approval": false,
                "required_review_thread_resolution": false,
                "allowed_merge_methods": ["merge"]
            }},
            {"type": "required_status_checks", "parameters": {
                "strict_required_status_checks_policy": true,
                "do_not_enforce_on_create": false,
                "required_status_checks": [{"context": PROOF_GATE_CONTEXT, "integration_id": app_id}]
            }}
        ]
    })
}

// verus-boundary b211b289a560f7a6bff8fc0c65f20ee1b8f0a0d6dd77e6e5588000ead2ad69b7 Serializes the GitHub main-update restriction and its pull-request-only App bypass.
fn proof_update_ruleset(app_id: u64) -> Value {
    json!({
        "name": PROOF_UPDATE_RULESET,
        "target": "branch",
        "enforcement": "active",
        "bypass_actors": [{"actor_id": app_id, "actor_type": "Integration", "bypass_mode": "pull_request"}],
        "conditions": {"ref_name": {"include": ["refs/heads/main"], "exclude": []}},
        "rules": [{"type": "update", "parameters": {"update_allows_fetch_and_merge": false}}]
    })
}

// verus-boundary 8ea262875405875dc5c9be3ec2acfd1cac8acdee8837d1cdb4898a832830e8e1 Resolves each required GitHub rule against its ruleset id and the checked same_rule parameter comparison.
fn ruleset_effective(rules: &[Value], id: u64, expected: &Value) -> bool {
    expected["rules"].as_array().is_some_and(|expected| {
        expected.iter().all(|rule| {
            rules
                .iter()
                .any(|actual| actual["ruleset_id"] == id && same_rule(actual, rule))
        })
    })
}

// verus-boundary aee743fa6c2185cc8f505ee241e4ad03e145299abf08169e4e0067dc613deb40 Decodes GitHub rules and applies proof_ruleset to their header, lengths and individual rule matches.
fn matches_proof_ruleset(actual: &Value, expected: &Value) -> bool {
    let (Some(actual_rules), Some(expected_rules)) =
        (actual["rules"].as_array(), expected["rules"].as_array())
    else {
        return false;
    };
    crate::repository_policy::proof_ruleset(
        [
            "name",
            "target",
            "enforcement",
            "bypass_actors",
            "conditions",
        ]
        .iter()
        .all(|key| actual[*key] == expected[*key]),
        actual_rules.len(),
        expected_rules.len(),
        expected_rules
            .iter()
            .all(|rule| actual_rules.iter().any(|actual| same_rule(actual, rule))),
    )
}

// verus-boundary bd0bc1f73a4549b2f179a4cc4a47e8e4bdcc91a087592b017d2bfcd022d28110 Compares JSON rule kinds and supplies explicit versus omitted provider parameters to rule_parameter.
fn same_rule(actual: &Value, expected: &Value) -> bool {
    actual["type"] == expected["type"]
        && expected["parameters"].as_object().is_none_or(|params| {
            params.iter().all(|(key, value)| {
                crate::repository_policy::rule_parameter(
                    &actual["parameters"][key] == value,
                    matches!(
                        key.as_str(),
                        "do_not_enforce_on_create" | "update_allows_fetch_and_merge"
                    ),
                    value == false,
                    actual["parameters"].get(key).is_none(),
                )
            })
        })
}

/// GitHub requests carry their installation gate through builder transformations.
/// Signed download redirects and OAuth requests do not use installation credentials.
pub(crate) struct RequestBuilder {
    http: reqwest::RequestBuilder,
    gate: Option<Gate>,
    tokens: Option<std::sync::Weak<TokenSlots>>,
}

impl RequestBuilder {
    // verus-boundary 9a4afa1bac3f4541f48bb3dc2073e14eab3b6f3fff273909ba09739b9d23b402 Wraps an external reqwest request without an installation quota gate.
    pub(crate) fn external(http: reqwest::RequestBuilder) -> Self {
        Self {
            http,
            gate: None,
            tokens: None,
        }
    }

    // verus-boundary 9626fc573db8ae82f1699e15498a2892533ace58deb92ea1a7d3fea9ee03457e Attaches the scoped bearer credential to the reqwest request builder.
    fn bearer_auth(self, token: impl std::fmt::Display) -> Self {
        Self {
            http: self.http.bearer_auth(token),
            ..self
        }
    }

    // verus-boundary 8db4c969b6d129bdab7146b1e5e09b92f014eb084fe17a581e3ee76dcec20c98 Serializes the supplied request body using reqwest JSON handling.
    pub(crate) fn json(self, value: &(impl Serialize + ?Sized)) -> Self {
        Self {
            http: self.http.json(value),
            ..self
        }
    }

    // verus-boundary 2d8164b32895a17e362ea3ee99ab5bd72fc3999beb0c4948534a078e90783c6b Serializes HTTP query parameters using the underlying reqwest builder.
    pub(crate) fn query(self, value: &(impl Serialize + ?Sized)) -> Self {
        Self {
            http: self.http.query(value),
            ..self
        }
    }

    // verus-boundary 4c236891472498acfacfb35ae9c602f5700304c652372c7d8401da95eef05690 Attaches the supplied reqwest header map to a provider request.
    pub(crate) fn headers(self, headers: HeaderMap) -> Self {
        Self {
            http: self.http.headers(headers),
            ..self
        }
    }

    #[cfg(test)]
    fn build(self) -> reqwest::Result<reqwest::Request> {
        self.http.build()
    }
}

impl GitHub {
    // verus-boundary 7ccd4ec3d5b9e035269dfb578322cd14f0bb369f630ac819d6dd9848cc7792bb Parses the deployment App id and RSA key and builds the non-redirecting, non-retrying HTTP client.
    pub fn new(settings: &crate::Settings) -> Result<Option<Self>, ConfigError> {
        let app = settings.get("GITHUB_APP_ID");
        let installation = settings.get("GITHUB_APP_INSTALLATION_ID");
        let key = settings.get("GITHUB_APP_PRIVATE_KEY");
        let (app_id, installation_id, key) = match (app, installation, key) {
            (None, None, None) => return Ok(None),
            (Some(app), Some(installation), Some(key)) => (app, installation, key),
            _ => return Err(ConfigError),
        };
        if !valid_id(app_id) || !valid_id(installation_id) {
            return Err(ConfigError);
        }
        let key = EncodingKey::from_rsa_pem(key.as_bytes()).map_err(|_| ConfigError)?;
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(REQUEST_TIMEOUT)
            .user_agent("lean4human-provisioning")
            .build()
            .map_err(|_| ConfigError)?;
        Ok(Some(Self {
            tokens: Arc::default(),
            comparisons: Mutex::default(),
            quota: None,
            http,
            origin: Url::parse("https://api.github.com/").expect("constant GitHub origin"),
            app_id: app_id.clone(),
            installation_id: installation_id.clone(),
            key,
            workflow_hook: WorkflowHook::from_settings(settings),
            file_routes: None,
        }))
    }

    // verus-boundary 04ffcfb64c83253bc74d04e32f52ca4fae95af47351224c8373062f94a878afe Attaches the installation-specific MongoDB quota actor to the GitHub client.
    pub(super) fn with_quota(mut self, db: &mongodb::Database) -> Result<Self, ConfigError> {
        self.quota = Some(Quota::start(db, &self.installation_id).map_err(|_| ConfigError)?);
        Ok(self)
    }

    // verus-boundary 2d0e983e20b4122d64d6bce62b6e391a7cf331b52e1182435ae655308a70ca60 Resolves a GitHub API-relative resource against the configured origin.
    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let url = self.origin.join(path).expect("fixed GitHub API path");
        self.request_url(method, url, "application/vnd.github+json")
    }

    // verus-boundary 97b929466399b358f493b4f49c62443b9a9e2c2f4031db54903d952926daedc3 Builds the HTTP request and attaches the installation gate for the requested API resource.
    fn request_url(&self, method: Method, url: Url, accept: &'static str) -> RequestBuilder {
        let gate = self
            .quota
            .as_ref()
            .filter(|_| url.origin() == self.origin.origin())
            .map(|actor| {
                Gate::new(
                    actor,
                    if url.path() == "/graphql" {
                        Bucket::Graphql
                    } else {
                        Bucket::Core
                    },
                    &self.installation_id,
                )
            });
        let tokens = (url.origin() == self.origin.origin()).then(|| Arc::downgrade(&self.tokens));
        let http = self
            .http
            .request(method, url)
            .header("accept", accept)
            .header("x-github-api-version", "2022-11-28");
        RequestBuilder { http, gate, tokens }
    }

    // verus-boundary e9a22c642a80a82a8c87cdb993f6067e7952ed97ec0e35ae3a98ab8408bbf167 Installs actor discovery for reads scoped to this GitHub App and installation.
    pub(super) fn configure_file_routes(
        &mut self,
        directory: mongodb::Collection<mongodb::bson::Document>,
        network: crate::actor_network::ActorNetwork,
        cache: Option<crate::stats_redis::SiteRedis>,
    ) {
        self.file_routes = Some(crate::file_routing::FileRoutes::new(
            &self.app_id,
            &self.installation_id,
            directory,
            network,
            cache,
        ));
    }

    // verus-boundary 564b0dee3ec95efd16a20779bbc0a3261dc269e30b2f422d199a735fa6cec481 Shuts down the file router and quota actor owned by this client.
    pub(super) async fn shutdown(&self) -> Result<(), ()> {
        let files = async {
            if let Some(routes) = &self.file_routes {
                routes.shutdown().await?;
            }
            Ok(())
        };
        let quota = async {
            if let Some(actor) = &self.quota {
                let stopped = actor.stop_gracefully().await;
                actor.wait_for_shutdown().await;
                stopped.map_err(|_| ())?;
            }
            Ok(())
        };
        let (files, quota) = tokio::join!(files, quota);
        files.and(quota)
    }

    // verus-boundary ed81240ef2b84a4a56cdd949ddad2355af8657761bbefb92630afaf9758fb28d Signs a time-bound RS256 App JWT with the configured installation key.
    fn app_jwt(&self) -> Result<String, Failure> {
        let now = jsonwebtoken::get_current_timestamp();
        jsonwebtoken::encode(
            &Header::new(Algorithm::RS256),
            &Claims {
                iat: now.saturating_sub(60),
                exp: now + 540,
                iss: &self.app_id,
            },
            &self.key,
        )
        .map_err(|_| FailureCode::InstallationUnavailable.into())
    }

    // verus-boundary 12a1f6a57962d45ca371d4369c616fed0d1f8288cc12de2ba2319c36cdf8cb4d Obtains the scoped write token, closes the GitHub pull request and checks the returned resource.
    pub(crate) async fn close_pull(
        &self,
        installation: &str,
        repository: u64,
        slug: &str,
        number: u64,
    ) -> Result<(), Failure> {
        let error = FailureCode::RepositoryUnavailable;
        let token = self
            .repository_token(installation, repository, json!({"pull_requests":"write"}))
            .await?;
        let pull: Value = read(
            self.request(Method::PATCH, &format!("repos/{slug}/pulls/{number}"))
                .bearer_auth(token)
                .json(&json!({"state":"closed"})),
            StatusCode::OK,
            error,
        )
        .await?;
        if pull["number"] != number
            || pull["base"]["repo"]["id"] != repository
            || pull["state"] != "closed"
        {
            return Err(error.into());
        }
        Ok(())
    }

    // verus-boundary 77375dc24d0bbc3aa031f663851ea434be91dd7de1567d82e0755a16bb6fbcfa Requests the repository-scoped token needed to read proof, pull request and workflow data.
    pub(crate) async fn proof_access(
        &self,
        installation: &str,
        repository: u64,
    ) -> Result<ProofAccess<'_>, Failure> {
        let token = self
            .repository_token(
                installation,
                repository,
                serde_json::json!({"actions": "read", "checks": "read", "contents": "read", "pull_requests": "read"}),
            )
            .await?;
        Ok(ProofAccess {
            repository,
            github: self,
            token,
        })
    }

    /// Upgrade only the registered portal hook on the repository covered by this token.
    // verus-boundary 9848ac5ed0b8082c3797e634ac50078a91ae96e290d06f6ef72c6c29e38a0ab7 Reads the bound webhook, updates the managed subscription when required and checks the returned event set.
    pub(super) async fn ensure_proof_hook_events(
        &self,
        verified: &super::VerifiedRepository,
        hook_id: &str,
        intent: &super::Intent,
    ) -> Result<(), Failure> {
        let conflict = FailureCode::WorkflowHookConflict;
        let repository = verified.id.parse::<u64>().map_err(|_| conflict)?;
        let id = hook_id
            .parse::<u64>()
            .ok()
            .filter(|id| *id > 0)
            .ok_or(conflict)?;
        let settings = self
            .workflow_hook
            .as_ref()
            .ok_or(FailureCode::WorkflowHookNotConfigured)?;
        let expected_url = super::Attempt::hook_url(settings, intent)?;
        let repo_url = crate::problems::repository_url(&verified.url).ok_or(conflict)?;
        let slug = repo_url.path().trim_start_matches('/');
        if slug.split_once('/').map(|(owner, _)| owner) != Some(repository_owner()) {
            return Err(conflict.into());
        }
        let path = format!("repos/{slug}/hooks/{id}");
        let token = self
            .repository_token(
                &verified.installation_id,
                repository,
                json!({"repository_hooks":"write"}),
            )
            .await?;
        let hook: Hook = read(
            self.request(Method::GET, &path).bearer_auth(&token),
            StatusCode::OK,
            FailureCode::WorkflowHookUnavailable,
        )
        .await?;
        if hook.id != id || !hook.managed(&expected_url) {
            return Err(conflict.into());
        }
        if hook.matches(&expected_url) {
            return Ok(());
        }
        let updated: Hook = read(
            self.request(Method::PATCH, &path)
                .bearer_auth(&token)
                .json(&json!({"add_events":["pull_request"]})),
            StatusCode::OK,
            FailureCode::WorkflowHookUnconfirmed,
        )
        .await?;
        if updated.id != id || !updated.matches(&expected_url) {
            return Err(conflict.into());
        }
        Ok(())
    }

    // verus-boundary 8ee475836f3c347dcf462d47841344d49ff15bbf1d141d202f17da374f7f60be Applies main-branch protection with the proof gate enabled and returns the confirmed ruleset id.
    pub(super) async fn ensure_proof_ruleset(
        &self,
        installation: &str,
        repository: &Repository,
        baseline: &str,
    ) -> Result<u64, Failure> {
        self.ensure_main_rules(installation, repository, baseline, true)
            .await
    }

    // verus-boundary a61882db84191b837f8c50e9de2d634411bd82349916e3e1d8192a80c9d93a55 Reuses listed rule IDs in this reconciliation, reads live rule details, and verifies effective rules and the main revision.
    async fn ensure_main_rules(
        &self,
        installation: &str,
        repository: &Repository,
        baseline: &str,
        proof_gate: bool,
    ) -> Result<u64, Failure> {
        let unavailable = FailureCode::ProofRulesetUnavailable;
        let conflict = FailureCode::ProofRulesetConflict;
        let token = self
            .repository_token(
                installation,
                repository.id,
                json!({"administration": "write", "contents": "read"}),
            )
            .await?;
        let path = format!("repos/{}/rulesets", repository.full_name);
        let app_id = self.app_id.parse::<u64>().map_err(|_| conflict)?;
        let proof = proof_ruleset(app_id);
        let updates = proof_update_ruleset(app_id);
        let list_rulesets = async || -> Result<Vec<Value>, Failure> {
            let list: Vec<Value> = read(
                self.request(Method::GET, &path)
                    .bearer_auth(&token)
                    .query(&[("includes_parents", "false"), ("per_page", "100")]),
                StatusCode::OK,
                unavailable,
            )
            .await?;
            // Avoid creating a rule when a truncated listing may already contain it.
            if list.len() >= 100 {
                return Err(unavailable.into());
            }
            Ok(list)
        };
        let read_ruleset =
            async |expected: &Value, list: &[Value]| -> Result<Option<u64>, Failure> {
                let mut ids = Vec::new();
                for row in list.iter().filter(|row| row["name"] == expected["name"]) {
                    let id = row["id"].as_u64().filter(|id| *id > 0).ok_or(conflict)?;
                    let rule: Value = read(
                        self.request(Method::GET, &format!("{path}/{id}"))
                            .bearer_auth(&token),
                        StatusCode::OK,
                        unavailable,
                    )
                    .await?;
                    if rule["id"] != id || !matches_proof_ruleset(&rule, expected) {
                        return Err(conflict.into());
                    }
                    ids.push(id);
                }
                Ok(ids.into_iter().min())
            };
        let ensure_ruleset =
            async |expected: &Value, list: &mut Vec<Value>| -> Result<u64, Failure> {
                // A listed name can locate the next rule. Refresh a missing name
                // before creating anything and always verify the live details.
                if !list.iter().any(|row| row["name"] == expected["name"]) {
                    *list = list_rulesets().await?;
                }
                if let Some(id) = read_ruleset(expected, list).await? {
                    return Ok(id);
                }
                let created: Result<Value, Failure> = read(
                    self.request(Method::POST, &path)
                        .bearer_auth(&token)
                        .json(expected),
                    StatusCode::CREATED,
                    unavailable,
                )
                .await;
                // Reconcile an ambiguous write by reading the actual rule. Preserve the
                // original failure if GitHub cannot yet confirm the desired state.
                *list = list_rulesets().await?;
                read_ruleset(expected, list)
                    .await?
                    .ok_or_else(|| created.err().unwrap_or_else(|| unavailable.into()))
            };
        let mut list = Vec::new();
        let proof_id = if proof_gate {
            Some(ensure_ruleset(&proof, &mut list).await?)
        } else {
            None
        };
        let updates_id = ensure_ruleset(&updates, &mut list).await?;
        let prefix = format!("repos/{}", repository.full_name);
        let (current, branch, rules): (Repository, Value, Vec<Value>) = tokio::try_join!(
            read(
                self.request(Method::GET, &prefix).bearer_auth(&token),
                StatusCode::OK,
                unavailable
            ),
            read(
                self.request(Method::GET, &format!("{prefix}/branches/main"))
                    .bearer_auth(&token),
                StatusCode::OK,
                unavailable
            ),
            read(
                self.request(
                    Method::GET,
                    &format!("{prefix}/rules/branches/main?per_page=100")
                )
                .bearer_auth(&token),
                StatusCode::OK,
                unavailable
            ),
        )?;
        let effective = ruleset_effective(&rules, updates_id, &updates)
            && proof_id.is_none_or(|id| id != updates_id && ruleset_effective(&rules, id, &proof));
        if current.id != repository.id
            || current.full_name != repository.full_name
            || current.private
            || current.default_branch != "main"
            || branch["protected"] != true
            || branch["commit"]["sha"] != baseline
            || !effective
        {
            return Err(conflict.into());
        }
        Ok(proof_id.unwrap_or(updates_id))
    }

    // verus-boundary 599de7570588b02ad54731cb2f3f25e7efea50862d8d21ccece6b1b26dd49857 Requests a read session with the permissions needed to fetch immutable GitHub workflow evidence.
    pub(super) async fn evidence_access(
        &self,
        installation: &str,
        repository: u64,
    ) -> Result<ReadSession<'_>, Failure> {
        let token = self
            .repository_token(
                installation,
                repository,
                serde_json::json!({"actions": "read", "contents": "read", "pull_requests": "read"}),
            )
            .await?;
        Ok(ReadSession::new(
            self,
            token,
            ReadScope::Evidence(repository),
        ))
    }

    // verus-boundary 4c72edaf3b077a86b236e5a534cc1019dfe0a71816513947e2173eee76a2231b Obtains a repository-scoped session for reading the target and its audit files.
    pub(super) async fn target_access(
        &self,
        installation: &str,
        repository: u64,
    ) -> Result<ReadSession<'_>, Failure> {
        let token = self
            .repository_token(
                installation,
                repository,
                serde_json::json!({"contents": "read"}),
            )
            .await?;
        Ok(ReadSession::new(self, token, ReadScope::Target(repository)))
    }

    // verus-boundary 51b12d5110746fb1b20c711f010eda88726e1890c146ec3cab8362ae08bbb64e Posts the requested repository id and permissions to the installation token endpoint.
    async fn repository_token(
        &self,
        installation: &str,
        repository: u64,
        permissions: serde_json::Value,
    ) -> Result<String, Failure> {
        if installation != self.installation_id || repository == 0 {
            return Err(FailureCode::InstallationScope.into());
        }
        self.scoped_token(
            Some(repository),
            permissions,
            FailureCode::InstallationTokenUnavailable,
        )
        .await
    }

    // verus-boundary 95e69b972903afee938772a11ca4042d1b9c26373e1de0308ed80fa36d09a35d Shares concurrent signing for identical scopes, removing failed, orphaned and expiring entries before selecting the slot.
    fn token_slot(&self, repository: Option<u64>, permissions: &Value) -> TokenSlot {
        let mut entries = self.tokens.lock().unwrap();
        let now = now_seconds();
        let key = (repository, permissions.to_string());
        let mut retained_others = 0;
        entries.retain(|scope, slot| match slot.get() {
            Some(Ok(grant))
                if crate::repository_policy::reusable_installation_token(grant.expires_at, now) =>
            {
                if scope == &key {
                    return true;
                }
                retained_others += 1;
                retained_others < TOKEN_CACHE_LIMIT
            }
            Some(_) => false,
            // An in-flight issuer must remain discoverable while its callers wait.
            None => Arc::strong_count(slot) > 1,
        });
        entries.entry(key).or_default().clone()
    }

    // verus-boundary 49f9343e5736e08c40a04b7a0bd194be02499e1b00bdccde6ac3d91ff57aebb7 Requests the exact repositories and permissions from the installation endpoint and reads the absolute GitHub expiry.
    async fn scoped_token(
        &self,
        repository: Option<u64>,
        mut permissions: Value,
        code: FailureCode,
    ) -> Result<String, Failure> {
        permissions.sort_all_objects();
        let slot = self.token_slot(repository, &permissions);
        let result = slot
            .get_or_init(|| async {
                let mut body = json!({"permissions":permissions});
                if let Some(id) = repository {
                    body["repository_ids"] = json!([id]);
                }
                let token: Token = read(
                    self.request(
                        Method::POST,
                        &format!("app/installations/{}/access_tokens", self.installation_id),
                    )
                    .bearer_auth(self.app_jwt()?)
                    .json(&body),
                    StatusCode::CREATED,
                    code,
                )
                .await?;
                let expires_at = token
                    .expires_at
                    .as_deref()
                    .and_then(|s| {
                        time::OffsetDateTime::parse(
                            s,
                            &time::format_description::well_known::Rfc3339,
                        )
                        .ok()
                    })
                    .map(|date| date.unix_timestamp());
                if token.token.is_empty() || expires_at.is_some_and(|at| at <= now_seconds()) {
                    return Err(code.into());
                }
                let fingerprint =
                    ring::digest::digest(&ring::digest::SHA256, token.token.as_bytes());
                Ok(GrantedToken {
                    secret: token.token,
                    expires_at,
                    fingerprint,
                })
            })
            .await;
        match result {
            Ok(grant) => Ok(grant.secret.clone()),
            Err(failure) => Err(Failure {
                code,
                ..failure.clone()
            }),
        }
    }

    // verus-boundary 9d824e98f11d39403d4ef6d2c1b84c61ede22cbf554618011fd3d8cd65862ce9 Reads the App installation, applies can_generate to its scope and permissions, and obtains the generation token.
    pub async fn installation(&self) -> Result<Session<'_>, Failure> {
        let jwt = self.app_jwt()?;
        let path = format!("app/installations/{}", self.installation_id);
        let installation: Installation = read(
            self.request(Method::GET, &path).bearer_auth(&jwt),
            StatusCode::OK,
            FailureCode::InstallationUnavailable,
        )
        .await?;
        if !crate::publication_policy::can_generate(crate::publication_policy::Installation {
            owner: installation.account.owner.login == repository_owner(),
            owner_id: installation.account.owner.id,
            organization: installation.account.kind == "Organization",
            app: installation.app_id.to_string() == self.app_id,
            installation: installation.id.to_string() == self.installation_id,
            all_repositories: installation.repository_selection == "all",
            active: installation.suspended_at.is_none(),
            metadata: installation.permissions.metadata.as_deref() == Some("read"),
            creation: installation.permissions.repository_creation.as_deref() == Some("write"),
            contents: matches!(
                installation.permissions.contents.as_deref(),
                Some("read" | "write")
            ),
        }) {
            return Err(FailureCode::InstallationScope.into());
        }
        if installation.permissions.repository_hooks.as_deref() != Some("write") {
            return Err(FailureCode::WorkflowHookScope.into());
        }
        let token = self
            .scoped_token(
                None,
                json!({
                    "metadata":"read", "contents":"read", "repository_creation":"write"
                }),
                FailureCode::InstallationTokenUnavailable,
            )
            .await?;
        Ok(Session {
            reader: ReadSession::new(self, token, ReadScope::Generate),
            owner_id: installation.account.owner.id.to_string(),
            installation_id: installation.id.to_string(),
        })
    }
}

// verus-boundary 3fa66d517611ba17cd90515579961f720d37f203ac019ea3fe101926338ecd16 Decode one HTTP entity tag and its compact commit and check the validator using branch_validator_usable.
fn branch_validator(bytes: &[u8]) -> Option<(reqwest::header::HeaderValue, Commit)> {
    let (tag, prior): (String, Commit) = serde_json::from_slice(bytes).ok()?;
    let opaque = tag
        .strip_prefix("W/")
        .unwrap_or(&tag)
        .strip_prefix('"')?
        .strip_suffix('"')?;
    if !crate::repository_policy::branch_validator_usable(
        opaque
            .bytes()
            .all(|byte| byte == 0x21 || (0x23..=0x7e).contains(&byte)),
        valid_sha(&prior.sha),
        valid_sha(&prior.commit.tree.sha),
    ) {
        return None;
    }
    Some((reqwest::header::HeaderValue::from_str(&tag).ok()?, prior))
}

impl<'a> ReadSession<'a> {
    // verus-boundary bd6c1005bc674d4f8cc22391b473fdd4c5d2a6f866ee6a12b02e36085c015291 Bind serialized metadata coordinates to the current deployment, installation, read scope and user grant.
    fn metadata(
        &self,
        grant: &Option<String>,
        coordinates: impl Serialize,
    ) -> Option<super::file_reads::RedisFile<'_>> {
        let redis = self.github.file_routes.as_ref()?.cache.as_ref()?;
        Some(super::file_reads::RedisFile::new(
            redis,
            &(
                &self.github.app_id,
                &self.github.installation_id,
                self.scope,
                grant,
                coordinates,
            ),
        ))
    }

    // verus-boundary b1e86a910d6c6b2898edfeca13ca224f821df4e61f9dbe541d43d925b773d7a2 Selects an unexpired scoped comparison cell and applies body_fits to FIFO retention.
    fn comparison_cell(
        &self,
        repository: u64,
        from: &str,
        to: &str,
        grant: Option<String>,
    ) -> Arc<OnceCell<bool>> {
        let mut entries = self.github.comparisons.lock().unwrap();
        let now = Instant::now();
        while entries.front().is_some_and(|entry| entry.expires <= now) {
            entries.pop_front();
        }
        if let Some(entry) = entries.iter().find(|entry| {
            crate::repository_policy::reusable_ancestry(
                entry.scope == self.scope && entry.grant == grant,
                entry.repository == repository,
                entry.from == from,
                entry.to == to,
                entry.expires > now,
            )
        }) {
            return entry.result.clone();
        }
        if !crate::repository_policy::body_fits(entries.len(), 1, ANCESTOR_LIMIT) {
            entries.pop_front();
        }
        let result = Arc::new(OnceCell::new());
        entries.push_back(Comparison {
            repository,
            scope: self.scope,
            grant,
            from: from.into(),
            to: to.into(),
            expires: now + ANCESTOR_LIFETIME,
            result: result.clone(),
        });
        result
    }

    // verus-boundary 9ea49da92594d2b21fdc51b17261abf491a51459262e6312505f9486bcd2a4bb Authenticates the scoped repository read, checks fixed revisions and projects the verified compare response through ancestor_result.
    pub(super) async fn ancestor(
        &self,
        repo: &Repository,
        from: &str,
        to: &str,
    ) -> Result<bool, Failure> {
        let code = FailureCode::TargetReadUnavailable;
        if !self.scope.covers(repo.id) {
            return Err(FailureCode::InstallationScope.into());
        }
        if !valid_sha(from) || !valid_sha(to) {
            return Err(code.into());
        }
        if from == to {
            return Ok(true);
        }
        let grant = delegate::fingerprint(self.github.quota.is_some()).await;
        let cell = self.comparison_cell(repo.id, from, to, grant.clone());
        let mut fetched = false;
        let result = cell
            .get_or_try_init(|| async {
                let mut cached = self.metadata(&grant, ("ancestor", repo.id, from, to));
                if let Some(entry) = &cached {
                    match entry.load().await {
                        Ok(Some(bytes)) => {
                            if let Ok(value) = serde_json::from_slice::<bool>(&bytes) {
                                crate::telemetry::cache_lookup("ancestry", "hit");
                                tracing::info!(
                                    event = "github_ancestry_redis_hit",
                                    repository_id = repo.id
                                );
                                return Ok::<bool, Failure>(value);
                            }
                            crate::telemetry::cache_lookup("ancestry", "error");
                        }
                        Ok(None) => crate::telemetry::cache_lookup("ancestry", "miss"),
                        Err(_) => {
                            crate::telemetry::cache_lookup("ancestry", "error");
                            cached = None;
                        }
                    }
                } else {
                    crate::telemetry::cache_lookup("ancestry", "bypass");
                }
                fetched = true;
                let path = format!("repositories/{}/compare/{from}...{to}?per_page=1", repo.id);
                let request = self
                    .github
                    .request(Method::GET, &path)
                    .bearer_auth(&self.token);
                let response = send(request, code).await?;
                let actual = response
                    .extensions()
                    .get::<delegate::UserFingerprint>()
                    .map(|f| &f.0);
                if actual != grant.as_ref() {
                    cached = None;
                    self.github
                        .comparisons
                        .lock()
                        .unwrap()
                        .retain(|entry| !Arc::ptr_eq(&entry.result, &cell));
                }
                let response: Value = decode(response, StatusCode::OK, code).await?;
                let merge_base = response["merge_base_commit"]["sha"].as_str();
                let value = crate::repository_policy::ancestor_result(
                    response["base_commit"]["sha"] == from,
                    merge_base.is_some_and(valid_sha),
                    merge_base == Some(from),
                )
                .ok_or_else(|| Failure::from(code))?;
                if let Some(entry) = cached {
                    entry.fill(if value { b"true" } else { b"false" }).await;
                }
                Ok(value)
            })
            .await?;
        if !fetched {
            tracing::info!(
                event = "github_ancestry_reused",
                installation_id = self.github.installation_id.as_str(),
                repository_id = repo.id
            );
        }
        Ok(*result)
    }

    // verus-boundary 8b3c8b0ca0ba49a514b2d74c0e36ed7e313d570e6dc09bf248fc2717f876ca88 Stores the scoped GitHub token and allocates the session's pinned-file cache.
    pub(super) fn new(github: &'a GitHub, token: String, scope: ReadScope) -> Self {
        Self {
            github,
            token,
            scope,
            files: Default::default(),
        }
    }

    // verus-boundary 89de137bc796d0cd2a2ba6e2f92d11791ff19760ee2118641cb4e3119fd299ca Checks the session scope and constructs a shared actor-routing key for a pinned GitHub file.
    pub(super) fn shared_file(
        &self,
        repository: u64,
        revision: &str,
        path: &str,
    ) -> Result<Option<(&crate::file_routing::FileRoutes, FileKey)>, Failure> {
        if !self.scope.covers(repository) {
            return Err(FailureCode::InstallationScope.into());
        }
        Ok(self.github.file_routes.as_deref().map(|routes| {
            (
                routes,
                FileKey {
                    app: self.github.app_id.clone(),
                    installation: self.github.installation_id.clone(),
                    scope: self.scope,
                    repository,
                    revision: revision.into(),
                    path: path.into(),
                },
            )
        }))
    }

    // verus-boundary 3dc252fc6d5980bf10e43ba79ccdfe15a196e1db45d0c9f9785c3c6a88059317 Looks up the in-session OnceCell cache by repository, immutable revision and path.
    pub(super) fn pinned_file(&self, repo: u64, revision: &str, path: &str) -> Option<FileRead> {
        if !valid_sha(revision) {
            return None;
        }
        let key = (repo, revision.to_owned(), path.to_owned());
        Some(self.files.lock().unwrap().entry(key).or_default().clone())
    }

    // verus-boundary 5011ba566fdd6dffd76e70403aea40716c299831643845795ba7b49284321888 Binds public_contents evidence from installation metadata to one exact GitHub path and ref before routing the cache miss.
    pub(super) async fn read_target_file(
        &self,
        repo: &Repository,
        revision: &str,
        path: &str,
        named: bool,
        fetch: impl std::future::Future<Output = Result<Vec<u8>, Failure>>,
    ) -> Result<Vec<u8>, Failure> {
        let shared = self.shared_file(repo.id, revision, path)?;
        let safe = |part: &str| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        };
        let public = crate::repository_policy::public_contents(
            named,
            self.github.quota.is_some(),
            repo.owner.login == repository_owner()
                && repo
                    .full_name
                    .split_once('/')
                    .is_some_and(|(owner, name)| owner == repository_owner() && safe(name)),
            repo.private,
            repo.visibility.as_deref() == Some("public"),
            valid_sha(revision),
            path.split('/').all(safe),
        );
        let target = public.then(|| delegate::PublicFile {
            path: format!("/repos/{}/contents/{path}", repo.full_name),
            query: format!("ref={revision}"),
        });
        if let Some((routes, key)) = shared {
            return Box::pin(routes.read_target(key, target, fetch)).await;
        }
        match target {
            Some(file) => file.route(fetch).await.1.await,
            None => fetch.await,
        }
    }

    // verus-boundary 22354eab5b55680f37ad26c583fe647171129f441a7ba808298f237db455ff82 Sends the scoped GitHub GraphQL query and applies workspace_commit_matches to its immutable repository and commit evidence.
    pub(super) async fn workspace_files(
        &self,
        repo: &Repository,
        revision: &str,
        paths: &[&str],
    ) -> Result<Option<Value>, Failure> {
        let code = FailureCode::TargetReadUnavailable;
        let (owner, name) = repo.full_name.split_once('/').ok_or(code)?;
        let mut variables = json!({"owner":owner,"name":name,"revision":revision});
        let mut query = String::from(
            "query WorkspaceFiles($owner:String!, $name:String!, $revision:GitObjectID!",
        );
        let mut fields = String::new();
        for (index, path) in paths.iter().enumerate() {
            let alias = format!("file{index}");
            query.push_str(&format!(", ${alias}:String!"));
            fields.push_str(&format!(
                " {alias}:file(path:${alias}) {{ ...WorkspaceEntry }}"
            ));
            variables[alias] = json!(path);
        }
        query.push_str(
            ") { rateLimit { cost } repository(owner:$owner, name:$name) {
            fullDatabaseId object(oid:$revision) { ... on Commit { oid",
        );
        query.push_str(&fields);
        query.push_str(
            " } } } } fragment WorkspaceEntry on TreeEntry { path mode object {
            ... on Blob { oid byteSize isBinary isTruncated text } } }",
        );
        let request = self
            .github
            .request(Method::POST, "graphql")
            .bearer_auth(&self.token)
            .json(&json!({"query":query,"variables":variables}));
        // A GraphQL-only failure can recover through Contents. The fresh core
        // admission below observes any installation-wide deadline before I/O.
        let (result, _) = super::with_rate_limit(Box::pin(read_graphql_bounded(
            request,
            "WorkspaceFiles",
            code,
            REST_JSON_LIMIT,
        )))
        .await;
        let Ok((mut body, response)) = result else {
            return Ok(None);
        };
        let repository = body
            .pointer_mut("/data/repository")
            .ok_or_else(|| response.clone())?;
        if !crate::repository_policy::workspace_commit_matches(
            repository["fullDatabaseId"]
                .as_str()
                .and_then(|id| id.parse::<u64>().ok())
                == Some(repo.id),
            repository["object"]["oid"] == revision,
        ) {
            return Err(response);
        }
        let commit = repository["object"].take();
        tracing::info!(
            event = "github_workspace_files",
            repository_id = repo.id,
            revision,
            graphql_cost = body["data"]["rateLimit"]["cost"].as_u64()
        );
        Ok(Some(commit))
    }

    // verus-boundary 49b575683abb900b672d1a79cc282e338cf41551e029d56a8f246b772ef5b0dd Checks the selected template name and repository identity before reading its main commit and root tree.
    pub(super) async fn template_pin(&self) -> Result<TemplatePin, Failure> {
        let (template, expected_id) = template_source(repository_owner());
        let repo: Repository = read(
            self.github
                .request(Method::GET, &format!("repos/{template}"))
                .bearer_auth(&self.token),
            StatusCode::OK,
            FailureCode::TemplateUnavailable,
        )
        .await?;
        if repo.id != expected_id
            || repo.private
            || repo.full_name != template
            || repo.default_branch != "main"
            || repo.visibility.as_deref().is_some_and(|v| v != "public")
        {
            return Err(FailureCode::TemplateUnavailable.into());
        }
        if !repo.is_template {
            return Err(FailureCode::TemplateNotEnabled.into());
        }
        // Bind the read to the verified repository and the branch, even if a tag is also named main.
        let commit = self
            .branch_commit(
                &format!("repositories/{}", repo.id),
                "refs/heads/main",
                FailureCode::TemplateUnavailable,
            )
            .await?;
        Ok(TemplatePin {
            id: repo.id.to_string(),
            commit_sha: commit.sha,
            tree_sha: commit.commit.tree.sha,
        })
    }

    // verus-boundary faf92ccad26af71fc8944200a4d07aff7b6f2390230e624ab7fa64f714ec3686 Sends the scoped branch lookup and decodes the provider's commit response.
    async fn branch_commit(
        &self,
        repo_path: &str,
        branch: &str,
        error: FailureCode,
    ) -> Result<Commit, Failure> {
        if branch.is_empty() || matches!(branch, "." | "..") {
            return Err(error.into());
        }
        let grant = delegate::fingerprint(self.github.quota.is_some()).await;
        let mut cached = self.metadata(&grant, ("branch", repo_path, branch));
        let prior = if let Some(entry) = &cached {
            match entry.load().await {
                Ok(bytes) => bytes.as_deref().and_then(branch_validator),
                Err(_) => {
                    cached = None;
                    None
                }
            }
        } else {
            None
        };
        let (commit, etag) = self
            .read_branch(repo_path, branch, error, prior, grant)
            .await?;
        if let (Some(entry), Some(tag)) = (cached, etag) {
            if let Ok(bytes) = serde_json::to_vec(&(tag, &commit)) {
                entry.store(&bytes, true).await;
            }
        }
        Ok(commit)
    }

    // verus-boundary bc8e7bdc7caa8cba6db9bfe02be5f44d92daafd490d932f8b3b688065b109e49 Send the scoped GitHub GET with one If-None-Match and require branch_revalidated before using the matching cached commit.
    async fn read_branch(
        &self,
        repo_path: &str,
        branch: &str,
        error: FailureCode,
        prior: Option<(reqwest::header::HeaderValue, Commit)>,
        grant: Option<String>,
    ) -> Result<(Commit, Option<String>), Failure> {
        let mut request = self.branch_commit_request(repo_path, branch);
        if let Some((validator, _)) = &prior {
            let mut headers = HeaderMap::new();
            headers.insert(reqwest::header::IF_NONE_MATCH, validator.clone());
            request = request.headers(headers);
        }
        let response = send(request, error).await?;
        let actual = response
            .extensions()
            .get::<delegate::UserFingerprint>()
            .map(|f| &f.0);
        let same_grant = grant.as_ref() == actual;
        if crate::repository_policy::branch_revalidated(
            response.status().as_u16(),
            prior.is_some(),
            same_grant,
        ) {
            tracing::info!(event = "github_branch_revalidated", installation_id = %self.github.installation_id);
            return Ok((prior.ok_or(error)?.1, None));
        }
        let tag = response
            .headers()
            .get(reqwest::header::ETAG)
            .filter(|_| same_grant)
            .and_then(|tag| tag.to_str().ok())
            .map(str::to_owned);
        Ok((decode_commit(response, error).await?, tag))
    }

    // verus-boundary 736d1927013c5d75c196218756233114a012adbb4e0f48104922fa24d09d1e37 Builds the authenticated branch lookup using URL path segments to escape the revision.
    fn branch_commit_request(&self, repo_path: &str, branch: &str) -> RequestBuilder {
        let mut url = self
            .github
            .origin
            .join(repo_path)
            .expect("fixed GitHub repository path");
        url.path_segments_mut()
            .expect("GitHub origin is hierarchical")
            .push("commits")
            .push(branch);
        self.github
            .request_url(Method::GET, url, "application/vnd.github+json")
            .bearer_auth(&self.token)
    }

    // verus-boundary f045253473fadf5eaad1c4e20ede109959a762f621b890de49e2c108b50a2b86 Builds a token-authenticated GET against the exact repository-relative target resource.
    pub(super) fn target_read(&self, repository: &Repository, path: &str) -> RequestBuilder {
        self.github
            .request(
                Method::GET,
                &format!("repos/{}/{path}", repository.full_name),
            )
            .bearer_auth(&self.token)
    }

    // verus-boundary 331aad2b9dd0277bcc195cd5ae4411dca5d6389d1cb24ed6f06324e963f87dba Constructs a scoped Contents GET by immutable repository ID for a workspace file.
    pub(super) fn workspace_contents(&self, repo: &Repository, path: &str) -> RequestBuilder {
        self.github
            .request(
                Method::GET,
                &format!("repositories/{}/contents/{path}", repo.id),
            )
            .bearer_auth(&self.token)
    }

    // verus-boundary 4cec70fe0cc9128285056d537dfd7304b21cd032608bfb293ab7410d934cbfa5 Parses GitHub's release redirect and validates its origin and credentials before constructing the download.
    pub(super) fn release_asset_request(&self, location: &str) -> Option<RequestBuilder> {
        let url = Url::parse(location).ok()?;
        crate::repository_policy::asset_redirect(
            url.origin().ascii_serialization() == "https://release-assets.githubusercontent.com",
            !url.username().is_empty(),
            url.password().is_some(),
        )
        .then(|| {
            self.github
                .request_url(Method::GET, url, "application/vnd.github+json")
        })
    }

    // verus-boundary f8ac847dbc49aa23ba7df55fb7c918d77c13c0cd9b5f1eddb965d0e169f2cb30 Reads the named repository, preserving HTTP 404 as an absent value.
    pub async fn repository(&self, name: &str) -> Result<Option<Repository>, Failure> {
        let error = FailureCode::RepositoryUnavailable;
        let response = self.repository_response(name).await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        decode(response, StatusCode::OK, error).await.map(Some)
    }

    // verus-boundary ce009bdc8a86d651070200d3b422d2555dd971136f3e44407ba5e67c5b5968ea Fetches a required repository and maps a missing response to the operation-specific failure.
    pub(super) async fn existing_repository(
        &self,
        name: &str,
        missing: FailureCode,
    ) -> Result<Repository, Failure> {
        let response = self.repository_response(name).await?;
        let code = if response.status() == StatusCode::NOT_FOUND {
            missing
        } else {
            FailureCode::RepositoryUnavailable
        };
        decode(response, StatusCode::OK, code).await
    }

    // verus-boundary 3f97eca98d85ef1ea0e81e57c35f999e27d8be1c8a3c60fc0ca9ece455c53206 Sends the authenticated lookup under the deployment's configured repository owner.
    async fn repository_response(&self, name: &str) -> Result<Response, Failure> {
        let request = self
            .github
            .request(Method::GET, &format!("repos/{}/{name}", repository_owner()))
            .bearer_auth(&self.token);
        send(request, FailureCode::RepositoryUnavailable).await
    }

    // verus-boundary 579dbd8f0cc85c6c945dd379dc07e362ca1d7a4cbbb810a46f7915aebb05c608 Reads the repository's declared default branch through the scoped GitHub session.
    pub async fn initial_commit(&self, repository: &Repository) -> Result<Commit, Failure> {
        // Read by immutable repository ID so replacement of the name cannot substitute a tree.
        self.branch_commit(
            &format!("repositories/{}", repository.id),
            &repository.default_branch,
            FailureCode::InitialTreeUnavailable,
        )
        .await
    }

    // verus-boundary a82f4706bd7b91507c952448a4450cb53a5a0cb9ebec0d38bba0b41bd02f613f Reads the branch under a single Tokio deadline, applies the verified visibility retry schedule and confirms the returned commit with scoped ancestry.
    pub(super) async fn confirm_target_commit(
        &self,
        repository: &Repository,
        stage: &str,
        parent: &str,
        created: &str,
    ) -> Result<Commit, Failure> {
        use crate::repository_policy::{
            branch_visibility_retry_offset_ms, target_commit_confirmed,
        };
        let error = FailureCode::TargetInitializationUnconfirmed;
        let started = Instant::now();
        let deadline = started + REQUEST_TIMEOUT;
        let mut scheduled = started;
        let mut last_head = None;
        let mut retry = 0;
        let log_failure = |observed: Option<&str>, reason: &str| {
            log_target_commit_failure(repository, stage, parent, created, observed, reason);
        };
        loop {
            let read = async {
                tokio::time::sleep_until(scheduled).await;
                self.initial_commit(repository).await
            };
            let commit = tokio::select! {
                biased;
                _ = tokio::time::sleep_until(deadline) => {
                    log_failure(last_head.as_deref(), "readback_deadline");
                    return Err(error.into());
                },
                result = read => result.inspect_err(|_| {
                    log_failure(last_head.as_deref(), "branch_read");
                })?,
            };
            let distinct_write = created != parent;
            let advanced = commit.sha != parent;
            if let Some(offset) =
                branch_visibility_retry_offset_ms(distinct_write && !advanced, retry)
            {
                last_head = Some(commit.sha);
                scheduled = started + Duration::from_millis(offset);
                retry += 1;
                continue;
            }
            let includes_write = if distinct_write && advanced {
                tokio::select! {
                    biased;
                    _ = tokio::time::sleep_until(deadline) => {
                        log_failure(Some(&commit.sha), "ancestry_deadline");
                        return Err(error.into());
                    },
                    result = self.ancestor(repository, created, &commit.sha) => {
                        result.inspect_err(|_| log_failure(Some(&commit.sha), "ancestry_read"))?
                    },
                }
            } else {
                false
            };
            if target_commit_confirmed(distinct_write, advanced, includes_write) {
                return Ok(commit);
            }
            let reason = if !distinct_write {
                "write_returned_parent"
            } else if !advanced {
                "old_head_retry_exhausted"
            } else {
                "unrelated_head"
            };
            log_failure(Some(&commit.sha), reason);
            return Err(error.into());
        }
    }

    // verus-boundary 524e1d17172657c972da412a1d52b8ee4d25ab2bd883d34a084fb780fcfb8a6a Reads the persisted repository's branch once under a bounded HTTP deadline; MongoDB schedules subsequent probes.
    pub(super) async fn initial_commit_after_creation(
        &self,
        repository: &Repository,
    ) -> Result<Commit, Failure> {
        let code = FailureCode::InitialTreeUnavailable;
        let branch = &repository.default_branch;
        if branch.is_empty() || matches!(branch.as_str(), "." | "..") {
            return Err(code.into());
        }
        let path = format!("repositories/{}", repository.id);
        read_initial_commit(
            self.branch_commit_request(&path, branch),
            Instant::now() + REQUEST_TIMEOUT,
        )
        .await
        .unwrap_or_else(|| Err(code.into()))
    }
}

// verus-boundary 613c9b78277e38140714a999703fc5702d58a6707b40e3cac56d3bd10ba0b6fc Reports the scoped repository and fixed commit identities without recording publication contents or credentials.
pub(super) fn log_target_commit_failure(
    repository: &Repository,
    stage: &str,
    parent: &str,
    created: &str,
    observed: Option<&str>,
    reason: &str,
) {
    tracing::warn!(
        event = "github_target_commit_unconfirmed",
        repository_id = repository.id,
        repository = repository.full_name.as_str(),
        stage,
        parent_sha = parent,
        expected_sha = created,
        observed_sha = observed,
        reason,
    );
}

impl Session<'_> {
    // verus-boundary 8d447d7d821ac2024768666e9cc8ccb6a14227ee3562ae0ac11fc464dadb37aa Applies the verified pages decision to GitHub Pages reads, creation and update responses.
    pub(super) async fn ensure_workflow_pages(
        &self,
        repository: &Repository,
    ) -> Result<(), Failure> {
        let github = self.reader.github;
        let error = FailureCode::PagesConfigurationUnavailable;
        let token = github
            .repository_token(
                &self.installation_id,
                repository.id,
                json!({"pages": "write", "administration": "write"}),
            )
            .await?;
        let path = format!("repos/{}/pages", repository.full_name);
        let request = |method| github.request(method, &path).bearer_auth(&token);
        let site = send(request(Method::GET), error).await?;
        let missing = site.status() == StatusCode::NOT_FOUND;
        let config = if missing {
            Value::Null
        } else {
            decode(site, StatusCode::OK, error).await?
        };
        use crate::publication_policy::{pages, Pages};
        let workflow = json!({"build_type": "workflow"});
        let site: Value = match pages(
            missing,
            config["build_type"] == "workflow",
            config["build_type"] == "legacy",
        ) {
            Pages::Create => {
                read(
                    request(Method::POST).json(&workflow),
                    StatusCode::CREATED,
                    error,
                )
                .await?
            }
            Pages::Reuse => config,
            Pages::Update => {
                let response = send(request(Method::PUT).json(&workflow), error).await?;
                expect_status(response, StatusCode::NO_CONTENT, error).await?;
                read(request(Method::GET), StatusCode::OK, error).await?
            }
            Pages::Reject => return Err(error.into()),
        };
        if site["build_type"] != "workflow" {
            return Err(error.into());
        }
        if repository
            .homepage
            .as_deref()
            .unwrap_or_default()
            .is_empty()
        {
            let homepage = site["html_url"]
                .as_str()
                .filter(|url| !url.is_empty())
                .ok_or(error)?;
            let updated: Repository = read(
                github
                    .request(Method::PATCH, &format!("repos/{}", repository.full_name))
                    .bearer_auth(&token)
                    .json(&json!({"homepage": homepage})),
                StatusCode::OK,
                error,
            )
            .await?;
            if updated.id != repository.id || updated.homepage.as_deref() != Some(homepage) {
                return Err(error.into());
            }
        }
        Ok(())
    }

    // verus-boundary 2ccbf5eb9d61b2e9b58088374f6538c9769dd00f60f6db67cb122aa54d25503e Applies and reads back the main update restriction for a review before its proof gate exists.
    pub(super) async fn protect_review_merge(
        &self,
        repository: &Repository,
        base: &str,
    ) -> Result<(), Failure> {
        self.reader
            .github
            .ensure_main_rules(&self.installation_id, repository, base, false)
            .await
            .map(|_| ())
    }

    // verus-boundary 49b2ddb91e4ecda1be0929083a763ca97b9aded1ef1eb7a71d510c88f61096d9 Obtains repository-scoped contents and pull-request write permissions for the review transaction.
    pub(super) async fn source_review_token(
        &self,
        repository: &Repository,
    ) -> Result<String, Failure> {
        self.reader
            .github
            .repository_token(
                &self.installation_id,
                repository.id,
                json!({"contents":"write","pull_requests":"write"}),
            )
            .await
    }

    // verus-boundary 4d5e37a47af7be7ed63aed68c1c28dee5dbdb184e711cde5f38f5041f536bbdf Constructs an authenticated repository-relative request for the review token.
    pub(super) fn review_request(
        &self,
        repository: &Repository,
        token: &str,
        method: Method,
        path: &str,
    ) -> RequestBuilder {
        self.reader
            .github
            .request(method, &format!("repos/{}/{path}", repository.full_name))
            .bearer_auth(token)
    }
    // verus-boundary 9096c5f2823c543c86ab66a60ed344dddf6ca81dd7a103aeeafb7e728fe3800f Marks a draft pull ready through GitHub GraphQL and checks the returned node and head.
    pub(super) async fn ready_source_review(
        &self,
        token: &str,
        node: &str,
        head: &str,
    ) -> Result<(), Failure> {
        let error = FailureCode::TargetInitializationUnconfirmed;
        let response = read_graphql(
            self.reader.github.request(Method::POST, "graphql").bearer_auth(token).json(&json!({
                "query": "mutation($id: ID!) { markPullRequestReadyForReview(input: {pullRequestId: $id}) { pullRequest { id isDraft headRefOid } } }",
                "variables": {"id": node}
            })),
            "markPullRequestReadyForReview",
            error,
        ).await?;
        let pull = &response["data"]["markPullRequestReadyForReview"]["pullRequest"];
        if !crate::repository_policy::ready_pull(
            pull["id"] == node,
            pull["isDraft"] != false,
            pull["headRefOid"] == head,
        ) {
            return Err(error.into());
        }
        Ok(())
    }

    // verus-boundary 242ce19f78e330e50025400ea89c40fa3dcbda90fc40ec7c97bc2c0c04aea04d Obtains the repository-scoped contents write grant before claiming the pending input.
    pub(super) async fn problem_input_token(
        &self,
        repository: &Repository,
    ) -> Result<String, Failure> {
        self.reader
            .github
            .repository_token(
                &self.installation_id,
                repository.id,
                json!({"contents":"write"}),
            )
            .await
    }

    // GitHub Contents can compare the old blob but cannot guard the branch head.
    // Check the returned parent before handing the commit to the publication worker.
    // verus-boundary 17d5d5c44905e6c79fa02d4eb33a7034b025eaeed66322a9ab4d7e3bf927fd05 Sends one GitHub Contents PUT and applies problem_input_status and problem_input_confirmed to the response.
    pub(super) async fn put_problem_input(
        &self,
        repository: &Repository,
        token: &str,
        bytes: &[u8],
        previous_blob: Option<&str>,
        expected_head: &str,
    ) -> Result<String, Failure> {
        use base64::{engine::general_purpose::STANDARD, Engine};

        if !valid_sha(expected_head) || previous_blob.is_some_and(|sha| !valid_sha(sha)) {
            return Err(FailureCode::TargetWorkspaceConflict.into());
        }
        let mut body = json!({
            "branch": repository.default_branch,
            "message": "Publish Lean4Human problem.json",
            "content": STANDARD.encode(bytes),
        });
        if let Some(sha) = previous_blob {
            body["sha"] = json!(sha);
        }
        let status = crate::repository_policy::problem_input_status(previous_blob.is_some());
        let status = StatusCode::from_u16(status).expect("GitHub Contents response status");
        let github = self.reader.github;
        let error = FailureCode::TargetInitializationUnconfirmed;
        let response: Value = read(
            github
                .request(
                    Method::PUT,
                    &format!("repos/{}/contents/problem.json", repository.full_name),
                )
                .bearer_auth(token)
                .json(&body),
            status,
            error,
        )
        .await?;
        let content = &response["content"];
        let commit = &response["commit"];
        let sha = commit["sha"].as_str().ok_or(error)?;
        let parents = commit["parents"].as_array().map(Vec::as_slice);
        if crate::repository_policy::problem_input_confirmed(
            content["type"] == "file",
            content["path"] == "problem.json",
            content["sha"] == super::target::git_blob_oid(bytes),
            matches!(parents, Some([parent]) if parent["sha"] == expected_head),
            valid_sha(sha),
            sha != expected_head,
        ) {
            Ok(sha.to_owned())
        } else {
            Err(error.into())
        }
    }

    // verus-boundary 8ed557a39acdafeda17357910efead6eb1a2ca28142244a97d8a9cd65e982169 Forwards the target preparation additions to the expected-head GitHub commit writer.
    pub(super) async fn commit_target_preparation(
        &self,
        repository: &Repository,
        expected_head: &str,
        additions: Vec<serde_json::Value>,
    ) -> Result<String, Failure> {
        self.commit_review_files(
            repository,
            &repository.default_branch,
            expected_head,
            additions,
            "Prepare the frozen Lean4Human publication",
        )
        .await
    }

    // verus-boundary 5d9a92ea802238cc6e822fb72f0f517591002ea45412153d6230e45384a4e578 Commits the supplied additions through GraphQL with an expected head and validates the resulting revision.
    pub(super) async fn commit_review_files(
        &self,
        repository: &Repository,
        branch: &str,
        expected_head: &str,
        additions: Vec<Value>,
        message: &str,
    ) -> Result<String, Failure> {
        let token = self
            .reader
            .github
            .scoped_token(
                Some(repository.id),
                json!({"contents":"write"}),
                FailureCode::TargetWriteTokenUnavailable,
            )
            .await?;
        let error = FailureCode::TargetInitializationUnconfirmed;
        // GitHub FileChanges defines an empty object as a commit with no file changes.
        let changes = if additions.is_empty() {
            json!({})
        } else {
            json!({"additions": additions})
        };
        let input = json!({
            "branch": {"repositoryNameWithOwner": repository.full_name, "branchName": branch},
            "expectedHeadOid": expected_head,
            "message": {"headline": message},
            "fileChanges": changes,
        });
        let response = read_graphql(
            self.reader.github.request(Method::POST, "graphql").bearer_auth(&token).json(&json!({
                "query": "mutation($input: CreateCommitOnBranchInput!) { createCommitOnBranch(input: $input) { commit { oid } } }",
                "variables": {"input": input}
            })),
            "createCommitOnBranch",
            error,
        ).await?;
        response["data"]["createCommitOnBranch"]["commit"]["oid"]
            .as_str()
            .filter(|oid| valid_sha(oid))
            .map(str::to_owned)
            .ok_or_else(|| error.into())
    }

    // verus-boundary f1eff544241a0b9a1c0ee6036ad2abc977d5cc1024119947a614756cb03a2dd7 Sends the Generate request for the same configured owner and template used for template_pin.
    pub async fn generate(&self, name: &str, description: &str) -> Result<Repository, Failure> {
        let owner = repository_owner();
        let (template, _) = template_source(owner);
        let request = self
            .reader
            .github
            .request(Method::POST, &format!("repos/{template}/generate"))
            .bearer_auth(&self.reader.token)
            .json(&serde_json::json!({
                "owner": owner,
                "name": name,
                "description": description,
                "include_all_branches": false,
                "private": false
            }));
        let response = send(request, FailureCode::CreationUnconfirmed).await?;
        let error = if crate::publication_policy::generation_rejected(response.status().as_u16()) {
            FailureCode::CreationRejected
        } else {
            FailureCode::CreationUnconfirmed
        };
        decode(response, StatusCode::CREATED, error).await
    }

    // verus-boundary 14de3b6bb9374a91f1f04c0d4e46ac853ec366161b2341402598475ca7d86e3e Reads and reconciles the managed GitHub webhook with the expected identity, configuration and event set.
    pub(super) async fn ensure_workflow_hook(
        &self,
        repository: &Repository,
        url: &Url,
        settings: &WorkflowHook,
    ) -> Result<u64, Failure> {
        let token = self
            .reader
            .github
            .scoped_token(
                Some(repository.id),
                json!({"repository_hooks":"write"}),
                FailureCode::WorkflowHookTokenUnavailable,
            )
            .await?;
        // GitHub's documented hooks route uses the name. The token confines writes to the ID.
        let path = format!("repos/{}/hooks", repository.full_name);
        let mut existing = None;
        for page in 1.. {
            const PAGE_SIZE: usize = 100;
            let code = FailureCode::WorkflowHookUnavailable;
            let response = send(
                self.reader
                    .github
                    .request(Method::GET, &path)
                    .bearer_auth(&token)
                    .query(&[("per_page", PAGE_SIZE), ("page", page)]),
                code,
            )
            .await?;
            let next = has_next_page(response.headers());
            let hooks: Vec<Hook> = decode(response, StatusCode::OK, code).await?;
            let next = next.ok_or(code)?;
            for hook in &hooks {
                if hook.config.url.as_deref() == Some(url.as_str()) {
                    if existing.is_some() || !hook.managed(url) {
                        return Err(FailureCode::WorkflowHookConflict.into());
                    }
                    existing = Some(hook.id);
                }
            }
            if !next {
                break;
            }
        }

        let error = FailureCode::WorkflowHookUnconfirmed;
        if let Some(id) = existing {
            // GitHub masks the secret on read. Reapply it only to this publication's hook.
            let hook: Hook = read(
                self.reader
                    .github
                    .request(Method::PATCH, &format!("{path}/{id}"))
                    .bearer_auth(&token)
                    .json(&json!({"events": HOOK_EVENTS,"config":{"secret": settings.secret}})),
                StatusCode::OK,
                error,
            )
            .await?;
            return if hook.id == id && hook.matches(url) {
                Ok(id)
            } else {
                Err(FailureCode::WorkflowHookConflict.into())
            };
        }

        // GitHub rejects overlapping events for the same configuration. If the result
        // is ambiguous, the next explicit resume reads the hooks before trying again.
        let hook: Hook = read(
            self.reader
                .github
                .request(Method::POST, &path)
                .bearer_auth(&token)
                .json(&serde_json::json!({
                    "name": "web", "active": true, "events": HOOK_EVENTS,
                    "config": {
                        "url": url.as_str(), "content_type": "json", "insecure_ssl": "0",
                        "secret": settings.secret
                    }
                })),
            StatusCode::CREATED,
            error,
        )
        .await?;
        if hook.matches(url) {
            Ok(hook.id)
        } else {
            Err(error.into())
        }
    }
}

// verus-boundary 0deef7b3a49583238f6fed76e3bafabeec24e79bf9f6c91b2b52dc64e18be6e1 Parses the provider id as u64 and supplies its decimal round trip to github_id.
pub(crate) fn valid_id(id: &str) -> bool {
    id.parse::<u64>()
        .is_ok_and(|value| crate::repository_policy::github_id(value, value.to_string() == id))
}

// verus-boundary 01739102871801148dabf0aeb4485a099ad04a617575687a17d73b1df13172a8 Checks the requested Git object width and supplies its bytes to identifier_field for lowercase hexadecimal.
pub(super) fn valid_sha(sha: &str) -> bool {
    sha.len() == 40
        && crate::repository_policy::identifier_field(
            sha.as_bytes(),
            crate::repository_policy::IdentifierField::LowerHex,
        )
}

/// GitHub's REST pagination links contain a target and a quoted relation. The
/// next request is built locally, so the link target never receives credentials.
// verus-boundary 0785152f28c1e755dfedbe0987fc445f23285dfb4ddf24ad79180b7d100cbc48 Decodes GitHub REST Link headers into the presence of a next page.
pub(crate) fn has_next_page(headers: &HeaderMap) -> Option<bool> {
    let mut next = false;
    for header in headers.get_all(reqwest::header::LINK) {
        for link in header.to_str().ok()?.split(',') {
            let (_, relation) = link.trim().strip_prefix('<')?.split_once('>')?;
            let relation = relation.trim().strip_prefix(';')?.trim();
            match relation {
                "rel=\"next\"" => next = true,
                "rel=\"first\"" | "rel=\"prev\"" | "rel=\"last\"" => {}
                _ => return None,
            }
        }
    }
    Some(next)
}

// verus-boundary d9fb58f5c509cc309db85b03d54906de1cb821551ac82fc6181167ec592c5da1 Classifies a reqwest URL for tracing and delegates recognized GitHub resources to github_api_path.
fn endpoint(url: &Url) -> &str {
    if url.host_str() != Some("api.github.com") {
        #[cfg(test)]
        if url.host_str() == Some("127.0.0.1") {
            return github_api_path(url.path());
        }
        return "download";
    }
    github_api_path(url.path())
}

// verus-boundary 1cb553344fc97dd00d0a1635dd9b63f8648402b856ca0b8a8d47d83223563bc0 Selects bounded provider path categories for logging and hides unrecognized request data.
fn github_api_path(path: &str) -> &str {
    if matches!(path, "/graphql" | "/app")
        || (["/repos/", "/repositories/", "/orgs/", "/app/"]
            .iter()
            .any(|prefix| path.starts_with(prefix))
            && path.len() <= 240
            && path.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.')
            }))
    {
        path
    } else {
        "other"
    }
}

// verus-boundary 916c42908a39a80075ab3eb0f283da24c4e01f05ea887d5684eb86647b054427 Maps reqwest transport failures to the existing bounded timing labels.
fn transport_outcome(cause: &reqwest::Error) -> &'static str {
    if cause.is_timeout() {
        "timeout"
    } else if cause.is_connect() {
        "connect"
    } else {
        "request"
    }
}

// verus-boundary bdf7f62aedf1acd43d83f217f6905757df735da81fae62a0a84472e5a18fd8f5 Translates provider status codes to the HTTP class recorded by operation_timing.
fn http_outcome(status: u16) -> &'static str {
    match status / 100 {
        1 => "http_1xx",
        2 => "http_2xx",
        3 => "http_3xx",
        4 => "http_4xx",
        5 => "http_5xx",
        _ => "http_other",
    }
}

// verus-boundary 0965a9a8d6b03d5d927b3aef0ac23bcf3efc2433e4aec9feb0a6e9422eb29189 Logs quota_rejection outcomes before external I/O and records the reqwest request and response outcomes.
async fn send_logged(
    request: RequestBuilder,
    code: FailureCode,
    proof: bool,
) -> Result<Response, Failure> {
    let RequestBuilder { http, gate, tokens } = request;
    let (client, request) = http.build_split();
    let transport = |cause: reqwest::Error| {
        if proof {
            Failure {
                transport_unavailable: cause.is_timeout()
                    || cause.is_connect()
                    || cause.is_request(),
                ..code.into()
            }
        } else {
            Failure::from(code).with_transport_error(cause)
        }
    };
    let mut request = request.inspect_err(|_| {
        tracing::warn!(event = "github_request_failed", error_code = ?code, failure = "build_request");
    }).map_err(transport)?;
    let method = request.method().clone();
    let path = endpoint(request.url()).to_owned();
    let operation = match path.as_str() {
        "/graphql" => "github_graphql_headers",
        "download" => "github_download_headers",
        _ if method == Method::GET || method == Method::HEAD => "github_rest_read_headers",
        _ => "github_rest_write_headers",
    };
    let delegation = match Box::pin(delegate::send(
        &client,
        &mut request,
        code,
        gate.is_some() && tokens.is_some(),
    ))
    .await
    .map_err(transport)?
    {
        delegate::Attempt::User(response) => return Ok(response),
        delegate::Attempt::Installation(reason) => reason,
    };
    if let Some(gate) = &gate {
        use crate::publication_policy::{quota_rejection, QuotaRejection};
        let admission_started = std::time::Instant::now();
        if let Some(rejection) = quota_rejection(gate.deadline().await) {
            let (failure, retry_at) = match rejection {
                QuotaRejection::Paused(until) => {
                    super::note_publisher_rate_limit(until);
                    ("quota_paused", Some(until))
                }
                QuotaRejection::Unconfirmed => ("quota_unconfirmed", None),
            };
            // A creation denied before network IO has no ambiguous remote side effect.
            let blocked = Failure {
                code: if code == FailureCode::CreationUnconfirmed {
                    FailureCode::CreationRejected
                } else {
                    code
                },
                transport_unavailable: true,
                retry_at,
                ..code.into()
            };
            crate::logging::operation_timing(operation, failure, admission_started);
            tracing::warn!(
                event = "github_request_failed",
                error_code = ?blocked.code,
                %method,
                endpoint = path,
                failure,
                installation_id = gate.installation_id.as_str(),
                bucket = ?gate.bucket(),
                retry_at,
            );
            return Err(blocked);
        }
    }
    let authorization = request
        .headers()
        .get(reqwest::header::AUTHORIZATION)
        .cloned();
    let started = std::time::Instant::now();
    let mut response = client.execute(request).await.inspect_err(|cause| {
        let failure = transport_outcome(cause);
        tracing::info!(
            event = "operation_timing",
            operation,
            outcome = failure,
            business = delegate::business(),
            credential = "installation",
            delegation,
            duration_ms = started.elapsed().as_secs_f64() * 1000.0,
            %method,
            endpoint = path,
            installation_id = gate.as_ref().map(|gate| gate.installation_id.as_str()),
            bucket = gate.as_ref().map(|gate| tracing::field::debug(gate.bucket())),
        );
        tracing::warn!(event = "github_request_failed", error_code = ?code, %method, endpoint = path, failure);
    }).map_err(transport)?;
    let status = response.status().as_u16();
    if status == 401 || status == 403 || path == "/graphql" {
        if let (Some(slots), Some(secret)) = (
            tokens,
            authorization
                .as_ref()
                .and_then(|value| value.as_bytes().strip_prefix(b"Bearer ")),
        ) {
            let sent = SentToken {
                slots,
                fingerprint: ring::digest::digest(&ring::digest::SHA256, secret),
            };
            if crate::repository_policy::reject_installation_token(status, false) {
                sent.invalidate();
            } else {
                response.extensions_mut().insert(sent);
            }
        }
    }
    let outcome = http_outcome(status);
    response.extensions_mut().insert(method.clone());
    if let Some(gate) = gate {
        response.extensions_mut().insert(gate);
    }
    let diagnostic = ResponseDiagnostics::new(code, &response);
    tracing::info!(
        event = "operation_timing",
        operation,
        outcome,
        business = delegate::business(),
        credential = "installation",
        delegation,
        duration_ms = started.elapsed().as_secs_f64() * 1000.0,
        %method,
        endpoint = path,
        installation_id = diagnostic.gate.as_ref().map(|gate| gate.installation_id.as_str()),
        bucket = diagnostic.gate.as_ref().map(|gate| tracing::field::debug(gate.bucket())),
        http_status = status,
        github_request_id = diagnostic.failure.request_id(),
        rate_limit = diagnostic.rate_limit,
        rate_limit_remaining = diagnostic.remaining,
        rate_limit_used = diagnostic.used,
        rate_limit_reset = diagnostic.reset,
        rate_limit_resource = diagnostic.resource.as_deref(),
        retry_after_seconds = diagnostic.retry_after,
    );
    if diagnostic.gate.is_some() {
        if let Some(pause) = diagnostic.pause(None) {
            // A completed write carries its own confirmation. Retain the pause for
            // the next admission even if its journal write temporarily fails.
            let _ = diagnostic.report(pause).await;
            response.extensions_mut().insert(pause);
        }
    }
    Ok(response)
}

#[derive(Clone)]
pub(crate) struct FixedEndpoint(pub(crate) &'static str);

// verus-boundary f2ca5d7c5082373d5a9e36b58cb167793d8bafbfd9eeb00cc892463ed75b583f Sends a request through the GitHub diagnostic and quota path with the supplied failure code.
pub(super) async fn send(request: RequestBuilder, code: FailureCode) -> Result<Response, Failure> {
    Box::pin(send_logged(request, code, false)).await
}

// verus-boundary 19041134cdaba46a1bbaffbc74fab0833c6a2083510d31e68a975feb5a3f9dc8 Sends a proof operation and maps its transport or provider admission failures.
pub(crate) async fn send_proof_request(
    request: RequestBuilder,
    code: FailureCode,
) -> Result<Response, Failure> {
    Box::pin(send_logged(request, code, true)).await
}

pub(crate) struct ResponseDiagnostics {
    sent_token: Option<SentToken>,
    gate: Option<Gate>,
    failure: Failure,
    method: Option<Method>,
    endpoint: String,
    rate_limit: Option<u64>,
    remaining: Option<u64>,
    used: Option<u64>,
    reset: Option<u64>,
    retry_after: Option<u64>,
    resource: Option<String>,
    accepted_permissions: Option<String>,
}

impl ResponseDiagnostics {
    // verus-boundary 99e0ea5662c5276f81c96c765e22af7f64a66bb7271c0d3c1fca293d27e725f3 Collects reqwest response metadata and parses recognized GitHub quota and permissions headers.
    pub(crate) fn new(code: FailureCode, response: &Response) -> Self {
        let headers = response.headers();
        let number = |name| header(headers, name).and_then(|value| value.parse::<u64>().ok());
        let resource = header(headers, "x-ratelimit-resource").filter(|value| {
            !value.is_empty()
                && value.len() <= 40
                && value.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        });
        let accepted_permissions =
            header(headers, "x-accepted-github-permissions").filter(|value| {
                !value.is_empty()
                    && value.len() <= 240
                    && value.split([';', ',']).all(|entry| {
                        entry.trim().split_once('=').is_some_and(|(name, access)| {
                            !name.is_empty()
                                && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                                && matches!(access, "read" | "write" | "admin" | "none")
                        })
                    })
            });
        let remaining = number("x-ratelimit-remaining");
        let reset = number("x-ratelimit-reset");
        let retry_after = number("retry-after");
        Self {
            sent_token: response.extensions().get::<SentToken>().cloned(),
            gate: response.extensions().get::<Gate>().cloned(),
            failure: Failure::response(code, response),
            method: response.extensions().get::<Method>().cloned(),
            endpoint: response
                .extensions()
                .get::<FixedEndpoint>()
                .map_or_else(|| endpoint(response.url()), |route| route.0)
                .to_owned(),
            rate_limit: number("x-ratelimit-limit"),
            remaining,
            used: number("x-ratelimit-used"),
            reset,
            retry_after,
            resource: resource.map(str::to_owned),
            accepted_permissions: accepted_permissions.map(str::to_owned),
        }
    }

    // verus-boundary 0fe5fd5c6e2cde3d903dc9f1109cdef75e3a84ccdd9b097024de01c96e01455e Emits bounded tracing fields for the failed GitHub operation, including the installation and retained request identifier.
    pub(crate) fn log(
        &self,
        expected: StatusCode,
        operation: Option<&str>,
        result: &str,
        reason: Option<&str>,
    ) {
        tracing::warn!(
            event = "github_response_failed",
            error_code = ?self.failure.code,
            method = self.method.as_ref().map(Method::as_str),
            endpoint = self.endpoint,
            operation,
            installation_id = self.gate.as_ref().map(|gate| gate.installation_id.as_str()),
            http_status = self.failure.http_status,
            expected_status = expected.as_u16(),
            github_request_id = self.failure.request_id(),
            rate_limit = self.rate_limit,
            rate_limit_remaining = self.remaining,
            rate_limit_used = self.used,
            rate_limit_reset = self.reset,
            retry_after_seconds = self.retry_after,
            retry_at = self.failure.retry_at,
            rate_limit_resource = self.resource.as_deref(),
            accepted_github_permissions = self.accepted_permissions.as_deref(),
            details = result,
            github_reason = reason,
        );
    }

    // verus-boundary f6783c94c1b06135d0d382db9578b2fe0a9b5e5bdae444b98271347b6261aafb Converts HTTP reasons and headers to verified quota_scope and quota_deadline decisions.
    fn pause(&self, reason: Option<&str>) -> Option<Pause> {
        let status = self.failure.http_status()?;
        let exhausted = self.remaining == Some(0);
        use crate::publication_policy::{quota_scope, QuotaScope};
        let scope = quota_scope(
            exhausted,
            matches!(reason, Some("primary_rate_limit" | "rate_limited")),
            matches!(reason, Some("secondary_rate_limit" | "abuse_detection")),
            self.retry_after.is_some(),
            status == StatusCode::TOO_MANY_REQUESTS,
            status == StatusCode::FORBIDDEN,
        );
        let bucket = match scope {
            QuotaScope::Available => return None,
            QuotaScope::Installation => Bucket::Installation,
            QuotaScope::Resource => match self.resource.as_deref() {
                Some("graphql") => Bucket::Graphql,
                Some("core") => Bucket::Core,
                _ => self
                    .gate
                    .as_ref()
                    .map_or(Bucket::Installation, Gate::bucket),
            },
        };
        let until = crate::publication_policy::quota_deadline(
            now_seconds(),
            self.retry_after.and_then(|value| i64::try_from(value).ok()),
            exhausted,
            self.reset.and_then(|value| i64::try_from(value).ok()),
        )?;
        Some(Pause { bucket, until })
    }

    // verus-boundary 739284c816c86975d7302283f3707c26c446c99c9ec9af1c1f97b88274b66e0c Reports the observed deadline to the task and its durable quota actor before another GitHub request.
    async fn report(&self, pause: Pause) -> Result<(), Failure> {
        if self
            .failure
            .http_status()
            .is_some_and(|status| !status.is_success())
        {
            super::note_publisher_rate_limit(pause.until);
        }
        if let Some(gate) = &self.gate {
            gate.pause(pause).await.map_err(|_| {
                tracing::warn!(event = "github_quota_pause_unconfirmed", bucket = ?pause.bucket, until = pause.until);
                Failure {
                transport_unavailable: true,
                retry_at: Some(pause.until),
                ..self.failure.clone()
                }
            })?;
        }
        Ok(())
    }

    // verus-boundary f2686b32273e5ca4ade75ce8683d77a9ecd191bded77597f0cc96fdd19df0daa Records a recognized GitHub limit in the response diagnostic and persists the pause using the gate.
    pub(crate) async fn note_reported_rate_limit(&mut self, reason: Option<&str>) {
        let refused = matches!(
            reason,
            Some(
                "integration_permission"
                    | "token_permission"
                    | "forbidden"
                    | "unauthorized"
                    | "bad_credentials"
                    | "installation_suspended"
            )
        );
        if self.failure.http_status().is_some_and(|status| {
            crate::repository_policy::reject_installation_token(status.as_u16(), refused)
        }) {
            if let Some(sent) = &self.sent_token {
                sent.invalidate();
            }
        }
        if let Some(pause) = self.pause(reason) {
            super::note_publisher_rate_limit(pause.until);
            if self.gate.is_some() {
                self.failure.retry_at = Some(pause.until);
            }
            if let Err(error) = self.report(pause).await {
                self.failure = error;
            }
        }
    }
}

// verus-boundary 8505fb104daff08363dc22d403fe2444e639a30c201994e05d7071d082f99e62 Converts the MongoDB UTC clock from milliseconds to Unix seconds for quota calculations.
pub(super) fn now_seconds() -> i64 {
    mongodb::bson::DateTime::now()
        .timestamp_millis()
        .div_euclid(1000)
}

// verus-boundary 4a7928fd1f108da74e59bc8a9e9587e454ae80a94e4aebab41cbb66745cf422a Extracts a UTF-8 HTTP header by name from the reqwest response.
fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

// verus-boundary 790fe3ab1429ebfe1159594e45d36cf27ddf0bb49c6cce3db1e350d2836e6c07 Translates GitHub's recognized REST messages and GraphQL error codes into bounded diagnostic strings.
pub(crate) fn github_reason(error: &Value) -> Option<&'static str> {
    // GitHub can interpolate request data in messages. Keep recognizable causes
    // and GraphQL codes without writing arbitrary provider text to logs.
    if let Some(message) = error["message"].as_str() {
        let message = message.to_ascii_lowercase();
        for (phrase, reason) in [
            (
                "you have exceeded a secondary rate limit",
                "secondary_rate_limit",
            ),
            ("secondary rate limit", "secondary_rate_limit"),
            ("api rate limit exceeded", "primary_rate_limit"),
            (
                "resource not accessible by integration",
                "integration_permission",
            ),
            (
                "resource not accessible by personal access token",
                "token_permission",
            ),
            ("bad credentials", "bad_credentials"),
            ("installation suspended", "installation_suspended"),
            ("not found", "not_found"),
            ("validation failed", "validation_failed"),
            ("abuse detection", "abuse_detection"),
        ] {
            if message.starts_with(phrase) {
                return Some(reason);
            }
        }
    }
    match error["type"]
        .as_str()
        .or_else(|| error["extensions"]["code"].as_str())?
    {
        "RATE_LIMITED" => Some("rate_limited"),
        "FORBIDDEN" => Some("forbidden"),
        "UNAUTHORIZED" => Some("unauthorized"),
        "NOT_FOUND" => Some("not_found"),
        "STALE_DATA" => Some("stale_data"),
        "UNPROCESSABLE" => Some("unprocessable"),
        _ => None,
    }
}

enum JsonReadError {
    Body(reqwest::Error),
    Limit,
    Empty,
    Invalid,
}

impl JsonReadError {
    // verus-boundary 90e7baf37975ea96b4ac90896d1c0c3b02d2fb02b83677aea212002856c9dcb8 Renders a JSON stream failure as its stable tracing event detail.
    fn detail(&self) -> &'static str {
        match self {
            Self::Body(_) => "body_read_failed",
            Self::Limit => "body_too_large",
            Self::Empty => "body_empty",
            Self::Invalid => "body_not_json",
        }
    }

    // verus-boundary 07f1149c6430e7eb5f8d55fc829faca22e5b01cad337cfa8f44a809354be13f3 Preserves a reqwest body transport error when mapping to the provider failure record.
    fn failure(self, failure: Failure) -> Failure {
        match self {
            Self::Body(cause) => failure.with_transport_error(cause),
            _ => failure,
        }
    }
}

#[derive(Clone, Copy)]
struct LimitBody {
    detail: &'static str,
    reason: Option<&'static str>,
}

// verus-boundary e3f7d654a32f8762b1721fe39cc8def1488aec9b1dbb180be1924ca2f1aa0af8 Reads the bounded GitHub error body or reuses its redacted diagnostics from the delegation attempt.
async fn error_body(response: &mut Response, deadline: Instant) -> LimitBody {
    if let Some(body) = response.extensions().get::<LimitBody>() {
        return *body;
    }
    match tokio::time::timeout_at(
        deadline,
        read_json_body::<Value>(response, ERROR_BODY_LIMIT),
    )
    .await
    {
        Ok(Ok(value)) => LimitBody {
            detail: "http_error",
            reason: response_reason(&value),
        },
        Ok(Err(error)) => LimitBody {
            detail: error.detail(),
            reason: None,
        },
        Err(_) => LimitBody {
            detail: "body_timeout",
            reason: None,
        },
    }
}

// verus-boundary f38bec63893a2109ab15d2e9f61158de39511f4a4d607c352d1be36f9f5662df Retains the bounded provider diagnostic for response_failure after checking a possible primary throttle.
async fn primary_limit(response: &mut Response) -> bool {
    let body = error_body(response, Instant::now() + ERROR_BODY_TIMEOUT).await;
    response.extensions_mut().insert(body);
    body.reason == Some("primary_rate_limit")
}

// verus-boundary efb38e2887dfe2ad4234813cbe6e12a9419a775a4facc15d935dbb30f82098c0 Passes ownership of the provider response to the bounded serde decoder.
async fn read_json<T: DeserializeOwned>(
    mut response: Response,
    limit: usize,
) -> Result<T, JsonReadError> {
    read_json_body(&mut response, limit).await
}

// verus-boundary 9b1b2e48756fc4c9e0a030e1ec741429014b17222588572d970d8b45a1a5f0e2 Decodes a bounded reqwest byte stream through serde and maps empty, oversized or invalid responses.
async fn read_json_body<T: DeserializeOwned>(
    response: &mut Response,
    limit: usize,
) -> Result<T, JsonReadError> {
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(JsonReadError::Limit);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(JsonReadError::Body)? {
        if !crate::repository_policy::body_fits(bytes.len(), chunk.len(), limit) {
            return Err(JsonReadError::Limit);
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(JsonReadError::Empty);
    }
    serde_json::from_slice(&bytes).map_err(|_| JsonReadError::Invalid)
}

// verus-boundary 5d0cfa829526da6e4ebe3b028e450b340611d1ad1835a612b61b41eae703c92b Delegates the expected HTTP status check to the provider diagnostic reader.
pub(crate) async fn expect_status(
    response: Response,
    status: StatusCode,
    code: FailureCode,
) -> Result<Response, Failure> {
    expect_status_for(response, status, code, None).await
}

// verus-boundary 693aeceb0fbc57b4cbf18bfb49ea45b5e71598d4eb3deac10667a822fa6d62a2 Checks the reqwest response code and invokes bounded error-body decoding on a difference.
pub(crate) async fn expect_status_for(
    response: Response,
    status: StatusCode,
    code: FailureCode,
    operation: Option<&str>,
) -> Result<Response, Failure> {
    if response.status() == status {
        return Ok(response);
    }
    Err(Box::pin(response_failure(
        response,
        status,
        code,
        operation,
        Instant::now() + ERROR_BODY_TIMEOUT,
    ))
    .await)
}

// verus-boundary c3507e56d93602402e3305e657e715f15a7be94e175b3d52cfea94231946650b Captures the failing GitHub response under the original deadline and persists observed rate limits.
async fn response_failure(
    mut response: Response,
    status: StatusCode,
    code: FailureCode,
    operation: Option<&str>,
    deadline: Instant,
) -> Failure {
    let mut diagnostic = ResponseDiagnostics::new(code, &response);
    let mut pending = PendingFailure {
        diagnostic: &diagnostic,
        expected: status,
        operation,
        completed: false,
    };
    let body = error_body(&mut response, deadline).await;
    diagnostic.log(status, operation, body.detail, body.reason);
    pending.completed = true;
    drop(pending);
    if diagnostic.failure.http_status() == Some(StatusCode::FORBIDDEN) && body.reason.is_some() {
        diagnostic.note_reported_rate_limit(body.reason).await;
    }
    diagnostic.failure
}

struct PendingFailure<'a> {
    diagnostic: &'a ResponseDiagnostics,
    expected: StatusCode,
    operation: Option<&'a str>,
    completed: bool,
}

impl Drop for PendingFailure<'_> {
    // verus-boundary c273f64dd7d1d73c1dfb04ef5542677dcee03775f0e60cda9d4764659c0dfeed Logs a cancelled reqwest error-body read when its guard leaves scope before completion.
    fn drop(&mut self) {
        if !self.completed {
            self.diagnostic
                .log(self.expected, self.operation, "body_cancelled", None);
        }
    }
}

// verus-boundary 78136257eccc1776ac622fc371a38daf8371863702a68b8f03149fcadc964190 Deserializes GitHub's commit and checks the canonical commit and tree SHA strings through valid_sha.
async fn decode_commit(response: Response, error: FailureCode) -> Result<Commit, Failure> {
    let commit: Commit = decode(response, StatusCode::OK, error).await?;
    if valid_sha(&commit.sha) && valid_sha(&commit.commit.tree.sha) {
        Ok(commit)
    } else {
        Err(error.into())
    }
}

// verus-boundary dee66f71c97c5d7314afbe00aaeb5fb88f84c26ad9dd2960c572c73b96327cbd Bounds one GitHub root-commit read and its body with the same Tokio deadline.
async fn read_initial_commit(
    request: RequestBuilder,
    deadline: Instant,
) -> Option<Result<Commit, Failure>> {
    let code = FailureCode::InitialTreeUnavailable;
    let attempt = send(request, code);
    let response = tokio::select! {
        biased;
        _ = tokio::time::sleep_until(deadline) => return None,
        response = attempt => response,
    };
    let response = match response {
        Ok(response) => response,
        Err(error) => return Some(Err(error)),
    };
    if response.status() != StatusCode::OK {
        return Some(decode_initial_commit(response, deadline).await);
    }
    let diagnostic = ResponseDiagnostics::new(code, &response);
    tokio::select! {
        biased;
        _ = tokio::time::sleep_until(deadline) => {
            diagnostic.log(StatusCode::OK, None, "body_timeout", None);
            None
        }
        result = decode_commit(response, code) => Some(result),
    }
}

// verus-boundary f31cfc16a4b10cdea82ee07a322c89432f5b7eb6b480ba4ed457f7c5b7199317 Handles a newly generated branch's transient response and preserves diagnostics until the next scheduled read.
async fn decode_initial_commit(response: Response, deadline: Instant) -> Result<Commit, Failure> {
    let code = FailureCode::InitialTreeUnavailable;
    match response.status() {
        StatusCode::OK => decode_commit(response, code).await,
        StatusCode::CONFLICT => {
            // A newly generated branch can return 409 until it becomes readable.
            // Save the headers immediately and leave the retry window for the next read.
            let diagnostic = ResponseDiagnostics::new(code, &response);
            diagnostic.log(StatusCode::OK, None, "initial_commit_pending", None);
            Err(diagnostic.failure)
        }
        _ => {
            let deadline = deadline.min(Instant::now() + ERROR_BODY_TIMEOUT);
            Err(response_failure(response, StatusCode::OK, code, None, deadline).await)
        }
    }
}

// verus-boundary 9519f401a94ac4d08797f50954a279d713418653ed34cefd13949b31c0d56626 Extracts the bounded diagnostic category from the decoded GitHub error body.
fn response_reason(body: &Value) -> Option<&'static str> {
    github_reason(body).or_else(|| body["errors"].as_array()?.iter().find_map(github_reason))
}

// verus-boundary 73f7261db8402cb3b47e9b58b4e36a66079628993460483164c684c656f1e021 Sends a scoped GitHub request and decodes its body against the expected status.
pub(super) async fn read<T: DeserializeOwned>(
    request: RequestBuilder,
    status: StatusCode,
    error: FailureCode,
) -> Result<T, Failure> {
    let response = send(request, error).await?;
    decode(response, status, error).await
}

// verus-boundary 1aa8cf67ab01629f3bb1552b176bcbdbebaf0f2f9486582dd4aebe03494d9a09 Forwards the reqwest response to the operation-aware bounded JSON decoder.
pub(super) async fn decode<T: DeserializeOwned>(
    response: Response,
    status: StatusCode,
    error: FailureCode,
) -> Result<T, Failure> {
    decode_for(response, status, error, None).await
}

// verus-boundary 576954a342337bffd9cc12637f7a4159531b8c0101e488167b2ee6a7da473d86 Handles status, diagnostic logging and JSON deserialization for the specified GitHub operation.
pub(crate) async fn decode_for<T: DeserializeOwned>(
    response: Response,
    status: StatusCode,
    error: FailureCode,
    operation: Option<&str>,
) -> Result<T, Failure> {
    let response = expect_status_for(response, status, error, operation).await?;
    let diagnostic = ResponseDiagnostics::new(error, &response);
    Box::pin(read_json::<T>(response, REST_JSON_LIMIT))
        .await
        .map_err(|error| {
            diagnostic.log(status, operation, error.detail(), None);
            error.failure(diagnostic.failure)
        })
}

// verus-boundary e0755c8e016a873d5822c5491eacbed8b0caae94556848dd81169167e644d226 Passes GitHub mutations to the bounded decoder with the mutation reply limit.
async fn read_graphql(
    request: RequestBuilder,
    operation: &'static str,
    code: FailureCode,
) -> Result<Value, Failure> {
    read_graphql_bounded(request, operation, code, ERROR_BODY_LIMIT)
        .await
        .map(|(body, _)| body)
}

// verus-boundary 33919928f88308e57d4a76e5d49b09dede50ee55920701cd660c98adc86122ac Checks HTTP and GraphQL provider errors and records quota observations from the bounded JSON body.
async fn read_graphql_bounded(
    request: RequestBuilder,
    operation: &'static str,
    code: FailureCode,
    limit: usize,
) -> Result<(Value, Failure), Failure> {
    let status = StatusCode::OK;
    let response =
        expect_status_for(send(request, code).await?, status, code, Some(operation)).await?;
    let mut diagnostic = ResponseDiagnostics::new(code, &response);
    match Box::pin(read_json::<Value>(response, limit)).await {
        Ok(body) if body.get("errors").is_some() => {
            let reason = response_reason(&body);
            diagnostic.note_reported_rate_limit(reason).await;
            diagnostic.log(status, Some(operation), "graphql_error", reason);
            Err(diagnostic.failure)
        }
        Ok(body) => Ok((body, diagnostic.failure)),
        Err(error) => {
            diagnostic.log(status, Some(operation), error.detail(), None);
            Err(error.failure(diagnostic.failure))
        }
    }
}

#[cfg(test)]
mod proof_merge_rules_tests {
    use super::*;
    use std::io::{self, Write};
    use tracing::instrument::WithSubscriber;

    #[tokio::test]
    async fn problem_input_put_scopes_one_write_and_checks_the_exact_receipt() {
        use axum::{extract::Request, Json, Router};

        let parent = "1".repeat(40);
        let previous = "2".repeat(40);
        let created = "3".repeat(40);
        let input = b"{}\n";
        let receipt = json!({
            "content": {"type":"file","path":"problem.json","sha":super::super::target::git_blob_oid(input)},
            "commit": {"sha":created,"parents":[{"sha":parent}]}
        });
        let reply = Arc::new(Mutex::new((StatusCode::CREATED, receipt.clone())));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let endpoint = Router::new().fallback({
            let reply = reply.clone();
            let requests = requests.clone();
            move |request: Request| {
                let reply = reply.clone();
                let requests = requests.clone();
                async move {
                    let (parts, body) = request.into_parts();
                    let body = axum::body::to_bytes(body, 4096).await.unwrap();
                    let token = parts.uri.path() == "/app/installations/20/access_tokens";
                    requests.lock().unwrap().push((
                        parts.method,
                        parts.uri.to_string(),
                        parts.headers["authorization"].to_str().unwrap() == "Bearer scoped",
                        serde_json::from_slice::<Value>(&body).unwrap(),
                    ));
                    if token {
                        return (
                            StatusCode::CREATED,
                            Json(json!({
                                "token":"scoped", "expires_at":"2099-01-01T00:00:00Z"
                            })),
                        );
                    }
                    let (status, response) = reply.lock().unwrap().clone();
                    (status, Json(response))
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let github = crate::provisioning::tests::github_at(
            format!("http://{}/", listener.local_addr().unwrap())
                .parse()
                .unwrap(),
        );
        let (stop, end) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, endpoint)
                .with_graceful_shutdown(async {
                    let _ = end.await;
                })
                .await
                .unwrap();
        });
        let repository = serde_json::from_value::<Repository>(json!({
            "id":42, "owner":{"id":1,"login":"lean4human"}, "private":false,
            "full_name":"lean4human/example", "default_branch":"main"
        }))
        .unwrap();
        let session = Session {
            reader: ReadSession::new(&github, "reader".into(), ReadScope::Generate),
            owner_id: "1".into(),
            installation_id: "20".into(),
        };
        for (old, head) in [(None, "bad"), (Some("bad"), parent.as_str())] {
            assert!(session
                .put_problem_input(&repository, "unused", input, old, head)
                .await
                .is_err());
        }
        assert!(requests.lock().unwrap().is_empty());
        let token = session.problem_input_token(&repository).await.unwrap();
        let put = |old| session.put_problem_input(&repository, &token, input, old, &parent);
        assert_eq!(put(None).await.unwrap(), created);
        *reply.lock().unwrap() = (StatusCode::OK, receipt.clone());
        assert_eq!(put(Some(&previous)).await.unwrap(), created);
        {
            let calls = requests.lock().unwrap();
            assert_eq!(calls.len(), 3);
            assert_eq!(calls[0].0, Method::POST);
            assert_eq!(
                calls[0].3,
                json!({"permissions":{"contents":"write"},"repository_ids":[42]})
            );
            let mut expected = json!({"content":"e30K","branch":"main","message":"Publish Lean4Human problem.json"});
            for call in &calls[1..] {
                assert_eq!(call.0, Method::PUT);
                assert_eq!(call.1, "/repos/lean4human/example/contents/problem.json");
                assert!(call.2);
                assert_eq!(call.3, expected);
                expected["sha"] = json!(previous);
            }
        }
        for (path, value) in [
            ("/content/path", json!("README.md")),
            ("/content/type", json!("symlink")),
            ("/content/sha", json!(previous)),
            ("/commit", Value::Null),
            ("/commit/sha", json!("bad")),
            ("/commit/sha", json!(parent)),
            ("/commit/parents", json!([{"sha":previous}])),
            ("/commit/parents", json!([{"sha":parent},{"sha":previous}])),
        ] {
            let mut invalid = receipt.clone();
            *invalid.pointer_mut(path).unwrap() = value;
            *reply.lock().unwrap() = (StatusCode::CREATED, invalid);
            let before = requests.lock().unwrap().len();
            assert!(put(None).await.is_err(), "{path}");
            assert_eq!(requests.lock().unwrap().len(), before + 1);
        }
        for status in [
            StatusCode::OK,
            StatusCode::CONFLICT,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::BAD_GATEWAY,
        ] {
            *reply.lock().unwrap() = (status, receipt.clone());
            let before = requests.lock().unwrap().len();
            assert!(put(None).await.is_err(), "{status}");
            assert_eq!(requests.lock().unwrap().len(), before + 1);
        }
        stop.send(()).unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn installation_grants_share_only_live_exact_scopes_and_evict_rejected_credentials() {
        use axum::{extract::Path, routing::post, Json, Router};
        use futures_util::future::join_all;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let signed = Arc::new(Mutex::new(Vec::new()));
        let writes = Arc::new(AtomicUsize::new(0));
        let endpoint = Router::new()
            .route(
                "/app/installations/{installation}/access_tokens",
                post({
                    let signed = signed.clone();
                    move |Path(installation): Path<String>, Json(body): Json<Value>| {
                        let signed = signed.clone();
                        async move {
                            let mut calls = signed.lock().unwrap();
                            calls.push((installation, body.clone()));
                            let n = calls.len();
                            let repository = body["repository_ids"][0].as_u64();
                            let seconds = match repository {
                                Some(8) => Some(120),
                                Some(9) => Some(-1),
                                Some(10) => None,
                                _ => Some(3600),
                            };
                            let mut result = json!({"token":format!("grant-{n}")});
                            if let Some(offset) = seconds {
                                let expires = mongodb::bson::DateTime::from_millis(
                                    (now_seconds() + offset) * 1000,
                                );
                                result["expires_at"] =
                                    json!(expires.try_to_rfc3339_string().unwrap());
                            }
                            (StatusCode::CREATED, Json(result))
                        }
                    }
                }),
            )
            .route(
                "/write/{reason}",
                post({
                    let writes = writes.clone();
                    move |Path(reason): Path<String>| {
                        let writes = writes.clone();
                        async move {
                            writes.fetch_add(1, Ordering::SeqCst);
                            match reason.as_str() {
                                "revoked" => (
                                    StatusCode::UNAUTHORIZED,
                                    Json(json!({"message":"Bad credentials"})),
                                ),
                                "permissions" => (
                                    StatusCode::FORBIDDEN,
                                    Json(
                                        json!({"message":"Resource not accessible by integration"}),
                                    ),
                                ),
                                "quota" => (
                                    StatusCode::FORBIDDEN,
                                    Json(json!({"message":"API rate limit exceeded"})),
                                ),
                                _ => unreachable!(),
                            }
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut github = GitHub::new(&crate::provisioning::tests::settings())
            .unwrap()
            .unwrap();
        github.origin = format!("http://{}/", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let (stop, end) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            axum::serve(listener, endpoint)
                .with_graceful_shutdown(async {
                    let _ = end.await;
                })
                .await
                .unwrap();
        });
        let permissions = json!({"checks":"read","contents":"read"});
        let code = FailureCode::InstallationTokenUnavailable;
        let grant = || github.repository_token("20", 7, permissions.clone());
        let concurrent = join_all((0..16).map(|_| grant())).await;
        let first = concurrent[0].as_ref().unwrap();
        assert!(concurrent
            .iter()
            .all(|result| result.as_ref().unwrap() == first));
        let reordered = github
            .repository_token("20", 7, json!({"contents":"read","checks":"read"}))
            .await
            .unwrap();
        assert_eq!(&reordered, first);
        assert_eq!(signed.lock().unwrap().len(), 1);
        assert!(github
            .repository_token("21", 7, permissions.clone())
            .await
            .is_err());
        assert!(github
            .repository_token("20", 0, permissions.clone())
            .await
            .is_err());
        let broad = github
            .scoped_token(None, permissions.clone(), code)
            .await
            .unwrap();
        let write = github
            .repository_token("20", 7, json!({"contents":"write"}))
            .await
            .unwrap();
        let other = github
            .repository_token("20", 11, permissions.clone())
            .await
            .unwrap();
        assert_ne!(&broad, first);
        assert_ne!(&write, first);
        assert_ne!(&other, first);
        assert_eq!(
            signed.lock().unwrap().as_slice(),
            &[
                (
                    "20".into(),
                    json!({"permissions":permissions,"repository_ids":[7]})
                ),
                ("20".into(), json!({"permissions":permissions})),
                (
                    "20".into(),
                    json!({"permissions":{"contents":"write"},"repository_ids":[7]})
                ),
                (
                    "20".into(),
                    json!({"permissions":permissions,"repository_ids":[11]})
                ),
            ]
        );
        let reject = async |token: &str, reason: &str| {
            let response = read::<Value>(
                github
                    .request(Method::POST, &format!("write/{reason}"))
                    .bearer_auth(token),
                StatusCode::OK,
                code,
            )
            .await;
            assert!(response.is_err());
        };
        reject(first, "quota").await;
        assert_eq!(&grant().await.unwrap(), first);
        reject(first, "revoked").await;
        let second = grant().await.unwrap();
        assert_ne!(&second, first);
        reject(first, "revoked").await;
        assert_eq!(grant().await.unwrap(), second);
        reject(&second, "permissions").await;
        assert_ne!(grant().await.unwrap(), second);
        assert_eq!(writes.load(Ordering::SeqCst), 4);
        assert_eq!(signed.lock().unwrap().len(), 6);
        for id in [8, 10] {
            let one = github
                .repository_token("20", id, permissions.clone())
                .await
                .unwrap();
            let two = github
                .repository_token("20", id, permissions.clone())
                .await
                .unwrap();
            assert_ne!(one, two);
        }
        assert!(github
            .repository_token("20", 9, permissions.clone())
            .await
            .is_err());
        assert!(github.repository_token("20", 9, permissions).await.is_err());
        assert_eq!(signed.lock().unwrap().len(), 12);
        stop.send(()).unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn scoped_ancestry_reuses_success_and_recovers_after_bad_evidence() {
        use axum::{
            extract::{Path, Query},
            routing::get,
            Json, Router,
        };
        use futures_util::future::join_all;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let origin = Router::new().route("/repositories/{repo}/compare/{range}", get(
            move |Path((_id, range)): Path<(u64, String)>, headers: axum::http::HeaderMap,
                  Query(params): Query<HashMap<String, String>>| {
                let n = count.fetch_add(1, Ordering::SeqCst);
                async move {
                    assert_eq!(params["per_page"], "1");
                    assert_eq!(headers["authorization"], "Bearer fixture");
                    let (from, to) = range.split_once("...").unwrap();
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    Json(json!({"base_commit":{"sha": if n == 0 {to} else {from}},
                        "merge_base_commit":{"sha": if n == 1 { "invalid" } else if from < to {from} else {to}}}))
                }
            }
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut github = GitHub::new(&crate::provisioning::tests::settings())
            .unwrap()
            .unwrap();
        github.origin = format!("http://{}/", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let server = tokio::spawn(async { axum::serve(listener, origin).await.unwrap() });
        let repo = |id: u64| {
            serde_json::from_value::<Repository>(json!({
                "id":id, "owner":{"id":1,"login":"lean4human"}, "private":false,
                "full_name":"lean4human/example","default_branch":"main"
            }))
            .unwrap()
        };
        let first = repo(11);
        let second = repo(12);
        let from = "1".repeat(40);
        let to = "2".repeat(40);
        let reader = ReadSession::new(&github, "fixture".into(), ReadScope::Target(11));
        let fresh = ReadSession::new(&github, "fixture".into(), ReadScope::Target(11));
        let broad = ReadSession::new(&github, "fixture".into(), ReadScope::Generate);
        assert!(reader.ancestor(&first, &from, &from).await.unwrap());
        assert!(reader.ancestor(&second, &from, &to).await.is_err());
        assert!(reader.ancestor(&first, "main", &to).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        for _ in 0..2 {
            assert!(reader.ancestor(&first, &from, &to).await.is_err());
        }
        let started = Instant::now();
        let results = join_all((0..32).map(|_| reader.ancestor(&first, &from, &to))).await;
        let cold_ms = started.elapsed().as_secs_f64() * 1000.0;
        assert!(results.into_iter().all(|x| x.unwrap()));
        let warm = Instant::now();
        for _ in 0..32 {
            assert!(fresh.ancestor(&first, &from, &to).await.unwrap());
        }
        let warm_elapsed = warm.elapsed();
        println!("ancestry fixed-pair: concurrency=32 cold_ms={cold_ms:.3} warm_reads=32 warm_ms={:.3} successful_requests={}", warm_elapsed.as_secs_f64() * 1000.0, calls.load(Ordering::SeqCst) - 2);
        assert!(warm_elapsed < Duration::from_millis(320));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert!(!reader.ancestor(&first, &to, &from).await.unwrap());
        assert!(!fresh.ancestor(&first, &to, &from).await.unwrap());
        assert!(broad.ancestor(&first, &from, &to).await.unwrap());
        assert!(broad.ancestor(&second, &from, &to).await.unwrap());
        assert_eq!(calls.load(Ordering::SeqCst), 6);
        for i in 0..ANCESTOR_LIMIT {
            reader.comparison_cell(first.id, &from, &format!("{i:040x}"), None);
        }
        assert!(reader.ancestor(&first, &from, &to).await.unwrap());
        assert_eq!(calls.load(Ordering::SeqCst), 7);
        for entry in github.comparisons.lock().unwrap().iter_mut() {
            entry.expires = Instant::now();
        }
        assert!(reader.ancestor(&first, &from, &to).await.unwrap());
        assert_eq!(calls.load(Ordering::SeqCst), 8);
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    }

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);
    impl Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    #[ignore = "requires TEST_REDIS_URL and TEST_MONGODB_URI"]
    async fn metadata_crosses_replicas_only_for_matching_scope_and_orders() {
        use crate::{actor_network::ActorNetwork, stats_redis::SiteRedis};
        use axum::{extract::Path, response::IntoResponse, routing::get, Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let db_name = format!("test_metadata_{}", mongodb::bson::oid::ObjectId::new());
        let db = mongodb::Client::with_uri_str(std::env::var("TEST_MONGODB_URI").unwrap())
            .await
            .unwrap()
            .database(&db_name);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}/", listener.local_addr().unwrap());
        let replica = || {
            let mut github = GitHub::new(&crate::provisioning::tests::settings())
                .unwrap()
                .unwrap();
            github.origin = Url::parse(&origin).unwrap();
            let redis = SiteRedis::new(
                &std::env::var("TEST_REDIS_URL").unwrap(),
                &db_name,
                std::env::var("TEST_REDIS_CA_FILE").ok().as_deref(),
            )
            .unwrap();
            github.configure_file_routes(
                db.collection("owners"),
                ActorNetwork::new(db.collection("swarm")),
                Some(redis),
            );
            github
        };
        let first = replica();
        let second = replica();
        let a = ReadSession::new(&first, "a".into(), ReadScope::Target(42));
        let b = ReadSession::new(&second, "b".into(), ReadScope::Target(42));
        let different = ReadSession::new(&second, "general".into(), ReadScope::Generate);
        let compare = Arc::new(AtomicUsize::new(0));
        let count = compare.clone();
        let validators = Arc::new(Mutex::new(Vec::new()));
        let seen = validators.clone();
        let app = Router::new()
            .route("/repositories/42/compare/{range}", get(move |Path(range): Path<String>| {
                count.fetch_add(1, Ordering::SeqCst);
                async move {
                    let (from, to) = range.split_once("...").unwrap();
                    Json(json!({"base_commit":{"sha":from}, "merge_base_commit":{"sha":from.min(to)}}))
                }
            }))
            .route("/repositories/42/commits/main", get(move |headers: HeaderMap| {
                let tag = headers.get("if-none-match").map(|h| h.to_str().unwrap().to_owned());
                let mut log = seen.lock().unwrap();
                log.push(tag);
                let n = log.len();
                async move {
                    if n == 2 || n == 4 {
                        return StatusCode::NOT_MODIFIED.into_response();
                    }
                    let sha = if n == 1 { "a" } else { "b" };
                    ([("etag", format!("\"{sha}\""))], Json(json!({
                        "sha":sha.repeat(40),"commit":{"tree":{"sha":"c".repeat(40)}},"parents":[]
                    }))).into_response()
                }
            }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let repo = serde_json::from_value::<Repository>(json!({
            "id":42,"owner":{"id":1,"login":"lean4human"},"private":false,
            "full_name":"lean4human/example","default_branch":"main"
        }))
        .unwrap();
        let from = "a".repeat(40);
        let to = "b".repeat(40);
        assert!(a.ancestor(&repo, &from, &to).await.unwrap());
        assert!(b.ancestor(&repo, &from, &to).await.unwrap());
        assert_eq!(compare.load(Ordering::SeqCst), 1);
        assert!(!b.ancestor(&repo, &to, &from).await.unwrap());
        assert!(!a.ancestor(&repo, &to, &from).await.unwrap());
        assert!(different.ancestor(&repo, &from, &to).await.unwrap());
        assert_eq!(compare.load(Ordering::SeqCst), 3);
        for (reader, expected) in [
            (&a, &from),
            (&b, &from),
            (&a, &to),
            (&b, &to),
            (&different, &to),
        ] {
            assert_eq!(&reader.initial_commit(&repo).await.unwrap().sha, expected);
        }
        assert_eq!(
            *validators.lock().unwrap(),
            vec![
                None,
                Some("\"a\"".into()),
                Some("\"a\"".into()),
                Some("\"b\"".into()),
                None
            ]
        );
        first.shutdown().await.unwrap();
        second.shutdown().await.unwrap();
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
        db.drop().await.unwrap();
    }

    #[tokio::test]
    async fn conditional_branch_reads_require_matching_data_and_live_github_confirmation() {
        use axum::{response::IntoResponse, routing::get, Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut github = GitHub::new(&crate::provisioning::tests::settings())
            .unwrap()
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        github.origin = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let reader = ReadSession::new(&github, "fixture".into(), ReadScope::Target(42));
        let counter = Arc::new(AtomicUsize::new(0));
        let calls = counter.clone();
        let app = Router::new().route("/repositories/42/commits/main", get(move |headers: HeaderMap| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(headers["authorization"], "Bearer fixture");
                if n == 4 {
                    assert!(!headers.contains_key("if-none-match"));
                } else {
                    assert_eq!(headers["if-none-match"], "W/\"a\"");
                }
                match n {
                    0 | 4 | 5 => StatusCode::NOT_MODIFIED.into_response(),
                    1 | 6 => ([("etag", "\"b\"")], Json(json!({
                        "sha":"b".repeat(40),"commit":{"tree":{"sha":"c".repeat(40)}},"parents":[]
                    }))).into_response(),
                    2 => StatusCode::FORBIDDEN.into_response(),
                    _ => Json(json!({"sha":"bad","commit":{"tree":{"sha":"c".repeat(40)}},"parents":[]})).into_response(),
                }
            }
        }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let saved = |etag: &str, sha: &str| {
            serde_json::to_vec(&json!([etag, {
                "sha":sha,"commit":{"tree":{"sha":"b".repeat(40)}},"parents":[]
            }]))
            .unwrap()
        };
        let sha = "a".repeat(40);
        for bad in ["*", "W/*", "\"a\",\"b\"", "no-quotes", "\"a\n\""] {
            assert!(branch_validator(&saved(bad, &sha)).is_none());
        }
        assert!(branch_validator(&saved("\"a\"", "bad")).is_none());
        let read = |cached: bool, grant: Option<String>| {
            let prior = cached.then(|| branch_validator(&saved("W/\"a\"", &sha)).unwrap());
            reader.read_branch(
                "repositories/42",
                "main",
                FailureCode::InitialTreeUnavailable,
                prior,
                grant,
            )
        };
        assert_eq!(read(true, None).await.unwrap().0.sha, sha);
        let changed = read(true, None).await.unwrap();
        assert_eq!(changed.0.sha, "b".repeat(40));
        assert_eq!(changed.1.as_deref(), Some("\"b\""));
        assert!(read(true, None).await.is_err());
        assert!(read(true, None).await.is_err());
        assert!(read(false, None).await.is_err());
        assert!(read(true, Some("old-grant".into())).await.is_err());
        let fallback = read(true, Some("old-grant".into())).await.unwrap();
        assert_eq!(fallback.0.sha, "b".repeat(40));
        assert!(fallback.1.is_none());
        assert_eq!(counter.load(Ordering::SeqCst), 7);
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    }

    #[tokio::test]
    async fn root_probe_returns_first_conflict_to_its_durable_scheduler() {
        use axum::{response::IntoResponse, routing::get, Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut github = GitHub::new(&crate::provisioning::tests::settings())
            .unwrap()
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        github.origin = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let reader = ReadSession::new(&github, "test-token".into(), ReadScope::Generate);
        let repository: Repository = serde_json::from_value(json!({
            "id":42,"owner":{"id":1,"login":"lean4human"},"private":false,
            "full_name":"lean4human/probe","default_branch":"main"
        }))
        .unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let calls = count.clone();
        let app = Router::new().route("/repositories/42/commits/main", get(move || {
            let attempt = calls.fetch_add(1, Ordering::Relaxed);
            async move {
                if attempt == 0 {
                    return (StatusCode::CONFLICT, [("x-github-request-id","AB:42:1")]).into_response();
                }
                Json(json!({"sha":"a".repeat(40),"commit":{"tree":{"sha":"b".repeat(40)}},"parents":[]})).into_response()
            }
        }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let conflict = reader
            .initial_commit_after_creation(&repository)
            .await
            .err()
            .unwrap();
        assert_eq!(conflict.http_status(), Some(StatusCode::CONFLICT));
        assert_eq!(conflict.request_id(), Some("AB:42:1"));
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert_eq!(
            reader
                .initial_commit_after_creation(&repository)
                .await
                .unwrap()
                .sha,
            "a".repeat(40)
        );
        assert_eq!(count.load(Ordering::Relaxed), 2);
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    }

    #[tokio::test]
    #[ignore = "requires TEST_MONGODB_URI"]
    async fn shared_quota_fences_rest_and_graphql_across_instances_and_restarts() {
        use axum::{extract::State, http::Uri, response::IntoResponse, Json, Router};
        use mongodb::{bson::oid::ObjectId, Client};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let db = Client::with_uri_str(std::env::var("TEST_MONGODB_URI").unwrap())
            .await
            .unwrap()
            .database(&format!("test_installation_quota_{}", ObjectId::new()));
        let total = Arc::new(AtomicUsize::new(0));
        let reset = now_seconds() + 90;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin: Url = format!("http://{}/", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let router = Router::new()
            .fallback(
                move |State(total): State<Arc<AtomicUsize>>, uri: Uri| async move {
                    total.fetch_add(1, Ordering::SeqCst);
                    match uri.path() {
                        "/repos/lean4human/warm" => (
                            [
                                ("x-github-request-id", "1234:ABCD".to_owned()),
                                ("x-ratelimit-limit", "15000".to_owned()),
                                ("x-ratelimit-resource", "core".to_owned()),
                                ("x-ratelimit-remaining", "14999".to_owned()),
                                ("x-ratelimit-used", "1".to_owned()),
                                ("x-ratelimit-reset", reset.to_string()),
                            ],
                            Json(json!({"marker": "private-response-body"})),
                        )
                            .into_response(),
                        "/repos/lean4human/limited" => (
                            StatusCode::FORBIDDEN,
                            [
                                ("x-github-request-id", "ABCD:1234".to_owned()),
                                ("x-ratelimit-resource", "core".to_owned()),
                                ("x-ratelimit-remaining", "0".to_owned()),
                                ("x-ratelimit-reset", reset.to_string()),
                            ],
                            Json(json!({})),
                        )
                            .into_response(),
                        "/last" => (
                            [
                                ("x-ratelimit-resource", "core".to_owned()),
                                ("x-ratelimit-remaining", "0".to_owned()),
                                ("x-ratelimit-reset", reset.to_string()),
                            ],
                            Json(json!({"last":true})),
                        )
                            .into_response(),
                        "/graphql" => {
                            Json(json!({"errors":[{"type":"RATE_LIMITED"}]})).into_response()
                        }
                        "/retry" => (
                            StatusCode::TOO_MANY_REQUESTS,
                            [("retry-after", "45")],
                            Json(json!({"message":"secondary rate limit"})),
                        )
                            .into_response(),
                        _ => Json(json!({})).into_response(),
                    }
                },
            )
            .with_state(total.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let replica = |installation: &str| {
            let mut settings = crate::provisioning::tests::settings();
            settings.insert("GITHUB_APP_INSTALLATION_ID".into(), installation.into());
            let mut github = GitHub::new(&settings)
                .unwrap()
                .unwrap()
                .with_quota(&db)
                .unwrap();
            github.origin = origin.clone();
            github
        };
        let first = replica("20");
        let second = replica("20");
        let independent = replica("21");
        let code = FailureCode::RepositoryUnavailable;
        let install_error = FailureCode::InstallationUnavailable;
        let request = |client: &GitHub, path| client.request(Method::GET, path);
        let output = Capture::default();
        let writer = output.clone();
        let subscriber = tracing::Dispatch::new(
            tracing_subscriber::fmt()
                .json()
                .with_writer(move || writer.clone())
                .finish(),
        );
        assert!(send(
            request(&second, "repos/lean4human/warm?sig=private-success-query")
                .bearer_auth("private-success-token"),
            code,
        )
        .with_subscriber(subscriber.clone())
        .await
        .unwrap()
        .status()
        .is_success());
        let upstream = read::<Value>(
            request(&first, "repos/lean4human/limited"),
            StatusCode::OK,
            install_error,
        )
        .with_subscriber(subscriber.clone())
        .await
        .unwrap_err();
        assert_eq!(upstream.http_status(), Some(StatusCode::FORBIDDEN));
        assert_eq!(upstream.request_id(), Some("ABCD:1234"));
        let blocked = send(
            request(&second, "repos/lean4human/next?sig=private-signature")
                .bearer_auth("private-token")
                .json(&json!({"secret":"private-request"})),
            install_error,
        )
        .with_subscriber(subscriber.clone())
        .await
        .unwrap_err();
        assert_eq!(blocked.code, install_error);
        assert_eq!(blocked.retry_at, Some(reset));
        assert!(blocked.http_status().is_none());
        assert!(blocked.request_id().is_none());
        assert!(blocked.is_transport_unavailable());
        assert_eq!(total.load(Ordering::SeqCst), 2);
        // A new actor restores the confirmed pause; a pre-existing GraphQL permit remains independent.
        let restarted = replica("20");
        assert_eq!(
            send(request(&restarted, "next"), code)
                .await
                .unwrap_err()
                .retry_at,
            Some(reset)
        );
        let graphql = read_graphql(
            second.request(Method::POST, "graphql"),
            "workflowSource",
            code,
        )
        .await
        .unwrap_err();
        assert_eq!(graphql.http_status(), Some(StatusCode::OK));
        assert!(graphql.retry_at.is_some());
        assert!(send(restarted.request(Method::POST, "graphql"), code)
            .await
            .is_err());
        assert_eq!(total.load(Ordering::SeqCst), 3);
        // Rate-limited writes denied before submission retain an unambiguous creation checkpoint.
        let create = send(
            first.request(Method::POST, "repos/template/generate"),
            FailureCode::CreationUnconfirmed,
        )
        .await
        .unwrap_err();
        assert!(create.definitely_rejected());
        assert_eq!(total.load(Ordering::SeqCst), 3);
        assert!(send(request(&independent, "ordinary"), code).await.is_ok());
        let retry = read::<Value>(request(&independent, "retry"), StatusCode::OK, code)
            .await
            .unwrap_err();
        assert_eq!(retry.http_status(), Some(StatusCode::TOO_MANY_REQUESTS));
        assert!(send(independent.request(Method::POST, "graphql"), code)
            .await
            .is_err());
        assert_eq!(total.load(Ordering::SeqCst), 5);
        // A successful write can consume the last point while the pause journal
        // is unavailable. Preserve its response and fence the next operation.
        let writer = replica("22");
        db.run_command(
            mongodb::bson::doc! {"collMod":"eventStreams","validator":{"_id":{"$exists":false}}},
        )
        .await
        .unwrap();
        let response = send(writer.request(Method::POST, "last"), code)
            .await
            .unwrap();
        assert_eq!(response.json::<Value>().await.unwrap()["last"], true);
        let unconfirmed = send(request(&writer, "repos/lean4human/ordinary"), install_error)
            .with_subscriber(subscriber)
            .await
            .unwrap_err();
        assert_eq!(unconfirmed.code, install_error);
        assert!(unconfirmed.retry_at.is_none());
        assert!(unconfirmed.http_status().is_none());
        assert!(unconfirmed.request_id().is_none());
        assert!(unconfirmed.is_transport_unavailable());
        assert_eq!(total.load(Ordering::SeqCst), 6);
        db.run_command(mongodb::bson::doc! {"collMod":"eventStreams","validator":{}})
            .await
            .unwrap();
        assert_eq!(
            send(request(&writer, "ordinary"), code)
                .await
                .unwrap_err()
                .retry_at,
            Some(reset)
        );
        assert_eq!(total.load(Ordering::SeqCst), 6);
        for client in [first, second, restarted, independent, writer] {
            let actor = client.quota.unwrap();
            actor.stop_gracefully().await.unwrap();
            actor.wait_for_shutdown().await;
        }
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
        db.drop().await.unwrap();

        let bytes = output.0.lock().unwrap();
        let events = std::str::from_utf8(&bytes).unwrap();
        assert!(!events.contains("private-"), "{events}");
        let fields: Vec<Value> = events
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["fields"].clone())
            .collect();
        let attempts: Vec<_> = fields
            .iter()
            .filter(|fields| {
                fields["event"] == "operation_timing" && fields["http_status"].is_number()
            })
            .collect();
        assert_eq!(attempts.len(), 2);
        let success = attempts
            .iter()
            .find(|event| event["http_status"] == 200)
            .unwrap();
        assert_eq!(success["operation"], "github_rest_read_headers");
        assert_eq!(success["business"], "unknown");
        assert_eq!(success["credential"], "installation");
        assert_eq!(success["delegation"], "unknown");
        assert_eq!(success["outcome"], "http_2xx");
        assert_eq!(success["method"], "GET");
        assert_eq!(success["endpoint"], "/repos/lean4human/warm");
        assert_eq!(success["installation_id"], "20");
        assert_eq!(success["bucket"], "Core");
        assert_eq!(success["github_request_id"], "1234:ABCD");
        assert_eq!(success["rate_limit"], 15000);
        assert_eq!(success["rate_limit_used"], 1);
        assert_eq!(success["rate_limit_remaining"], 14999);
        assert_eq!(success["rate_limit_reset"], reset);
        assert_eq!(success["rate_limit_resource"], "core");
        assert!(success["duration_ms"].is_number());
        let failed = attempts
            .iter()
            .find(|event| event["http_status"] == 403)
            .unwrap();
        assert_eq!(failed["github_request_id"], "ABCD:1234");
        assert_eq!(failed["rate_limit_remaining"], 0);
        let upstream = fields
            .iter()
            .find(|fields| fields["event"] == "github_response_failed")
            .unwrap();
        assert_eq!(upstream["installation_id"], "20");
        assert_eq!(upstream["github_request_id"], "ABCD:1234");
        assert_eq!(upstream["rate_limit_remaining"], 0);
        assert_eq!(upstream["rate_limit_reset"], reset);
        assert_eq!(upstream["retry_at"], reset);
        assert_eq!(upstream["rate_limit_resource"], "core");
        let rejected: Vec<_> = fields
            .iter()
            .filter(|fields| fields["event"] == "github_request_failed")
            .collect();
        assert_eq!(rejected.len(), 2);
        for (fields, installation, path, outcome, retry_at) in [
            (
                rejected[0],
                "20",
                "/repos/lean4human/next",
                "quota_paused",
                Some(reset),
            ),
            (
                rejected[1],
                "22",
                "/repos/lean4human/ordinary",
                "quota_unconfirmed",
                None,
            ),
        ] {
            assert_eq!(fields["installation_id"], installation);
            assert_eq!(fields["bucket"], "Core");
            assert_eq!(fields["error_code"], "InstallationUnavailable");
            assert_eq!(fields["method"], "GET");
            assert_eq!(fields["endpoint"], path);
            assert_eq!(fields["failure"], outcome);
            assert_eq!(
                fields.get("retry_at"),
                retry_at.map(|until| json!(until)).as_ref()
            );
            assert!(fields.get("github_request_id").is_none());
            assert!(fields.get("http_status").is_none());
        }
        let timings: Vec<_> = fields
            .iter()
            .filter(|fields| fields["event"] == "operation_timing")
            .map(|fields| {
                assert_eq!(fields["operation"], "github_rest_read_headers");
                assert!(fields["duration_ms"].as_f64().unwrap() >= 0.0);
                fields["outcome"].as_str().unwrap()
            })
            .collect();
        assert_eq!(
            timings,
            ["http_2xx", "http_4xx", "quota_paused", "quota_unconfirmed"]
        );
    }

    #[tokio::test]
    async fn graphql_rate_limit_preserves_retry_after_on_http_success() {
        use axum::{routing::post, Json, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/graphql", listener.local_addr().unwrap());
        let service = Router::new().route(
            "/graphql",
            post(|| async {
                (
                    [("retry-after", "300")],
                    Json(json!({"errors":[{"type":"RATE_LIMITED"}]})),
                )
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, service).await });
        let before = mongodb::bson::DateTime::now()
            .timestamp_millis()
            .div_euclid(1000);
        super::super::publisher_retry_key()
            .scope(std::cell::Cell::new(None), async {
                let result = read_graphql(
                    RequestBuilder::external(reqwest::Client::new().post(endpoint)),
                    "createCommitOnBranch",
                    FailureCode::TargetInitializationUnconfirmed,
                )
                .await;
                assert_eq!(result.unwrap_err().http_status(), Some(StatusCode::OK));
                let now = mongodb::bson::DateTime::now()
                    .timestamp_millis()
                    .div_euclid(1000);
                assert!((before + 300..=now + 300)
                    .contains(&super::super::publisher_retry_at().unwrap()));
            })
            .await;
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    }

    #[tokio::test]
    async fn github_failures_emit_upstream_evidence_without_secrets() {
        use axum::{
            body::Body,
            response::IntoResponse,
            routing::{get, post},
            Json, Router,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let fixture = Router::new()
            .route("/app/stalled", get(std::future::pending::<StatusCode>))
            .route(
                "/repos/lean4human/example",
                get(|| async {
                    (
                        StatusCode::FORBIDDEN,
                        [
                            ("x-github-request-id", "ABC0:1234:DEF5"),
                            ("x-ratelimit-limit", "5000"),
                            ("x-ratelimit-remaining", "42"),
                            ("x-ratelimit-used", "4958"),
                            ("x-ratelimit-reset", "1796749999"),
                            ("x-ratelimit-resource", "core"),
                            ("retry-after", "60"),
                            ("x-accepted-github-permissions", "contents=read; metadata=read"),
                            ("set-cookie", "private-cookie"),
                        ],
                        Json(json!({"message": "You have exceeded a secondary rate limit. private-body"})),
                    )
                        .into_response()
                }),
            )
            .route(
                "/graphql",
                post(|| async {
                    (
                        [("x-github-request-id", "9876:5432")],
                        Json(json!({"errors": [{
                            "type": "FORBIDDEN",
                            "message": "Resource not accessible by integration. private-graphql"
                        }]})),
                    )
                }),
            )
            .route(
                "/app/large",
                get(|| async { (StatusCode::BAD_GATEWAY, "private-large".repeat(1024)) }),
            )
            .route(
                "/repositories/42/commits/main",
                get(|| async {
                    let stalled = futures_util::stream::pending::<Result<&'static str, io::Error>>();
                    (
                        StatusCode::FORBIDDEN,
                        [("x-github-request-id", "CDEF:1234")],
                        Body::from_stream(stalled),
                    )
                }),
            )
            .route(
                "/repositories/43/commits/main",
                get(|| async {
                    let stalled = futures_util::stream::pending::<Result<&'static str, io::Error>>();
                    (
                        StatusCode::OK,
                        [("x-github-request-id", "CDEF:4321")],
                        Body::from_stream(stalled),
                    )
                }),
            )
            .route(
                "/repositories/44/commits/main",
                get(|| async {
                    let stalled = futures_util::stream::pending::<Result<&'static str, io::Error>>();
                    (
                        StatusCode::CONFLICT,
                        [("x-github-request-id", "CAFE:4444")],
                        Body::from_stream(stalled),
                    )
                }),
            )
            .route(
                "/repos/lean4human/missing",
                get(|| async {
                    (
                        StatusCode::NOT_FOUND,
                        [("x-github-request-id", "ABCD:5678")],
                        Json(json!({"message": "Not Found"})),
                    )
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, fixture).await });
        let output = Capture::default();
        let writer = output.clone();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_writer(move || writer.clone())
            .finish();
        let http = reqwest::Client::new();
        let mut github = GitHub::new(&crate::provisioning::tests::settings())
            .unwrap()
            .unwrap();
        github.origin = Url::parse(&origin).unwrap();
        let reader = ReadSession::new(&github, "private-token".into(), ReadScope::Generate);
        async {
            let denied = read::<Value>(
                RequestBuilder::external(http.get(format!("{origin}/repos/lean4human/example?token=private-query")).bearer_auth("private-token")),
                StatusCode::OK,
                FailureCode::RepositoryUnavailable,
            )
            .await
            .unwrap_err();
            assert_eq!(
                serde_json::to_value(denied).unwrap(),
                json!({"code":"repository_unavailable","httpStatus":403,"requestId":"ABC0:1234:DEF5"})
            );
            let graphql = read_graphql(
                RequestBuilder::external(http.post(format!("{origin}/graphql")).json(&json!({"secret":"private-request"}))),
                "createCommitOnBranch",
                FailureCode::TargetInitializationUnconfirmed,
            )
            .await
            .unwrap_err();
            assert_eq!(graphql.request_id(), Some("9876:5432"));
            assert_eq!(graphql.http_status(), Some(StatusCode::OK));
            let large = read::<Value>(
                RequestBuilder::external(http.get(format!("{origin}/app/large"))),
                StatusCode::OK,
                FailureCode::InstallationUnavailable,
            )
            .await
            .unwrap_err();
            assert_eq!(large.http_status(), Some(StatusCode::BAD_GATEWAY));
            let near_deadline = read_initial_commit(
                RequestBuilder::external(http.get(format!("{origin}/repositories/42/commits/main"))),
                Instant::now() + Duration::from_millis(160),
            )
            .await
            .expect("GitHub sent the failure headers before the retry deadline");
            let denied = near_deadline.err().unwrap();
            assert_eq!(denied.http_status(), Some(StatusCode::FORBIDDEN));
            assert_eq!(denied.request_id(), Some("CDEF:1234"));
            assert!(reader.repository("missing").await.unwrap().is_none());
            let missing = reader
                .existing_repository("missing", FailureCode::CreationUnconfirmed)
                .await
                .err()
                .unwrap();
            assert_eq!(missing.code, FailureCode::CreationUnconfirmed);
            assert_eq!(missing.http_status(), Some(StatusCode::NOT_FOUND));
            assert_eq!(missing.request_id(), Some("ABCD:5678"));
            assert!(read_initial_commit(
                RequestBuilder::external(http.get(format!("{origin}/repositories/43/commits/main"))),
                Instant::now() + Duration::from_millis(160),
            ).await.is_none());
            let stalled = send(
                RequestBuilder::external(http.get(format!("{origin}/repositories/42/commits/main"))),
                FailureCode::InitialTreeUnavailable,
            )
            .await
            .unwrap();
            let mut pending = Box::pin(expect_status(
                stalled,
                StatusCode::OK,
                FailureCode::InitialTreeUnavailable,
            ));
            assert!(futures_util::poll!(pending.as_mut()).is_pending());
            drop(pending);

            let conflict = send(
                RequestBuilder::external(http.get(format!("{origin}/repositories/44/commits/main"))),
                FailureCode::InitialTreeUnavailable,
            )
            .await
            .unwrap();
            let mut decode = Box::pin(decode_initial_commit(
                conflict,
                Instant::now() + REQUEST_TIMEOUT,
            ));
            let std::task::Poll::Ready(Err(conflict)) = futures_util::poll!(decode.as_mut()) else {
                panic!("retryable conflicts must return from the response headers");
            };
            assert_eq!(conflict.http_status(), Some(StatusCode::CONFLICT));

            let timeout = send(
                RequestBuilder::external(http.get(format!("{origin}/app/stalled")).timeout(Duration::from_millis(60))),
                FailureCode::InstallationUnavailable,
            )
            .await
            .unwrap_err();
            assert!(timeout.is_transport_unavailable());
        }
        .with_subscriber(subscriber)
        .await;
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
        let bytes = output.0.lock().unwrap();
        let events = std::str::from_utf8(&bytes).unwrap();
        assert!(!events.contains("private-"), "{events}");
        let events: Vec<Value> = events
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let timings: Vec<_> = events
            .iter()
            .map(|event| &event["fields"])
            .filter(|fields| fields["event"] == "operation_timing")
            .map(|fields| {
                assert!(fields["duration_ms"].as_f64().unwrap() >= 0.0);
                let outcome = fields["outcome"].as_str().unwrap();
                let method = fields["method"].as_str().unwrap();
                let endpoint = fields["endpoint"].as_str().unwrap();
                assert!(matches!(method, "GET" | "POST"));
                assert!(endpoint.starts_with('/'));
                if outcome == "timeout" {
                    assert_eq!(method, "GET");
                    assert_eq!(endpoint, "/app/stalled");
                    assert!(fields.get("http_status").is_none());
                    assert!(fields.get("github_request_id").is_none());
                    assert!(fields.get("rate_limit_remaining").is_none());
                } else {
                    assert!(fields["http_status"].is_number());
                }
                (fields["operation"].as_str().unwrap(), outcome)
            })
            .collect();
        assert_eq!(
            timings,
            [
                ("github_rest_read_headers", "http_4xx"),
                ("github_graphql_headers", "http_2xx"),
                ("github_rest_read_headers", "http_5xx"),
                ("github_rest_read_headers", "http_4xx"),
                ("github_rest_read_headers", "http_4xx"),
                ("github_rest_read_headers", "http_4xx"),
                ("github_rest_read_headers", "http_2xx"),
                ("github_rest_read_headers", "http_4xx"),
                ("github_rest_read_headers", "http_4xx"),
                ("github_rest_read_headers", "timeout"),
            ]
        );
        let transport_failures: Vec<_> = events
            .iter()
            .map(|event| &event["fields"])
            .filter(|fields| fields["event"] == "github_request_failed")
            .collect();
        assert_eq!(transport_failures.len(), 1);
        assert_eq!(transport_failures[0]["failure"], "timeout");
        let events: Vec<_> = events
            .iter()
            .filter(|event| event["fields"]["event"] == "github_response_failed")
            .collect();
        assert_eq!(events.len(), 8);
        let fields = &events[0]["fields"];
        for (key, expected) in [
            ("event", json!("github_response_failed")),
            ("github_request_id", json!("ABC0:1234:DEF5")),
            ("method", json!("GET")),
            ("endpoint", json!("/repos/lean4human/example")),
            ("http_status", json!(403)),
            ("expected_status", json!(200)),
            ("rate_limit", json!(5000)),
            ("rate_limit_remaining", json!(42)),
            ("rate_limit_used", json!(4958)),
            ("rate_limit_reset", json!(1796749999)),
            ("rate_limit_resource", json!("core")),
            ("retry_after_seconds", json!(60)),
            (
                "accepted_github_permissions",
                json!("contents=read; metadata=read"),
            ),
            ("github_reason", json!("secondary_rate_limit")),
        ] {
            assert_eq!(fields[key], expected, "field {key}");
        }
        assert_eq!(events[1]["fields"]["details"], "graphql_error");
        assert_eq!(events[1]["fields"]["method"], "POST");
        assert_eq!(events[1]["fields"]["operation"], "createCommitOnBranch");
        assert_eq!(
            events[1]["fields"]["github_reason"],
            "integration_permission"
        );
        assert_eq!(events[2]["fields"]["details"], "body_too_large");
        assert_eq!(events[3]["fields"]["details"], "body_timeout");
        assert_eq!(events[3]["fields"]["github_request_id"], "CDEF:1234");
        assert_eq!(events[4]["fields"]["github_request_id"], "ABCD:5678");
        assert_eq!(events[4]["fields"]["http_status"], 404);
        assert_eq!(events[5]["fields"]["http_status"], 200);
        assert_eq!(events[5]["fields"]["details"], "body_timeout");
        assert_eq!(events[5]["fields"]["github_request_id"], "CDEF:4321");
        assert_eq!(events[6]["fields"]["details"], "body_cancelled");
        assert_eq!(events[6]["fields"]["github_request_id"], "CDEF:1234");
        assert_eq!(events[7]["fields"]["details"], "initial_commit_pending");
        assert_eq!(events[7]["fields"]["github_request_id"], "CAFE:4444");
    }

    #[test]
    fn release_redirect_uses_only_the_asset_origin_without_the_repository_token() {
        let github = GitHub::new(&crate::provisioning::tests::settings())
            .unwrap()
            .unwrap();
        let reader = ReadSession::new(&github, "fixture-installation".into(), ReadScope::Generate);
        let location = "https://release-assets.githubusercontent.com/download?sig=fixture";
        let download = reader
            .release_asset_request(location)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(download.url().as_str(), location);
        assert!(!download
            .headers()
            .contains_key(reqwest::header::AUTHORIZATION));
        assert!(reader
            .release_asset_request("https://other.example/download")
            .is_none());
        assert!(reader
            .release_asset_request("https://user@release-assets.githubusercontent.com/download")
            .is_none());
    }

    #[test]
    fn app_only_rule_requires_pull_request_bypass_and_an_effective_update_restriction() {
        let expected = proof_update_ruleset(6015688);
        let mut actual = json!({
            "id": 28676781,
            "name": "Lean4Human App-only topic merges",
            "target": "branch",
            "enforcement": "active",
            "bypass_actors": [{
                "actor_id": 6015688,
                "actor_type": "Integration",
                "bypass_mode": "pull_request"
            }],
            "conditions": {"ref_name": {"include": ["refs/heads/main"], "exclude": []}},
            "rules": [{"type": "update"}]
        });
        let mut effective = vec![json!({
            "type": "update",
            "ruleset_id": 28676781,
        })];
        assert!(matches_proof_ruleset(&actual, &expected));
        assert!(ruleset_effective(&effective, 28676781, &expected));
        assert!(!ruleset_effective(&effective, 28614949, &expected));
        assert!(!ruleset_effective(&[], 28676781, &expected));

        let fetch_merge = json!({"update_allows_fetch_and_merge": true});
        actual["rules"][0]["parameters"] = fetch_merge.clone();
        effective[0]["parameters"] = fetch_merge;
        assert!(!matches_proof_ruleset(&actual, &expected));
        assert!(!ruleset_effective(&effective, 28676781, &expected));

        actual["rules"][0]["parameters"] = json!({"update_allows_fetch_and_merge": false});
        actual["bypass_actors"][0]["bypass_mode"] = json!("always");
        assert!(!matches_proof_ruleset(&actual, &expected));
        actual["bypass_actors"][0]["bypass_mode"] = json!("pull_request");
        actual["bypass_actors"][0]["actor_id"] = json!(123);
        assert!(!matches_proof_ruleset(&actual, &expected));
        actual["bypass_actors"] = Value::Null;
        assert!(!matches_proof_ruleset(&actual, &expected));
    }
}
