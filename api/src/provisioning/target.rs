use super::github::RequestBuilder;
use super::github::{
    decode, log_target_commit_failure, read, send, valid_sha, Commit, Failure, FailureCode,
    ReadSession, Repository, ResponseDiagnostics, Session, TEMPLATE,
};
use super::VerifiedRepository;
use crate::proofs::Checker;
use crate::publishing::{Frozen, LeanInputKind};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::future::try_join_all;
use reqwest::StatusCode;
use ring::digest::{digest, Context as DigestContext, SHA1_FOR_LEGACY_USE_ONLY, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue, Value};
use std::{borrow::Cow, collections::HashSet};
use tokio::sync::OnceCell;
use url::Url;

const TARGET_ID: &str = "proposition";
pub(crate) const TARGET_LEAN: &str = "lean/targets/proposition/Target.lean";
const REGISTRY: &str = "lean/targets.json";
const PUBLICATION: &str = "lean/preparation/portal-publication";
const PUBLICATION_README: &str = "lean/preparation/portal-publication/README.md";
const PUBLICATION_LEAN: &str = "lean/preparation/portal-publication/Target.lean";
const MANUSCRIPT: &str = "README.md";
const FILEMAP: &str = ".chrono-harness/FILEMAP.json";
const ANSWERS: [&str; 2] = [
    ".chrono-harness/template-answers.yml",
    "lean/engineering/.chrono-harness/template-answers.yml",
];
pub(crate) const CHECKER: &str = "55048672a6a06975ea8b588e2d4e93f374581cda";
pub(crate) const UPDATE_CHECKER: &str = "cf81743c82e46e0ab32f752566fa6f727962e770";
pub(crate) const FORK_CHECKER: &str = "98baef636c8ad193d53302651ab58eed89208210";
pub(crate) const VERIFIED_FORK_CHECKER: &str = "5387791f1d524bd114e7303a2df70f0a4a85bf9d";
pub(crate) const SITE_REVIEW_CHECKER: &str = "2902e03cd84c8b2489a5fbbd1887559faf51ba1d";
pub(crate) const RUN_UPSTREAM_CHECKER: &str = "6a95a4b647fe66128e2057b8e31444b8da2e7bee";
pub(crate) const MODULE_CACHE_CHECKER: &str = "24b379018529c912f0359754e8cdbb2c49616234";
pub(crate) const ORIGINAL_EVENT_CHECKER: &str = "66556b0dfdcccd410e160362aab8b2c16217be07";
const STAGED_CHECKER: &str = "b8483ecf90939dddd5500b13a3a2fc55d423f7f0";
pub(crate) const PUBLICATION_CHECKER: &str = "e23bd358a985e46c85333ec5d51cdba90b7c58e2";
pub(crate) const RELEASE_CACHE_CHECKER: &str = "abebdce16014650a62b105edfc9566425543bd7f";
pub(crate) const RECEIPT_INDEX_CHECKER: &str = "37a30f9844354f84a03ea53e59afca8da5f730cf";
pub(crate) const INDEX_COVERAGE_CHECKER: &str = "3c7feca4c5b3db77c2eb837228d8c3240ce17095";
pub(crate) const DIAGNOSTICS_CHECKER: &str = "ebca77581295188aca5dceb294420bf00c804263";
pub(crate) const SHARED_IMAGE_CHECKER: &str = "7c4d354f939d2feac97eac7fb0ee0a1ef09fe091";
pub(crate) const SIX_HOUR_PROOF_CHECKER: &str = "d1b183641e0034958572fd9d11ea0f424bd7d938";
const PRE_INPUT_CHECKER: &str = "cf9d775bf15aa5f62dc9b0f89fcf0de95401c122";
const INPUT_CHECKER: &str = "676bb69f43c79d642fdce8ac64d6c82ec9d3ef67";
const STAGING_TEMPLATE_CHECKER: &str = "f415a814c3444d318fe37245d6995e954c6a7799";
const SIGNED_INPUT_CHECKER: &str = "84009d86218d9cbd7ae39fa138402d8f2b212e07";
const CURRENT_TEMPLATE_CHECKER: &str = "4b61356bc65d05ed90cee2f342db5cae1e8c2381";
pub(crate) const PUBLISH_WORKFLOW: &str = ".github/workflows/paper-publish.yml";
pub(crate) const PROOF_WORKFLOW: &str = ".github/workflows/paper-proof.yml";

pub(crate) struct PaperPolicy {
    pub checker: &'static str,
    supports_site_review: bool,
    // A revision can admit proofs without participating in the maintenance history.
    pub(crate) migration: Option<Checker>,
    pub proof_digest: &'static str,
    pub(crate) receipt_upload_step: u64,
    pub(crate) publish_digest: &'static str,
    allow_solution_updates: bool,
    pub(crate) resolve_upstream: bool,
}

// SHA-256 of the proof and publication workflows emitted by paper-init at each pinned checker.
pub(crate) const PAPER_POLICIES: [PaperPolicy; 21] = [
    PaperPolicy {
        checker: CHECKER,
        supports_site_review: false,
        migration: Some(Checker::Original),
        receipt_upload_step: 19,
        proof_digest: "3958fd9a7af43777e5c6fa695711e1e29dcf97432972f24bbc572bcd4cbc2030",
        publish_digest: "c28799dfd672623b064c363ea618b3338f00349d25e130a10fb42b19945fd3a2",
        allow_solution_updates: false,
        resolve_upstream: false,
    },
    PaperPolicy {
        checker: UPDATE_CHECKER,
        supports_site_review: false,
        migration: Some(Checker::Updates),
        receipt_upload_step: 19,
        proof_digest: "c5d07c4eca5d42ad603c52052bde0f30d1725b1ff83635765711521557ba23dd",
        publish_digest: "5f54dfb8846915bb1f10053317c512e22d1e2629e9d3baf7f311fbf57f218e31",
        allow_solution_updates: true,
        resolve_upstream: false,
    },
    PaperPolicy {
        checker: FORK_CHECKER,
        supports_site_review: false,
        migration: Some(Checker::Fork),
        receipt_upload_step: 19,
        proof_digest: "61b95fe1b80513cf1c858e42c3e78efa81815ec13d6f6fb72a0432a2416a1bb5",
        publish_digest: "e694df6c148cf7aad6ebf28fdfd5da7792b03b47f0f1188b5b486b2d60ec3bcf",
        allow_solution_updates: true,
        resolve_upstream: false,
    },
    PaperPolicy {
        checker: VERIFIED_FORK_CHECKER,
        supports_site_review: false,
        migration: Some(Checker::VerifiedFork),
        receipt_upload_step: 19,
        proof_digest: "ce8ee4ad4df421f14c20a7c1fd5ad4eda28cb134cba1dbc1a41e67bd2fd44b5d",
        publish_digest: "259ecb5f8fad49db51fb598722a63c4955e24c871110a2bc1a3a182f99f337fa",
        allow_solution_updates: true,
        resolve_upstream: false,
    },
    PaperPolicy {
        checker: RUN_UPSTREAM_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::RunUpstream),
        receipt_upload_step: 19,
        proof_digest: "06f6078414389029d038ce94bbd0244cc9ebddf74c51fa5b44d83cff9e11065f",
        publish_digest: "cdfd7f29b1960ba5a31fb3d8f3bcbd5186cea36b6f728f0217387a5df7df82ec",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: SITE_REVIEW_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::SiteReview),
        receipt_upload_step: 19,
        proof_digest: "13acd7400efdb7c93772e899a9fcfb1fff3b0c40feb948f335cc2f12a2c32c60",
        publish_digest: "7443cc3c739649ba146267ae72545498e20d0d7cfd1c0895fbfdd813f1487a69",
        allow_solution_updates: true,
        resolve_upstream: false,
    },
    PaperPolicy {
        checker: MODULE_CACHE_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::ModuleCache),
        receipt_upload_step: 19,
        proof_digest: "572ec22fbd1581054d9348f34d002ab7c9cdad2b5fa573775474be1031b659d2",
        publish_digest: "de90c5f2ffaaa1d78a7d9d084970224e377a6db3cdfa45c967deed18586f52e5",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: ORIGINAL_EVENT_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::OriginalEvent),
        receipt_upload_step: 19,
        proof_digest: "c17ad12e3e1f9ce2754f39754625792726ee05b5f132e003a2cdda696404175d",
        publish_digest: "72eee4bb7722c446ec74eedaf81226b96b1620a3a74f3be63473e9002407252e",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: STAGED_CHECKER,
        supports_site_review: true,
        migration: None,
        receipt_upload_step: 19,
        proof_digest: "320cb46ddf504ef2db0eb4084a6b582c03b3cc5d3f3fbdfc41688332f63156f4",
        publish_digest: "b6494c797fd1a973f1435a324de89f9f587c372a444771197306d07c468ff8ca",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: PUBLICATION_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::Publication),
        receipt_upload_step: 18,
        proof_digest: "2fe01dd2a8121e6a29a0da337c7159418f51b1f01f9cc825c00f0040239541e4",
        publish_digest: "3c2433ea9bb921688d3b24d85e098107b62a838083d8e5b2b7ca545fecdee5e7",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: RELEASE_CACHE_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::ReleaseCache),
        receipt_upload_step: 18,
        proof_digest: "24e049273cd277029a6e0681a90ff69906f37f6b9bfae7402b0ab8a258a06777",
        publish_digest: "2dee35e8d22bc402a299300d5bc7d9c48c555674e56a7408f49e31c2dd4c5022",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: RECEIPT_INDEX_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::ReceiptIndex),
        receipt_upload_step: 18,
        proof_digest: "d93ba8ad35bd74654b652288d6b0751a5a7ec30b2651bf4ab0e20cc41d6c0c40",
        publish_digest: "4cbbe92f4cbea9849d2f6ee8c9b244ccbcde760f576664d0bed7a082263e6e2c",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: INDEX_COVERAGE_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::IndexCoverage),
        receipt_upload_step: 18,
        proof_digest: "b14459da9c624ced2050ad14952691796278f0a12eb041455c8d86a3e4e7af2f",
        publish_digest: "8f6edf1d8c8807d46695f07cac1efc8b8508f7429d21365d2965d297eceeec67",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: DIAGNOSTICS_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::Diagnostics),
        receipt_upload_step: 18,
        proof_digest: "78a40497f397f9c4417a49a364fbd627cac9ad3ae2a8858c15a50d962f075a02",
        publish_digest: "faeb6e6b0a7adbe532f9d3deeb3cd8d65f2682cb21a9a7ecb96e6e2731a5cf19",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: SHARED_IMAGE_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::SharedImage),
        receipt_upload_step: 18,
        proof_digest: "90fb6b04df6ae16ee8554f6d35319c5fb869efab04eca52453c410ec059a2684",
        publish_digest: "f7cbd153bda420ef660e8acc58f0bc4b219ddcc5fbfc58e3f5aee81fee29b10c",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: SIX_HOUR_PROOF_CHECKER,
        supports_site_review: true,
        migration: Some(Checker::SixHourProof),
        receipt_upload_step: 18,
        proof_digest: "a54e07e3521a0ae2e914cce901f6c070f4a877ca008bb97f535d10e35015a289",
        publish_digest: "c09d66cd216d6c8c487ee8720fcc0b4efa6c48208ecb41c7de1c730754ac1eac",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: PRE_INPUT_CHECKER,
        supports_site_review: true,
        migration: None,
        receipt_upload_step: 18,
        proof_digest: "83289c37234ed51d2d236b968b40c336fa83ed4eb3f2062ede5fb020d9211e89",
        publish_digest: "24de168c944a0c63a1a411499852790c72ce3fccecbaa3bcda807c371f7eb633",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: INPUT_CHECKER,
        supports_site_review: true,
        migration: None,
        receipt_upload_step: 18,
        proof_digest: "b08b1a1dc8f8f7511cc295015110630da09978532a53c05725531aee6ecf8179",
        publish_digest: "85b78bbc6e47d461f933e0fd14f4646c4d6d4e4d418ce72efc1b87a0a0e22b68",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: STAGING_TEMPLATE_CHECKER,
        supports_site_review: true,
        migration: None,
        receipt_upload_step: 18,
        proof_digest: "7ab471ce6c59fe9380f4ac44569539a385376bfc0bf2a53a0dda0fd96eb8751d",
        publish_digest: "9011b38cced0040b8342ce2923e78dd06676e34e87020c1ed15942b1f22dd73c",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: SIGNED_INPUT_CHECKER,
        supports_site_review: true,
        migration: None,
        receipt_upload_step: 18,
        proof_digest: "bd410478fb806f7fd65b7938e032d97800add62935327dadf7dce21d8c490a0a",
        publish_digest: "5a7cf89dbbc8a4c2881d1c556df08aeeb3fba664df5edd633441cf99d33d5ea3",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
    PaperPolicy {
        checker: CURRENT_TEMPLATE_CHECKER,
        supports_site_review: true,
        migration: None,
        receipt_upload_step: 18,
        proof_digest: "e89cf152ce7738dce184734c78d4f954d6e36f7123ddfd5f42ff304b670ebf80",
        publish_digest: "b2ecf0aee8b507d4b3bd1103e5074a15c199b50d368ff03ec2ad7071ef76dda8",
        allow_solution_updates: true,
        resolve_upstream: true,
    },
];

// verus-boundary b610a954e05608e280d6929210a7abab63e83f117aa9921a055749d26b00f7be Reads the harness revision from the JSON registry and looks up its registered site-review capability.
fn supports_site_review(registry: &Value) -> bool {
    registry["harness_revision"]
        .as_str()
        .and_then(paper_policy)
        .is_some_and(|policy| policy.supports_site_review)
}

