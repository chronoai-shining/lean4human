use super::*;
use ring::digest::{digest, SHA256};
use std::collections::BTreeMap;

pub(crate) const BOUND: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
pub(crate) const CORRECTED: &str = "5555000055550000555500005555000055550000";
const CORRECTION_FENCE: &str = "7777000077770000777700007777000077770000";
const CORRECTED_REGISTRY: &str = "6666000066660000666600006666000066660000";
const ADVANCED: &str = "abababababababababababababababababababab";
pub(crate) const REVIEW_PACKET: &str = "3131313131313131313131313131313131313131";
const REVIEW_CANDIDATE: &str = "3232323232323232323232323232323232323232";
const REVIEW_ADVANCED: &str = "4949494949494949494949494949494949494949";
const BACKFILLED: &str = "4444444444444444444444444444444444444444";
const BOUND_TREE: &str = "5555555555555555555555555555555555555555";
const BACKFILLED_TREE: &str = "6666666666666666666666666666666666666666";
pub(crate) const ADMITTED: &str = "ffffffffffffffffffffffffffffffffffffffff";
const SOURCE_SHA: &str = "2222222222222222222222222222222222222222";
const ADMISSION_PR_HEAD: &str = "1111111111111111111111111111111111111111";
const TEMPLATE: &str = "the-omega-institute/lean4human-prover-template";
const ID: &str = "proposition";
const REGISTRY: &str = "lean/targets.json";
const ANSWERS: [&str; 2] = [
    ".chrono-harness/template-answers.yml",
    "lean/engineering/.chrono-harness/template-answers.yml",
];
const TARGET: &str = "lean/targets/proposition/Target.lean";
const PROPOSAL: &str = "lean/preparation/proposition/proposal.json";
const INPUT_README: &str = "lean/preparation/portal-publication/README.md";
const INPUT_LEAN: &str = "lean/preparation/portal-publication/Target.lean";
const MANUSCRIPT: &str = "README.md";
const TEMPLATE_GUIDE: &[u8] = b"# Template guide\n";
const FILEMAP: &str = ".chrono-harness/FILEMAP.json";
const AUDIT: &str = "lean/preparation/proposition/audit.json";
const CHECKER: &str = "37a30f9844354f84a03ea53e59afca8da5f730cf";
const WORKFLOW: &str = ".github/workflows/paper-proof.yml";
pub(crate) const PUBLISHER: &str = ".github/workflows/paper-publish.yml";
pub(crate) const STATEMENT: &str = "For every natural number n, n + 0 = n.";
pub(crate) const LEAN: &str =
    "import Mathlib.Data.Nat.Basic\r\n\r\ndef wishpool_target_prop : Prop := ∀ n : Nat, n + 0 = n";

const INITIAL_FILEMAP: &str = r#"{
  "schema_version": 2,
  "status": "active",
  "files": [
    {"path": ".chrono-harness/FILEMAP.json", "owner": "maintenance", "unknown": {"keep": [1, 2]}},
    {"path": "lean/targets.json", "owner": "verification"},
    {"path": "tools/ci/harness_check.py", "owner": "maintenance"}
  ],
  "custom": {"files": ["unchanged"], "value": 1.00}
}
"#;

#[derive(Default)]
pub(crate) struct TargetMock {
    pub(super) input_workflow: bool,
    pub(super) input_declaration: Option<&'static str>,
    pub(super) input_script: Option<&'static str>,
    preparation_ancestry_reads: usize,
    pub(super) repository: MockRepository,
    pub(crate) tokens: usize,
    pub(crate) mutations: usize,
    pub(crate) lose_response: bool,
    backfilled: bool,
    advanced: bool,
    pub(crate) lose_registration_response: bool,
    pub(crate) unconfirmed_preparation_read: bool,
    readback_after_mutation: usize,
    readback_heads: VecDeque<&'static str>,
    readback_delays: VecDeque<Duration>,
    unrelated_readback: bool,
    changed_readback_file: Option<&'static str>,
    preparation_contents_reads: usize,
    prepared_filemap_gets: usize,
    initial_tree_gets: usize,
    changed_preparation_filemap: Option<bool>,
    bound_source_gets: usize,
    bound_source_batches: usize,
    template_batches: usize,
    template_guide_gets: usize,
    pub(crate) registration_file_gets: usize,
    pub(crate) registration_file_batches: usize,
    pub(crate) lose_correction_response: bool,
    correction_message: Option<String>,
    correction_paths: Vec<String>,
    corrected_source: BTreeMap<String, Vec<u8>>,
    corrected_registry: bool,
    original: BTreeMap<String, Vec<u8>>,
    conflict: bool,
    nonempty_initial: bool,
    overwrite_branch: bool,
    published: bool,
    pub(crate) invalid_asset: bool,
    substituted_file: Option<&'static str>,
    ci_recheck_requests: usize,
    environment_contents_gets: usize,
    admitted_workflow_gets: usize,
    pub(crate) skipped_publisher_receipt: bool,
    pub(crate) unprotected: bool,
    permission_denied: bool,
    substituted_pull_file: Option<&'static str>,
    admission_contents_gets: usize,
    admission_batches: usize,
    template_without_filemap: bool,
    filemap_removed: bool,
    obstructed_source: bool,
    filemap_directory: bool,
    rebound: BTreeMap<String, Vec<u8>>,
    review_branch: String,
    review_main_advanced: bool,
    lose_review_ref: bool,
    lose_merge: bool,
    pub(crate) reject_review_merge: bool,
    pub(crate) concurrent_review_merge: bool,
    pub(crate) source_commit_reads: usize,
    changed_review_actor: bool,
    review_head: String,
    pub(crate) review_packet_queries: usize,
    review_packet_contents_gets: usize,
    pub(crate) review_base_map_readbacks: Vec<String>,
    review_candidate_base_gets: usize,
    review_pull: bool,
    review_draft: bool,
    pub(crate) stale_bound_pull: bool,
    lose_ready_response: bool,
    pub(crate) review_check_complete: bool,
    pub(crate) review_check_failed: bool,
    pub(crate) review_check_skipped: bool,
    pub(crate) failed_run: u64,
    pub(crate) failed_steps: Value,
    pub(crate) close_calls: usize,
    pub(crate) review_closed: bool,
    pub(crate) reject_correction_before_write: bool,
    pub(crate) correction_history_unavailable: bool,
    pub(crate) correction_fenced: bool,
    pub(crate) lose_fence_response: bool,
    pub(crate) change_head_after_evidence: bool,
    pub(crate) merge_after_evidence: bool,
    evidence_read: bool,
    review_files: BTreeMap<String, Vec<u8>>,
    admitted: BTreeMap<String, Vec<u8>>,
}

impl TargetMock {
    pub(super) fn branch_readback(&mut self) -> (&'static str, &'static str, Duration) {
        if self.mutations == self.readback_after_mutation {
            if let Some(head) = self.readback_heads.pop_front() {
                let tree = match head {
                    INITIAL_COMMIT => PINNED_TREE,
                    BACKFILLED | ADVANCED => BACKFILLED_TREE,
                    _ => BOUND_TREE,
                };
                return (
                    head,
                    tree,
                    self.readback_delays.pop_front().unwrap_or_default(),
                );
            }
        }
        (self.head(), self.tree(), Duration::ZERO)
    }

    pub(crate) fn reset_failed_evidence_read(&mut self) {
        self.evidence_read = false;
    }

    pub(crate) fn original_review_is_open(&self) -> bool {
        self.review_pull && !self.review_closed && self.head() != ADMITTED
    }

    pub(crate) fn review_pr(&self) -> (&str, &str, bool) {
        assert!(self.original_review_is_open());
        (&self.review_branch, &self.review_head, self.review_draft)
    }

    pub(crate) fn correction_written(&self) -> bool {
        self.correction_message.is_some()
    }

    pub(crate) fn allow_another_review(&mut self) {
        assert!(!self.review_closed);
        self.review_closed = false;
        self.review_branch.clear();
        self.review_files.clear();
        self.review_head.clear();
        self.review_pull = false;
        self.review_check_complete = false;
        self.review_check_failed = false;
        self.failed_run = 0;
    }

