//! Admit the managed engineering update from the official prover template.
use super::{
    bounded, graphql, json, policy, provider_response, sha, ProofAccess, Verification, MAIN_REF,
    MAX_JSON, PROOF_WORKFLOW, PUBLISH_WORKFLOW, SOURCE,
};
use crate::provisioning::TARGET_LEAN;
use reqwest::{Method, StatusCode};
use serde_json::Value;
use std::collections::{btree_map::Entry as CacheEntry, BTreeMap, BTreeSet};

const INVALID: &str = "invalid_managed_template_update";
const OFFICIAL_REQUEST_LIMIT: u8 = 24;
const OFFICIAL_REQUEST_LIMIT_EXCEEDED: &str = "managed_template_source_request_limit_exceeded";
const MANIFEST: &str = "template-manifest.json";
pub(super) const SIX_HOUR_TEMPLATE: &str = "6207b30837c04b8cf1555313618c19a2f1a37f23";
const WORKFLOW_VERIFIER: &str = "lean/engineering/paper_workflows.py";
pub(super) const FILEMAP: &str = ".chrono-harness/FILEMAP.json";
const VIZ_HUB_TEST: &str = "tools/tests/viz_server_hub.mjs";
pub(super) const MANAGED: &[&str] = &[
    MANIFEST,
    "template.toml",
    "docs/CHANGELOG.md",
    ".github/workflows/ci.yml",
    "tools/ci/plan.py",
    "tools/tests/test_ci_transport.py",
    ".chrono-harness/config-linux-x86_64.json",
    ".chrono-harness/config-macos-aarch64.json",
    ".chrono-harness/judges-linux-x86_64.json",
    ".chrono-harness/judges-macos-aarch64.json",
    ".config/mise/conf.d/chrono-harness.toml",
    ".github/actions/harness-tools/action.yml",
];
// Managed paths in the Books v2.0.8 publication release. The official Prover
// snapshots must still identify every blob and any Prover-specific overlay.
const PUBLICATION_MANAGED: &[&str] = &[
    MANIFEST,
    "template.toml",
    "docs/CHANGELOG.md",
    ".github/workflows/ci.yml",
    FILEMAP,
    ".chrono-harness/USAGE.md",
    ".chrono-harness/config-linux-x86_64.json",
    ".chrono-harness/config-macos-aarch64.json",
    ".chrono-harness/judges-linux-x86_64.json",
    ".chrono-harness/judges-macos-aarch64.json",
    ".chrono-harness/verification/publication_boundary.rs",
    ".config/mise/conf.d/chrono-harness.toml",
    "tools/ci/harness_accept.py",
    "tools/node/viz-server.mjs",
    "tools/tests/test_harness.py",
    "tools/tests/test_template.py",
    "tools/tests/test_verification.py",
    VIZ_HUB_TEST,
];