// verus-boundary 53560b1fb13cfab30d09dcb5606a4d497c92e4d312ceee7c0299d86f10f21bd0 Resolves the pinned checker revision against the table of supported Mathesis releases.
pub(crate) fn paper_policy(checker: &str) -> Option<&'static PaperPolicy> {
    PAPER_POLICIES
        .iter()
        .find(|policy| policy.checker == checker)
}
const WORKSPACE: FailureCode = FailureCode::TargetWorkspaceConflict;
const ADMISSION: FailureCode = FailureCode::TargetAdmissionConflict;
const READ: FailureCode = FailureCode::TargetReadUnavailable;
const MAX_RECORD: usize = 512 * 1024;

pub(crate) struct PublisherRun<'a> {
    pub id: u64,
    pub attempt: i64,
    pub workflow: u64,
    pub head: &'a str,
    pub event: &'a str,
}

// verus-boundary 52ca230ac1aa5bb29f93c4eeddf4f89809dbf63b134a6056d6d7f8cb63b98ae5 Rereads the provider run, applies matches_run and validates the preserved source and target before returning admission.
pub(super) async fn read_after_publisher(
    reader: &ReadSession<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
    publisher: &PublisherRun<'_>,
    frozen: &Frozen,
    lean: &str,
    review: Option<&crate::publishing::SourceReview>,
) -> Result<Option<Target>, Failure> {
    let Some(publication_commit) = verified.publication_commit_sha.as_deref() else {
        return Ok(None);
    };
    if repository.default_branch != "main" || repository.default_branch != verified.default_branch {
        return Ok(None);
    }
    let head = reader.initial_commit(repository).await?.sha;
    if head != publisher.head {
        return Ok(None);
    }
    let run_path = format!(
        "actions/runs/{}/attempts/{}",
        publisher.id, publisher.attempt
    );
    let jobs =
        repository_json(reader, repository, &format!("{run_path}/jobs?per_page=100")).await?;
    if !publisher_receipt_saved(&jobs, publisher.event)? {
        return Ok(None);
    }
    let (run, (rebound, answers)) = tokio::try_join!(
        repository_json(reader, repository, &run_path),
        workspace_base(reader, repository, verified),
    )?;
    require(
        crate::publication_policy::matches_run(
            crate::publication_policy::Run {
                id: publisher.id,
                attempt: i128::from(publisher.attempt),
                workflow: publisher.workflow,
                repository: repository.id,
            },
            run_evidence(
                &run,
                run["head_sha"] == head,
                run["head_branch"] == repository.default_branch,
                PUBLISH_WORKFLOW,
                run["event"] == publisher.event,
            ),
        ),
        ADMISSION,
    )?;
    let workspace = read_initialized(
        reader,
        repository,
        verified,
        head,
        publication_commit,
        &rebound,
        &answers,
    )
    .await?;
    if frozen.target_registration.is_some() {
        if ready_target(&workspace.registry)?.is_none() {
            return Ok(None);
        }
        let expected = registered_entry(
            reader,
            repository,
            verified,
            publication_commit,
            frozen,
            lean,
        )
        .await?;
        validate_registration(&workspace.registry, &expected)?;
    }
    // The shared readback binds the CI receipt and owner admission to this revision.
    read_ready(reader, repository, verified, workspace, lean, review).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Target {
    id: String,
    digest: String,
    pub(super) baseline_sha: String,
    pub(super) proof_ruleset_id: Option<String>,
    source_path: String,
    proof_path: String,
    contribution_url: String,
    admission_pull_request: u64,
    elaboration_run_id: u64,
    elaboration_run_attempt: u64,
}

// verus-boundary 964acb0c3b3100dba51ea5e871eef9582e232ed3a03ba6c8e7f8ca2eae0ac6eb Constructs commit-pinned GitHub manuscript and Lean links after validating the revision bytes.
pub(crate) fn review_material_urls(root: &Url, sha: &str) -> Option<(String, String)> {
    if !valid_sha(sha) {
        return None;
    }
    let blob = |path: &str| {
        crate::problems::github_link(root, ["blob", sha].into_iter().chain(path.split('/'))).ok()
    };
    Some((blob(MANUSCRIPT)?, blob(TARGET_LEAN)?))
}

// verus-boundary d9d8c488abb3c193cc40aa4c4f8f9164dfb10afe10b8ae789e82976f4b70cb39 Constructs the GitHub tree link to the publication directory using the validated commit SHA.
pub(crate) fn publication_url(root: &Url, sha: &str) -> Option<String> {
    if !valid_sha(sha) {
        return None;
    }
    crate::problems::github_link(
        root,
        ["tree", sha].into_iter().chain(PUBLICATION.split('/')),
    )
    .ok()
}

// verus-boundary db6e3f6126822b4711cefae719703ae1af2656e61015d50e86e5ff86e9f8dbaf Serializes either the supplied Lean file or the Mathlib proposition wrapper for the Mathesis verifier.
pub(crate) fn lean_file(frozen: &Frozen) -> Cow<'_, str> {
    match frozen.lean_input_kind {
        LeanInputKind::File => Cow::Borrowed(&frozen.lean_statement),
        LeanInputKind::Proposition => Cow::Owned(format!(
            "import Mathlib\n\ndef wishpool_target_prop : Prop := (\n{}\n)\n",
            frozen.lean_statement
        )),
    }
}

// verus-boundary abbea90674d4e43f328ca8f8aac046647b8fa5bf4ad1cd559963a55855890be3 Renders the frozen publication's preparation guide as Markdown for the topic repository.
fn publication_readme(frozen: &Frozen) -> String {
    let mut readme = String::from("# Lean4Human publication\n\n**Status: preparing**\n\n");
    readme.push_str(if frozen.target_registration.is_some() {
        "The portal freezes the statement below and registers the exact [Lean target](../../targets/proposition/Target.lean). \
         The [Mathesis worksheet](../../PROPOSITION.md) describes source review and admission.\n"
    } else {
        "The portal froze the input below with [Target.lean](Target.lean). \
         Use these files to prepare the target and review it against the original source. \
         Admission requires the source details, proposal, independent audit, owner merge \
         and pinned elaboration described in the [Mathesis worksheet](../../PROPOSITION.md).\n"
    });
    for (label, value) in std::iter::once(("Title", &frozen.title)).chain(source_sections(frozen)) {
        readme.push_str(&format!("\n## {label}\n\n"));
        if value.trim().is_empty() {
            readme.push_str("None supplied.\n");
        } else {
            for line in value.replace("\r\n", "\n").split(['\r', '\n']) {
                readme.push_str("    ");
                readme.push_str(line);
                readme.push('\n');
            }
        }
    }
    revised_source_sections(frozen, &mut readme);
    readme
}

// verus-boundary bdcbc2600c35acac60eea72871a4ae2408cfcce4251c04406db424e916cc306a Renders attribution and the recorded title, category and other Chinese text for the pinned manuscript.
fn revised_source_sections(frozen: &Frozen, manuscript: &mut String) {
    let Some(revision) = &frozen.manuscript else {
        return;
    };
    let Some(registration) = &frozen.target_registration else {
        return;
    };
    let credit = &registration.registration;
    manuscript.push_str(&format!(
        "\n## Source attribution\n\nAuthors: {}\n\nLocation: {}\n\n",
        credit.authors.join(", "),
        credit.locator,
    ));
    if revision.show_registration_kind {
        manuscript.push_str(&format!("Registration kind: `{}`\n\n", credit.kind));
    }
    manuscript.push_str(&format!(
        "{}\n\nPrevious manuscript commit: `{}`\n",
        credit.prior_credit, revision.previous_revision,
    ));
    let chinese = registration.reading.get("zh");
    if let Some(title) = chinese
        .filter(|_| revision.show_chinese_title)
        .and_then(|reading| reading["title"].as_str())
    {
        manuscript.push_str(&format!("\n## 中文题名\n\n{title}\n"));
    }
    if let Some(statement) = chinese.and_then(|reading| reading["statement"].as_str()) {
        manuscript.push_str(&format!("\n## 中文题面\n\n{statement}\n"));
    }
    if let Some(assumptions) = &revision.chinese_assumptions {
        manuscript.push_str(&format!("\n## 中文假设\n\n{assumptions}\n"));
    }
    if let Some(source) = &revision.chinese_source {
        manuscript.push_str(&format!("\n## 中文来源说明\n\n{source}\n"));
    }
    if revision.show_values {
        for (locale, heading) in [("en", "Mathematical value"), ("zh", "中文价值说明")] {
            if let Some(value) = credit.value.get(locale) {
                manuscript.push_str(&format!("\n## {heading}\n\n{value}\n"));
            }
        }
    }
}

