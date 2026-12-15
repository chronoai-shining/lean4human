//! Generate the application manifest and update patch for a pair of tested images.
use crate::target_policy;
use anyhow::{ensure, Context, Result};
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;

static REPOSITORY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_-]*/[A-Za-z0-9_.-]+$").unwrap());
static REGISTRY_COMPONENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9]+(?:[._-][a-z0-9]+)*$").unwrap());
static ORG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Fa-f0-9]{8}-(?:[A-Fa-f0-9]{4}-){3}[A-Fa-f0-9]{12}$").unwrap()
});

#[derive(Debug, Clone)]
pub struct Target {
    pub repository: String,
    pub project: String,
    pub app: String,
    pub org: String,
    pub image_prefix: String,
    pub prefix: String,
    pub app_path: String,
    pub status_path: String,
}

// verus-boundary 1dbda58313751194bc9fdb2f1428583a8eda60f75f2be8e4aa9bf0ef7ca516cb Hashes the registry or service label using the SHA-256 library and encodes its prefix.
fn hashed_name(name: &str) -> String {
    format!(
        "app-{:.16}",
        format!("{:x}", Sha256::digest(name.as_bytes()))
    )
}

// verus-boundary c2db9351930641903357d3a479086c8216557fcba4989009070e93fb83bc38fa Parses the GHCR and NyxID formats, calls dns_label, app_name and hash_service_prefix, and renders the selected names and paths.
pub fn deployment_target(repository: &str, project: &str, app: &str, org: &str) -> Result<Target> {
    ensure!(
        target_policy::dns_label(project.as_bytes()),
        "project must be a lowercase DNS label of 1 to 40 characters"
    );
    ensure!(
        target_policy::app_name(app, target_policy::dns_label(app.as_bytes())),
        "app must be a valid, unreserved app name"
    );
    ensure!(
        org.is_empty() || ORG.is_match(org),
        "org_id must be a NyxID organization UUID"
    );
    ensure!(
        REPOSITORY.is_match(repository),
        "repository must use the GitHub owner/repo format"
    );
    let normalized = repository.to_ascii_lowercase();
    let (owner, repo) = normalized
        .split_once('/')
        .context("missing repository owner")?;
    ensure!(
        REGISTRY_COMPONENT.is_match(owner),
        "Invalid GHCR owner name"
    );
    let package = if REGISTRY_COMPONENT.is_match(repo) {
        repo.to_owned()
    } else {
        hashed_name(repo)
    };
    let prefix = if target_policy::hash_service_prefix(app.len(), app.starts_with("tenant-")) {
        hashed_name(app)
    } else {
        app.to_owned()
    };
    let base = format!("api/v1/projects/{project}/apps/{app}");
    let scope = if org.is_empty() {
        String::new()
    } else {
        format!("?org_id={org}")
    };
    Ok(Target {
        repository: repository.into(),
        project: project.into(),
        app: app.into(),
        org: org.into(),
        image_prefix: format!("ghcr.io/{owner}/{package}"),
        prefix,
        app_path: format!("{base}{scope}"),
        status_path: format!("{base}/status{scope}"),
    })
}

// verus-boundary 5fea456db36a30c2595cf38f26cf18e64ffc5a9147a4ce86ac93e830ebfe2e82 Reads the deployment workflow environment and passes it to deployment_target.
pub fn target_from_environment() -> Result<Target> {
    deployment_target(
        &env::var("GITHUB_REPOSITORY")?,
        &env::var("CD_PROJECT")?,
        &env::var("CD_APP")?,
        &env::var("CD_ORG").unwrap_or_default(),
    )
}

// verus-boundary aab501ffdc3416fe85fce3cad82eac1b4efbbe5fc3014f9db51d8079c35b8de5 Serializes the managed service image and the API organization into chrono-cd JSON.
pub fn service_update(target: &Target, kind: &str, image: &str) -> Value {
    let mut service =
        json!({"image":image, "replicas":target_policy::initial_replicas(kind == "web")});
    if kind == "api" && !target.org.is_empty() {
        service["env"] = json!({"NYXID_ORG_ID":target.org});
    }
    if kind == "api" {
        // The platform injects the standard OTEL_* exporter settings into this service.
        service["otlp"] = json!({});
    }
    service
}