// verus-boundary 7e83a298923033c01c2f6f5da6b33799fa446e7170319c5a3add6ddd7203b9a9 Reads GitHub first-parent pages and immutable Git objects within spend_official_request, then verifies the selected delta.
pub(super) async fn resolve(
    access: &ProofAccess<'_>,
    checker: policy::Checker,
    base: &Value,
    head: &Value,
    filemaps: Option<(&[u8], &[u8])>,
) -> Verification<String> {
    let (before, after) = (entries(base)?, entries(head)?);
    let (old_manifest, new_manifest) = (manifest_oid(&before)?, manifest_oid(&after)?);
    let publication = matches!(checker, policy::Checker::Publication);

    // The manifest is only an index. Prover overlays can change without
    // changing it. Publication checks each side against one official tree.
    let fields = r#"oid tree{oid} file(path:"template-manifest.json"){object{__typename oid}}"#;
    let mut page = "oid".to_owned();
    const PAGE_DEPTH: usize = 8;
    for _ in 0..PAGE_DEPTH {
        page = format!("{fields} parents(first:1){{nodes{{{page}}}}}");
    }
    let (owner, repo) = SOURCE
        .split_once('/')
        .expect("registered template repository");
    let query = format!(
        r#"query($rev:String!){{repository(owner:"{owner}",name:"{repo}"){{object(expression:$rev){{... on Commit{{{page}}}}}}}}}"#
    );
    let prefix = format!("repos/{SOURCE}");
    let mut revision = MAIN_REF.to_owned();
    let mut seen = BTreeSet::new();
    let mut release: Option<(String, String)> = None;
    let mut trees = BTreeMap::new();
    let mut blobs = BTreeMap::new();
    let mut remaining = OFFICIAL_REQUEST_LIMIT;
    loop {
        remaining =
            policy::spend_official_request(remaining).ok_or(OFFICIAL_REQUEST_LIMIT_EXCEEDED)?;
        let request = access.request(Method::POST, "graphql").json(&json!({
            "query":query, "variables":{"rev":revision}
        }));
        let response: Value = graphql(
            request,
            "managedTemplateRevisions",
            |body: &Value| {
                body.get("errors")
                    .map(|errors| errors.as_array().map_or(&[][..], Vec::as_slice))
            },
            INVALID,
        )
        .await?;
        let mut commit = &response["data"]["repository"]["object"];
        if revision != MAIN_REF && commit["oid"] != revision {
            return Err(INVALID);
        }
        for _ in 0..PAGE_DEPTH {
            let parents = commit.get("parents").ok_or(INVALID)?;
            let oid = commit["oid"].as_str().filter(|s| sha(s)).ok_or(INVALID)?;
            if !seen.insert(oid.to_owned()) {
                return Err(INVALID);
            }
            let manifest = match &commit["file"] {
                Value::Null if commit.get("file").is_some() => None,
                file if file["object"]["__typename"] == "Blob" => Some(
                    file["object"]["oid"]
                        .as_str()
                        .filter(|s| sha(s))
                        .ok_or(INVALID)?,
                ),
                _ => return Err(INVALID),
            };
            let check_head = release.is_none() && manifest == Some(new_manifest);
            let check_base = manifest == Some(old_manifest);
            if !publication && check_base && release.is_none() && !check_head {
                return Err(INVALID);
            }
            if check_head || (check_base && release.is_some()) {
                let tree_id = commit["tree"]["oid"]
                    .as_str()
                    .filter(|s| sha(s))
                    .ok_or(INVALID)?;
                let tree = match trees.entry(tree_id.to_owned()) {
                    CacheEntry::Occupied(cached) => cached.into_mut(),
                    CacheEntry::Vacant(slot) => {
                        remaining = policy::spend_official_request(remaining)
                            .ok_or(OFFICIAL_REQUEST_LIMIT_EXCEEDED)?;
                        let tree: Value = json(access.request(
                            Method::GET,
                            &format!("{prefix}/git/trees/{tree_id}?recursive=1"),
                        ))
                        .await?;
                        if tree["sha"] != tree_id {
                            return Err(INVALID);
                        }
                        slot.insert(tree)
                    }
                };
                let official = entries(tree)?;
                if manifest_oid(&official)? != manifest.ok_or(INVALID)? {
                    return Err(INVALID);
                }
                let filemap = if let Some(entry) = official
                    .get(FILEMAP)
                    .filter(|entry| publication && regular_file(entry))
                {
                    let blob = match blobs.entry(entry.oid.to_owned()) {
                        CacheEntry::Occupied(cached) => cached.into_mut(),
                        CacheEntry::Vacant(slot) => {
                            remaining = policy::spend_official_request(remaining)
                                .ok_or(OFFICIAL_REQUEST_LIMIT_EXCEEDED)?;
                            let response = provider_response(
                                access.raw(&format!("{prefix}/git/blobs/{}", entry.oid)),
                                StatusCode::OK,
                                INVALID,
                            )
                            .await?;
                            slot.insert(bounded(response, MAX_JSON).await?)
                        }
                    };
                    Some(blob.as_slice())
                } else {
                    None
                };
                // OriginalEvent uses the manifest-identified delta, including its
                // existing allowance for untouched local overrides. Verify still
                // binds any verifier repair to both workflows on the release tree.
                let matches = |installed, filemap| {
                    !publication || publication_snapshot_matches(installed, &official, filemap)
                };
                if check_head && matches(&after, filemap.zip(filemaps.map(|(_, new)| new))) {
                    release = Some((oid.to_owned(), tree_id.to_owned()));
                }
                if let Some((release_oid, release_tree_id)) = &release {
                    if check_base && matches(&before, filemap.zip(filemaps.map(|(old, _)| old))) {
                        let release_tree = trees.get(release_tree_id).ok_or(INVALID)?;
                        verify(
                            checker,
                            base,
                            head,
                            &trees[tree_id],
                            release_tree,
                            publication,
                        )?;
                        return Ok(release_oid.to_owned());
                    }
                }
            }
            let [parent] = parents["nodes"].as_array().ok_or(INVALID)?.as_slice() else {
                return Err(INVALID);
            };
            commit = parent;
        }
        if commit.get("parents").is_some() {
            return Err(INVALID);
        }
        let next = commit["oid"].as_str().filter(|s| sha(s)).ok_or(INVALID)?;
        if seen.contains(next) {
            return Err(INVALID);
        }
        revision = next.to_owned();
    }
}