// verus-boundary 88b89c294bd213447929d01dc16b9a0a9be841fca1e857d6e6e05b5a6b644038 Maps the three canonical manuscript section headings to their frozen text values.
fn source_sections(frozen: &Frozen) -> [(&'static str, &String); 3] {
    [
        ("Original statement", &frozen.statement),
        ("Source or original work", &frozen.source),
        ("Definitions and assumptions", &frozen.assumptions),
    ]
}

// verus-boundary a650395aba6904dfc3c2eb9f7815754706540778d7878c6b61271df66ab4a6aa Serializes frozen source sections, optional revisions and template guide as the committed manuscript bytes.
pub(crate) fn publication_manuscript(frozen: &Frozen, template_guide: &[u8]) -> Vec<u8> {
    let mut manuscript = format!("# {}\n", frozen.title);
    for (label, value) in source_sections(frozen) {
        let text = if value.trim().is_empty() {
            "None supplied."
        } else {
            value
        };
        manuscript.push_str(&format!("\n## {label}\n\n{text}\n"));
    }
    revised_source_sections(frozen, &mut manuscript);
    manuscript.push_str(
        "\n[Portal preparation and Lean input](lean/preparation/portal-publication/README.md)\n",
    );
    let mut bytes = manuscript.into_bytes();
    bytes.push(b'\n');
    if let Some(citation) = &frozen.paper_citation {
        bytes.extend_from_slice(b"## Original paper\n\n");
        bytes.extend_from_slice(citation.as_bytes());
    } else {
        bytes.extend_from_slice(template_guide);
    }
    bytes
}

pub(super) struct Workspace {
    head: String,
    pub(super) registry: Value,
    pub publication_commit: String,
}

// verus-boundary e2374542688771d950c0540222263c57d8fa6ce405c34aaeb88e906acba9d79f Reads the initialized workspace for a saved review event without preparing or registering another target.
pub(super) async fn read_review_workspace(
    reader: &ReadSession<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
) -> Result<Workspace, Failure> {
    let source = verified
        .publication_commit_sha
        .as_deref()
        .ok_or(WORKSPACE)?;
    let ((rebound, answers), head) = tokio::try_join!(
        workspace_base(reader, repository, verified),
        reader.initial_commit(repository),
    )?;
    read_initialized(
        reader, repository, verified, head.sha, source, &rebound, &answers,
    )
    .await
}

// verus-boundary fb3fc1dedf35073e7a8ec0241de00e612b5908c9a67dcb44a5f51cf123082567 Reuses the initial Git tree and performs the original expected-head publication and recovery reads.
pub(super) async fn initialize(
    session: &Session<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
    frozen: &Frozen,
    lean: &str,
    initial_tree: Option<GitTree>,
) -> Result<Workspace, Failure> {
    let reader = &session.reader;
    let template = FileBatch::new([REGISTRY, ANSWERS[0], ANSWERS[1], MANUSCRIPT]);
    let (rebound, answers) = workspace_inputs(reader, repository, verified, &template).await?;
    let parent = reader.initial_commit(repository).await?;
    let initial = &verified.initial_commit_sha;
    let guide = || file_with_batch(reader, repository, MANUSCRIPT, initial, Some(&template));
    let readme = publication_readme(frozen);

    let preparation = [
        (PUBLICATION_README, readme.as_bytes()),
        (PUBLICATION_LEAN, lean.as_bytes()),
    ];
    let recovered_source;
    let saved_publication = match verified.publication_commit_sha.as_deref() {
        None if frozen.target_registration.is_some() && parent.sha != *initial => {
            // A lost CAS response can be followed by unrelated commits on main.
            let history = provider_json(reader.target_read(repository, "commits").query(&[
                ("sha", parent.sha.as_str()),
                ("path", TARGET_LEAN),
                ("per_page", "1"),
            ]))
            .await?;
            let commit = history
                .as_array()
                .and_then(|rows| rows.first())
                .ok_or(WORKSPACE)?;
            require(
                commit["parents"]
                    .as_array()
                    .is_some_and(|p| p.len() == 1 && p[0]["sha"] == *initial),
                WORKSPACE,
            )?;
            recovered_source = commit_sha(&commit["sha"])?.to_owned();
            let ((source, target), template) = tokio::try_join!(
                target_files(reader, repository, &recovered_source, MANUSCRIPT),
                guide(),
            )?;
            require(
                source == publication_manuscript(frozen, &template) && target == lean.as_bytes(),
                WORKSPACE,
            )?;
            Some(recovered_source.as_str())
        }
        saved => saved,
    };
    let mut additions = Vec::new();
    let registry = if parent.sha == *initial && saved_publication.is_none() {
        require(
            parent.commit.tree.sha == verified.initial_tree_sha,
            WORKSPACE,
        )?;
        let mut contents = serde_json::to_vec_pretty(&rebound).map_err(|_| WORKSPACE)?;
        contents.push(b'\n');
        additions.push(addition(REGISTRY, &contents));
        additions.extend(answers.iter().map(|(path, bytes)| addition(path, bytes)));
        rebound.clone()
    } else {
        let workspace = read_initialized(
            reader,
            repository,
            verified,
            parent.sha.clone(),
            saved_publication.unwrap_or(&parent.sha),
            &rebound,
            &answers,
        )
        .await?;
        // A ready target needs the elaboration at its original branch head.
        if workspace.registry["targets"]
            .as_object()
            .is_some_and(|rows| rows.values().any(|entry| entry["state"] == "ready"))
        {
            if saved_publication.is_none() {
                for (path, expected) in preparation {
                    require(
                        file(reader, repository, path, &parent.sha).await? == expected,
                        WORKSPACE,
                    )?;
                }
            }
            return Ok(workspace);
        }
        workspace.registry
    };
    // Preserve the template guide following the frozen proposition in the repository front.
    let original_guide = guide().await?;
    let guide = publication_manuscript(frozen, &original_guide);
    let mut inputs = vec![
        preparation[0],
        preparation[1],
        (MANUSCRIPT, guide.as_slice()),
    ];
    if frozen.target_registration.is_some() {
        inputs.push((TARGET_LEAN, lean.as_bytes()));
    }
    let tree = match initial_tree {
        Some(tree) if tree.sha == parent.commit.tree.sha => tree,
        _ => git_tree(reader, repository, &parent.commit.tree.sha).await?,
    };
    let (files, prepared_filemap) = publication_additions(
        reader,
        repository,
        verified,
        (&parent, &tree),
        &inputs,
        &original_guide,
        None,
    )
    .await?;
    additions.extend(files);
    if additions.is_empty() {
        return Ok(Workspace {
            publication_commit: saved_publication.unwrap_or(&parent.sha).to_owned(),
            head: parent.sha,
            registry,
        });
    }
    // Once these bytes have been published, recovery only verifies them.
    require(
        frozen.target_registration.is_none() || parent.sha == *initial,
        WORKSPACE,
    )?;
    let created = session
        .commit_target_preparation(repository, &parent.sha, additions)
        .await?;
    let commit =
        Box::pin(reader.confirm_target_commit(repository, "preparation", &parent.sha, &created))
            .await?;
    let head = &commit.sha;
    let log_failure = |reason| {
        log_target_commit_failure(
            repository,
            "preparation",
            &parent.sha,
            &created,
            Some(head),
            reason,
        );
    };
    // The checked parent contains the initial commit. The expected-head write and
    // confirmed readback already bind that parent to this observed revision.
    let registry = rebound_registry(reader, repository, head, &rebound, &answers)
        .await
        .inspect_err(|_| log_failure("registry_readback"))?;
    let committed_tree = git_tree(reader, repository, &commit.commit.tree.sha).await?;
    publication_additions(
        reader,
        repository,
        verified,
        (&commit, &committed_tree),
        &inputs,
        &original_guide,
        Some(&prepared_filemap),
    )
    .await
    .and_then(|(additions, _)| require(additions.is_empty(), WORKSPACE))
    .inspect_err(|_| log_failure("publication_readback"))?;
    Ok(Workspace {
        publication_commit: saved_publication.unwrap_or(&created).to_owned(),
        head: commit.sha,
        registry,
    })
}

// A native registry row names an existing source commit. Persist the source commit
// before this CAS so recovery can never substitute the registration commit for it.
// verus-boundary 9d9399888cc00ab3a67ef29fe1f12fd16f4a5a8dfc1eb8bbd31f3a2a2cd26a44 Rechecks the preparation tree and registers the frozen Mathesis target through GitHub.
pub(super) async fn register(
    session: &Session<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
    mut workspace: Workspace,
    frozen: &Frozen,
    lean: &str,
) -> Result<Workspace, Failure> {
    if frozen.target_registration.is_none() {
        return Ok(workspace);
    }
    let expected = registered_entry(
        &session.reader,
        repository,
        verified,
        &workspace.publication_commit,
        frozen,
        lean,
    )
    .await?;
    let rows = workspace.registry["targets"].as_object().ok_or(WORKSPACE)?;
    if !rows.is_empty() {
        validate_registration(&workspace.registry, &expected)?;
        return Ok(workspace);
    }
    require(workspace.registry.get("primary").is_none(), WORKSPACE)?;
    workspace.registry["targets"][TARGET_ID] = expected;
    commit_registration(session, repository, workspace, lean).await
}

// verus-boundary 78b00f76b2a07d6730412916cac87e9f138acbebb678b8d22f60d1a01bdfe2f8 Commits the registry against the expected branch head and verifies its observed commit, registry and Lean bytes.
async fn commit_registration(
    session: &Session<'_>,
    repository: &Repository,
    mut workspace: Workspace,
    lean: &str,
) -> Result<Workspace, Failure> {
    let mut bytes = serde_json::to_vec_pretty(&workspace.registry).map_err(|_| WORKSPACE)?;
    bytes.push(b'\n');
    let created = session
        .commit_target_preparation(
            repository,
            &workspace.head,
            vec![addition(REGISTRY, &bytes)],
        )
        .await?;
    let commit = Box::pin(session.reader.confirm_target_commit(
        repository,
        "registration",
        &workspace.head,
        &created,
    ))
    .await?;
    let log_failure = |reason| {
        log_target_commit_failure(
            repository,
            "registration",
            &workspace.head,
            &created,
            Some(&commit.sha),
            reason,
        );
    };
    let (registry, target) = target_files(&session.reader, repository, &commit.sha, REGISTRY)
        .await
        .inspect_err(|_| log_failure("content_read"))?;
    serde_json::from_slice::<Value>(&registry)
        .map_err(|_| Failure::from(WORKSPACE))
        .and_then(|registry| require(registry == workspace.registry, WORKSPACE))
        .inspect_err(|_| log_failure("registry_readback"))?;
    require(
        target == lean.as_bytes(),
        FailureCode::TargetPropositionMismatch,
    )
    .inspect_err(|_| log_failure("target_readback"))?;
    workspace.head = commit.sha;
    Ok(workspace)
}

// verus-boundary fa98886678bfef5a40504f8123bf33bd9c04d2a3489bcb37bdf2e7267868779e Reads the manuscript or registry together with the Lean target at one commit through the scoped Git blob batch and Contents fallback.
async fn target_files(
    reader: &ReadSession<'_>,
    repository: &Repository,
    revision: &str,
    companion: &str,
) -> Result<(Vec<u8>, Vec<u8>), Failure> {
    let batch = FileBatch::new([companion, TARGET_LEAN]);
    tokio::try_join!(
        file_with_batch(reader, repository, companion, revision, Some(&batch)),
        file_with_batch(reader, repository, TARGET_LEAN, revision, Some(&batch)),
    )
}

// verus-boundary 112ff914e313d0a6d5129d4e5375694a8722e1a5e2a26000ddadef407fbd526b Reads the pinned manuscript and target before constructing the Mathesis registration.
async fn registered_entry(
    reader: &ReadSession<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
    source_commit: &str,
    frozen: &Frozen,
    lean: &str,
) -> Result<Value, Failure> {
    let ((source, target), template) = tokio::try_join!(
        target_files(reader, repository, source_commit, MANUSCRIPT),
        file(reader, repository, MANUSCRIPT, &verified.initial_commit_sha),
    )?;
    require(
        source == publication_manuscript(frozen, &template),
        WORKSPACE,
    )?;
    require(
        target == lean.as_bytes(),
        FailureCode::TargetPropositionMismatch,
    )?;
    registration_entry(source_commit, frozen, lean, &source)
}

// verus-boundary 2ccbe8f93eba9c074b223661a84222cda87632031b2f28c5177ad55b5ae8d63f Serializes frozen registration fields and SHA-256 digests into the Mathesis target format.
fn registration_entry(
    source_commit: &str,
    frozen: &Frozen,
    lean: &str,
    source: &[u8],
) -> Result<Value, Failure> {
    let registration = frozen.target_registration.as_ref().ok_or(WORKSPACE)?;
    let fields = &registration.registration;
    Ok(json!({
        "kind": fields.kind, "state": "preparing", "target_digest": sha256(lean.as_bytes()),
        "source": {"revision":source_commit, "path":MANUSCRIPT, "sha256":sha256(source),
                   "authors":fields.authors, "locator":fields.locator, "prior_credit":fields.prior_credit},
        "reading":registration.reading,
    }))
}

// verus-boundary d83f592cfc4648d23ac25c9ee86fbe79b8a97ebb3619816e355df720d4bafdf4 Retrieves the frozen registry and manuscript and asks Mathesis to validate the submitted review packet.
pub(super) async fn validate_review(
    reader: &ReadSession<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
    frozen: &Frozen,
    review: &mut crate::publishing::SourceReview,
) -> Result<(), crate::JsonError> {
    let unavailable = crate::ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "review_repository_unavailable",
    );
    let conflict = crate::ApiError(StatusCode::CONFLICT, "stale_source_review");
    let source_revision = verified.publication_commit_sha.as_deref().ok_or(conflict)?;
    if review.source_revision != source_revision {
        return Err(conflict.into());
    }
    let lean = lean_file(frozen);
    let head = reader
        .initial_commit(repository)
        .await
        .map_err(|_| unavailable)?
        .sha;
    let expected = registered_entry(reader, repository, verified, source_revision, frozen, &lean)
        .await
        .map_err(|_| conflict)?;
    let ((registry, canonical), manuscript) = tokio::try_join!(
        target_files(reader, repository, &head, REGISTRY),
        file(reader, repository, MANUSCRIPT, source_revision),
    )
    .map_err(|_| unavailable)?;
    let mut registry =
        workspace_registry(&registry, &repository.full_name, &repository.default_branch)
            .map_err(|_| conflict)?;
    if !supports_site_review(&registry) {
        return Err(crate::ApiError(
            StatusCode::CONFLICT,
            "source_review_checker_upgrade_required",
        )
        .into());
    }
    validate_registration(&registry, &expected).map_err(|_| conflict)?;
    if canonical != lean.as_bytes() || registry["targets"][TARGET_ID]["state"] != "preparing" {
        return Err(conflict.into());
    }
    complete_review_packets(
        review,
        &expected,
        &registry["environment"],
        &repository.full_name,
        lean.as_ref(),
    )?;
    let proposal = &review.proposal;
    // The native preparation API validates a candidate before inserting it into a registry.
    // Reconstruct that input from the already bound preparing row and discard its generated row.
    registry["targets"]
        .as_object_mut()
        .ok_or(conflict)?
        .remove(TARGET_ID);
    registry.as_object_mut().ok_or(conflict)?.remove("primary");
    let registry = serde_json::from_value(registry).map_err(|_| conflict)?;
    mathesis_proof_harness::paper::source_review::prepare(
        &registry,
        TARGET_ID,
        proposal,
        &review.audit,
        std::str::from_utf8(&manuscript).map_err(|_| conflict)?,
    )
    .map_err(|diagnostic| {
        (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({"error":"invalid_source_review","diagnostic":diagnostic})),
        )
    })?;
    Ok(())
}

pub(crate) struct ReviewInputError {
    pub(crate) code: crate::ApiError,
    path: String,
}

impl ReviewInputError {
    // verus-boundary 22ca76a4879c16757a48ced03dcf96f67b5b8ad42084367856099e59e81644fe Pairs an API diagnostic code with its JSON Pointer into the submitted review packet.
    fn new(code: &'static str, path: &str) -> Self {
        Self {
            code: crate::invalid(code),
            path: path.to_owned(),
        }
    }
}

impl From<ReviewInputError> for crate::JsonError {
    // verus-boundary ea2ff2d01ddb2260fbd22bc66f87ca7dfb9ba74cf85810e6f56002b17bbd9add Serializes the review diagnostic and its JSON Pointer into the Axum error response.
    fn from(error: ReviewInputError) -> Self {
        (
            error.code.0,
            axum::Json(json!({"error": error.code.1, "path": error.path})),
        )
    }
}

// Report the first rejected key using an RFC 6901 pointer into the submitted packet.
// verus-boundary d6c0a78d00689c3112116f7631eecdd366b635325846084cce4c53c14706b16a Checks the Mathesis packet's JSON object fields and encodes the first unknown field as an RFC 6901 path.
fn review_fields(
    object: &Value,
    allowed: &[&str],
    code: &'static str,
    path: &str,
) -> Result<(), ReviewInputError> {
    let fields = object
        .as_object()
        .ok_or_else(|| ReviewInputError::new(code, path))?;
    if let Some(key) = fields.keys().find(|key| !allowed.contains(&key.as_str())) {
        let key = key.replace('~', "~0").replace('/', "~1");
        return Err(ReviewInputError::new(code, &format!("{path}/{key}")));
    }
    Ok(())
}