// verus-boundary 0f8673288b33c9d6be5d28399bd035e6a9effafdd9642909936a601d84565055 Encodes the two chrono-cd manifests from service_update and the digests checked by sha256_hex.
pub fn image_specs(target: &Target, digests: &Value) -> Result<(Value, Value)> {
    let mut create = json!({"addons":{"mongodb":{}}, "services":{}});
    let mut update = json!({"services":{}});
    if !target.org.is_empty() {
        create["target_org_id"] = json!(target.org);
    }
    for (kind, route, health) in [("web", "/", "/healthz"), ("api", "/api", "/api/healthz")] {
        let digest = digests[kind].as_str().unwrap_or_default();
        ensure!(
            digest
                .strip_prefix("sha256:")
                .is_some_and(|hex| target_policy::sha256_hex(hex.as_bytes())),
            "{kind} requires a valid image digest"
        );
        let name = format!("{}-{kind}", target.prefix);
        let image = format!("{}-{kind}@{digest}", target.image_prefix);
        let mut service = service_update(target, kind, &image);
        let mut patch = json!({"image":image});
        if let Some(env) = service.get("env") {
            patch["env"] = env.clone();
        }
        if let Some(otlp) = service.get("otlp") {
            patch["otlp"] = otlp.clone();
        }
        service["port"] = json!(8080);
        service["routes"] = json!([route]);
        service["health_path"] = json!(health);
        if kind == "api" {
            service["env"]["MONGODB_MAX_POOL_SIZE"] = json!("8");
            service["addon_env"] =
                json!({"mongodb":{"uri":"MONGODB_URI","database":"MONGODB_DATABASE"}});
        }
        create["services"][&name] = service;
        update["services"][&name] = patch;
    }
    Ok((create, update))
}

// verus-boundary 9e1903587e467f81972bb4bc4e6a41ab2a908df13323488c06f2e29f86f62f81 Reads image references from JSON and checks structural equality against the authoritative output of image_specs.
pub fn manifest_digests(target: &Target, manifest: &Value) -> Result<Value> {
    let mut digests = json!({});
    for kind in ["web", "api"] {
        let name = format!("{}-{kind}", target.prefix);
        if let Some((_, digest)) = manifest["services"][name]["image"]
            .as_str()
            .and_then(|image| image.split_once('@'))
        {
            digests[kind] = json!(digest);
        }
    }
    let (expected, _) = image_specs(target, &digests)?;
    ensure!(
        manifest == &expected,
        "The build manifest does not match the target repository, app or organization"
    );
    Ok(digests)
}

// verus-boundary ee7ab8a14a6a0c4bc5127bd8b6e49d94f45155e60f05a5c6b7d6529b6db306f5 Appends a GitHub Actions output or summary to its workflow-provided file.
fn append(path: impl AsRef<Path>, value: &str) -> Result<()> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(value.as_bytes())?;
    Ok(())
}

// verus-boundary fe715bd45527684f84b1a6b613a8bba9b73a797434e35dee21e6138ed89d57de Reads the Actions command, digests and environment and writes the rendered manifests and summary.
pub fn run(args: &[String]) -> Result<()> {
    let target = target_from_environment()?;
    match args {
        [cmd] if cmd == "prepare" => {
            return append(
                env::var("GITHUB_OUTPUT")?,
                &format!("prefix={}\n", target.image_prefix),
            );
        }
        [cmd] if cmd == "manifest" => {}
        _ => anyhow::bail!("usage: release prepare|manifest"),
    }
    let digests = json!({"web":env::var("WEB_DIGEST")?, "api":env::var("API_DIGEST")?});
    let (create, update) = image_specs(&target, &digests)?;
    let dir = Path::new(&env::var("RUNNER_TEMP")?).join("chrono-cd");
    fs::create_dir_all(&dir)?;
    for (name, value) in [("app.json", create), ("images.patch.json", update)] {
        fs::write(
            dir.join(name),
            format!("{}\n", serde_json::to_string_pretty(&value)?),
        )?;
    }
    let summary = env::var("GITHUB_STEP_SUMMARY")?;
    let Target {
        project,
        app,
        app_path,
        status_path,
        repository,
        ..
    } = &target;
    if !env::var("DEPLOY_ENVIRONMENT")
        .unwrap_or_default()
        .is_empty()
    {
        return append(summary, &format!("\nGenerated the image manifests for {project} / {app}. See the deploy job in this run for the result.\n"));
    }
    let id = env::var("GITHUB_RUN_ID")?;
    let attempt = env::var("GITHUB_RUN_ATTEMPT")?;
    let local = format!("chrono-cd-{id}-{attempt}");
    append(
        summary,
        &format!(
            r#"## Deploy to {project} / {app}

Sign in to NyxID locally and download the manifests for this build.

```sh
nyxid login
gh run download {id} --repo {repository} --name chrono-cd-{attempt} --dir {local}
```

Create the app

```sh
nyxid proxy request chrono-cd '{app_path}' --method PUT --header 'If-Match:0' --data @{local}/app.json --output json
```

Update both images and preserve the capacity settings

```sh
nyxid proxy request chrono-cd '{app_path}' --method PATCH --data @{local}/images.patch.json --output json
```

Check the cluster status. The create or update response contains the app address in the `url` field.

```sh
nyxid proxy request chrono-cd '{status_path}' --output json
```
"#
        ),
    )
}