// verus-boundary 5686e27405c05732e5acac62a6f631f5b286f7695b630564259a9a74ae1725d8 Parses both managed JSON manifests and passes each normalized file change to manifest_entry.
pub(super) fn manifest_delta(
    original: &[u8],
    candidate: &[u8],
    publication: bool,
) -> Verification<(String, String)> {
    let fields = |bytes: &[u8]| -> Verification<Value> {
        let document: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        if document["schema"] != "trureturing-books.template-manifest.v1"
            || document["template"] != "trureturing-books-template"
            || !document["files"].is_object()
        {
            return Err(INVALID);
        }
        Ok(document)
    };
    let before = fields(original)?;
    let after = fields(candidate)?;
    let old = before["files"].as_object().ok_or(INVALID)?;
    let new = after["files"].as_object().ok_or(INVALID)?;
    let managed = if publication {
        PUBLICATION_MANAGED
    } else {
        MANAGED
    };
    if old.keys().chain(new.keys()).any(|path| {
        !policy::manifest_entry(
            old.get(path) == new.get(path),
            managed.contains(&path.as_str()),
        )
    }) {
        return Err(INVALID);
    }
    let version = |v: &Value| {
        v["version"]
            .as_str()
            .filter(|version| !version.is_empty())
            .map(str::to_owned)
            .ok_or(INVALID)
    };
    Ok((version(&before)?, version(&after)?))
}

// verus-boundary 7e72466faba3bac9136e41fc7d1c63a91f2ca6aa2ad9d6d1feb5e3347f000b88 Splits the actual template.toml section into preserved byte spans and applies version_line to each version assignment.
pub(super) fn version_edit(
    original: &[u8],
    candidate: &[u8],
    before: &str,
    after: &str,
) -> Verification<()> {
    if before == after {
        return if original == candidate {
            Ok(())
        } else {
            Err(INVALID)
        };
    }
    // The managed release file has a single version assignment in [template].
    // Keep every other setting, managed path and comment byte-for-byte.
    let text = std::str::from_utf8(original).map_err(|_| INVALID)?;
    let (prefix, template) = text.split_once("[template]\n").ok_or(INVALID)?;
    let old = format!("version = \"{before}\"");
    let new = format!("version = \"{after}\"");
    let mut changed = false;
    let mut section = true;
    let mut expected = format!("{prefix}[template]\n");
    for line in template.split_inclusive('\n') {
        let content = line.trim_end_matches('\n');
        if content.starts_with('[') {
            section = false;
        }
        match policy::version_line(section, content == old, changed) {
            policy::VersionLine::Duplicate => return Err(INVALID),
            policy::VersionLine::Replace => {
                changed = true;
                expected.push_str(&new);
                expected.push_str(&line[content.len()..]);
            }
            policy::VersionLine::Preserve => expected.push_str(line),
        }
    }
    if changed && expected.as_bytes() == candidate {
        Ok(())
    } else {
        Err(INVALID)
    }
}

#[derive(PartialEq, Eq)]
struct Entry<'a> {
    kind: &'a str,
    mode: &'a str,
    oid: &'a str,
}

type Entries<'a> = BTreeMap<&'a str, Entry<'a>>;