// verus-boundary 64331e21a1994adfbb2dbcd5146c1b7459b2c67c799befe326a71cb6606ad7a1 Fills submission JSON from the pinned source and target, then binds the canonical Mathesis proposal digest into its audit.
pub(crate) fn complete_review_packets(
    review: &mut crate::publishing::SourceReview,
    expected: &Value,
    environment: &Value,
    repository: &str,
    lean: &str,
) -> Result<(), ReviewInputError> {
    let proposal = &mut review.proposal;
    let audit = &mut review.audit;
    let header_error = "invalid_source_review_header";
    if expected["target_digest"] != review.target_digest {
        return Err(ReviewInputError::new(header_error, "/targetDigest"));
    }
    review_fields(
        proposal,
        &["reading", "clauses", "review_scope"],
        header_error,
        "/proposal",
    )?;
    review_fields(
        audit,
        &[
            "disposition",
            "source_completeness_argument",
            "clauses",
            "omitted_source_clauses",
        ],
        header_error,
        "/audit",
    )?;
    if audit["disposition"] != "supported" {
        return Err(ReviewInputError::new(header_error, "/audit/disposition"));
    }
    let scope = &mut proposal["review_scope"];
    let scope_error = "invalid_source_review_scope";
    review_fields(
        scope,
        &[
            "correspondence",
            "domains",
            "nonvacuity",
            "dependencies",
            "boundary_cases",
        ],
        scope_error,
        "/proposal/review_scope",
    )?;
    review_fields(
        &scope["correspondence"],
        &[
            "source_statement",
            "definitions",
            "hypotheses",
            "conclusion",
            "correspondence",
            "scope",
        ],
        scope_error,
        "/proposal/review_scope/correspondence",
    )?;
    let source = &expected["source"];
    let producer = format!("site-publication-{}", review.source_revision);
    scope["source_sha256"] = source["sha256"].clone();
    scope["target_digest"] = expected["target_digest"].clone();
    scope["preparer"] = json!(producer);
    scope["reviewer"] = json!(review.reviewer);
    scope["correspondence"]["reviewer"] = json!(review.reviewer);
    review_fields(
        &proposal["reading"],
        &["en", "zh"],
        "invalid_source_review_readings",
        "/proposal/reading",
    )?;
    for locale in ["en", "zh"] {
        let row = &mut proposal["reading"][locale];
        review_fields(
            row,
            &["motivation", "credit", "contribution"],
            "invalid_source_review_reading",
            &format!("/proposal/reading/{locale}"),
        )?;
        row["title"] = expected["reading"][locale]["title"].clone();
        row["statement"] = expected["reading"][locale]["statement"].clone();
    }
    let clauses = proposal["clauses"]
        .as_array_mut()
        .ok_or_else(|| ReviewInputError::new("invalid_source_review", "/proposal/clauses"))?;
    for (index, clause) in clauses.iter_mut().enumerate() {
        review_fields(
            clause,
            &["id", "excerpt", "lean_fragment"],
            "invalid_source_review_clause",
            &format!("/proposal/clauses/{index}"),
        )?;
        clause["source"] = json!(MANUSCRIPT);
    }
    for (name, value) in [
        ("schema", json!("mathesis.paper-target-proposal.v1")),
        ("repository", json!(repository)),
        ("target_id", json!(TARGET_ID)),
        ("kind", expected["kind"].clone()),
        ("source", source.clone()),
        ("source_digest", source["sha256"].clone()),
        ("environment", environment.clone()),
        ("sources", json!({(MANUSCRIPT):{"sha256":source["sha256"]}})),
        ("producer_operation", json!(producer)),
        (
            "target",
            json!({"state":"preparing","lean":lean,"target_digest":review.target_digest}),
        ),
    ] {
        proposal[name] = value;
    }
    if audit.get("omitted_source_clauses").is_none() {
        audit["omitted_source_clauses"] = json!([]);
    }
    audit["schema"] = json!("mathesis.paper-target-audit.v1");
    audit["repository"] = json!(repository);
    audit["target_id"] = json!(TARGET_ID);
    audit["source_digest"] = source["sha256"].clone();
    audit["reviewer_operation"] = json!(review.reviewer);
    audit["proposal_digest"] = json!(sha256(
        mathesis_proof_harness::preparation::packed(proposal)
            .map_err(|_| ReviewInputError::new("invalid_source_review", "/proposal"))?
            .as_bytes()
    ));
    Ok(())
}

// verus-boundary 3c99c18d8bd85fc5c4e87ae1058ed5fdf1de1c12ec00db94e3619325f8ea327d Compares the serialized target registry against the expected frozen target before the GitHub transition.
fn validate_registration(registry: &Value, expected: &Value) -> Result<(), Failure> {
    let rows = registry["targets"].as_object().ok_or(WORKSPACE)?;
    let entry = rows.get(TARGET_ID).ok_or(WORKSPACE)?;
    require(
        crate::repository_policy::frozen_registration(
            rows.len(),
            ["kind", "source", "target_digest", "reading"]
                .into_iter()
                .all(|key| entry[key] == expected[key]),
        ),
        WORKSPACE,
    )?;
    require(
        matches!(entry["state"].as_str(), Some("ready" | "preparing")),
        WORKSPACE,
    )
}

// verus-boundary 5e0d236e31f1687e33f3a132be141e8c55de527d097d480496004c2e212bf58b Reads the initial registry and template answers through the authorized per-file cache and binds them to the target repository.
async fn workspace_base(
    session: &ReadSession<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
) -> Result<(Value, Vec<(&'static str, Vec<u8>)>), Failure> {
    let batch = FileBatch::new([REGISTRY, ANSWERS[0], ANSWERS[1]]);
    workspace_inputs(session, repository, verified, &batch).await
}

// verus-boundary 23b2c55a740c9456681f259c2085d5d0a064d1624e8d431853b6aede35a9bc8a Reads the pinned template registry and answer files through a single request-local GitHub batch and rebinds them to the verified repository.
async fn workspace_inputs(
    session: &ReadSession<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
    batch: &FileBatch<'_>,
) -> Result<(Value, Vec<(&'static str, Vec<u8>)>), Failure> {
    if repository.default_branch != verified.default_branch
        || repository.default_branch != "main"
        || !valid_sha(&verified.initial_commit_sha)
    {
        return Err(WORKSPACE.into());
    }
    let initial = &verified.initial_commit_sha;
    let input = |path| file_with_batch(session, repository, path, initial, Some(batch));
    let initial_bytes = input(REGISTRY).await?;
    let mut rebound = workspace_registry(&initial_bytes, TEMPLATE, &repository.default_branch)?;
    let empty = rebound["targets"]
        .as_object()
        .is_some_and(|rows| rows.is_empty());
    require(
        empty && rebound.get("primary").is_none() && rebound["auto_merge"] == false,
        WORKSPACE,
    )?;
    rebound["repository"] = json!(repository.full_name);
    let answers = try_join_all(ANSWERS.into_iter().map(|path| async move {
        let original = input(path).await?;
        rebind_answers(&original, &repository.full_name).map(|bytes| (path, bytes))
    }))
    .await?;
    Ok((rebound, answers))
}

// verus-boundary f72daad60048dee11d58530bd779ba817e17ac97ded63e72526a86785b6fccda Confirms the publication commit ancestry and retrieves the initialized registry and answer files from GitHub.
async fn read_initialized(
    session: &ReadSession<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
    head: String,
    publication_commit: &str,
    rebound: &Value,
    answers: &[(&str, Vec<u8>)],
) -> Result<Workspace, Failure> {
    require(valid_sha(publication_commit), WORKSPACE)?;
    let (initialized, descended, registry) = tokio::try_join!(
        ancestor(session, repository, publication_commit, &head),
        ancestor(session, repository, &verified.initial_commit_sha, &head),
        rebound_registry(session, repository, &head, rebound, answers),
    )?;
    require(initialized && descended, WORKSPACE)?;
    Ok(Workspace {
        head,
        registry,
        publication_commit: publication_commit.to_owned(),
    })
}

// verus-boundary 2fd4d3261d60b733e41c0f0379d7b899c592a5cb9b6e04ef5124b3e5f5f68696 Reads the target registry and checks the rebound answer files at the specified revision.
async fn rebound_registry(
    session: &ReadSession<'_>,
    repository: &Repository,
    head: &str,
    rebound: &Value,
    answers: &[(&str, Vec<u8>)],
) -> Result<Value, Failure> {
    let batch = FileBatch::new([REGISTRY, ANSWERS[0], ANSWERS[1]]);
    let input = |path| file_with_batch(session, repository, path, head, Some(&batch));
    let registry = workspace_registry(
        &input(REGISTRY).await?,
        &repository.full_name,
        &repository.default_branch,
    )?;
    try_join_all(
        answers
            .iter()
            .map(|(path, bytes)| async { require(input(path).await? == *bytes, WORKSPACE) }),
    )
    .await?;
    require(
        registry["environment"] == rebound["environment"] && registry["auto_merge"] == false,
        WORKSPACE,
    )?;
    Ok(registry)
}

#[derive(Deserialize)]
pub(super) struct GitTree {
    sha: String,
    truncated: bool,
    tree: Vec<TreeEntry>,
}

#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    sha: String,
    mode: String,
    #[serde(rename = "type")]
    kind: String,
}

impl GitTree {
    // verus-boundary c1b6d3af00d71784ae608ba9cb01afa3ee61be911b0262a2b908a02b2aa901c8 Interprets Git tree modes, blob paths and intermediate directory entries from GitHub's recursive tree response.
    fn regular_blob_oid(&self, path: &str) -> Result<Option<&str>, Failure> {
        let mut found = None;
        for entry in &self.tree {
            if entry.path == path {
                require(
                    crate::repository_policy::regular_blob(
                        found.is_some(),
                        entry.kind == "blob",
                        entry.mode == "100644",
                    ),
                    WORKSPACE,
                )?;
                require(valid_sha(&entry.sha), WORKSPACE)?;
                found = Some(entry.sha.as_str());
            } else if path
                .strip_prefix(&entry.path)
                .is_some_and(|tail| tail.starts_with('/'))
            {
                require(
                    crate::repository_policy::directory_tree(
                        entry.kind == "tree",
                        entry.mode == "040000",
                    ),
                    WORKSPACE,
                )?;
            }
        }
        Ok(found)
    }
}

// verus-boundary c3103020c0b5f13c99fe7ea1985b24a089699f2645a6ec37109e14e489fe31b5 Reads and decodes a GitHub recursive tree for the exact expected SHA.
pub(super) async fn git_tree(
    session: &ReadSession<'_>,
    repository: &Repository,
    sha: &str,
) -> Result<GitTree, Failure> {
    require(valid_sha(sha), WORKSPACE)?;
    let tree: GitTree = read(
        session.target_read(repository, &format!("git/trees/{sha}?recursive=1")),
        StatusCode::OK,
        READ,
    )
    .await?;
    require(tree.sha == sha && !tree.truncated, READ)?;
    Ok(tree)
}

enum PreparedFilemap {
    Blob(String),
    AbsentFromInitialTree,
}

// verus-boundary 2e225f92d27a1e0d35955fe47e34ddaa028936759d894d3688862bd3b4bcc4b9 Maps verified tree entries to GitHub file changes using publication_blob_write and initial_filemap_read_required.
async fn publication_additions(
    session: &ReadSession<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
    (head, tree): (&Commit, &GitTree),
    inputs: &[(&str, &[u8])],
    original_guide: &[u8],
    prepared_filemap: Option<&PreparedFilemap>,
) -> Result<(Vec<Value>, PreparedFilemap), Failure> {
    if head.sha == verified.initial_commit_sha {
        require(
            !tree.tree.iter().any(|entry| {
                ["lean/targets", "lean/preparation", "lean/proofs"].contains(&entry.path.as_str())
            }),
            WORKSPACE,
        )?;
    }
    let mut additions = Vec::new();
    for (path, expected) in inputs {
        let oid = tree.regular_blob_oid(path)?;
        let write = crate::repository_policy::publication_blob_write(
            oid.is_some(),
            oid.is_some_and(|oid| oid == git_blob_oid(expected)),
            *path == MANUSCRIPT && oid.is_some_and(|oid| oid == git_blob_oid(original_guide)),
        )
        .ok_or(WORKSPACE)?;
        if write {
            additions.push(addition(path, expected));
        }
    }
    if let Some(oid) = tree.regular_blob_oid(FILEMAP)? {
        // A regular blob with the prepared OID already contains the registered paths.
        if matches!(prepared_filemap, Some(PreparedFilemap::Blob(prepared)) if prepared == oid) {
            return Ok((additions, PreparedFilemap::Blob(oid.to_owned())));
        }
        let current = file(session, repository, FILEMAP, &head.sha).await?;
        if let Some(updated) = register_publication(
            &current,
            inputs.iter().any(|(path, _)| *path == TARGET_LEAN),
        )? {
            additions.push(addition(FILEMAP, updated.as_bytes()));
            return Ok((
                additions,
                PreparedFilemap::Blob(git_blob_oid(updated.as_bytes())),
            ));
        }
        return Ok((additions, PreparedFilemap::Blob(git_blob_oid(&current))));
    }
    if crate::repository_policy::initial_filemap_read_required(
        tree.sha == verified.initial_tree_sha,
        matches!(
            prepared_filemap,
            Some(PreparedFilemap::AbsentFromInitialTree)
        ),
    ) {
        let initial = git_tree(session, repository, &verified.initial_tree_sha).await?;
        require(initial.regular_blob_oid(FILEMAP)?.is_none(), WORKSPACE)?;
    }
    Ok((additions, PreparedFilemap::AbsentFromInitialTree))
}

#[derive(Deserialize)]
struct FileMap<'a> {
    schema_version: u32,
    status: &'a str,
    #[serde(borrow)]
    files: &'a RawValue,
    #[serde(default)]
    reserved_files: Vec<Value>,
}

#[derive(Deserialize)]
struct FileMapPath {
    path: String,
}

const DATA_CLASSIFICATION: &str = r#", "verification": {"role": "data", "roots": []}"#;

// verus-boundary e60f7afeac4d716c1b100c517ba068c128b9efca8c5a6bb9b7d86e7dcbd0f1d7 Encodes one generated publication path as a Mathesis FILEMAP JSON row.
fn publication_row(path: &str) -> String {
    format!(
        r#"{{"path": "{path}", "owner": "verification", "surface": "product", "cost": "unmeasured", "edges": [{{"kind": "runtime-input", "to": "file:{PROOF_WORKFLOW}"}}, {{"kind": "test-execution", "to": "test:tbook"}}]{DATA_CLASSIFICATION}}}"#,
    )
}