    pub(super) fn tree(&self) -> &'static str {
        match self.head() {
            INITIAL_COMMIT => PINNED_TREE,
            BACKFILLED => BACKFILLED_TREE,
            _ => BOUND_TREE,
        }
    }

    pub(super) fn head(&self) -> &'static str {
        if !self.admitted.is_empty() || self.overwrite_branch {
            ADMITTED
        } else if self.corrected_registry {
            CORRECTED_REGISTRY
        } else if self.correction_message.is_some() {
            CORRECTED
        } else if self.correction_fenced {
            CORRECTION_FENCE
        } else if self.review_main_advanced {
            REVIEW_ADVANCED
        } else if self.backfilled {
            BACKFILLED
        } else if self.advanced {
            ADVANCED
        } else if !self.rebound.is_empty() {
            BOUND
        } else {
            INITIAL_COMMIT
        }
    }

    pub(crate) fn assert_registered(&self, lean: &str) {
        let manifest: Value = serde_json::from_slice(&self.rebound[REGISTRY]).unwrap();
        let row = &manifest["targets"][ID];
        assert_eq!(manifest["targets"].as_object().unwrap().len(), 1);
        assert_eq!(row["state"], "preparing");
        assert_eq!(row["target_digest"], hash(lean));
        assert_eq!(self.rebound[TARGET], lean.as_bytes());
        assert_eq!(row["source"]["revision"], BOUND);
        assert_eq!(row["source"]["path"], MANUSCRIPT);
        assert_eq!(row["source"]["sha256"], hash(&self.original[MANUSCRIPT]));
        let map: Value = serde_json::from_slice(&self.rebound[FILEMAP]).unwrap();
        assert!(map["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["path"] == TARGET));
    }

    pub(crate) fn publication(&self) -> (&str, &[u8]) {
        (
            std::str::from_utf8(&self.rebound[INPUT_README]).unwrap(),
            &self.rebound[INPUT_LEAN],
        )
    }

    pub(crate) fn manuscript(&self) -> &str {
        std::str::from_utf8(&self.rebound[MANUSCRIPT]).unwrap()
    }

    pub(crate) fn assert_corrected(&self, previous_lean: &str, lean: &str, excerpt: &str) {
        assert_eq!(self.rebound[TARGET], lean.as_bytes());
        assert_eq!(self.rebound[INPUT_LEAN], lean.as_bytes());
        assert_eq!(self.original[TARGET], previous_lean.as_bytes());
        assert_eq!(self.original[INPUT_LEAN], previous_lean.as_bytes());
        assert_eq!(self.corrected_source[TARGET], lean.as_bytes());
        assert_eq!(self.corrected_source[INPUT_LEAN], lean.as_bytes());
        let mut modified = vec![MANUSCRIPT, INPUT_README];
        if previous_lean != lean {
            modified.extend([INPUT_LEAN, TARGET]);
        }
        assert_eq!(self.correction_paths, modified);
        assert!(self.manuscript().contains(excerpt));
        assert!(!std::str::from_utf8(&self.original[MANUSCRIPT])
            .unwrap()
            .contains(excerpt));
        let registry: Value = serde_json::from_slice(&self.rebound[REGISTRY]).unwrap();
        assert_eq!(registry["targets"][ID]["source"]["revision"], CORRECTED);
        assert_eq!(
            registry["targets"][ID]["source"]["sha256"],
            hash(&self.rebound[MANUSCRIPT])
        );
        assert_eq!(registry["targets"][ID]["target_digest"], hash(lean));
        assert_eq!(self.mutations, 4);
    }

    pub(crate) fn assert_registered_titles(&self, en: &str, zh: &str) {
        let registry: Value = serde_json::from_slice(&self.rebound[REGISTRY]).unwrap();
        let reading = &registry["targets"][ID]["reading"];
        assert_eq!(reading["en"]["title"], en);
        assert_eq!(reading["zh"]["title"], zh);
    }

    fn current_filemap(&self) -> Option<&[u8]> {
        if self.filemap_removed {
            None
        } else {
            self.rebound
                .get(FILEMAP)
                .map(Vec::as_slice)
                .or_else(|| (!self.template_without_filemap).then_some(INITIAL_FILEMAP.as_bytes()))
        }
    }

    pub(crate) fn admit(&mut self, lean: &str, statement: &str) {
        let name = &self.repository.name;
        let repo = format!("lean4human/{name}");
        let mut registry: Value = serde_json::from_slice(&self.rebound[REGISTRY]).unwrap();
        let registered = registry["targets"][ID].is_object();
        let source = if registered {
            registry["targets"][ID]["source"].clone()
        } else {
            json!({"revision":SOURCE_SHA,"path":MANUSCRIPT,"sha256":hash(statement)})
        };
        let kind = registry["targets"][ID]["kind"]
            .as_str()
            .unwrap_or("open-question")
            .to_owned();
        let scope = json!({
            "source_sha256": source["sha256"], "target_digest": hash(lean),
            "preparer":"test-proposal-operation", "reviewer":"test-audit-operation",
        });
        let proposal = json!({
            "schema":"mathesis.paper-target-proposal.v1","repository":repo,"target_id":ID,
            "source":source,"source_digest":source["sha256"],"kind":kind,"environment":registry["environment"],
            "target":{"state":"preparing","lean":lean,"target_digest":hash(lean)},
            "producer_operation":"test-proposal-operation","review_scope":scope,
        });
        let canonical = format!("{}\n", serde_json::to_string_pretty(&proposal).unwrap());
        let audit = json!({
            "schema":"mathesis.paper-target-audit.v1","repository":repo,"target_id":ID,
            "source_digest":source["sha256"],"proposal_digest":hash(&canonical),
            "reviewer_operation":"test-audit-operation","disposition":"supported","omitted_source_clauses":[],
        }).to_string();
        let mut review = scope;
        review["evidence"] = json!({
            "owner_pull_request":2,"proposal_sha256":hash(&canonical),"audit_sha256":hash(&audit),
        });
        let row = &mut registry["targets"][ID];
        row["state"] = json!("ready");
        row["kind"] = json!(kind);
        row["source"] = source;
        row["target_digest"] = json!(hash(lean));
        row["review"] = review;
        self.admitted.extend([
            (REGISTRY.into(), registry.to_string().into_bytes()),
            (TARGET.into(), lean.into()),
            (PROPOSAL.into(), canonical.into_bytes()),
            (AUDIT.into(), audit.into_bytes()),
            ("README.md".into(), statement.into()),
        ]);
    }

    pub(crate) fn publish_elaboration(&mut self) {
        self.published = true;
    }

    fn release_assets(&self) -> [Vec<u8>; 2] {
        let name = &self.repository.name;
        let elaboration = json!({
            "schema":"mathesis.target-elaboration.v1", "closed_prop_guard":true,
            "environment":registry(TEMPLATE)["environment"],
            "environment_files":{
                "lake-manifest.json":hash("lake-manifest.json"),
                "lakefile.toml":hash("lakefile.toml"),
                "lean-toolchain":hash("lean-toolchain"),
            },
            "targets":{ID: hash(&self.admitted[TARGET])},
        })
        .to_string()
        .into_bytes();
        let admission = json!({
            "schema":"mathesis.paper-elaboration-evidence.v1","repository":format!("lean4human/{name}"),
            "revision":ADMITTED,"harness_revision":CHECKER,"elaboration_sha256":hash(&elaboration),
            "execution":{"run_id":501,"run_attempt":2,"workflow_id":17,"artifact_digest":format!("sha256:{}",hash("original artifact")),
                "run_url":format!("https://github.com/lean4human/{name}/actions/runs/501")},
        }).to_string().into_bytes();
        [admission, elaboration]
    }

    fn review_pull_response(&self, path: &str, id: u64, repo: &str) -> Response {
        let bot = json!({"login":"publisher[bot]","id":if self.changed_review_actor {86} else {85},"type":"Bot"});
        let merged = self.head() == ADMITTED;
        if path == "pulls/3" {
            let visible_head = if (self.evidence_read && self.change_head_after_evidence)
                || (self.stale_bound_pull && self.review_head == REVIEW_CANDIDATE)
            {
                REVIEW_PACKET
            } else {
                &self.review_head
            };
            let merged = merged || (self.evidence_read && self.merge_after_evidence);
            Json(json!({"id":83,"number":3,"node_id":"PR_test_review","draft":self.review_draft,"merged":merged,"state":if merged || self.review_closed {"closed"}else{"open"},
            "changed_files":self.review_files.len(),"merge_commit_sha":if merged{Some(ADMITTED)}else{None},
            "user":bot,"merged_by":if merged{bot.clone()}else{Value::Null},
            "head":{"sha":visible_head,"ref":self.review_branch,"repo":{"id":id,"full_name":repo}},
            "base":{"ref":"main","repo":{"id":id,"full_name":repo},"sha":if self.corrected_registry { CORRECTED_REGISTRY } else if self.review_main_advanced { REVIEW_ADVANCED } else { BACKFILLED }}})).into_response()
        } else {
            Json(self.review_files.keys().map(|path|json!({"filename":path,"status":if path==REGISTRY || path==FILEMAP {"modified"}else{"added"}})).collect::<Vec<_>>()).into_response()
        }
    }

    fn initial_workspace_text(&self, path: &str) -> Option<String> {
        if path == REGISTRY {
            let mut initial = registry(TEMPLATE);
            if self.nonempty_initial {
                initial["targets"][ID] = json!({"state":"preparing"});
            }
            Some(initial.to_string())
        } else if path == ANSWERS[0] {
            Some(format!(
                "repository: \"{TEMPLATE}\"\ndev_branch: \"main\"\n"
            ))
        } else if path == ANSWERS[1] {
            Some(format!("dev_branch: main\nrepository: {TEMPLATE}\n"))
        } else {
            None
        }
    }

    fn contents_at(&self, file: &str, revision: &str) -> Option<Vec<u8>> {
        match (file, revision) {
            (MANUSCRIPT, INITIAL_COMMIT) => Some(TEMPLATE_GUIDE.to_vec()),
            (MANUSCRIPT, BOUND | BACKFILLED) if !self.rebound.contains_key(MANUSCRIPT) => {
                Some(TEMPLATE_GUIDE.to_vec())
            }
            (_, INITIAL_COMMIT) if file == REGISTRY || ANSWERS.contains(&file) => {
                self.initial_workspace_text(file).map(String::into_bytes)
            }
            (REGISTRY, ADMITTED) if self.overwrite_branch => {
                Some(registry("wrong/repo").to_string().into_bytes())
            }
            (FILEMAP, INITIAL_COMMIT) => {
                (!self.template_without_filemap).then_some(INITIAL_FILEMAP.as_bytes().to_vec())
            }
            (_, REVIEW_PACKET | REVIEW_CANDIDATE) if !self.review_branch.is_empty() => self
                .review_files
                .get(file)
                .or_else(|| self.rebound.get(file))
                .cloned(),
            (FILEMAP, _) => self.current_filemap().map(<[u8]>::to_vec),
            (WORKFLOW, ADMITTED | BACKFILLED | REVIEW_ADVANCED | CORRECTED_REGISTRY) => {
                Some(include_bytes!("fixtures/mathesis/staged-paper-proof.yml").to_vec())
            }
            (PUBLISHER, ADMITTED) => {
                Some(include_bytes!("fixtures/mathesis/staged-paper-publish.yml").to_vec())
            }
            (_, ADMITTED) if self.substituted_file == Some(file) => Some(b"changed".to_vec()),
            (_, ADMITTED) if file.starts_with("lean/environment/") => Some(
                file.strip_prefix("lean/environment/")
                    .unwrap()
                    .as_bytes()
                    .to_vec(),
            ),
            (_, ADMISSION_PR_HEAD) if self.substituted_pull_file == Some(file) => {
                Some(b"changed".to_vec())
            }
            (_, ADVANCED) if self.changed_readback_file == Some(file) => Some(b"{}".to_vec()),
            (_, ADMITTED | ADMISSION_PR_HEAD | SOURCE_SHA) => self
                .admitted
                .get(file)
                .or_else(|| self.rebound.get(file))
                .cloned(),
            (_, CORRECTED) => self.corrected_source.get(file).cloned(),
            (_, BOUND) if self.head() != BOUND => self.original.get(file).cloned(),
            (_, BOUND | ADVANCED | BACKFILLED | REVIEW_ADVANCED | CORRECTED_REGISTRY) => {
                self.rebound.get(file).cloned()
            }
            _ => panic!("unexpected Git file {file} at {revision}"),
        }
    }

    pub(super) fn respond(
        &mut self,
        method: &str,
        path: &str,
        query: Option<&str>,
        auth: &str,
        body: &[u8],
    ) -> Response {
        let MockRepository { name, id } = &self.repository;
        let repo = format!("lean4human/{name}");
        let review_path = path.strip_prefix(&format!("/repos/{repo}/")).unwrap_or("");
        if method == "POST"
            && path == "/graphql"
            && matches!(
                auth,
                "Bearer mock-installation-token" | "Bearer mock-target-read-token"
            )
        {
            let input: Value = serde_json::from_slice(body).unwrap();
            assert!(input["query"]
                .as_str()
                .unwrap()
                .contains("query WorkspaceFiles("));
            let revision = input["variables"]["revision"].as_str().unwrap();
            let vars = &input["variables"];
            assert_eq!(vars["owner"], "lean4human");
            assert_eq!(vars["name"], name.as_str());
            let paths: Vec<_> = (0..vars.as_object().unwrap().len() - 3)
                .map(|index| {
                    let alias = format!("file{index}");
                    let query = input["query"].as_str().unwrap();
                    assert!(query.contains(&format!("${alias}:String!")));
                    assert!(query.contains(&format!(
                        "{alias}:file(path:${alias}) {{ ...WorkspaceEntry }}"
                    )));
                    vars[alias].as_str().unwrap()
                })
                .collect();
            if self.unconfirmed_preparation_read
                && revision == BOUND
                && paths == [REGISTRY, ANSWERS[0], ANSWERS[1]]
            {
                self.unconfirmed_preparation_read = false;
                return ([( "x-github-request-id", "AA:42:CC")],
                    Json(json!({"data":{"repository":{"fullDatabaseId":id.to_string(),"object":null}}})))
                    .into_response();
            }
            let template_batch = paths == [REGISTRY, ANSWERS[0], ANSWERS[1], MANUSCRIPT];
            if template_batch {
                assert_eq!(revision, INITIAL_COMMIT);
                self.template_batches += 1;
            }
            let admission_batch =
                paths == [TARGET, PROPOSAL, AUDIT, REGISTRY] || paths == [TARGET, PROPOSAL, AUDIT];
            let source_batch = paths == [MANUSCRIPT, TARGET];
            let registration_batch = paths == [REGISTRY, TARGET];
            if registration_batch && matches!(revision, BACKFILLED | ADVANCED) {
                self.registration_file_batches += 1;
            }
            if source_batch && revision == BOUND {
                self.bound_source_batches += 1;
            }
            if admission_batch {
                self.admission_batches += 1;
            }
            let environment = paths
                == [
                    WORKFLOW,
                    PUBLISHER,
                    "lean/environment/lake-manifest.json",
                    "lean/environment/lakefile.toml",
                    "lean/environment/lean-toolchain",
                ];
            if environment {
                assert_eq!(revision, ADMITTED);
                self.ci_recheck_requests += 1;
            }
            assert!(
                paths == [REGISTRY, ANSWERS[0], ANSWERS[1]]
                    || template_batch
                    || paths == [PROPOSAL, AUDIT, TARGET, REGISTRY]
                    || admission_batch
                    || source_batch
                    || registration_batch
                    || environment
            );
            if paths == [PROPOSAL, AUDIT, TARGET, REGISTRY] {
                self.review_packet_queries += 1;
            }
            let mut commit = json!({"oid":revision});
            for (index, path) in paths.into_iter().enumerate() {
                let Some(bytes) = self.contents_at(path, revision) else {
                    continue;
                };
                let text = String::from_utf8(bytes).unwrap();
                let oid: String = digest(
                    &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
                    format!("blob {}\0{text}", text.len()).as_bytes(),
                )
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
                commit[format!("file{index}")] = json!({"path":path,"mode":33188,"object":{
                    "byteSize":text.len(),"text":text,"oid":oid,"isBinary":false,"isTruncated":false}});
            }
            return Json(json!({"data":{"rateLimit":{"cost":1},"repository":{"fullDatabaseId":id.to_string(),"object":commit}}})).into_response();
        }
        if auth == "Bearer mock-review-close-token" {
            assert_eq!((method, review_path), ("PATCH", "pulls/3"));
            assert_eq!(
                serde_json::from_slice::<Value>(body).unwrap(),
                json!({"state":"closed"})
            );
            assert!(!self.review_closed);
            self.review_closed = true;
            self.close_calls += 1;
            return self.review_pull_response(review_path, *id, &repo);
        }
        if auth == "Bearer mock-source-review-token" {
            if method == "POST" && path == "/graphql" {
                let request: Value = serde_json::from_slice(body).unwrap();
                assert!(request["query"]
                    .as_str()
                    .unwrap()
                    .contains("markPullRequestReadyForReview"));
                assert_eq!(request["variables"]["id"], "PR_test_review");
                assert_eq!(self.review_head, REVIEW_CANDIDATE);
                assert!(self.review_draft);
                self.review_draft = false;
                if self.lose_ready_response {
                    return StatusCode::BAD_GATEWAY.into_response();
                }
                return Json(
                    json!({"data":{"markPullRequestReadyForReview":{"pullRequest":{
                        "id":"PR_test_review", "isDraft":false, "headRefOid":self.review_head
                    }}}}),
                )
                .into_response();
            }
            return match (method, review_path) {
                ("GET", p) if p.starts_with("git/ref/heads/") => {
                    if self.review_branch.is_empty() {
                        StatusCode::NOT_FOUND.into_response()
                    } else {
                        assert_eq!(p, format!("git/ref/heads/{}", self.review_branch));
                        Json(json!({"ref":format!("refs/heads/{}",self.review_branch),"object":{"type":"commit","sha":self.review_head}})).into_response()
                    }
                }
                ("POST", "git/refs") => {
                    let data: Value = serde_json::from_slice(body).unwrap();
                    assert!(self.review_branch.is_empty());
                    assert_eq!(data["sha"], self.head());
                    self.review_branch = data["ref"]
                        .as_str()
                        .unwrap()
                        .strip_prefix("refs/heads/")
                        .unwrap()
                        .into();
                    self.review_head = self.head().into();
                    if self.lose_review_ref {
                        return StatusCode::BAD_GATEWAY.into_response();
                    }
                    (StatusCode::CREATED, Json(data)).into_response()
                }
                ("GET", "pulls") => Json(if self.review_pull {
                    json!([{"number":3}])
                } else {
                    json!([])
                })
                .into_response(),
                ("POST", "pulls") => {
                    assert!(!self.review_pull);
                    assert_eq!(self.review_head, REVIEW_PACKET);
                    let input: Value = serde_json::from_slice(body).unwrap();
                    assert_eq!(input["draft"], true);
                    self.review_pull = true;
                    self.review_draft = true;
                    (
                        StatusCode::CREATED,
                        self.review_pull_response("pulls/3", *id, &repo),
                    )
                        .into_response()
                }
                ("PUT", "pulls/3/merge") => {
                    let data: Value = serde_json::from_slice(body).unwrap();
                    assert_eq!(data["sha"], REVIEW_CANDIDATE);
                    assert!(self.review_check_complete);
                    assert!(!self.review_draft);
                    assert!(self.original_review_is_open());
                    if self.reject_review_merge {
                        return StatusCode::METHOD_NOT_ALLOWED.into_response();
                    }
                    self.admitted = self.review_files.clone();
                    self.admitted
                        .insert(TARGET.into(), self.rebound[TARGET].clone());
                    if self.concurrent_review_merge {
                        return StatusCode::METHOD_NOT_ALLOWED.into_response();
                    }
                    if self.lose_merge {
                        return StatusCode::BAD_GATEWAY.into_response();
                    }
                    Json(json!({"merged":true,"sha":ADMITTED})).into_response()
                }
                // The create receipt can arrive before the new PR detail becomes visible.
                ("GET", "pulls/3") if self.review_head == REVIEW_PACKET => {
                    StatusCode::NOT_FOUND.into_response()
                }
                ("GET", "pulls/3" | "pulls/3/files") => {
                    self.review_pull_response(review_path, *id, &repo)
                }
                _ => panic!("unexpected review request {method} {path}"),
            };
        }
        if method == "POST" && path == "/graphql" {
            assert_eq!(auth, "Bearer mock-target-contents-token");
            let request: Value = serde_json::from_slice(body).unwrap();
            assert!(request["query"]
                .as_str()
                .unwrap()
                .contains("createCommitOnBranch"));
            let input = &request["variables"]["input"];
            if !self.review_branch.is_empty() && input["branch"]["branchName"] == self.review_branch
            {
                assert_eq!(input["expectedHeadOid"], self.review_head);
                for change in input["fileChanges"]["additions"].as_array().unwrap() {
                    let path = change["path"].as_str().unwrap();
                    assert!(matches!(path, PROPOSAL | AUDIT | REGISTRY | FILEMAP));
                    self.review_files.insert(
                        path.into(),
                        STANDARD
                            .decode(change["contents"].as_str().unwrap())
                            .unwrap(),
                    );
                }
                self.review_head = if self.review_files.contains_key(REGISTRY) {
                    REVIEW_CANDIDATE
                } else {
                    REVIEW_PACKET
                }
                .into();
                return Json(
                    json!({"data":{"createCommitOnBranch":{"commit":{"oid":self.review_head}}}}),
                )
                .into_response();
            }
            assert_eq!(
                input["branch"],
                json!({"repositoryNameWithOwner":repo,"branchName":"main"})
            );
            if input["expectedHeadOid"] != self.head() {
                return Json(json!({"errors":[{"message":"head changed"}]})).into_response();
            }
            let message = input["message"]["headline"].as_str().unwrap();
            if message.starts_with("Cancel Lean4Human source correction (") {
                assert_eq!(input["fileChanges"], json!({}));
                assert_eq!(self.head(), BACKFILLED);
                self.correction_fenced = true;
                if self.lose_fence_response {
                    return StatusCode::BAD_GATEWAY.into_response();
                }
                return Json(
                    json!({"data":{"createCommitOnBranch":{"commit":{"oid":CORRECTION_FENCE}}}}),
                )
                .into_response();
            }
            let additions = input["fileChanges"]["additions"].as_array().unwrap();
            let paths: Vec<_> = additions
                .iter()
                .map(|entry| entry["path"].as_str().unwrap())
                .collect();
            let correction = message.starts_with("Correct Lean4Human frozen manuscript (");
            let rebind = self.head() == CORRECTED && paths == [REGISTRY];
            if correction || rebind {
                if correction {
                    if self.reject_correction_before_write {
                        return StatusCode::BAD_GATEWAY.into_response();
                    }
                    assert_eq!(self.head(), BACKFILLED);
                    assert!(
                        paths == [MANUSCRIPT, INPUT_README]
                            || paths == [MANUSCRIPT, INPUT_README, INPUT_LEAN, TARGET]
                    );
                    self.correction_message = Some(message.to_owned());
                } else {
                    self.corrected_registry = true;
                }
                self.mutations += 1;
                for entry in additions {
                    let path = entry["path"].as_str().unwrap();
                    let data = STANDARD
                        .decode(entry["contents"].as_str().unwrap())
                        .unwrap();
                    let previous = self.rebound.insert(path.into(), data).unwrap();
                    if correction && previous != self.rebound[path] {
                        self.correction_paths.push(path.to_owned());
                    }
                }
                if correction {
                    self.corrected_source = self.rebound.clone();
                }
                if (correction && self.lose_correction_response)
                    || (rebind && self.lose_registration_response)
                {
                    return StatusCode::BAD_GATEWAY.into_response();
                }
                return Json(
                    json!({"data":{"createCommitOnBranch":{"commit":{"oid":self.head()}}}}),
                )
                .into_response();
            }
            let registering = matches!(self.head(), BOUND | ADVANCED) && paths == [REGISTRY];
            let mut expected_paths = Vec::new();
            if self.head() == INITIAL_COMMIT {
                expected_paths.extend([REGISTRY, ANSWERS[0], ANSWERS[1]]);
            }
            expected_paths.extend(
                [INPUT_README, INPUT_LEAN, MANUSCRIPT]
                    .into_iter()
                    .filter(|path| !self.rebound.contains_key(*path)),
            );
            if self.head() == INITIAL_COMMIT && paths.contains(&TARGET) {
                expected_paths.push(TARGET);
            }
            if registering {
                expected_paths.push(REGISTRY);
            } else if self.current_filemap().is_some() {
                expected_paths.push(FILEMAP);
            }
            assert_eq!(
                additions
                    .iter()
                    .map(|entry| entry["path"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                expected_paths
            );
            if self.head() == INITIAL_COMMIT {
                let expected_registry =
                    serde_json::to_string_pretty(&self::registry(&repo)).unwrap() + "\n";
                let expected_root = format!("repository: \"{repo}\"\ndev_branch: \"main\"\n");
                let expected_engineering = format!("dev_branch: main\nrepository: {repo}\n");
                for (entry, name, bytes) in [
                    (&additions[0], REGISTRY, expected_registry),
                    (&additions[1], ANSWERS[0], expected_root),
                    (&additions[2], ANSWERS[1], expected_engineering),
                ] {
                    assert_eq!(
                        entry,
                        &json!({"path":name,"contents":STANDARD.encode(&bytes)})
                    );
                }
            }
            self.mutations += 1;
            if self.conflict {
                self.overwrite_branch = true;
                return Json(json!({"errors":[{"message":"head changed"}]})).into_response();
            }
            if self.head() != INITIAL_COMMIT {
                self.backfilled = true;
            }
            for entry in additions {
                let path = entry["path"].as_str().unwrap();
                let data = STANDARD
                    .decode(entry["contents"].as_str().unwrap())
                    .unwrap();
                let previous = self.rebound.insert(path.into(), data);
                assert!(
                    previous.is_none()
                        || path == FILEMAP
                        || path == MANUSCRIPT
                        || (registering && path == REGISTRY)
                );
            }
            if let Some(valid) = self.changed_preparation_filemap.take() {
                let mut map: Value = serde_json::from_slice(&self.rebound[FILEMAP]).unwrap();
                if valid {
                    map["other"] = json!("independent change");
                } else {
                    map["files"] = json!([]);
                }
                self.rebound
                    .insert(FILEMAP.into(), serde_json::to_vec(&map).unwrap());
            }
            if self.original.is_empty() {
                self.original = self.rebound.clone();
            }
            if self.lose_response || (registering && self.lose_registration_response) {
                let lost = futures_util::stream::once(async {
                    Err::<String, _>(std::io::Error::other("mock target response interrupted"))
                });
                return (StatusCode::OK, Body::from_stream(lost)).into_response();
            }
            return Json(json!({"data":{"createCommitOnBranch":{"commit":{"oid":self.head()}}}}))
                .into_response();
        }
        assert_eq!(method, "GET");
        let path = path
            .strip_prefix(&format!("/repos/{repo}/"))
            .or_else(|| {
                path.strip_prefix(&format!("/repositories/{id}/"))
                    .filter(|p| p.starts_with("compare/") || p.starts_with("contents/"))
            })
            .unwrap();
        // Admission must still work when GitHub refuses anonymous API reads.
        if path.starts_with("actions/")
            || path == "pulls"
            || path.starts_with("pulls/")
            || path.starts_with("releases/")
        {
            assert_eq!(auth, "Bearer mock-target-read-token");
        }
        if !self.review_branch.is_empty() {
            if matches!(path, "pulls/3" | "pulls/3/files") {
                return self.review_pull_response(path, *id, &repo);
            }
            if path == "pulls" {
                return Json(json!([{"id":83,"number":3}])).into_response();
            }
            if self.failed_run > 0 {
                let run = self.failed_run;
                let attempt_path = format!("actions/runs/{run}/attempts/1");
                let attempt = json!({
                    "id":run,"run_attempt":1,"workflow_id":72,
                    "repository":{"id":id},"head_repository":{"id":id},"path":WORKFLOW,
                    "head_sha":REVIEW_CANDIDATE,"head_branch":self.review_branch,"event":"pull_request_target",
                    "status":"completed","conclusion":"failure",
                    "pull_requests":[{"id":83,"number":3,
                        "head":{"repo":{"id":id},"sha":REVIEW_CANDIDATE,"ref":self.review_branch},
                        "base":{"repo":{"id":id},"sha":BACKFILLED,"ref":"main"}}],
                });
                if path == "actions/workflows/paper-proof.yml/runs" {
                    return Json(json!({"workflow_runs":[attempt]})).into_response();
                }
                if path == attempt_path {
                    return Json(attempt).into_response();
                }
                if path == format!("{attempt_path}/jobs") {
                    self.evidence_read = true;
                    return Json(json!({"jobs":[{
                        "id":73,"run_id":run,"head_sha":REVIEW_CANDIDATE,
                        "name":"Paper contribution checks","status":"completed","conclusion":"failure",
                        "steps": self.failed_steps,
                    }]})).into_response();
                }
            }
            if path == format!("commits/{BACKFILLED}") {
                return Json(json!({"sha":BACKFILLED, "commit":{"tree":{"sha":BACKFILLED_TREE}}}))
                    .into_response();
            }
            if path == format!("commits/{CORRECTED_REGISTRY}") {
                return Json(
                    json!({"sha":CORRECTED_REGISTRY, "commit":{"tree":{"sha":BOUND_TREE}}}),
                )
                .into_response();
            }
            if path == "actions/workflows/paper-proof.yml/runs" {
                let params: BTreeMap<_, _> =
                    url::form_urlencoded::parse(query.unwrap().as_bytes()).collect();
                assert_eq!(params["head_sha"], REVIEW_CANDIDATE);
                assert_eq!(params["branch"], self.review_branch);
                assert_eq!(params["event"], "pull_request_target");
                let conclusion = if self.review_check_skipped {
                    "skipped"
                } else if self.review_check_failed {
                    "failure"
                } else {
                    "success"
                };
                let runs = if self.review_check_complete || self.review_check_skipped {
                    let run = if self.review_check_skipped { 504 } else { 503 };
                    json!([{"id":run,"run_attempt":1,"repository":{"id":id},"head_repository":{"id":id},"path":WORKFLOW,"head_sha":REVIEW_CANDIDATE,"head_branch":self.review_branch,"event":"pull_request_target","status":"completed","conclusion":conclusion}])
                } else {
                    json!([])
                };
                return Json(json!({"workflow_runs":runs})).into_response();
            }
            if path == "actions/runs/503/attempts/1/jobs" {
                assert!(!self.review_check_skipped);
                return Json(json!({"jobs":[{"name":"Paper contribution checks","conclusion":"success","steps":(["Read candidate Git objects and select the target","Extract target statements for maintenance validation","Preserve actual inputs and receipts","Publish the result for this proof revision"].map(|name|json!({"name":name,"conclusion":"success"})))}]})).into_response();
            }
        }
        if path == format!("commits/{BOUND}") {
            self.source_commit_reads += 1;
            return Json(json!({"sha":BOUND,"author":{"type":"Bot","id":85},"commit":{"verification":{"verified":true}}})).into_response();
        }
        if path == format!("commits/{CORRECTION_FENCE}") {
            return Json(json!({
                "sha":CORRECTION_FENCE, "commit":{"message":"Cancellation fence"},
                "parents":[{"sha":BACKFILLED}]
            }))
            .into_response();
        }
        if path == format!("commits/{CORRECTED}") {
            if self.correction_history_unavailable {
                return StatusCode::GATEWAY_TIMEOUT.into_response();
            }
            return Json(json!({
                "sha":CORRECTED, "author":{"type":"Bot","id":85},
                "parents":[{"sha":BACKFILLED}],
                "commit":{"message":self.correction_message,"verification":{"verified":true}},
                "files":(self.correction_paths.iter().map(|filename| json!({"filename":filename,"status":"modified"})).collect::<Vec<_>>()),
            })).into_response();
        }
        if let Some(tree) = path.strip_prefix("git/trees/") {
            assert!(matches!(
                auth,
                "Bearer mock-installation-token" | "Bearer mock-target-read-token"
            ));
            assert_eq!(query, Some("recursive=1"));
            assert!(tree == PINNED_TREE || tree == BACKFILLED_TREE || tree == self.tree());
            let initial = tree == PINNED_TREE;
            if initial {
                self.initial_tree_gets += 1;
            }
            let mut files = BTreeMap::from([
                (MANUSCRIPT, ("100644", "blob")),
                ("lean", ("040000", "tree")),
                (".chrono-harness", ("040000", "tree")),
            ]);
            let has_filemap = if initial {
                !self.template_without_filemap
            } else {
                self.current_filemap().is_some()
            };
            if has_filemap {
                files.insert(FILEMAP, ("100644", "blob"));
            }
            if self.filemap_directory {
                files.insert(FILEMAP, ("040000", "tree"));
            }
            if self.obstructed_source {
                files.insert(MANUSCRIPT, ("120000", "blob"));
            }
            if !initial {
                for path in self.rebound.keys().chain(self.admitted.keys()) {
                    if path == FILEMAP && !has_filemap {
                        continue;
                    }
                    files.insert(path.as_str(), ("100644", "blob"));
                    for (index, _) in path.match_indices('/') {
                        files.entry(&path[..index]).or_insert(("040000", "tree"));
                    }
                }
            }
            let revision = if initial {
                INITIAL_COMMIT
            } else if tree == BACKFILLED_TREE {
                BACKFILLED
            } else {
                self.head()
            };
            let mut entries = files
                .into_iter()
                .map(|(path, (mode, kind))| {
                    let oid = if kind == "blob" {
                        let bytes = self.contents_at(path, revision).unwrap();
                        let header = format!("blob {}\0", bytes.len());
                        let object = [header.as_bytes(), &bytes].concat();
                        ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &object)
                            .as_ref()
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect()
                    } else {
                        PINNED_TREE.to_owned()
                    };
                    json!({"path":path,"mode":mode,"type":kind,"sha":oid})
                })
                .collect::<Vec<_>>();
            if let Some(sha) = self.input_declaration.filter(|_| initial) {
                entries.push(json!({
                    "path":".github/problem-input.json","mode":"100644","type":"blob","sha":sha
                }));
            }
            if initial && self.input_workflow {
                entries.push(json!({
                    "path":".github/workflows/layer-lean4human-problem-input.yml","mode":"100644","type":"blob",
                    "sha":"02a639830bb28ca01c6463b923ff718cc74f2454"
                }));
                if let Some(sha) = self.input_script {
                    entries.push(json!({
                        "path":".github/problem-input.cjs","mode":"100644","type":"blob","sha":sha
                    }));
                }
            }
            return Json(json!({"sha":tree,"truncated":false,"tree":entries})).into_response();
        }
        if let Some(file) = path.strip_prefix("contents/") {
            if file.starts_with("lean/environment/") {
                self.environment_contents_gets += 1;
            }
            if matches!(file, INPUT_LEAN | INPUT_README) {
                self.preparation_contents_reads += 1;
            }
            assert!(matches!(
                auth,
                "Bearer mock-installation-token" | "Bearer mock-target-read-token"
            ));
            let revision = query.unwrap().strip_prefix("ref=").unwrap();
            if revision == BOUND && file == FILEMAP {
                self.prepared_filemap_gets += 1;
            }
            if revision == INITIAL_COMMIT && file == MANUSCRIPT {
                self.template_guide_gets += 1;
            }
            if revision == BOUND && matches!(file, MANUSCRIPT | TARGET) {
                self.bound_source_gets += 1;
            }
            if matches!(revision, BACKFILLED | ADVANCED) && matches!(file, REGISTRY | TARGET) {
                self.registration_file_gets += 1;
            }
            if (revision == ADMISSION_PR_HEAD && file == REGISTRY)
                || (revision == ADMITTED && matches!(file, TARGET | PROPOSAL | AUDIT))
            {
                self.admission_contents_gets += 1;
            }
            if revision == ADMITTED && matches!(file, WORKFLOW | PUBLISHER) {
                self.admitted_workflow_gets += 1;
            }
            if file == FILEMAP
                && self.review_pull
                && self.review_head == REVIEW_PACKET
                && matches!(revision, BACKFILLED | REVIEW_ADVANCED)
            {
                self.review_base_map_readbacks.push(revision.to_owned());
            }
            if file == FILEMAP
                && self.review_head == REVIEW_CANDIDATE
                && revision == REVIEW_ADVANCED
            {
                self.review_candidate_base_gets += 1;
            }
            if matches!(revision, REVIEW_PACKET | REVIEW_CANDIDATE)
                && matches!(file, PROPOSAL | AUDIT | TARGET | REGISTRY | FILEMAP)
            {
                self.review_packet_contents_gets += 1;
            }
            let content = self.contents_at(file, revision);
            return match content {
                Some(bytes) => Json(json!({"type":"file","path":file,"encoding":"base64","size":bytes.len(),"content":STANDARD.encode(bytes)})).into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            };
        }
        if path == "commits" {
            let values: BTreeMap<_, _> =
                url::form_urlencoded::parse(query.unwrap().as_bytes()).collect();
            assert_eq!(values["sha"], self.head());
            assert_eq!(values["per_page"], "1");
            if values["path"] == MANUSCRIPT {
                assert!(self.correction_message.is_some());
                return Json(json!([{"sha":CORRECTED}])).into_response();
            }
            assert_eq!(values["path"], TARGET);
            return Json(json!([{"sha":BOUND,"parents":[{"sha":INITIAL_COMMIT}]}])).into_response();
        }
        if let Some(range) = path.strip_prefix("compare/") {
            if range == format!("{INITIAL_COMMIT}...{BOUND}") {
                self.preparation_ancestry_reads += 1;
            }
            assert!(matches!(
                auth,
                "Bearer mock-installation-token" | "Bearer mock-target-read-token"
            ));
            let (from, to) = range.split_once("...").unwrap();
            if matches!(to, REVIEW_PACKET | REVIEW_CANDIDATE) {
                assert_eq!(query, Some("per_page=1"));
                assert_eq!(from, self.head());
                let files: Vec<_> = self.review_files.iter().map(|(path, bytes)| {
                    let header = format!("blob {}\0", bytes.len());
                    let object = [header.as_bytes(), bytes].concat();
                    let sha: String = digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &object).as_ref().iter().map(|b| format!("{b:02x}")).collect();
                    json!({"filename":path, "sha":sha, "status":if path == REGISTRY || path == FILEMAP {"modified"} else {"added"}})
                }).collect();
                return Json(json!({"files":files})).into_response();
            }
            if to == ADVANCED && self.backfilled && matches!(from, BOUND | BACKFILLED) {
                // An advanced main can contain the same files without containing the CAS commit.
                let merge_base = if self.unrelated_readback { BOUND } else { from };
                return Json(
                    json!({"base_commit":{"sha":from},"merge_base_commit":{"sha":merge_base}}),
                )
                .into_response();
            }
            if matches!(from, REVIEW_PACKET | REVIEW_CANDIDATE) {
                assert_eq!(to, self.head());
                return Json(
                    json!({"base_commit":{"sha":from},"merge_base_commit":{"sha":BACKFILLED}}),
                )
                .into_response();
            }
            assert!(matches!(
                from,
                INITIAL_COMMIT
                    | SOURCE_SHA
                    | BOUND
                    | ADVANCED
                    | BACKFILLED
                    | CORRECTED
                    | CORRECTED_REGISTRY
            ));
            assert!(to == self.head() || to == CORRECTED);
            return Json(json!({"base_commit":{"sha":from},"merge_base_commit":{"sha":from}}))
                .into_response();
        }
        let bot = json!({"id":41898282,"login":"github-actions[bot]","type":"Bot"});
        if matches!(
            path,
            "actions/runs/501/attempts/2/jobs" | "actions/runs/501/artifacts"
        ) {
            self.ci_recheck_requests += 1;
        }
        let result = match path {
            "branches/main" => {
                json!({"name":"main","protected":!self.unprotected,"commit":{"sha": self.head()}})
            }
            "actions/runs/502/attempts/1" => {
                json!({
                    "id":502, "run_attempt":1, "workflow_id":18, "repository":{"id":id},
                    "head_repository":{"id":id}, "head_sha":ADMITTED, "head_branch":"main",
                    "path":PUBLISHER, "event":"workflow_run", "status":"completed", "conclusion":"success",
                })
            }
            "actions/runs/502/attempts/1/jobs" => json!({"jobs":[{
                "name":"preserve","conclusion":"success","steps":[{
                    "name":"Select a run that produced paper evidence", "conclusion":"success",
                },{
                    "name":"Preserve the original receipt with exact execution provenance",
                    "conclusion":if self.skipped_publisher_receipt {"skipped"} else {"success"},
                }],
            }]}),
            "collaborators/example-owner/permission" => {
                assert!(matches!(
                    auth,
                    "Bearer mock-installation-token" | "Bearer mock-target-read-token"
                ));
                json!({"permission":if self.permission_denied {"write"} else {"admin"},"user":{"id":77,"login":"example-owner"}})
            }
            "pulls/2" => json!({
                "number":2,"merged":true,"merge_commit_sha":ADMITTED,"head":{"sha":ADMISSION_PR_HEAD},
                "base":{"ref":"main","repo":{"id":id,"full_name":repo}},
                "merged_by":{"login":"example-owner","id":77,"type":"User"},
            }),
            "pulls/2/files" => {
                json!([REGISTRY, PROPOSAL, AUDIT]
                    .map(|path| json!({"filename":path,"status":"added"})))
            }
            path if path.starts_with("releases/tags/") => {
                assert_eq!(path, format!("releases/tags/paper-elaboration-{ADMITTED}"));
                if !self.published {
                    return StatusCode::NOT_FOUND.into_response();
                }
                let assets = self.release_assets();
                json!({
                    "tag_name":format!("paper-elaboration-{ADMITTED}"),"draft":false,"target_commitish":ADMITTED,"author":bot,
                    "assets":(["admission.json","elaboration.json"].iter().zip(assets.iter()).enumerate().map(|(index,(name, bytes))| json!({
                        "id":index+1,"name":name,"size":bytes.len(),"digest":format!("sha256:{}",hash(bytes)),"uploader":bot,
                    })).collect::<Vec<_>>()),
                })
            }
            "releases/assets/1" => return self.release_assets()[0].clone().into_response(),
            "releases/assets/2" => {
                let mut bytes = self.release_assets()[1].clone();
                if self.invalid_asset {
                    bytes[0] = b'?';
                }
                return bytes.into_response();
            }
            "actions/runs/501/attempts/2" => json!({
                "id":501,"run_attempt":2,"workflow_id":17,"repository":{"id":id},"head_repository":{"id":id},
                "head_sha":ADMITTED,"head_branch":"main","html_url":format!("https://github.com/{repo}/actions/runs/501"),
                "path":WORKFLOW,"event":"push","status":"completed","conclusion":"success",
            }),
            _ => panic!("unexpected GitHub target request {path}"),
        };
        Json(result).into_response()
    }
}

fn registry(repo: &str) -> Value {
    json!({
        "schema":"mathesis.paper-targets.v1","repository":repo,"branch":"main","auto_merge":false,
        "harness_revision":CHECKER,"allow_solution_updates":true,"targets":{},
        "environment":{"lean_toolchain":"leanprover/lean4:v4.35.0","mathlib_revision":"56a005855ea17e0b0958f73ec801ae140b0a1679"},
    })
}

fn hash(bytes: impl AsRef<[u8]>) -> String {
    digest(&SHA256, bytes.as_ref())
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

async fn save_frozen_registration(fixture: &Fixture) {
    fixture.collection.update_one(doc! {"_id": fixture.id},doc! {"$set": {
        "frozen.targetRegistration": {
            "registration": {"kind":"written-result", "authors":["Ada"], "locator":"Example 1", "priorCredit":"Original example",
            "value":{"en":"Check addition", "zh":"检查加法"}},
            "reading":{"en":{"title":"Add zero","statement":STATEMENT,"value":"Check addition"},
                       "zh":{"title":"加零","statement":"自然数加零不变。","value":"检查加法"}}
        }
    }}).await.unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn reviewed_publication_recovers_branch_and_merge_and_verifies_the_candidate() {
    let fixture = Fixture::new(Mock::default()).await;
    save_frozen_registration(&fixture).await;
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;

    // Supply a persisted, authorized review. The publishing tests exercise its HTTP producer.
    let review = {
        let mut mock = fixture.mock.lock().await;
        let target = &mut mock.target;
        assert!(target.review_branch.is_empty());
        target.admit(LEAN, STATEMENT);
        let proposal: Value = serde_json::from_slice(&target.admitted[PROPOSAL]).unwrap();
        let audit: Value = serde_json::from_slice(&target.admitted[AUDIT]).unwrap();
        target.admitted.clear();
        target.lose_review_ref = true;
        crate::publishing::SourceReview {
            reviewer_subject: "reviewer".into(),
            replacement_attestation: None,
            submission_digest: hash("test-submission"),
            reviewer: "test-audit-operation".into(),
            source_revision: BOUND.into(),
            target_digest: hash(LEAN),
            proposal,
            audit,
        }
    };
    fixture
        .collection
        .update_one(
            doc! {"_id":fixture.id},
            doc! {"$set":{
                "sourceReview":mongodb::bson::serialize_to_document(&review).unwrap()
            }},
        )
        .await
        .unwrap();
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    {
        let mut mock = fixture.mock.lock().await;
        assert!(!mock.target.review_branch.is_empty());
        assert!(!mock.target.review_pull);
        mock.target.review_main_advanced = true;
        mock.target.lose_review_ref = false;
        mock.target.stale_bound_pull = true;
    }
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.target.review_head, REVIEW_CANDIDATE);
        assert!(mock.target.review_draft);
        assert_eq!(mock.target.review_base_map_readbacks, [REVIEW_ADVANCED]);
        assert_eq!(mock.target.review_packet_queries, 1);
        assert_eq!(mock.target.review_packet_contents_gets, 0);
        mock.target.stale_bound_pull = false;
        mock.target.lose_ready_response = true;
    }
    let network = crate::actor_network::ActorNetwork::new(fixture.db.collection("swarm"));
    let mut recovery = fixture.service();
    recovery.configure_file_routes(fixture.db.collection("githubFileOwners"), network.clone());
    let status = recovery.resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    {
        let mock = fixture.mock.lock().await;
        assert!(!mock.target.review_draft);
        assert!(mock.target.admitted.is_empty());
    }
    let reads_before_retry = fixture.mock.lock().await.target.review_candidate_base_gets;
    recovery.resume(fixture.id).await.unwrap();
    recovery.shutdown().await.unwrap();
    network.shutdown().await;
    assert_eq!(
        fixture.mock.lock().await.target.review_candidate_base_gets,
        reads_before_retry,
        "retry of the same authorized base must reuse its FILEMAP"
    );
    let original_target = {
        let mut mock = fixture.mock.lock().await;
        assert!(mock.target.review_pull);
        assert_eq!(mock.target.review_head, REVIEW_CANDIDATE);
        assert!(mock.target.admitted.is_empty());
        mock.target.review_check_complete = true;
        mock.target
            .review_files
            .insert(TARGET.into(), b"substituted".to_vec())
    };
    assert!(original_target.is_none());
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetAdmissionConflict);
    let original_map = {
        let mut mock = fixture.mock.lock().await;
        assert!(mock.target.admitted.is_empty());
        mock.target.review_files.remove(TARGET);
        mock.target
            .review_files
            .insert(FILEMAP.into(), b"substituted".to_vec())
            .unwrap()
    };
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetAdmissionConflict);
    let original_registry = {
        let mut mock = fixture.mock.lock().await;
        assert!(mock.target.admitted.is_empty());
        mock.target
            .review_files
            .insert(FILEMAP.into(), original_map);
        mock.target
            .review_files
            .insert(REGISTRY.into(), b"{}".to_vec())
            .unwrap()
    };
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetAdmissionConflict);
    {
        let mut mock = fixture.mock.lock().await;
        assert!(mock.target.admitted.is_empty());
        mock.target
            .review_files
            .insert(REGISTRY.into(), original_registry);
        mock.target.changed_review_actor = true;
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetAdmissionConflict);
    {
        let mut mock = fixture.mock.lock().await;
        assert!(mock.target.admitted.is_empty());
        mock.target.changed_review_actor = false;
        mock.target.review_check_failed = true;
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetAdmissionConflict);
    {
        let mut mock = fixture.mock.lock().await;
        assert!(mock.target.admitted.is_empty());
        mock.target.review_check_failed = false;
        mock.target.lose_merge = true;
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert!(status.error.is_some());
    assert_eq!(fixture.mock.lock().await.target.head(), ADMITTED);
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    {
        let mut mock = fixture.mock.lock().await;
        mock.target.publish_elaboration();
        mock.lose_rule_response = true;
        mock.ruleset_requests.clear();
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert!(
        status.error.is_none(),
        "reviewed target failed: {:?}",
        status.error
    );
    let mock = fixture.mock.lock().await;
    let ruleset_calls: Vec<_> = mock
        .ruleset_requests
        .iter()
        .map(|(method, suffix)| (method.as_str(), suffix.as_str()))
        .collect();
    // The mock stored the proof rule but lost its creation response. Reconcile
    // both managed rules from one fresh listing and read each rule's details.
    let creation = ruleset_calls
        .iter()
        .rposition(|call| *call == ("POST", ""))
        .unwrap();
    assert_eq!(
        &ruleset_calls[creation + 1..],
        &[("GET", ""), ("GET", "/24"), ("GET", "/25")]
    );
    drop(mock);
    assert_eq!(fixture.saved().await.get_str("stage").unwrap(), "ready");
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn lost_publication_response_pins_the_original_source_after_branch_advances() {
    let fixture = Fixture::new(Mock {
        target: TargetMock {
            lose_response: true,
            ..TargetMock::default()
        },
        ..Mock::default()
    })
    .await;
    save_frozen_registration(&fixture).await;
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    {
        let mut mock = fixture.mock.lock().await;
        mock.target.lose_response = false;
        mock.target.advanced = true;
    }
    for path in [MANUSCRIPT, TARGET] {
        let original = fixture
            .mock
            .lock()
            .await
            .target
            .original
            .insert(path.into(), b"substituted".to_vec())
            .unwrap();
        let status = fixture.service().resume(fixture.id).await.unwrap();
        assert_eq!(failure(&status), FailureCode::TargetWorkspaceConflict);
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.target.mutations, 1);
        mock.target.original.insert(path.into(), original);
    }
    let batches = fixture.mock.lock().await.target.bound_source_batches;
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    let mock = fixture.mock.lock().await;
    mock.target.assert_registered(LEAN);
    assert_eq!(mock.target.bound_source_gets, 0);
    assert_eq!(mock.target.bound_source_batches - batches, 1);
    assert_eq!(mock.target.mutations, 2);
    drop(mock);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn registered_target_recovers_lost_receipt_and_rejects_changed_lean() {
    let fixture = Fixture::new(Mock {
        target: TargetMock {
            lose_registration_response: true,
            ..TargetMock::default()
        },
        ..Mock::default()
    })
    .await;
    save_frozen_registration(&fixture).await;
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    {
        let mock = fixture.mock.lock().await;
        assert_eq!(mock.target.template_batches, 1);
        assert_eq!(mock.target.template_guide_gets, 0);
        assert_eq!(mock.target.bound_source_gets, 0);
        assert_eq!(mock.target.bound_source_batches, 1);
    }
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    {
        let mut mock = fixture.mock.lock().await;
        mock.target.assert_registered(LEAN);
        assert_eq!(mock.target.preparation_contents_reads, 0);
        assert_eq!(mock.target.mutations, 2);
        let manifest: Value = serde_json::from_slice(&mock.target.rebound[REGISTRY]).unwrap();
        assert_eq!(manifest["targets"][ID]["kind"], "written-result");
        assert_eq!(manifest["targets"][ID]["source"]["authors"], json!(["Ada"]));
        mock.target
            .rebound
            .insert(TARGET.into(), b"def replacement := True".to_vec());
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetWorkspaceConflict);
    let mock = fixture.mock.lock().await;
    assert_eq!(mock.target.rebound[TARGET], b"def replacement := True");
    assert_eq!(mock.target.mutations, 2);
    drop(mock);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn preparation_readback_accepts_commit_after_old_head() {
    let fixture = Fixture::new(Mock {
        target: TargetMock {
            readback_after_mutation: 1,
            readback_heads: [INITIAL_COMMIT, BOUND].into(),
            ..TargetMock::default()
        },
        ..Mock::default()
    })
    .await;
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    {
        let mock = fixture.mock.lock().await;
        assert!(mock.target.readback_heads.is_empty());
        assert_eq!(mock.target.mutations, 1);
        assert_eq!(mock.target.tokens, 1);
        assert_eq!(mock.target.prepared_filemap_gets, 0);
        assert_eq!(mock.target.preparation_ancestry_reads, 0);
    }
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn preparation_readback_checks_a_changed_filemap() {
    for valid in [true, false] {
        let fixture = Fixture::new(Mock {
            target: TargetMock {
                changed_preparation_filemap: Some(valid),
                ..TargetMock::default()
            },
            ..Mock::default()
        })
        .await;
        let status = fixture.service().resume(fixture.id).await.unwrap();
        if valid {
            fixture.assert_waiting_target().await;
        } else {
            assert_eq!(failure(&status), FailureCode::TargetWorkspaceConflict);
        }
        {
            let mock = fixture.mock.lock().await;
            assert_eq!(mock.target.prepared_filemap_gets, 1);
            assert_eq!(mock.target.mutations, 1);
        }
        fixture.finish(1).await;
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn registration_readback_accepts_commit_or_descendant_after_old_head() {
    for observed in [BACKFILLED, ADVANCED] {
        let fixture = Fixture::new(Mock {
            target: TargetMock {
                readback_after_mutation: 2,
                readback_heads: [BOUND, observed].into(),
                ..TargetMock::default()
            },
            ..Mock::default()
        })
        .await;
        save_frozen_registration(&fixture).await;
        fixture.service().resume(fixture.id).await.unwrap();
        fixture.assert_waiting_target().await;
        {
            let mock = fixture.mock.lock().await;
            mock.target.assert_registered(LEAN);
            assert!(mock.target.readback_heads.is_empty());
            assert_eq!(mock.target.registration_file_gets, 0);
            assert_eq!(mock.target.registration_file_batches, 1);
            assert_eq!(mock.target.mutations, 2);
            assert_eq!(mock.target.tokens, 2);
        }
        fixture.finish(1).await;
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn registration_readback_rejects_unrelated_head_with_identical_content() {
    let fixture = Fixture::new(Mock {
        target: TargetMock {
            readback_after_mutation: 2,
            readback_heads: [ADVANCED, BACKFILLED].into(),
            unrelated_readback: true,
            ..TargetMock::default()
        },
        ..Mock::default()
    })
    .await;
    save_frozen_registration(&fixture).await;
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    {
        let mock = fixture.mock.lock().await;
        mock.target.assert_registered(LEAN);
        assert_eq!(mock.target.readback_heads, [BACKFILLED]);
        assert_eq!(mock.target.mutations, 2);
        assert_eq!(mock.target.tokens, 2);
    }
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn registration_readback_rejects_descendant_with_changed_target_or_registry() {
    for (file, error) in [
        (TARGET, FailureCode::TargetPropositionMismatch),
        (REGISTRY, FailureCode::TargetWorkspaceConflict),
    ] {
        let fixture = Fixture::new(Mock {
            target: TargetMock {
                readback_after_mutation: 2,
                readback_heads: [ADVANCED, BACKFILLED].into(),
                changed_readback_file: Some(file),
                ..TargetMock::default()
            },
            ..Mock::default()
        })
        .await;
        save_frozen_registration(&fixture).await;
        let status = fixture.service().resume(fixture.id).await.unwrap();
        assert_eq!(failure(&status), error);
        {
            let mock = fixture.mock.lock().await;
            assert_eq!(mock.target.readback_heads, [BACKFILLED]);
            assert_eq!(mock.target.mutations, 2);
            assert_eq!(mock.target.tokens, 2);
        }
        fixture.finish(1).await;
    }
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn registration_readback_exhausts_old_head_retry_budget() {
    let fixture = Fixture::new(Mock {
        target: TargetMock {
            readback_after_mutation: 2,
            readback_heads: [BOUND, BOUND, BOUND, BOUND, BACKFILLED].into(),
            ..TargetMock::default()
        },
        ..Mock::default()
    })
    .await;
    save_frozen_registration(&fixture).await;
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    {
        let mock = fixture.mock.lock().await;
        mock.target.assert_registered(LEAN);
        assert_eq!(mock.target.readback_heads, [BACKFILLED]);
        assert_eq!(mock.target.mutations, 2);
        assert_eq!(mock.target.tokens, 2);
    }
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn registration_readback_obeys_shared_deadline() {
    let fixture = Fixture::new(Mock {
        target: TargetMock {
            readback_after_mutation: 2,
            readback_heads: [BOUND, BACKFILLED, BACKFILLED].into(),
            // Both individual responses fit the HTTP timeout, but together exceed it.
            readback_delays: [Duration::from_secs(4), Duration::from_secs(6)].into(),
            ..TargetMock::default()
        },
        ..Mock::default()
    })
    .await;
    save_frozen_registration(&fixture).await;
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    {
        let mock = fixture.mock.lock().await;
        mock.target.assert_registered(LEAN);
        assert_eq!(mock.target.readback_heads, [BACKFILLED]);
        assert_eq!(mock.target.mutations, 2);
        assert_eq!(mock.target.tokens, 2);
    }
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn lost_atomic_commit_response_recovers_frozen_publication_with_no_second_token() {
    let fixture = Fixture::new(Mock {
        target: TargetMock {
            lose_response: true,
            ..TargetMock::default()
        },
        ..Mock::default()
    })
    .await;
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    assert_eq!(fixture.saved().await.get_str("stage").unwrap(), "failed");
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    let mock = fixture.mock.lock().await;
    assert_eq!(mock.target.tokens, 1);
    assert_eq!(mock.target.mutations, 1);
    assert_eq!(mock.target.publication().1, LEAN.as_bytes());
    assert_eq!(mock.hook_create_calls, 1);
    drop(mock);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn awaiting_target_recovers_missing_preparation_files() {
    let fixture = Fixture::new(Mock::default()).await;
    fixture.service().resume(fixture.id).await.unwrap();
    // Simulate the identity-only commit and database row produced by the old initializer.
    {
        let mut mock = fixture.mock.lock().await;
        mock.target.rebound.remove(INPUT_README);
        mock.target.rebound.remove(INPUT_LEAN);
        mock.target.rebound.remove(MANUSCRIPT);
        mock.target.rebound.remove(FILEMAP);
        mock.target
            .rebound
            .insert(PROPOSAL.into(), b"maintainer work".to_vec());
        mock.target
            .rebound
            .insert(INPUT_LEAN.into(), b"other Lean bytes".to_vec());
    }
    fixture
        .collection
        .update_one(
            doc! {"_id": fixture.id},
            doc! {
                "$unset": {"repository.publicationCommitSha": ""},
                "$set": {"title": "Display title changed"},
            },
        )
        .await
        .unwrap();
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetWorkspaceConflict);
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.target.mutations, 1);
        assert_eq!(
            mock.target.rebound.remove(INPUT_LEAN).unwrap(),
            b"other Lean bytes"
        );
        mock.target.lose_response = true;
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.service().resume(fixture.id).await.unwrap();
    let saved = fixture.saved().await;
    assert_eq!(saved.get_str("stage").unwrap(), "provisioning");
    assert_eq!(
        saved
            .get_document("repository")
            .unwrap()
            .get_str("publicationCommitSha")
            .unwrap(),
        BACKFILLED
    );
    let mock = fixture.mock.lock().await;
    let (readme, lean) = mock.target.publication();
    assert!(readme.contains("    Add zero\n"));
    assert!(!readme.contains("Display title changed"));
    assert_eq!(lean, LEAN.as_bytes());
    assert_eq!(mock.target.rebound[PROPOSAL], b"maintainer work");
    assert_eq!(mock.target.tokens, 2);
    assert_eq!(mock.target.mutations, 2);
    assert!(mock.target.manuscript().starts_with("# Add zero\n"));
    assert!(mock
        .target
        .manuscript()
        .as_bytes()
        .ends_with(TEMPLATE_GUIDE));
    drop(mock);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn older_preparation_gets_registered_and_keeps_its_saved_link() {
    let fixture = Fixture::new(Mock::default()).await;
    fixture.service().resume(fixture.id).await.unwrap();
    {
        let mut mock = fixture.mock.lock().await;
        mock.target.rebound.remove(MANUSCRIPT);
        mock.target.rebound.remove(FILEMAP);
        mock.target.filemap_removed = true;
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetWorkspaceConflict);
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.target.tokens, 1);
        mock.target.filemap_removed = false;
    }
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    let saved = fixture.saved().await;
    assert_eq!(
        saved
            .get_document("repository")
            .unwrap()
            .get_str("publicationCommitSha")
            .unwrap(),
        BOUND
    );
    let mock = fixture.mock.lock().await;
    assert_eq!(mock.target.head(), BACKFILLED);
    assert_eq!(mock.target.mutations, 2);
    assert_eq!(mock.target.publication().1, LEAN.as_bytes());
    let map = std::str::from_utf8(&mock.target.rebound[FILEMAP]).unwrap();
    let original: String = map
        .lines()
        .filter(|line| {
            ![INPUT_README, INPUT_LEAN, MANUSCRIPT]
                .iter()
                .any(|path| line.contains(path))
        })
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(
        original.replace(r#", "verification": {"role": "data", "roots": []}"#, ""),
        INITIAL_FILEMAP
    );
    let document: Value = serde_json::from_str(map).unwrap();
    for row in document["files"].as_array().unwrap() {
        if [INPUT_README, INPUT_LEAN, MANUSCRIPT, "lean/targets.json"]
            .contains(&row["path"].as_str().unwrap())
        {
            assert_eq!(row["verification"], json!({"role":"data", "roots":[]}));
        }
    }
    drop(mock);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn template_without_filemap_requires_the_pinned_tree_to_confirm_absence() {
    let fixture = Fixture::new(Mock {
        target: TargetMock {
            template_without_filemap: true,
            obstructed_source: true,
            ..TargetMock::default()
        },
        ..Mock::default()
    })
    .await;
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetWorkspaceConflict);
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.target.tokens, 0);
        mock.target.obstructed_source = false;
        mock.target.filemap_directory = true;
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetWorkspaceConflict);
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.target.tokens, 0);
        mock.target.filemap_directory = false;
        mock.target.initial_tree_gets = 0;
    }
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    let mock = fixture.mock.lock().await;
    assert_eq!(mock.target.initial_tree_gets, 1);
    assert_eq!(mock.target.mutations, 1);
    assert!(!mock.target.rebound.contains_key(FILEMAP));
    assert!(mock.target.manuscript().starts_with("# Add zero\n"));
    assert!(mock
        .target
        .manuscript()
        .as_bytes()
        .ends_with(TEMPLATE_GUIDE));
    drop(mock);
    // Recovery starts without the initial-tree observation from the earlier request.
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    assert_eq!(fixture.mock.lock().await.target.initial_tree_gets, 2);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn unsafe_template_and_competing_branch_write_never_overwrite_remote_files() {
    let fixture = Fixture::new(Mock {
        target: TargetMock {
            nonempty_initial: true,
            ..TargetMock::default()
        },
        ..Mock::default()
    })
    .await;
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetWorkspaceConflict);
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.target.tokens, 0);
        mock.target.nonempty_initial = false;
        mock.target.conflict = true;
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(
        failure(&status),
        FailureCode::TargetInitializationUnconfirmed
    );
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetWorkspaceConflict);
    let mock = fixture.mock.lock().await;
    assert_eq!(mock.target.tokens, 1);
    assert_eq!(mock.target.mutations, 1);
    assert!(mock.target.rebound.is_empty());
    drop(mock);
    fixture.finish(1).await;
}

#[tokio::test]
#[ignore = "requires TEST_MONGODB_URI"]
async fn readback_requires_matching_target_and_authenticated_admission() {
    let fixture = Fixture::new(Mock::default()).await;
    let initialized = fixture.service().resume(fixture.id).await.unwrap();
    assert!(initialized.error.is_none(), "{:?}", initialized.error);
    fixture
        .mock
        .lock()
        .await
        .target
        .admit("def wishpool_target_prop : Prop := True\n", STATEMENT);
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetPropositionMismatch);
    fixture.mock.lock().await.target.admit(LEAN, STATEMENT);
    fixture.service().resume(fixture.id).await.unwrap();
    fixture.assert_waiting_target().await;
    fixture.mock.lock().await.target.publish_elaboration();
    for file in [PROPOSAL, AUDIT] {
        fixture.mock.lock().await.target.substituted_file = Some(file);
        let status = fixture.service().resume(fixture.id).await.unwrap();
        assert_eq!(failure(&status), FailureCode::TargetAdmissionConflict);
        assert!(!fixture.saved().await.contains_key("target"));
    }
    {
        let mut mock = fixture.mock.lock().await;
        mock.target.substituted_file = None;
        mock.target.invalid_asset = true;
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetAdmissionConflict);
    {
        let mut mock = fixture.mock.lock().await;
        mock.target.invalid_asset = false;
    }
    for file in [TARGET, PROPOSAL, AUDIT] {
        fixture.mock.lock().await.target.substituted_pull_file = Some(file);
        let status = fixture.service().resume(fixture.id).await.unwrap();
        assert_eq!(failure(&status), FailureCode::TargetAdmissionConflict);
        assert!(!fixture.saved().await.contains_key("target"));
    }
    {
        let mut mock = fixture.mock.lock().await;
        mock.target.substituted_pull_file = None;
        mock.target.permission_denied = true;
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::TargetAdmissionConflict);
    assert!(!fixture.saved().await.contains_key("target"));
    {
        let mut mock = fixture.mock.lock().await;
        mock.target.permission_denied = false;
        mock.proof_ruleset = Some(json!({
            "id":24,"name":"Lean4Human proof-only main","enforcement":"evaluate"
        }));
    }
    let status = fixture.service().resume(fixture.id).await.unwrap();
    assert_eq!(failure(&status), FailureCode::ProofRulesetConflict);
    assert!(!fixture.saved().await.contains_key("target"));
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.proof_rule_writes, 0);
        mock.proof_ruleset = None;
        mock.lose_rule_response = true;
    }
    let (before, workflow_gets, admission_gets, admission_batches) = {
        let mock = fixture.mock.lock().await;
        (
            mock.target.ci_recheck_requests,
            mock.target.admitted_workflow_gets,
            mock.target.admission_contents_gets,
            mock.target.admission_batches,
        )
    };
    let (result, logs) = crate::logging::tests::capture(fixture.service().resume(fixture.id)).await;
    {
        let mock = fixture.mock.lock().await;
        assert_eq!(mock.target.admission_contents_gets - admission_gets, 0);
        assert_eq!(mock.target.admission_batches - admission_batches, 2);
        assert_eq!(mock.target.admitted_workflow_gets - workflow_gets, 0);
        assert_eq!(mock.target.environment_contents_gets, 0);
        assert_eq!(mock.target.ci_recheck_requests - before, 0);
    }
    let status = result.unwrap();
    let ready: Vec<_> = logs
        .iter()
        .filter(|record| record["fields"]["event"] == "problem_provisioning_ready")
        .collect();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0]["fields"]["problem_id"], NAME);
    assert_eq!(ready[0]["fields"]["baseline_sha"], ADMITTED);
    assert_eq!(ready[0]["fields"]["revision"], status.revision);
    let saved = fixture.saved().await;
    assert_eq!(saved.get_str("stage").unwrap(), "ready");
    let target = saved.get_document("target").unwrap();
    assert_eq!(target.get_str("proofRulesetId").unwrap(), "24");
    assert_eq!(fixture.mock.lock().await.proof_rule_writes, 1);
    assert_eq!(target.get_str("baselineSha").unwrap(), ADMITTED);
    assert_eq!(target.get_str("digest").unwrap(), hash(LEAN));
    assert_eq!(target.get_str("id").unwrap(), ID);
    assert_eq!(target.get_str("contributionUrl").unwrap(), format!(
        "https://github.com/lean4human/{NAME}/new/main?filename=lean%2Fproofs%2Fproposition%2FSolution.lean"
    ));
    assert_eq!(fixture.mock.lock().await.target.mutations, 1);
    let mut env = settings();
    env.insert(
        "MONGODB_URI".into(),
        std::env::var("TEST_MONGODB_URI").unwrap(),
    );
    env.insert("MONGODB_DATABASE".into(), fixture.db.name().to_owned());
    let mut app = crate::Application::new(
        json!({"name":"Lean4Human", "permissionNamespace":"lean4human", "layout":"focus", "theme":"nyx"}),
        &env,
    )
    .await
    .unwrap();
    Arc::get_mut(&mut app)
        .unwrap()
        .problem_provisioner
        .set_test_origin(fixture.origin.clone());
    let ready = doc! {"_id":fixture.id};
    fixture
        .collection
        .update_one(
            ready,
            doc! {"$unset":{"provisioning.pullRequestsReconciled":""}},
        )
        .await
        .unwrap();
    let prior_patches = {
        let mut mock = fixture.mock.lock().await;
        mock.hook.as_mut().unwrap()["events"] = json!(["workflow_run"]);
        mock.target.unprotected = true;
        mock.hook_patch_calls
    };
    app.problem_provisioner.migrate_proof_hooks(&app).await;
    let saved = fixture.saved().await;
    assert!(!saved
        .get_document("provisioning")
        .unwrap()
        .contains_key("pullRequestsReconciled"));
    {
        let mut mock = fixture.mock.lock().await;
        assert_eq!(mock.hook_patch_calls, prior_patches + 1);
        assert_eq!(
            mock.hook.as_ref().unwrap()["events"],
            json!(["pull_request", "workflow_run"])
        );
        mock.target.unprotected = false;
    }
    app.problem_provisioner.migrate_proof_hooks(&app).await;
    assert!(fixture
        .saved()
        .await
        .get_document("provisioning")
        .unwrap()
        .get_bool("pullRequestsReconciled")
        .unwrap());
    app.problem_provisioner.migrate_proof_hooks(&app).await;
    assert_eq!(
        fixture.mock.lock().await.hook_patch_calls,
        prior_patches + 1
    );
    fixture.finish(1).await;
}