// verus-boundary 51075b881e5bd3b3de2c369acc107ef146ba97d7ea6d958c1cbaa82bf8c20e64 Resolves the configured template repository and its current main before reading only immutable Git trees and blobs.
pub(super) async fn latest(
    access: &ProofAccess<'_>,
    slug: &str,
    base: &str,
    head: &str,
    requested: &str,
) -> Verification<&'static str> {
    let pin = access
        .official_template()
        .await
        .map_err(|_| "topic_workflow_unavailable")?;
    if requested != pin.commit_sha || !sha(requested) {
        return Err("official_template_revision_changed");
    }
    let source = format!("repositories/{}", pin.id);
    let topic = format!("repos/{slug}");
    let tree = |prefix: &str, rev: &str| {
        json::<Value>(access.request(
            Method::GET,
            &format!("{prefix}/git/trees/{rev}?recursive=1"),
        ))
    };
    let (before, after, official) = tokio::try_join!(
        tree(&topic, base),
        tree(&topic, head),
        tree(&source, &pin.tree_sha)
    )?;
    if official["sha"] != pin.tree_sha {
        return Err(INVALID);
    }
    latest_tree(&before, &after, &official)?;
    let (registry, original, candidate, proof, publish, filemap, mapped) = tokio::try_join!(
        super::raw_file(access, &source, super::TARGET_REGISTRY, requested),
        super::raw_file(access, &topic, super::TARGET_REGISTRY, base),
        super::raw_file(access, &topic, super::TARGET_REGISTRY, head),
        super::raw_file(access, &source, PROOF_WORKFLOW, requested),
        super::raw_file(access, &source, PUBLISH_WORKFLOW, requested),
        super::raw_file(access, &source, FILEMAP, requested),
        super::raw_file(access, &topic, FILEMAP, head),
    )?;
    let next = latest_registry(slug, &registry, &original, &candidate, &filemap, &mapped)?;
    let policy = super::paper_policy(next).ok_or(INVALID)?;
    if super::hash(&proof) != policy.proof_digest || super::hash(&publish) != policy.publish_digest
    {
        return Err(INVALID);
    }
    Ok(next)
}

// verus-boundary d1d8718f22fac6f1fc1767f8598a48b8d17bbd71acf0504ffc7450622c5d200c Compares Git objects and modes for every path in the three complete trees. Only the registry and projected FILEMAP are decoded separately.
pub(super) fn latest_tree(base: &Value, candidate: &Value, release: &Value) -> Verification<()> {
    let (before, after, official) = (entries(base)?, entries(candidate)?, entries(release)?);
    let owns = |path: &str| {
        matches!(
            path,
            "README.md"
                | "PROJECT.md"
                | "site.toml"
                | "LICENSE"
                | "problem.json"
                | ".chrono-harness/template-answers.yml"
                | "lean/engineering/.chrono-harness/template-answers.yml"
        ) || [
            "lean/targets/",
            "lean/proofs/",
            "lean/preparation/",
            "lean/environment/",
        ]
        .iter()
        .any(|folder| path.starts_with(folder))
    };
    for path in [
        PROOF_WORKFLOW,
        PUBLISH_WORKFLOW,
        super::TARGET_REGISTRY,
        FILEMAP,
    ] {
        if ![&before, &after, &official]
            .iter()
            .all(|tree| tree.get(path).is_some_and(regular_file))
        {
            return Err(INVALID);
        }
    }
    // Only leaf objects are compared. Git tree OIDs change with their children.
    let mut changed = false;
    for &path in before.keys().chain(official.keys()).chain(after.keys()) {
        let leaf = |entry: &&Entry<'_>| entry.kind != "tree";
        let old = before.get(path).filter(leaf);
        let new = after.get(path).filter(leaf);
        let source = official.get(path).filter(leaf);
        if !policy::official_file(
            matches!(path, super::TARGET_REGISTRY | FILEMAP),
            owns(path),
            source.is_some(),
            new == old,
            new == source,
        ) {
            return Err(INVALID);
        }
        changed |= new != old;
    }
    if !changed {
        return Err(INVALID);
    }
    Ok(())
}