// verus-boundary ee3e0b3dd4cf5e0c2b57ab806cdd17a12b335fcd53b9b316a14c530caee00493 Augments the serialized FILEMAP with the generated publication files and optional source additions.
pub(crate) fn register_publication(
    contents: &[u8],
    canonical_target: bool,
) -> Result<Option<String>, Failure> {
    let mut generated = vec![PUBLICATION_README, PUBLICATION_LEAN];
    if canonical_target {
        generated.push(TARGET_LEAN);
    }
    register_paths(contents, &generated)
}

// verus-boundary 0379a146321a1b071b291138c28c0b9f0a2c64181dc9dc0184664327f9d35e7e Edits the raw JSON offsets for generated FILEMAP paths while retaining unrelated existing bytes.
fn register_paths(contents: &[u8], generated: &[&str]) -> Result<Option<String>, Failure> {
    let text = std::str::from_utf8(contents).map_err(|_| WORKSPACE)?;
    let filemap: FileMap<'_> = serde_json::from_str(text).map_err(|_| WORKSPACE)?;
    require(
        filemap.schema_version == 2 && filemap.status == "active",
        WORKSPACE,
    )?;
    let array = filemap.files.get();
    let rows: Vec<&RawValue> = serde_json::from_str(array).map_err(|_| WORKSPACE)?;
    let mut existing = HashSet::new();
    let mut paths = Vec::new();
    let mut edits = Vec::new();
    let start = |raw: &str| raw.as_ptr() as usize - text.as_ptr() as usize;
    for row in &rows {
        let FileMapPath { path } = serde_json::from_str(row.get()).map_err(|_| WORKSPACE)?;
        require(!path.is_empty(), WORKSPACE)?;
        if ANSWERS.contains(&path.as_str()) || path == REGISTRY {
            let value: Value = serde_json::from_str(row.get()).map_err(|_| WORKSPACE)?;
            if value.get("verification").is_none() {
                edits.push((
                    start(row.get()) + row.get().len() - 1,
                    DATA_CLASSIFICATION.to_owned(),
                ));
            }
        }
        if generated.contains(&path.as_str()) {
            let value: Value = serde_json::from_str(row.get()).map_err(|_| WORKSPACE)?;
            let expected: Value =
                serde_json::from_str(&publication_row(&path)).map_err(|_| WORKSPACE)?;
            require(
                expected.as_object().is_some_and(|fields| {
                    fields
                        .iter()
                        .all(|(key, expected)| value.get(key) == Some(expected))
                }) && value.get("symlink").is_none(),
                WORKSPACE,
            )?;
        }
        require(existing.insert(path.clone()), WORKSPACE)?;
        paths.push(path);
    }
    for row in &filemap.reserved_files {
        let Some(path) = row["selector"]["path"].as_str() else {
            continue;
        };
        if generated.contains(&path) {
            let mut expected: Value =
                serde_json::from_str(&publication_row(path)).map_err(|_| WORKSPACE)?;
            let fields = expected.as_object_mut().ok_or(WORKSPACE)?;
            fields.remove("path");
            fields.insert("selector".to_owned(), json!({"path":path}));
            require(
                row == &expected && existing.insert(path.to_owned()),
                WORKSPACE,
            )?;
        }
    }
    let missing = generated
        .iter()
        .copied()
        .filter(|path| !existing.contains(*path));
    let mut insertions = vec![Vec::new(); rows.len() + 1];
    let sorted = paths.windows(2).all(|pair| pair[0] < pair[1]);
    for path in missing {
        let index = if sorted {
            paths.partition_point(|existing| existing.as_str() < path)
        } else {
            rows.len()
        };
        insertions[index].push(publication_row(path));
    }
    if edits.is_empty() && insertions.iter().all(Vec::is_empty) {
        return Ok(None);
    }

    // Apply offsets from the original JSON so unrelated rows retain their bytes.
    let first = rows
        .first()
        .map_or(start(array) + array.len() - 1, |row| start(row.get()));
    let leading = &text[start(array) + 1..first];
    let mut result = text.to_owned();
    for (index, added) in insertions.into_iter().enumerate().rev() {
        if added.is_empty() {
            continue;
        }
        let separator = format!(",{leading}");
        let mut insertion = added.join(&separator);
        let offset = if let Some(next) = rows.get(index) {
            insertion.push_str(&separator);
            start(next.get())
        } else if let Some(last) = rows.last() {
            insertion.insert_str(0, &separator);
            start(last.get()) + last.get().len()
        } else {
            first
        };
        edits.push((offset, insertion));
    }
    edits.sort_by_key(|(offset, _)| std::cmp::Reverse(*offset));
    for (offset, content) in edits {
        result.insert_str(offset, &content);
    }
    Ok(Some(result))
}

// verus-boundary 6a0f383c261d6dc075d68b1c1474f35177f12023d11e6447b771ed9ed3dd9a8b Builds the public target from the verified registry, owner admission, elaboration evidence and GitHub paths.
pub(super) async fn read_ready(
    session: &ReadSession<'_>,
    repository: &Repository,
    verified: &VerifiedRepository,
    workspace: Workspace,
    frozen_lean: &str,
    review: Option<&crate::publishing::SourceReview>,
) -> Result<Option<Target>, Failure> {
    let Workspace { registry, head, .. } = workspace;
    let Some((id, entry)) = ready_target(&registry)? else {
        return Ok(None);
    };
    let path = format!("lean/targets/{id}/Target.lean");
    let proposal = format!("lean/preparation/{id}/proposal.json");
    let audit = format!("lean/preparation/{id}/audit.json");
    let paths = [path.as_str(), proposal.as_str(), audit.as_str()];
    let admitted = FileBatch::new(paths);
    let lean = Box::pin(file_with_batch(
        session,
        repository,
        &path,
        &head,
        Some(&admitted),
    ))
    .await?;
    require(
        lean == frozen_lean.as_bytes(),
        FailureCode::TargetPropositionMismatch,
    )?;
    let target_hash = sha256(&lean);
    require(entry["target_digest"] == target_hash, ADMISSION)?;

    let Some(run) =
        read_elaboration(session, repository, &head, id, &target_hash, &registry).await?
    else {
        return Ok(None);
    };
    let pull = read_owner_admission(
        session,
        repository,
        &head,
        id,
        &registry,
        review,
        (&admitted, paths, &lean),
    )
    .await?;
    let branch = provider_json(session.target_read(repository, "branches/main")).await?;
    require(
        branch["protected"] == true && branch["commit"]["sha"] == head,
        ADMISSION,
    )?;
    let proof_path = format!("lean/proofs/{id}/Solution.lean");
    let root = crate::problems::repository_url(&verified.url).ok_or(WORKSPACE)?;
    let mut contribution_url = Url::parse(
        &crate::problems::github_link(&root, ["new", &repository.default_branch])
            .map_err(|_| WORKSPACE)?,
    )
    .map_err(|_| WORKSPACE)?;
    contribution_url
        .query_pairs_mut()
        .append_pair("filename", &proof_path);

    Ok(Some(Target {
        id: id.to_owned(),
        digest: target_hash,
        baseline_sha: head,
        proof_ruleset_id: None,
        source_path: path,
        proof_path,
        contribution_url: contribution_url.into(),
        admission_pull_request: pull,
        elaboration_run_id: run.0,
        elaboration_run_attempt: run.1,
    }))
}

// verus-boundary 8d3c1f10651356f4191c2fce4e5fe6e70c286d5450d4a3e0047d1fefc90e763a Decodes the target registry and applies the verified target selection decision to its primary, state and kind.
pub(super) fn ready_target(registry: &Value) -> Result<Option<(&str, &Value)>, Failure> {
    let rows = registry["targets"].as_object().ok_or(WORKSPACE)?;
    use crate::publication_policy::{target, Target as Admission};
    let first = rows.iter().next();
    let primary = registry.get("primary");
    let state = first.and_then(|(_, entry)| entry["state"].as_str());
    let supported = first.is_some_and(|(_, entry)| {
        matches!(
            entry["kind"].as_str(),
            Some("open-question" | "written-result")
        )
    });
    match target(
        rows.len(),
        primary.is_some(),
        first.is_some_and(|(id, _)| primary.is_some_and(|p| p == id)),
        first.is_some_and(|(id, _)| component(id)),
        state == Some("preparing"),
        state == Some("ready"),
        supported,
    ) {
        Admission::Waiting => Ok(None),
        Admission::Ready => Ok(first.map(|(id, entry)| (id.as_str(), entry))),
        Admission::WorkspaceConflict => Err(WORKSPACE.into()),
        Admission::InvalidAdmission => Err(ADMISSION.into()),
    }
}

// verus-boundary 02c20191c849939c5cdb10179b0a10ade624143230c48d15199899ba4cfab24f Decodes the pinned JSON registry against the release-specific repository, branch and environment schema.
fn workspace_registry(bytes: &[u8], repository: &str, branch: &str) -> Result<Value, Failure> {
    let registry: Value = serde_json::from_slice(bytes).map_err(|_| WORKSPACE)?;
    let keys = registry.as_object().ok_or(WORKSPACE)?.keys();
    let policy = registry["harness_revision"]
        .as_str()
        .and_then(paper_policy)
        .ok_or(WORKSPACE)?;
    require(
        keys.into_iter().all(|key| {
            matches!(
                key.as_str(),
                "schema"
                    | "repository"
                    | "branch"
                    | "harness_revision"
                    | "auto_merge"
                    | "allow_solution_updates"
                    | "environment"
                    | "primary"
                    | "targets"
            )
        }) && registry["schema"] == "mathesis.paper-targets.v1"
            && registry["repository"] == repository
            && registry["branch"] == branch
            && registry
                .get("allow_solution_updates")
                .map_or(!policy.allow_solution_updates, |flag| {
                    flag == policy.allow_solution_updates
                })
            && registry["environment"].is_object()
            && (!policy.resolve_upstream || registry["environment"].get("libraries").is_none()),
        WORKSPACE,
    )?;
    Ok(registry)
}

// verus-boundary 86018f93634aace68d18f486dd0ac8b72703bddaedbefbf654c3d6566a1358f5 Rewrites the single template repository entry in the answer file while preserving quoting and line endings.
fn rebind_answers(bytes: &[u8], repo: &str) -> Result<Vec<u8>, Failure> {
    let text = std::str::from_utf8(bytes).map_err(|_| WORKSPACE)?;
    let mut result = String::with_capacity(text.len());
    let mut count = 0;
    for line in text.split_inclusive('\n') {
        if let Some(value) = line.strip_prefix("repository: ") {
            let value = value.trim_end_matches(['\r', '\n']);
            let quoted = value.starts_with('"') && value.ends_with('"');
            if value.trim_matches('"') != TEMPLATE || (!quoted && value != TEMPLATE) {
                return Err(WORKSPACE.into());
            }
            result.push_str("repository: ");
            if quoted {
                result.push('"');
            }
            result.push_str(repo);
            if quoted {
                result.push('"');
            }
            result.push_str(&line["repository: ".len() + value.len()..]);
            count += 1;
        } else {
            result.push_str(line);
        }
    }
    require(count == 1, WORKSPACE)?;
    Ok(result.into_bytes())
}

// verus-boundary 5bfc8f3968a7287cf0c22e5b1bed4bbc24a57efa9a1ded0cd05610e62a015038 Encodes a GitHub GraphQL file addition with its repository path and base64 contents.
fn addition(path: &str, bytes: &[u8]) -> Value {
    json!({"path":path,"contents":STANDARD.encode(bytes)})
}

#[path = "problem_input.rs"]
pub(super) mod problem_input;
#[path = "source_correction.rs"]
mod source_correction;
pub(super) use source_correction::{
    apply_source_correction, check_source_correction, settle_failed_correction,
};

#[path = "source_review.rs"]
mod source_review;
pub(crate) use source_review::FailedReviewEvidence;
pub(in crate::provisioning) use source_review::{
    deliver_source_review, source_review_branch, ReviewDelivery,
};