// verus-boundary 49414a1824ed922727e1a01a1ef2e60d25e949d2bcd4a70735298ca0d458b87a Decodes the official and topic registries and projects the official FILEMAP reservations onto the admitted target ID.
pub(super) fn latest_registry(
    slug: &str,
    registry: &[u8],
    original: &[u8],
    candidate: &[u8],
    filemap: &[u8],
    mapped: &[u8],
) -> Verification<&'static str> {
    let mut expected: Value = serde_json::from_slice(original).map_err(|_| INVALID)?;
    let installed: Value = serde_json::from_slice(candidate).map_err(|_| INVALID)?;
    let official: Value = serde_json::from_slice(registry).map_err(|_| INVALID)?;
    let next = official["harness_revision"]
        .as_str()
        .and_then(super::paper_policy)
        .ok_or(INVALID)?;
    if official["schema"] != "mathesis.paper-targets.v1"
        || official["branch"] != "main"
        || official["repository"] != SOURCE
        || official["targets"] != json!({})
        || official["allow_solution_updates"] != true
        || official["auto_merge"] != false
        || expected["repository"] != slug
        || expected["branch"] != "main"
        || expected["schema"] != official["schema"]
        || expected["environment"] != official["environment"]
        || expected["harness_revision"]
            .as_str()
            .and_then(super::paper_policy)
            .is_none()
    {
        return Err(INVALID);
    }
    expected["harness_revision"] = json!(next.checker);
    expected["allow_solution_updates"] = json!(true);
    if installed != expected {
        return Err(INVALID);
    }
    let targets = expected["targets"]
        .as_object()
        .filter(|targets| targets.len() == 1)
        .ok_or(INVALID)?;
    let id = targets.keys().next().ok_or(INVALID)?;
    if id.is_empty()
        || !id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-'))
    {
        return Err(INVALID);
    }
    let mut expected_map = std::str::from_utf8(filemap)
        .map_err(|_| INVALID)?
        .to_owned();
    for group in ["preparation", "targets", "proofs"] {
        expected_map = expected_map.replace(
            &format!("lean/{group}/proposition/"),
            &format!("lean/{group}/{id}/"),
        );
    }
    if expected_map.as_bytes() != mapped {
        return Err(INVALID);
    }
    Ok(next.checker)
}

// verus-boundary e0826be2735a361d28b10534382dad326aa20d2526f54c51e6eb96037ffdd3d9 Renders the official FILEMAP bytes with the same canonical publication rows as provisioning.
pub(super) fn publication_filemap(official: &[u8], installed: &[u8]) -> bool {
    crate::provisioning::register_publication(official, true)
        .map(|rendered| rendered.as_ref().map_or(official, |text| text.as_bytes()) == installed)
        .unwrap_or(false)
}

// verus-boundary cfe1e55b8aaff36f2cccba7fe7b9d77e7876a0e3d41403d400c9dfdd0646b090 Decodes GitHub tree JSON into a BTreeMap, validating blob OIDs and rejecting duplicate paths or truncated trees.
fn entries(tree: &Value) -> Verification<Entries<'_>> {
    if tree["truncated"] != false {
        return Err(INVALID);
    }
    let mut result = BTreeMap::new();
    for entry in tree["tree"].as_array().ok_or(INVALID)? {
        let path = entry["path"].as_str().ok_or(INVALID)?;
        let kind = entry["type"].as_str().ok_or(INVALID)?;
        let mode = entry["mode"].as_str().ok_or(INVALID)?;
        let oid = entry["sha"].as_str().filter(|s| sha(s)).ok_or(INVALID)?;
        if result.insert(path, Entry { kind, mode, oid }).is_some() {
            return Err(INVALID);
        }
    }
    Ok(result)
}

// verus-boundary 9ed8228160c60fab9ae7f503d3f410a8da402e0b798efc55af7b385f03e111f2 Normalizes the manifest entry from a validated Git tree.
fn manifest_oid<'a>(tree: &Entries<'a>) -> Verification<&'a str> {
    tree.get(MANIFEST)
        .filter(|entry| regular_file(entry))
        .map(|entry| entry.oid)
        .ok_or(INVALID)
}

// verus-boundary 7791514cebbcf9907de70aa82ebc3554e4dd14532953faa9999351ebe7f52977 Decodes the Git tree entry type and mode for a non-executable file.
fn regular_file(entry: &Entry<'_>) -> bool {
    entry.kind == "blob" && entry.mode == "100644"
}

// verus-boundary 1d10fc327f5140477f1edb19d6dd05bb75d8434b312f4e77a8acd4e27bfff4a1 Compares the Publication managed Git entries and projected FILEMAP against a single official tree.
fn publication_snapshot_matches(
    installed: &Entries<'_>,
    official: &Entries<'_>,
    filemap: Option<(&[u8], &[u8])>,
) -> bool {
    let filemap_ok = filemap.is_some_and(|(source, topic)| {
        installed.get(FILEMAP).is_some_and(regular_file) && publication_filemap(source, topic)
    });
    let paths_match = PUBLICATION_MANAGED
        .iter()
        .copied()
        .filter(|path| *path != FILEMAP)
        .all(|path| {
            installed.get(path) == official.get(path)
                && official.get(path).is_none_or(|entry| {
                    entry.kind == "blob" && matches!(entry.mode, "100644" | "100755")
                })
        });
    policy::managed_snapshot(paths_match, filemap_ok)
}

// verus-boundary 3fb4bf8dc069895308397a985a6d3c854249d177f3a69246367d67ae638fc0a3 Compares both installed workflows and changed Git entries to the official tree and passes mode, source and completeness facts to managed_file and managed_release.
pub(super) fn verify(
    checker: policy::Checker,
    topic_base: &Value,
    candidate: &Value,
    template_base: &Value,
    template_release: &Value,
    filemap_matches: bool,
) -> Verification<()> {
    if !policy::managed_template_checker(checker) {
        return Err(INVALID);
    }
    let publication = matches!(checker, policy::Checker::Publication);
    let managed = match checker {
        policy::Checker::Publication => PUBLICATION_MANAGED,
        // SixHourProof installs the verifier accompanying the two pinned workflows.
        policy::Checker::SixHourProof => &[],
        _ => MANAGED,
    };
    let base = entries(topic_base)?;
    let head = entries(candidate)?;
    let before = entries(template_base)?;
    let release = entries(template_release)?;
    let projected_filemap_matches = filemap_matches
        && base
            .get(TARGET_LEAN)
            .is_some_and(|entry| entry.kind == "blob" && entry.mode == "100644");

    // Compare the complete trees so the compare endpoint's file limit cannot
    // hide a mixed contribution. The Publication release adds one registered test.
    let mut changed = false;
    for (path, added) in &head {
        if !base.contains_key(path) {
            if !policy::managed_file_addition(
                publication,
                *path == VIZ_HUB_TEST,
                !before.contains_key(path),
                added.kind == "blob" && added.mode == "100644",
                release.get(path) == Some(added),
            ) {
                return Err(INVALID);
            }
            changed = true;
        }
    }
    for (path, original) in &base {
        let updated = head.get(path).ok_or(INVALID)?;
        if original == updated {
            continue;
        }
        if original.kind == "tree" && updated.kind == "tree" && original.mode == updated.mode {
            continue;
        }
        // Topics upgraded to the new fork workflow can still carry its previous
        // verifier. Bind its replacement to the release and both installed workflows.
        let verifier = !publication && *path == WORKFLOW_VERIFIER;
        let projected_filemap = publication && *path == FILEMAP;
        let source_matches = if verifier {
            [PROOF_WORKFLOW, PUBLISH_WORKFLOW].iter().all(|workflow| {
                head.get(workflow).is_some_and(|entry| {
                    entry.kind == "blob"
                        && entry.mode == "100644"
                        && release.get(workflow) == Some(entry)
                })
            }) && updated.mode == "100644"
        } else if projected_filemap {
            projected_filemap_matches
                && [before.get(path), release.get(path)]
                    .into_iter()
                    .all(|entry| {
                        entry.is_some_and(|entry| entry.kind == "blob" && entry.mode == "100644")
                    })
                && updated.mode == "100644"
        } else {
            managed.contains(path) && before.get(path) == Some(original)
        };
        if !policy::managed_file(
            source_matches,
            original.kind == "blob",
            updated.kind == "blob",
            original.mode == updated.mode,
            matches!(updated.mode, "100644" | "100755"),
            if projected_filemap {
                projected_filemap_matches
            } else {
                release.get(path) == Some(updated)
            },
        ) {
            return Err(INVALID);
        }
        changed = true;
    }
    // A partially applied template release would register CI files the topic does not run.
    if !policy::managed_release(
        changed,
        managed.iter().all(|path| {
            before.get(path) == release.get(path)
                || if publication && *path == FILEMAP {
                    projected_filemap_matches && base.get(path) != head.get(path)
                } else {
                    release.contains_key(path) && head.get(path) == release.get(path)
                }
        }),
    ) {
        return Err(INVALID);
    }
    Ok(())
}