// verus-boundary 9aa191fb36780b24ad7a29ff2390629f2291ecac0b22761ea6de607990823d15 Checks PR and actor authority, then batches pinned files separately for the pull and admitted heads and applies owner_admission and supports_source.
async fn read_owner_admission(
    session: &ReadSession<'_>,
    repo: &Repository,
    head: &str,
    id: &str,
    registry: &Value,
    review: Option<&crate::publishing::SourceReview>,
    (admitted_batch, [target_path, proposal_path, audit_path], lean): (
        &FileBatch<'_>,
        [&str; 3],
        &[u8],
    ),
) -> Result<u64, Failure> {
    let entry = &registry["targets"][id];
    let mut scope = entry["review"].as_object().cloned().ok_or(ADMISSION)?;
    let evidence = scope.remove("evidence").ok_or(ADMISSION)?;
    let number = positive(&evidence["owner_pull_request"])?;
    let pr_path = format!("pulls/{number}");
    let pr = repository_json(session, repo, &pr_path).await?;
    let merge = commit_sha(&pr["merge_commit_sha"])?;
    let pr_head = commit_sha(&pr["head"]["sha"])?;
    require(
        pr["merged"] == true
            && pr["number"] == number
            && pr["base"]["repo"]["id"] == repo.id
            && pr["base"]["repo"]["full_name"] == repo.full_name
            && pr["base"]["ref"] == repo.default_branch
            && ancestor(session, repo, merge, head).await?,
        ADMISSION,
    )?;
    if pr["merged_by"]["type"] == "Bot" {
        let approved = review.ok_or(ADMISSION)?;
        require(supports_site_review(registry), ADMISSION)?;
        source_review::verify_site_pull(session, repo, &pr, approved).await?;
    } else {
        require(pr["merged_by"]["type"] == "User", ADMISSION)?;
        let actor = pr["merged_by"]["login"]
            .as_str()
            .filter(|name| component(name))
            .ok_or(ADMISSION)?;
        let actor_id = positive(&pr["merged_by"]["id"])?;
        let permission =
            provider_json(session.target_read(repo, &format!("collaborators/{actor}/permission")))
                .await?;
        require(
            crate::publication_policy::owner_admission(
                permission["user"]["id"] == actor_id,
                permission["user"]["login"] == actor,
                matches!(
                    permission["permission"].as_str(),
                    Some("admin" | "maintain")
                ),
                permission["permission"] == "write",
                permission["role_name"] == "maintain",
            ),
            ADMISSION,
        )?;
    }
    let pull_batch = FileBatch::new([target_path, proposal_path, audit_path, REGISTRY]);
    let pull_file = |path| file_with_batch(session, repo, path, pr_head, Some(&pull_batch));
    let original = workspace_registry(
        &pull_file(REGISTRY).await?,
        &repo.full_name,
        &repo.default_branch,
    )?;
    require(
        ["kind", "state", "source", "target_digest", "review"]
            .iter()
            .all(|key| original["targets"][id][*key] == entry[*key])
            && original["environment"] == registry["environment"],
        ADMISSION,
    )?;

    let files = repository_json(session, repo, &format!("{pr_path}/files?per_page=100")).await?;
    let files = files.as_array().ok_or(ADMISSION)?;
    require(pull_file(target_path).await? == lean, ADMISSION)?;
    for path in [REGISTRY, proposal_path, audit_path] {
        require(
            files.iter().any(|row| {
                row["filename"] == path
                    && matches!(row["status"].as_str(), Some("added" | "modified"))
            }),
            ADMISSION,
        )?;
    }
    let admitted_file = |path| file_with_batch(session, repo, path, head, Some(admitted_batch));
    let mut packets = Vec::new();
    for (path, key) in [
        (proposal_path, "proposal_sha256"),
        (audit_path, "audit_sha256"),
    ] {
        let bytes = pull_file(path).await?;
        require(
            evidence[key] == sha256(&bytes) && bytes == admitted_file(path).await?,
            ADMISSION,
        )?;
        let record: Value = serde_json::from_slice(&bytes).map_err(|_| ADMISSION)?;
        packets.push(record);
    }
    let proposal = &packets[0];
    let audit = &packets[1];
    let canonical_proposal = format!(
        "{}\n",
        serde_json::to_string_pretty(proposal).map_err(|_| ADMISSION)?
    );
    if let Some(approved) = review {
        require(
            proposal == &approved.proposal && audit == &approved.audit,
            ADMISSION,
        )?;
    }
    let source = &entry["source"];
    let source_sha = commit_sha(&source["revision"])?;
    let source_path = source["path"]
        .as_str()
        .filter(|path| path.split('/').all(component))
        .ok_or(ADMISSION)?;
    let source_hash = sha256(&file(session, repo, source_path, source_sha).await?);
    let producer = scope
        .get("preparer")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or(ADMISSION)?;
    let reviewer = scope
        .get("reviewer")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or(ADMISSION)?;
    require(
        ancestor(session, repo, source_sha, head).await?
            && source["sha256"] == source_hash
            && scope["source_sha256"] == source_hash
            && scope["target_digest"] == entry["target_digest"]
            && proposal["schema"] == "mathesis.paper-target-proposal.v1"
            && proposal["repository"] == repo.full_name
            && proposal["target_id"] == id
            && proposal["source"] == *source
            && proposal["source_digest"] == source_hash
            && proposal["kind"] == entry["kind"]
            && proposal["environment"] == registry["environment"]
            && proposal["target"]["state"] == "preparing"
            && proposal["target"]["target_digest"] == entry["target_digest"]
            && proposal["target"]["lean"]
                .as_str()
                .is_some_and(|text| text.as_bytes() == lean)
            && audit["schema"] == "mathesis.paper-target-audit.v1"
            && audit["repository"] == repo.full_name
            && audit["target_id"] == id
            && audit["source_digest"] == source_hash
            && audit["proposal_digest"] == sha256(canonical_proposal.as_bytes())
            && crate::publication_policy::supports_source(
                audit["disposition"] == "supported",
                audit["omitted_source_clauses"]
                    .as_array()
                    .is_some_and(Vec::is_empty),
                proposal["review_scope"] == json!(scope),
                reviewer != producer,
                proposal["producer_operation"] == producer,
                audit["reviewer_operation"] == reviewer,
            ),
        ADMISSION,
    )?;
    Ok(number)
}

// verus-boundary ca8cdf5d5fecb54030de1a7b6c95f1d02224403b0c8adbc37fb16ed530f6ff82 Reads the Actions release receipt and binds its target, environment and revision to the successful proof workflow attempt.
async fn read_elaboration(
    session: &ReadSession<'_>,
    repo: &Repository,
    head: &str,
    target: &str,
    target_hash: &str,
    registry: &Value,
) -> Result<Option<(u64, u64)>, Failure> {
    let policy = registry["harness_revision"]
        .as_str()
        .and_then(paper_policy)
        .ok_or(ADMISSION)?;
    let tag = format!("paper-elaboration-{head}");
    let response = send(
        session.target_read(repo, &format!("releases/tags/{tag}")),
        READ,
    )
    .await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let release: Value = decode(response, StatusCode::OK, READ).await?;
    require(
        release["tag_name"] == tag
            && release["target_commitish"] == head
            && release["draft"] == false
            && actions_bot(&release["author"]),
        ADMISSION,
    )?;
    let (admission, elaboration) = tokio::try_join!(
        asset(session, repo, &release, "admission.json"),
        asset(session, repo, &release, "elaboration.json"),
    )?;
    let record: Value = serde_json::from_slice(&admission).map_err(|_| ADMISSION)?;
    let execution = &record["execution"];
    let run_id = positive(&execution["run_id"])?;
    let attempt = positive(&execution["run_attempt"])?;
    let workflow = positive(&execution["workflow_id"])?;
    let detail: Value = serde_json::from_slice(&elaboration).map_err(|_| ADMISSION)?;
    let run_url = format!(
        "https://github.com/{}/actions/runs/{run_id}",
        repo.full_name
    );
    require(
        record["schema"] == "mathesis.paper-elaboration-evidence.v1"
            && record["repository"] == repo.full_name
            && record["revision"] == head
            && record["harness_revision"] == policy.checker
            && record["elaboration_sha256"] == sha256(&elaboration)
            && execution["run_url"] == run_url
            && crate::publication_policy::elaborated(
                detail["schema"] == "mathesis.target-elaboration.v1",
                detail["environment"] == registry["environment"],
                detail["targets"] == json!({target:target_hash}),
                detail["closed_prop_guard"] == true,
            ),
        ADMISSION,
    )?;
    let run_path = format!("actions/runs/{run_id}/attempts/{attempt}");
    let run = repository_json(session, repo, &run_path).await?;
    require(
        crate::publication_policy::matches_run(
            crate::publication_policy::Run {
                id: run_id,
                attempt: i128::from(attempt),
                workflow,
                repository: repo.id,
            },
            run_evidence(
                &run,
                run["head_sha"] == head,
                run["head_branch"] == repo.default_branch,
                PROOF_WORKFLOW,
                matches!(run["event"].as_str(), Some("push" | "workflow_dispatch")),
            ),
        ) && run["html_url"] == run_url,
        ADMISSION,
    )?;
    Ok(Some((run_id, attempt)))
}

// verus-boundary 32cb586a6993cea2798260a3356e4f7ec653bc8ee157b56b1515653adc8f4f2c Decodes GitHub workflow-run JSON into the typed facts consumed by matches_run.
fn run_evidence(
    run: &Value,
    head: bool,
    branch: bool,
    path: &str,
    event: bool,
) -> crate::publication_policy::RunEvidence {
    crate::publication_policy::RunEvidence {
        id: run["id"].as_u64(),
        attempt: run["run_attempt"]
            .as_i64()
            .map(i128::from)
            .or_else(|| run["run_attempt"].as_u64().map(i128::from)),
        workflow: run["workflow_id"].as_u64(),
        repository: run["repository"]["id"].as_u64(),
        source: run["head_repository"]["id"].as_u64(),
        head,
        branch,
        path: run["path"] == path,
        completed: run["status"] == "completed",
        success: run["conclusion"] == "success",
        event,
    }
}

// verus-boundary 891ed6bec84df276e4476b5e63892a389bf74d3f3421ea13748ec76115b9dcc8 Matches GitHub job names and step conclusions and requires them jointly through required_job.
fn successful_job(jobs: &Value, name: &str, required_steps: &[(&str, &str)]) -> bool {
    jobs["jobs"].as_array().is_some_and(|rows| {
        rows.iter().any(|job| {
            crate::repository_policy::required_job(
                job["name"] == name,
                job["conclusion"] == "success",
                job["steps"].as_array().is_some_and(|steps| {
                    required_steps.iter().all(|(name, conclusion)| {
                        steps
                            .iter()
                            .any(|step| step["name"] == *name && step["conclusion"] == *conclusion)
                    })
                }),
            )
        })
    })
}

const SAVE_RECEIPT: &str = "Preserve the original receipt with exact execution provenance";

// verus-boundary 2016663351eab53f522ba1da15926462f6f3d29f8907897db0eff1fee0835cf4 Reads the exact attempt's named job and steps and maps the receipt decision to the admission result.
fn publisher_receipt_saved(jobs: &Value, event: &str) -> Result<bool, Failure> {
    let saved = successful_job(jobs, "preserve", &[(SAVE_RECEIPT, "success")]);
    let skipped = successful_job(
        jobs,
        "preserve",
        &[
            ("Select a run that produced paper evidence", "success"),
            (SAVE_RECEIPT, "skipped"),
        ],
    );
    crate::repository_policy::publisher_receipt(saved, event == "workflow_run", skipped)
        .ok_or_else(|| ADMISSION.into())
}

// verus-boundary ca4a2d49503e3a149425d89d67961b64f34c6e9e849a531055cd6901d7b8897f Finds the unique release asset, applies release_asset, fetches its bytes and checks asset_integrity.
async fn asset(
    session: &ReadSession<'_>,
    repo: &Repository,
    release: &Value,
    name: &str,
) -> Result<Vec<u8>, Failure> {
    let rows = release["assets"].as_array().ok_or(ADMISSION)?;
    let mut matching = rows.iter().filter(|asset| asset["name"] == name);
    let asset = matching.next().ok_or(ADMISSION)?;
    let id = positive(&asset["id"])?;
    let size = positive(&asset["size"])?;
    require(
        crate::repository_policy::release_asset(
            matching.next().is_none(),
            actions_bot(&asset["uploader"]),
            size,
            MAX_RECORD as u64,
        ),
        ADMISSION,
    )?;
    let request = session
        .target_read(repo, &format!("releases/assets/{id}"))
        .headers(reqwest::header::HeaderMap::from_iter([(
            reqwest::header::ACCEPT,
            reqwest::header::HeaderValue::from_static("application/octet-stream"),
        )]));
    let response = send(request, READ).await?;
    let response = if response.status() == StatusCode::FOUND {
        let request = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .and_then(|location| session.release_asset_request(location));
        let Some(request) = request else {
            ResponseDiagnostics::new(ADMISSION, &response).log(
                StatusCode::FOUND,
                None,
                "invalid_download_redirect",
                None,
            );
            return Err(ADMISSION.into());
        };
        send(request, READ).await?
    } else {
        response
    };
    let bytes = read_bytes(response, size as usize).await?;
    require(
        crate::repository_policy::asset_integrity(
            bytes.len(),
            size as usize,
            asset["digest"] == format!("sha256:{}", sha256(&bytes)),
        ),
        ADMISSION,
    )?;
    Ok(bytes)
}

// verus-boundary ce28520d8e352471936cfdaff477d341b3bdead818b7086452be0e174e53e090 Maps GitHub user JSON into the fixed login, type and numeric ID used by actions_uploader.
fn actions_bot(value: &Value) -> bool {
    crate::repository_policy::actions_uploader(
        value["id"].as_u64().unwrap_or_default(),
        value["login"] == "github-actions[bot]",
        value["type"] == "Bot",
    )
}

// verus-boundary 63de4e91afd583681a6934b58ff884aed2dca2283a22c27898f08df02919fb79 Fetches a repository-relative JSON document using the authenticated read session.
async fn repository_json(
    session: &ReadSession<'_>,
    repo: &Repository,
    path: &str,
) -> Result<Value, Failure> {
    provider_json(session.target_read(repo, path)).await
}

// verus-boundary 4e582850f023b62513ea0fe79e8ea29fa2007d00637abbad879bf7ba57ca7bcb Decodes an HTTP 200 provider JSON response with the target reader's failure code.
async fn provider_json(request: RequestBuilder) -> Result<Value, Failure> {
    read(request, StatusCode::OK, READ).await
}

// verus-boundary 6a4cece532bc8c0b3d96fa1631a1948688f25303a0543f07a28ccf603d4662be Forwards the fixed commit pair to the scoped comparison reader, boxing the nested provider future.
async fn ancestor(
    session: &ReadSession<'_>,
    repo: &Repository,
    from: &str,
    to: &str,
) -> Result<bool, Failure> {
    Box::pin(session.ancestor(repo, from, to)).await
}

// verus-boundary 5f866fe8b4ac2c1d157543ebfbaa57f8dccc103a4dfc4e8b056a671e3c3d47d5 Uses the authorized pinned file reader for an individual GitHub Contents request.
async fn file(
    session: &ReadSession<'_>,
    repo: &Repository,
    path: &str,
    revision: &str,
) -> Result<Vec<u8>, Failure> {
    Box::pin(file_with_batch(session, repo, path, revision, None)).await
}

struct FileBatch<'a> {
    paths: Vec<&'a str>,
    response: OnceCell<Result<Option<Value>, Failure>>,
}

impl<'a> FileBatch<'a> {
    // verus-boundary 34adc7b5940900e197463673fe956f1197625a20db391bc549e16a59a5fadd07 Pairs one request-local GitHub response cell with the paths required at this revision.
    fn new<const N: usize>(paths: [&'a str; N]) -> Self {
        Self {
            paths: paths.into(),
            response: OnceCell::new(),
        }
    }
}

// A batch only runs inside the existing per-file cache miss. Other readers of the
// same pinned path keep using the same cache entry, regardless of read protocol.
// verus-boundary 7c25a5acfc9ee7ac6b8177d21312926575aafd90d5df9b7c7ab89c2b2e31e82d Obtains authorized pinned bytes through the session and shared file caches, fetching REST Contents or lazily resolving one workspace query.
async fn file_with_batch(
    session: &ReadSession<'_>,
    repo: &Repository,
    path: &str,
    revision: &str,
    batch: Option<&FileBatch<'_>>,
) -> Result<Vec<u8>, Failure> {
    let log_failure = |stage: &str, error: &Failure| {
        summer::tracing::warn!(
            event = "github_pinned_file_read_failed",
            stage,
            repository_id = repo.id,
            repository = %repo.full_name,
            revision,
            path,
            request_id = crate::logging::http_request_id().try_get().ok().map(summer::tracing::field::display),
            github_request_id = error.request_id(),
            http_status = error.http_status().map(|status| status.as_u16()),
        );
    };
    let fetch = async {
        let request = if let Some(batch) = batch {
            let index = batch
                .paths
                .iter()
                .position(|candidate| *candidate == path)
                .ok_or(READ)?;
            let commit = batch
                .response
                .get_or_init(|| Box::pin(session.workspace_files(repo, revision, &batch.paths)))
                .await
                .as_ref()
                .inspect_err(|error| log_failure("workspace_identity", error))
                .map_err(Clone::clone)?;
            if let Some(bytes) = commit
                .as_ref()
                .and_then(|commit| workspace_blob(&commit[format!("file{index}")], path))
            {
                summer::tracing::info!(
                    event = "github_workspace_file_read",
                    repository_id = repo.id,
                    revision,
                    path
                );
                return Ok(bytes.to_vec());
            }
            session.workspace_contents(repo, path)
        } else {
            session.target_read(repo, &format!("contents/{path}"))
        };
        let response = send(request.query(&[("ref", revision)]), READ)
            .await
            .inspect_err(|error| log_failure("contents_request", error))?;
        let metadata = Failure::response(READ, &response);
        let record = decode(response, StatusCode::OK, READ)
            .await
            .inspect_err(|error| log_failure("contents_response", error))?;
        file_bytes(&record, path)
            .map_err(|_| metadata)
            .inspect_err(|error| log_failure("contents_validation", error))
    };
    read_pinned(session, repo, revision, path, batch.is_none(), fetch).await
}

// verus-boundary b281e9c57417e6bd217aed6b812c85278b0a72a3113e4498ee3aee6b7d1eb574 Shares successful bytes for a scoped repository, immutable revision and path across read sessions.
async fn read_pinned(
    session: &ReadSession<'_>,
    repo: &Repository,
    revision: &str,
    path: &str,
    named: bool,
    fetch: impl std::future::Future<Output = Result<Vec<u8>, Failure>>,
) -> Result<Vec<u8>, Failure> {
    match session.pinned_file(repo.id, revision, path) {
        Some(entry) => entry
            // Keep network discovery and the remote mailbox future off the caller's
            // stack. A source correction nests this read inside several audit steps.
            .get_or_try_init(|| {
                Box::pin(session.read_target_file(repo, revision, path, named, fetch))
            })
            .await
            .cloned(),
        None => fetch.await,
    }
}

// verus-boundary 9b98f52c63af8f6e724906b4f8c26e927fb0eb314e0796961f747117f7331eac Hashes the Git blob header and raw bytes with the provider object format.
pub(super) fn git_blob_oid(bytes: &[u8]) -> String {
    let mut digest = DigestContext::new(&SHA1_FOR_LEGACY_USE_ONLY);
    digest.update(format!("blob {}\0", bytes.len()).as_bytes());
    digest.update(bytes);
    digest
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// GitHub returns text for complete UTF-8 blobs. Check the Git object identity
// before exposing those bytes through the same cache used by Contents.
// verus-boundary 3ffa2fb9492212c33284395c0e60521f4e5373703e058ca07f1ec3fbb520e7c8 Hashes GitHub Blob text with its Git object header and calls workspace_blob_usable on the tree entry and digest evidence.
fn workspace_blob<'a>(entry: &'a Value, path: &str) -> Option<&'a [u8]> {
    let blob = &entry["object"];
    let bytes = blob["text"].as_str()?.as_bytes();
    crate::repository_policy::workspace_blob_usable(
        entry["path"] == path,
        entry["mode"].as_u64()?,
        blob["isBinary"] == false && blob["isTruncated"] == false,
        bytes.len(),
        blob["byteSize"] == bytes.len(),
        blob["oid"] == git_blob_oid(bytes),
    )
    .then_some(bytes)
}

// verus-boundary 221d10fb4e03cfe5c7acc26a9697e269637fe420e3f021b3f17d509117aa0fd2 Applies pinned_file to GitHub Contents metadata and decodes and size-checks its base64 bytes.
fn file_bytes(record: &Value, path: &str) -> Result<Vec<u8>, Failure> {
    require(
        crate::repository_policy::pinned_file(
            record["path"] == path,
            record["type"] == "file",
            record["encoding"] == "base64",
        ),
        READ,
    )?;
    let content = record["content"]
        .as_str()
        .filter(|value| value.len() <= 1_500_000)
        .ok_or(READ)?;
    let bytes = STANDARD
        .decode(content.replace('\n', ""))
        .map_err(|_| READ)?;
    require(record["size"] == bytes.len(), READ)?;
    Ok(bytes)
}

// verus-boundary 020ffd030563d4c33d0d49c2107b7a9097c87933e5fe069552210f236bceb8eb Reads the reqwest stream under body_fits and propagates response diagnostics on a failed or oversized body.
async fn read_bytes(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, Failure> {
    if response.status() != StatusCode::OK {
        return decode(response, StatusCode::OK, READ).await;
    }
    let diagnostic = ResponseDiagnostics::new(READ, &response);
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| {
        diagnostic.log(StatusCode::OK, None, "body_read_failed", None);
        READ
    })? {
        if !crate::repository_policy::body_fits(bytes.len(), chunk.len(), limit) {
            diagnostic.log(StatusCode::OK, None, "body_too_large", None);
            return Err(ADMISSION.into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

// verus-boundary d42ad808a7fcd60e08aec6623a8e6260a05d58865568fa521769dd0eaede451d Hashes the original bytes with ring and renders the SHA-256 digest as lowercase hexadecimal.
fn sha256(bytes: &[u8]) -> String {
    digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// verus-boundary b6b18b4eda00cd143ffc75b6ed1488845429d44a078a3520814188df9347459a Excludes empty or dot path segments and checks the remaining bytes through identifier_field.
fn component(input: &str) -> bool {
    !input.is_empty()
        && !matches!(input, "." | "..")
        && crate::repository_policy::identifier_field(
            input.as_bytes(),
            crate::repository_policy::IdentifierField::Component,
        )
}

// verus-boundary f5f0df2c80f406e9f1155224faf749d58f7f9924bd6c6271c1d3f036da164c82 Decodes a positive unsigned integer from GitHub JSON or reports the admission error.
fn positive(field: &Value) -> Result<u64, Failure> {
    field
        .as_u64()
        .filter(|number| *number > 0)
        .ok_or_else(|| ADMISSION.into())
}

// verus-boundary e78eb9ae9007bd4fc9a6dcf404e8e6f26eeb9c92d85e1dc3be7cd02d8ff7aa7d Extracts the JSON SHA string and validates its canonical byte representation through valid_sha.
fn commit_sha(field: &Value) -> Result<&str, Failure> {
    field
        .as_str()
        .filter(|value| valid_sha(value))
        .ok_or_else(|| ADMISSION.into())
}

// verus-boundary f68615498d1428c32b172de233470b9bb464408c490094f2f03462d8656b3b74 Maps a failed workspace or admission check into the provider failure returned by its calling operation.
fn require(valid: bool, failure: FailureCode) -> Result<(), Failure> {
    if valid {
        Ok(())
    } else {
        Err(failure.into())
    }
}

#[cfg(test)]
#[path = "../../tests/file_reads.rs"]
mod cluster_tests;

#[cfg(test)]
mod tests {
    use super::{publication_row, ready_target, register_publication, ADMISSION, PUBLICATION_LEAN};
    use serde_json::{json, Value};

    #[tokio::test]
    async fn elaboration_published_during_a_pending_404_is_visible_to_the_next_reader() {
        use super::{read_elaboration, sha256, ReadSession, Repository, StatusCode};
        use crate::provisioning::{
            file_reads::ReadScope,
            tests::{github_at, Gate},
        };
        use axum::{response::IntoResponse, routing::get, Json, Router};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let repo: Repository = serde_json::from_value(json!({
            "id":1,"owner":{"id":5,"login":"owner"},"full_name":"owner/example",
            "default_branch":"main","private":false
        }))
        .unwrap();
        let head = "a".repeat(40);
        let hash = "b".repeat(64);
        let tag = format!("paper-elaboration-{head}");
        let registry = json!({"harness_revision":super::CURRENT_TEMPLATE_CHECKER,"environment":{}});
        let url = "https://github.com/owner/example/actions/runs/501";
        let bot = json!({"id":41898282,"login":"github-actions[bot]","type":"Bot"});
        let detail = json!({
            "schema":"mathesis.target-elaboration.v1","environment":{},
            "targets":{"proposition":hash},"closed_prop_guard":true
        })
        .to_string();
        let admission = json!({
            "schema":"mathesis.paper-elaboration-evidence.v1","repository":repo.full_name,
            "revision":head,"harness_revision":registry["harness_revision"],
            "elaboration_sha256":sha256(detail.as_bytes()),
            "execution":{"run_id":501,"run_attempt":2,"workflow_id":17,"run_url":url}
        })
        .to_string();
        let asset = |id: u64, name: &str, body: &str| {
            json!({"id":id,"name":name,"uploader":bot,"size":body.len(),
                "digest":format!("sha256:{}",sha256(body.as_bytes()))})
        };
        let release = json!({
            "tag_name":tag,"target_commitish":head,"author":bot,"draft":false,
            "assets":[asset(1,"admission.json",&admission),asset(2,"elaboration.json",&detail)]
        });
        let run = json!({
            "id":501,"run_attempt":2,"workflow_id":17,"html_url":url,
            "repository":{"id":1},"head_repository":{"id":1},"head_sha":head,
            "head_branch":"main","path":super::PROOF_WORKFLOW,"event":"push",
            "status":"completed","conclusion":"success"
        });
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Gate::default());
        let tags = {
            let calls = calls.clone();
            let gate = gate.clone();
            move || async move {
                match calls.fetch_add(1, Ordering::SeqCst) {
                    0 | 2 => {
                        gate.submitted.notify_one();
                        gate.release.notified().await;
                        StatusCode::NOT_FOUND.into_response()
                    }
                    3 => StatusCode::BAD_GATEWAY.into_response(),
                    _ => Json(release).into_response(),
                }
            }
        };
        let mock = Router::new().nest(
            "/repos/owner/example",
            Router::new()
                .route(&format!("/releases/tags/{tag}"), get(tags))
                .route("/releases/assets/1", get(move || async move { admission }))
                .route("/releases/assets/2", get(move || async move { detail }))
                .route(
                    "/actions/runs/501/attempts/2",
                    get(move || async move { Json(run) }),
                ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}/", listener.local_addr().unwrap());
        let github = github_at(origin.parse().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, mock).await });
        let read = || async {
            let session = ReadSession::new(&github, "fixture".into(), ReadScope::Evidence(repo.id));
            read_elaboration(&session, &repo, &head, "proposition", &hash, &registry).await
        };
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            // The completed workflow must not inherit the earlier recovery's missing tag.
            let (old, ()) = tokio::join!(read(), async {
                gate.submitted.notified().await;
                assert_eq!(read().await.unwrap(), Some((501, 2)));
                gate.release.notify_one();
            });
            assert_eq!(old.unwrap(), None);
            // Drop the next read only after the provider has received it.
            tokio::select! {
                _ = gate.submitted.notified() => {}
                result = read() => panic!("expected an in-flight tag read, got {result:?}"),
            }
            gate.release.notify_one();
            let error = read().await.unwrap_err();
            assert_eq!(error.code, super::READ);
            assert_eq!(error.http_status(), Some(StatusCode::BAD_GATEWAY));
            assert_eq!(read().await.unwrap(), Some((501, 2)));
            assert_eq!(calls.load(Ordering::SeqCst), 5);
        })
        .await;
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
        result.unwrap();
    }

    #[test]
    fn publisher_receipt_distinguishes_a_skipped_save_from_missing_or_failed_evidence() {
        let selection = "Select a run that produced paper evidence";
        let mut jobs = json!({"jobs": [{"name": "preserve", "conclusion": "success", "steps": [
            {"name": selection, "conclusion": "success"},
            {"name": super::SAVE_RECEIPT, "conclusion": "skipped"}
        ]}]});
        assert!(!super::publisher_receipt_saved(&jobs, "workflow_run").unwrap());
        assert!(super::publisher_receipt_saved(&jobs, "workflow_dispatch").is_err());
        jobs["jobs"][0]["steps"][0]["conclusion"] = json!("failure");
        assert!(super::publisher_receipt_saved(&jobs, "workflow_run").is_err());
        jobs["jobs"][0]["steps"][0]["conclusion"] = json!("success");
        jobs["jobs"][0]["steps"][1]["conclusion"] = json!("failure");
        assert!(super::publisher_receipt_saved(&jobs, "workflow_run").is_err());
        jobs["jobs"][0]["steps"][1]["conclusion"] = json!("success");
        assert!(super::publisher_receipt_saved(&jobs, "workflow_dispatch").unwrap());
        jobs["jobs"][0]["steps"].as_array_mut().unwrap().pop();
        assert!(super::publisher_receipt_saved(&jobs, "workflow_run").is_err());
    }

    #[test]
    fn legacy_revision_keeps_pinned_manuscript_and_preparation_readme_bytes() {
        let frozen: super::Frozen = serde_json::from_value(json!({
            "title": "An open problem",
            "statement": "Original statement",
            "source": "Original source",
            "assumptions": "Original assumptions",
            "leanStatement": "True",
            "targetRegistration": {
                "registration": {
                    "kind": "open-question",
                    "authors": ["Source Author"],
                    "locator": "Section I",
                    "priorCredit": "Prior work",
                    "value": {"en": "Original value", "zh": "原价值"}
                },
                "reading": {"zh": {"title": "原题名", "statement": "原题面"}}
            },
            "manuscript": {
                "previousRevision": "0123456789abcdef0123456789abcdef01234567",
                "chineseAssumptions": "原假设",
                "chineseSource": "原来源",
                "showRegistrationKind": true,
                "showValues": true
            }
        }))
        .unwrap();
        let manuscript = concat!(
            "# An open problem\n",
            "\n## Original statement\n\nOriginal statement\n",
            "\n## Source or original work\n\nOriginal source\n",
            "\n## Definitions and assumptions\n\nOriginal assumptions\n",
            "\n## Source attribution\n\nAuthors: Source Author\n\nLocation: Section I\n\n",
            "Registration kind: `open-question`\n\nPrior work\n\n",
            "Previous manuscript commit: `0123456789abcdef0123456789abcdef01234567`\n",
            "\n## 中文题面\n\n原题面\n",
            "\n## 中文假设\n\n原假设\n",
            "\n## 中文来源说明\n\n原来源\n",
            "\n## Mathematical value\n\nOriginal value\n",
            "\n## 中文价值说明\n\n原价值\n",
            "\n[Portal preparation and Lean input](lean/preparation/portal-publication/README.md)\n",
            "\nTemplate guide\n",
        );
        let readme = concat!(
            "# Lean4Human publication\n\n**Status: preparing**\n\n",
            "The portal freezes the statement below and registers the exact [Lean target](../../targets/proposition/Target.lean). ",
            "The [Mathesis worksheet](../../PROPOSITION.md) describes source review and admission.\n",
            "\n## Title\n\n    An open problem\n",
            "\n## Original statement\n\n    Original statement\n",
            "\n## Source or original work\n\n    Original source\n",
            "\n## Definitions and assumptions\n\n    Original assumptions\n",
            "\n## Source attribution\n\nAuthors: Source Author\n\nLocation: Section I\n\n",
            "Registration kind: `open-question`\n\nPrior work\n\n",
            "Previous manuscript commit: `0123456789abcdef0123456789abcdef01234567`\n",
            "\n## 中文题面\n\n原题面\n",
            "\n## 中文假设\n\n原假设\n",
            "\n## 中文来源说明\n\n原来源\n",
            "\n## Mathematical value\n\nOriginal value\n",
            "\n## 中文价值说明\n\n原价值\n",
        );
        assert_eq!(
            super::publication_manuscript(&frozen, b"Template guide\n").as_slice(),
            manuscript.as_bytes()
        );
        assert_eq!(
            super::publication_readme(&frozen).as_bytes(),
            readme.as_bytes()
        );
    }

    #[test]
    fn frozen_paper_citation_keeps_original_manuscript_bytes_and_digest() {
        let frozen: super::Frozen = serde_json::from_value(json!({
            "title": "Protocol safety",
            "statement": "Messages are delivered at most once.",
            "source": "A protocol specification",
            "assumptions": "",
            "leanStatement": "True",
            "paperCitation": "RFC 9000\n\nSection 13.3\n"
        }))
        .unwrap();
        let expected = concat!(
            "# Protocol safety\n",
            "\n## Original statement\n\nMessages are delivered at most once.\n",
            "\n## Source or original work\n\nA protocol specification\n",
            "\n## Definitions and assumptions\n\nNone supplied.\n",
            "\n[Portal preparation and Lean input](lean/preparation/portal-publication/README.md)\n",
            "\n## Original paper\n\nRFC 9000\n\nSection 13.3\n",
        );
        for template in [b"Pinned template guide\n".as_slice(), b"Different guide\n"] {
            let manuscript = super::publication_manuscript(&frozen, template);
            assert_eq!(manuscript, expected.as_bytes());
            assert_eq!(
                super::sha256(&manuscript),
                "99dcc8cb9a16b87bc27f4e7ef679abacfbadf0209e58a52445d51e88671c2a56"
            );
        }
    }

    #[tokio::test]
    async fn pinned_file_reads_share_only_valid_bytes_within_one_session() {
        use super::{file, ReadSession, Repository};
        use crate::provisioning::{file_reads::ReadScope, github::GitHub, tests::settings};
        use axum::{extract::Path, routing::get, Json, Router};
        use base64::{engine::general_purpose::STANDARD, Engine};
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let mock = Router::new().route("/repos/{owner}/{repo}/contents/{path}", get(
            move |Path((_, _, path)): Path<(String, String, String)>| {
                let n = count.fetch_add(1, Ordering::SeqCst) + 1;
                async move {
                    let bytes = n.to_string();
                    Json(json!({"type":"file","path":path,"encoding":"base64",
                        "size": if n == 1 {0} else {bytes.len()}, "content":STANDARD.encode(bytes)}))
                }
            }
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut github = GitHub::new(&settings()).unwrap().unwrap();
        github.origin = format!("http://{}/", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, mock).await });
        let reader = ReadSession::new(&github, "fixture".into(), ReadScope::Generate);
        let mut repo: Repository = serde_json::from_value(json!({
            "id":1,"owner":{"id":5,"login":"owner"},"full_name":"owner/example",
            "default_branch":"main","private":false
        }))
        .unwrap();
        let sha = "a".repeat(40);
        assert!(file(&reader, &repo, "README.md", &sha).await.is_err());
        let read = || file(&reader, &repo, "README.md", &sha);
        let (first, second) = tokio::try_join!(read(), read()).unwrap();
        assert_eq!(first, b"2");
        assert_eq!(second, first);
        assert_eq!(read().await.unwrap(), first);

        assert_eq!(file(&reader, &repo, "other", &sha).await.unwrap(), b"3");
        assert_eq!(
            file(&reader, &repo, "README.md", &"b".repeat(40))
                .await
                .unwrap(),
            b"4"
        );
        for expected in ["5", "6"] {
            assert_eq!(
                file(&reader, &repo, "README.md", "main").await.unwrap(),
                expected.as_bytes()
            );
        }
        repo.id = 2;
        assert_eq!(file(&reader, &repo, "README.md", &sha).await.unwrap(), b"7");
        let fresh = ReadSession::new(&github, "other-token".into(), ReadScope::Generate);
        assert_eq!(file(&fresh, &repo, "README.md", &sha).await.unwrap(), b"8");
        assert_eq!(calls.load(Ordering::SeqCst), 8);
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    }

    #[test]
    fn source_review_requires_a_registered_review_capable_checker() {
        for (revision, supported) in [
            (super::CHECKER, false),
            (super::UPDATE_CHECKER, false),
            (super::FORK_CHECKER, false),
            (super::VERIFIED_FORK_CHECKER, false),
            (super::SITE_REVIEW_CHECKER, true),
            (super::RUN_UPSTREAM_CHECKER, true),
            (super::MODULE_CACHE_CHECKER, true),
            (super::ORIGINAL_EVENT_CHECKER, true),
            (super::STAGED_CHECKER, true),
            (super::PUBLICATION_CHECKER, true),
            (super::RELEASE_CACHE_CHECKER, true),
            (super::RECEIPT_INDEX_CHECKER, true),
            (super::INDEX_COVERAGE_CHECKER, true),
            (super::DIAGNOSTICS_CHECKER, true),
            (super::SHARED_IMAGE_CHECKER, true),
            (super::SIX_HOUR_PROOF_CHECKER, true),
            (super::PRE_INPUT_CHECKER, true),
            (super::INPUT_CHECKER, true),
            (super::STAGING_TEMPLATE_CHECKER, true),
            (super::SIGNED_INPUT_CHECKER, true),
            (super::CURRENT_TEMPLATE_CHECKER, true),
            ("unknown", false),
        ] {
            assert_eq!(
                super::supports_site_review(&json!({"harness_revision": revision})),
                supported,
                "{revision}",
            );
        }
        assert!(!super::supports_site_review(&json!({})));
    }

    #[test]
    fn new_topic_accepts_the_current_template_registry() {
        let contract: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/mathesis/template-contract.json"
        ))
        .unwrap();
        let mut registry = contract["registry"].clone();
        let revision = registry["harness_revision"].as_str().unwrap();
        assert_eq!(revision, super::CURRENT_TEMPLATE_CHECKER);
        let previous = super::paper_policy(super::SIGNED_INPUT_CHECKER).unwrap();
        let policy = super::paper_policy(revision).unwrap();
        assert_ne!(previous.proof_digest, policy.proof_digest);
        assert_ne!(previous.publish_digest, policy.publish_digest);
        assert!(super::supports_site_review(&registry));
        assert_eq!(contract["proofSha256"], policy.proof_digest);
        assert_eq!(contract["publishSha256"], policy.publish_digest);
        assert_eq!(contract["receiptUploadStep"], policy.receipt_upload_step);
        assert_eq!(contract["resolveUpstream"], policy.resolve_upstream);
        let bytes = serde_json::to_vec(&registry).unwrap();
        assert_eq!(
            super::workspace_registry(&bytes, super::TEMPLATE, "main").unwrap(),
            registry
        );
        registry["harness_revision"] = json!(previous.checker);
        let bytes = serde_json::to_vec(&registry).unwrap();
        assert_eq!(
            super::workspace_registry(&bytes, super::TEMPLATE, "main").unwrap(),
            registry
        );
        registry["harness_revision"] = json!("a".repeat(40));
        let bytes = serde_json::to_vec(&registry).unwrap();
        assert!(super::workspace_registry(&bytes, super::TEMPLATE, "main").is_err());
    }

    #[test]
    fn a_single_target_can_be_ready_for_either_kind() {
        for kind in ["open-question", "written-result"] {
            let mut registry = json!({
                "primary": "proposition",
                "targets": {"proposition": {"state": "ready", "kind": kind}},
            });
            let (id, target) = ready_target(&registry).unwrap().unwrap();
            assert_eq!(id, "proposition");
            assert_eq!(target["kind"], kind);
            registry["targets"]["proposition"]["state"] = json!("preparing");
            assert!(ready_target(&registry).unwrap().is_none());
        }
    }

    #[test]
    fn target_admission_rejects_missing_and_unknown_kinds() {
        for entry in [
            json!({"state": "ready"}),
            json!({"state": "ready", "kind": "source-conflict"}),
        ] {
            let registry = json!({"targets": {"proposition": entry}});
            assert_eq!(ready_target(&registry).unwrap_err().code, ADMISSION);
        }
    }

    #[test]
    fn registers_sorted_rows_without_rewriting_existing_bytes() {
        let original = br#"{
  "schema_version": 2,
  "status": "active",
  "files": [
    {"path": ".chrono-harness/FILEMAP.json", "owner": "maintenance", "unknown": [1, 2]},
    {"path": "lean/targets.json", "owner": "verification"},
    {"path": "tools/ci/harness_check.py", "owner": "maintenance"}
  ],
  "custom": {"value": 1.00}
}
"#;
        let updated = register_publication(original, false).unwrap().unwrap();
        let parsed: Value = serde_json::from_str(&updated).unwrap();
        let paths: Vec<_> = parsed["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["path"].as_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            vec![
                ".chrono-harness/FILEMAP.json",
                "lean/preparation/portal-publication/README.md",
                "lean/preparation/portal-publication/Target.lean",
                "lean/targets.json",
                "tools/ci/harness_check.py",
            ]
        );
        assert!(updated.contains(r#""unknown": [1, 2]"#));
        assert!(updated.contains(r#""custom": {"value": 1.00}"#));
        assert!(register_publication(updated.as_bytes(), false)
            .unwrap()
            .is_none());
    }

    #[test]
    fn rejects_ambiguous_or_conflicting_registrations() {
        for files in [
            format!(r#"[{{"path":"{PUBLICATION_LEAN}","owner":"other"}}]"#),
            format!("[{0},{0}]", publication_row(PUBLICATION_LEAN)),
            "{}".to_owned(),
        ] {
            let map = format!(r#"{{"schema_version":2,"status":"active","files":{files}}}"#);
            assert!(register_publication(map.as_bytes(), false).is_err());
        }
    }
}
