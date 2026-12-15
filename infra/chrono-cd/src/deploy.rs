use crate::policy;
use crate::release::{deployment_target, manifest_digests, service_update, Target};
use crate::rollout_policy as rollout;
use anyhow::{anyhow, bail, ensure, Context, Result};
use reqwest::blocking::{Client, Request};
use reqwest::header::{ACCEPT, CONTENT_TYPE, IF_MATCH};
use reqwest::{Method, Url};
use serde_json::{json, Map, Value};
use std::env;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

const PROXY: &str = "https://api.nyxid.ai/api/v1/proxy/s/chrono-cd/";
pub const LEGACY_DIGESTS: [&str; 3] = [
    // Production run 48836292866, verified at generation 136.
    "sha256:e6f47bcd37f7f47a2015a9f5fd9733597992fc44ec1e356b1397441114e84321",
    "sha256:1e7f1a55b24d516c7934168e53b5f06265a54ed39121475f799ba26c626e3083",
    "sha256:241859d7792e816bce6b65273bc3c010c089b6227a20a1894ec0e48c2d5eec60",
];
pub const BRIDGE_DIGEST: &str =
    "sha256:660de5ea671176f9fcbd5ee49f2db47b08774f752e940e5682beecc8edc54cda";

#[derive(Debug)]
pub struct Pending {
    generation: i64,
    bridge: bool,
}

impl fmt::Display for Pending {
    // verus-boundary 368bc2e498d0cad1629c3aa6fcea2ea0279b884bc3827e8b14b213ec1fdd43c5 Writes the generation and recovery command to the caller-provided formatter.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.bridge {
            write!(f, "Migration pending at generation {}. Wait for all previous API pods to exit. Keep the original artifact and resume migration after completion.", self.generation)
        } else {
            write!(f, "Deployment pending at generation {}. After a completion signal verify the original app.json with CD_VERIFY_GENERATION={} lean4human-infra deploy app.json", self.generation,self.generation)
        }
    }
}
impl std::error::Error for Pending {}

/// All operations that talk to the cluster, registry, or clock.
pub trait DeployIo {
    fn send(&mut self, request: Request) -> Result<(u16, Vec<u8>)>;
    fn skopeo(&mut self, args: &[&str]) -> Result<Vec<u8>>;
    fn wait(&mut self, duration: Duration);
    fn report(&mut self, message: &str);
}

struct Live(Client);

impl DeployIo for Live {
    // verus-boundary c1c0b9d4d29549ded29b9edb471903a449c1e4455d89c7ef487edceed8dc33e5 Executes the supplied HTTP request and collects its response body and status.
    fn send(&mut self, request: Request) -> Result<(u16, Vec<u8>)> {
        let response = self.0.execute(request)?;
        Ok((response.status().as_u16(), response.bytes()?.to_vec()))
    }
    // verus-boundary fb22410fb1e388a1175c051ef59d4d95a98ad1a72150b07a25e0cb714ba8ecc1 Runs the registry inspection command with its requested deadline and returns stdout or the child exit status.
    fn skopeo(&mut self, args: &[&str]) -> Result<Vec<u8>> {
        let output = Command::new("skopeo")
            .args(args)
            .stderr(Stdio::null())
            .output()
            .context("inspect registry image with skopeo")?;
        ensure!(
            output.status.success(),
            "skopeo inspect failed ({})",
            output.status
        );
        Ok(output.stdout)
    }
    // verus-boundary 01749854e6ab3cf89ea110a75cfb813e05eefaf59f241929f55d634f934ddff4 Uses the system clock to wait for the requested observation or expiration interval.
    fn wait(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
    // verus-boundary 26537f59ff62d8e97a07db8b76478c4cbea715f9b9b1231e27bce410a95deab5 Writes an observation to the deployment job log.
    fn report(&mut self, message: &str) {
        println!("{message}");
    }
}

// verus-boundary 36f91b5fcbb44d4ea7f9c611720a523e38a1356bfbf9522555f19e1e2dd8ec85 Decodes a JSON number and applies safe_integer to the chrono-cd wire value.
fn integer(value: &Value) -> i64 {
    rollout::safe_integer(value.as_i64().unwrap_or(-1))
}

// verus-boundary dd12f02f5ce10e6610d20e926f2d6818479a141991e79eb1101b7d6ab13fa0f0 Extracts chrono-cd identity fields for the verified identity predicate.
pub fn app_identity(view: &Value, target: &Target) -> bool {
    let owner = view["owner"].as_str();
    let organization = !target.org.is_empty();
    policy::identity(
        view["name"] == target.app,
        view["project"] == target.project,
        view["owner_type"] == if organization { "org" } else { "person" },
        owner.is_some_and(|v| !v.is_empty()),
        organization,
        owner == Some(&target.org),
        integer(&view["generation"]),
    )
}

// verus-boundary 8872001dd4658379df1563c12534430783bf86a5c72f504f7094389cb995e435 Converts the verified app_identity result into the deployment error reported to the operator.
fn check_identity(view: &Value, target: &Target) -> Result<()> {
    ensure!(
        app_identity(view, target),
        "chrono-cd returned an unexpected app identity or generation"
    );
    Ok(())
}

// verus-boundary 4850c1b793296c18fb9d8974871d883521849ad396c26176ae2573c1993dfb14 Reads the organization bindings from the live and desired service documents and applies publisher_conflict and organization_matches.
fn org_matches(live: &Value, desired: &Value) -> Result<bool> {
    let requested = desired.get("env").and_then(|v| v.get("NYXID_ORG_ID"));
    let publisher = live["env"].get("L4H_PUBLISHER_ORG_ID");
    ensure!(
        !rollout::publisher_conflict(
            requested.is_some(),
            publisher.is_some(),
            requested == publisher
        ),
        "L4H_PUBLISHER_ORG_ID differs from the deployment organization"
    );
    let binding = live["env"]
        .get("NYXID_ORG_ID")
        .filter(|v| !v.is_null())
        .or(publisher);
    Ok(rollout::organization_matches(
        requested.is_some(),
        binding == requested,
    ))
}

// verus-boundary 0b79a9e73c3d7b7745b5dced3d1ef1964e79331a5044421b4205dc52e94920ca Reads whether a service that requests OTLP declares an OTLP object in its live spec.
fn otlp_matches(live: &Value, desired: &Value) -> bool {
    desired.get("otlp").is_none() || live.get("otlp").is_some_and(Value::is_object)
}

// verus-boundary bede912d3350b0fcb1205719a3b5a22f50e1c370103bd765609a994baa0557d2 Reads the live and requested capacity fields for the verified rollout capacity predicate.
fn capacity_matches(live: &Value, expected: &Value) -> bool {
    rollout::capacity_matches(
        live.get("replicas") == expected.get("replicas"),
        live["autoscaling"] == expected["autoscaling"],
        !expected["autoscaling"].is_null(),
        live.get("resources") == expected.get("resources"),
    )
}

// verus-boundary bf70983409c89795e1ff4d1767b679ee041a6f2f6153f2b6110476b750241877 Extracts the package portion of a serialized OCI image reference.
fn package(image: &str) -> &str {
    image.split([':', '@']).next().unwrap_or("")
}

// verus-boundary ea4725198a7ffeaa882eb783e2c5d6d13b152ccc199e738b9848f7334f2cdc6f Decodes a chrono-cd JSON object or reports a protocol error.
fn object(value: &Value) -> Result<&Map<String, Value>> {
    value
        .as_object()
        .context("expected a chrono-cd JSON object")
}

// verus-boundary f241af176acbb667e9a6c6af66eeabbc4d4a98896ae60d49edb6efd7db4a0546 Builds the writable chrono-cd document from the live spec, applying the verified organization check and omitting read-only digest fields.
pub fn update_spec(current: &Value, services: &Value) -> Result<Value> {
    let mut spec = current["spec"].clone();
    let live_services = spec["services"]
        .as_object_mut()
        .context("missing live service specifications")?;
    for (name, desired) in object(services)? {
        let live = live_services
            .get_mut(name)
            .with_context(|| format!("missing live service {name}"))?;
        let image = desired["image"].as_str().context("missing desired image")?;
        ensure!(
            live["image"].as_str().map(package) == Some(package(image)),
            "Cannot deploy {name} because its image belongs to a different repository"
        );
        let org_ok = org_matches(live, desired)?;
        let live = live.as_object_mut().context("invalid live service")?;
        live.insert("image".into(), Value::from(image));
        if let Some(otlp) = desired.get("otlp") {
            // Keep settings already declared on the live service; add the default otherwise.
            if !live.get("otlp").is_some_and(Value::is_object) {
                live.insert("otlp".into(), otlp.clone());
            }
        }
        if live.get("autoscaling").is_some_and(|v| !v.is_null()) {
            live.remove("replicas");
        } else {
            live.insert("replicas".into(), desired["replicas"].clone());
            live.remove("autoscaling");
        }
        if !org_ok {
            let env = live.entry("env").or_insert_with(|| json!({}));
            if env.is_null() {
                *env = json!({});
            }
            env.as_object_mut()
                .context("invalid service environment")?
                .extend(object(&desired["env"])?.clone());
        }
    }
    for live in live_services.values_mut() {
        live.as_object_mut()
            .context("invalid service specification")?
            .remove("image_digest");
    }
    Ok(spec)
}

// verus-boundary f24fbfe39f4daba44120ccb729e5bee6232e686029067fdcedb69864a85abcfe Decodes fixed capacity and autoscaler status, checking observed scale with autoscaler_target.
fn required_replicas(name: &str, spec: &Value, service: &Value) -> Result<i64> {
    let scale = &spec["autoscaling"];
    if scale.is_null() {
        return Ok(integer(&spec["replicas"]));
    }
    let observed = &service["autoscaler"];
    let desired = integer(&observed["desired_replicas"]);
    let expected_engine = scale
        .get("metric")
        .filter(|v| !v.is_null() && **v != "")
        .map(|_| "keda");
    ensure!(
        rollout::autoscaler_target(
            observed["found"] == true,
            observed.get("engine") == expected_engine.map(Value::from).as_ref(),
            observed.get("min_replicas") == scale.get("min_replicas")
                && observed.get("max_replicas") == scale.get("max_replicas"),
            integer(&scale["min_replicas"]),
            desired,
            integer(&scale["max_replicas"])
        ),
        "{name} live autoscaler has no confirmed target in the configured range"
    );
    Ok(desired)
}

// verus-boundary c22e0c96bf5029e129e08e374c02ee8d8b1b0b9b8ba52f360487c2f9ef853e14 Reads chrono-cd service and pod observations for route_serving, enough_replicas, pod_digest and service_replicas.
fn verify_status(status: &Value, services: &Value, spec: &Value) -> Result<()> {
    ensure!(
        policy::route_serving(
            status["phase"] == "ready",
            status["route"]["serving"] == true
        ),
        "Deployment verification failed with cluster phase {}, route.serving={}",
        status["phase"],
        status["route"]["serving"]
    );
    for (name, desired) in object(services)? {
        let service = &status["services"][name];
        let requested = required_replicas(name, &spec["services"][name], service)?;
        ensure!(
            rollout::enough_replicas(integer(&service["replicas"]), requested),
            "{name} replicas below expected {requested}"
        );
        let digest = desired["image"]
            .as_str()
            .and_then(|v| v.split_once('@'))
            .context("missing image digest")?
            .1;
        let registry_suffix = format!("@{digest}");
        let runtime_suffix = format!("://{digest}");
        let ready = service["pods"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["ready"] == true);
        let all_digests = ready.clone().all(|pod| {
            let image = pod["app_container"]["image_id"].as_str().unwrap_or("");
            policy::pod_digest(
                image == digest,
                image.ends_with(&registry_suffix),
                image.ends_with(&runtime_suffix),
            )
        });
        ensure!(
            policy::service_replicas(
                service["phase"] == "ready",
                requested,
                rollout::enough_replicas(integer(&service["ready"]), requested),
                rollout::enough_replicas(integer(&service["updated"]), requested),
                i64::try_from(ready.count())?,
                all_digests
            ),
            "{name} has too few ready replicas running the requested image"
        );
    }
    Ok(())
}

struct Session<'a> {
    target: &'a Target,
    key: &'a str,
    verify_only: bool,
    io: &'a mut dyn DeployIo,
}

impl Session<'_> {
    // verus-boundary 28dcc4dcb139401b192b4eb86bdb46b883dc42c5514aa6810861869c016c62e8 Sends a generation-conditional HTTP request and decodes the response using missing and reportable_code.
    fn call(
        &mut self,
        path: &str,
        write: Option<(&Value, i64)>,
        allow_missing: bool,
    ) -> Result<Option<Value>> {
        let method = if write.is_some() {
            Method::PUT
        } else {
            Method::GET
        };
        let mut req = Request::new(method.clone(), Url::parse(&format!("{PROXY}{path}"))?);
        req.headers_mut()
            .insert(ACCEPT, "application/json".parse()?);
        req.headers_mut().insert("X-API-Key", self.key.parse()?);
        *req.timeout_mut() = Some(Duration::from_secs(60));
        if let Some((body, generation)) = write {
            req.headers_mut()
                .insert(CONTENT_TYPE, "application/json".parse()?);
            req.headers_mut()
                .insert(IF_MATCH, generation.to_string().parse()?);
            *req.body_mut() = Some(serde_json::to_vec(body)?.into());
        }
        let (status, bytes) = self.io.send(req)?;
        if !(200..300).contains(&status) {
            let payload = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
            let code = payload["error"].as_str().unwrap_or("");
            if policy::missing(allow_missing, status.into(), code == "app_not_found") {
                return Ok(None);
            }
            let code = if rollout::reportable_code(code.as_bytes()) {
                code
            } else {
                ""
            };
            bail!("chrono-cd {method} {path} HTTP {status} {code}");
        }
        Ok(Some(
            serde_json::from_slice(&bytes).context("invalid chrono-cd response")?,
        ))
    }

    // verus-boundary 1a28f74a1bde564a2c1adc4c324805e17be98433b6634574799b29c0f1fbe325 Inspects the pinned registry image with a 60-second deadline and classifies its label and known production digest using legacy_format.
    fn replay_format(&mut self, image: &str) -> Result<String> {
        let output = self.io.skopeo(&[
            "--command-timeout",
            "60s",
            "inspect",
            "--config",
            &format!("docker://{image}"),
        ])?;
        let config: Value =
            serde_json::from_slice(&output).context("invalid registry image configuration")?;
        let config = config["config"]
            .as_object()
            .context("missing registry image configuration")?;
        let labels = config
            .get("Labels")
            .filter(|v| !v.is_null())
            .map(object)
            .transpose()?;
        let label = labels.and_then(|v| v.get("org.lean4human.replay-format"));
        let value = label
            .map(|v| v.as_str().context("invalid replay format label"))
            .transpose()?;
        let digest = image
            .rsplit_once('@')
            .context("expected digest-pinned registry image")?
            .1;
        Ok(if rollout::legacy_format(
            value.unwrap_or(""),
            value.is_none(),
            LEGACY_DIGESTS.contains(&digest),
        ) {
            "legacy-v1"
        } else {
            value.unwrap_or("")
        }
        .to_owned())
    }

    // verus-boundary b3fc5a4dc2c2124725e268daeb567609f73a7bbe91b0fbad453752b48d3f5f5c Coordinates the conditional PUT, wait and readback using write_allowed, next_generation, same_rollout and the verified service observations.
    fn roll(
        &mut self,
        current: Option<&Value>,
        desired: &Value,
        spec: &Value,
        wait: Duration,
    ) -> Result<(Value, Value)> {
        let mut matches = Vec::new();
        if let Some(view) = current {
            for (name, service) in object(desired)? {
                let live = &view["spec"]["services"][name];
                matches.push(rollout::service_matches(
                    live["image"] == service["image"],
                    capacity_matches(live, &spec["services"][name]) && otlp_matches(live, service),
                    org_matches(live, service)?,
                ));
            }
        }
        let needs_write = policy::apply(
            current.is_some(),
            matches.first().copied().unwrap_or(false),
            matches.get(1).copied().unwrap_or(true),
        );
        let applied;
        let accepted = if rollout::write_allowed(self.verify_only, needs_write) {
            let previous = current.map_or(0, |v| integer(&v["generation"]));
            applied = self
                .call(&self.target.app_path, Some((spec, previous)), false)?
                .context("empty PUT response")?;
            check_identity(&applied, self.target)?;
            ensure!(
                policy::next_generation(previous, integer(&applied["generation"])),
                "The PUT response returned an unexpected generation for this update"
            );
            self.io.report(&format!(
                "chrono-cd accepted generation {}. Deployment verification starts in {} minutes.",
                applied["generation"],
                wait.as_secs() / 60
            ));
            self.io.wait(wait);
            &applied
        } else {
            current.context("missing target app for verification")?
        };
        self.io.report(&format!(
            "Reading cluster status at {}, generation {}",
            self.target.status_path, accepted["generation"]
        ));
        let status = self
            .call(&self.target.status_path, None, false)?
            .context("empty status response")?;
        let actual = self
            .call(&self.target.app_path, None, false)?
            .context("empty app response")?;
        check_identity(&actual, self.target)?;
        let generation = integer(&actual["generation"]);
        ensure!(
            policy::same_rollout(
                integer(&accepted["generation"]),
                generation,
                actual["owner"] == accepted["owner"]
            ),
            "The target app changed during deployment verification"
        );
        for (name, service) in object(desired)? {
            let live = &actual["spec"]["services"][name];
            ensure!(
                capacity_matches(live, &spec["services"][name]),
                "{name} live replicas or autoscaling capacity differ from the requested spec"
            );
            ensure!(
                otlp_matches(live, service),
                "{name} live spec lacks the requested OTLP declaration"
            );
            ensure!(
                org_matches(live, service)?,
                "{name} NYXID_ORG_ID differs from deployment organization"
            );
            let digest = service["image"]
                .as_str()
                .and_then(|v| v.split_once('@'))
                .context("missing desired digest")?
                .1;
            ensure!(
                policy::live_image(
                    live["image"] == service["image"],
                    live["image_digest"] == digest
                ),
                "{name} has a live image reference or digest that differs from this build"
            );
        }
        if status["phase"] == "progressing" {
            return Err(Pending {
                generation,
                bridge: false,
            }
            .into());
        }
        verify_status(&status, desired, spec)?;
        Ok((actual, status))
    }
}

// verus-boundary 5e319baaa117309e84a1620451192ca140886c59b68a16a1acf4e09bf224ffbf Decodes the manifest and requested generation, coordinates registry and cluster I/O using the verified transition and rollout predicates and serializes the receipt.
pub fn deploy(
    target: &Target,
    key: &str,
    verify_generation: Option<&str>,
    manifest: &Value,
    io: &mut dyn DeployIo,
) -> Result<Value> {
    let digests = manifest_digests(target, manifest)?;
    let mut services = json!({});
    for kind in object(&digests)?.keys() {
        let name = format!("{}-{kind}", target.prefix);
        let image = manifest["services"][&name]["image"]
            .as_str()
            .context("missing manifest image")?;
        services[&name] = service_update(target, kind, image);
    }
    ensure!(!key.is_empty(), "Missing CHRONO_CD_API_KEY");
    let expected = verify_generation
        .map(|text| {
            let n = text
                .parse::<i64>()
                .ok()
                .filter(|n| rollout::positive_safe(*n) && n.to_string() == text);
            n.context("CD_VERIFY_GENERATION must be a positive decimal safe integer")
        })
        .transpose()?;
    let mut session = Session {
        target,
        key,
        verify_only: expected.is_some(),
        io,
    };
    let mut current = session.call(&target.app_path, None, expected.is_none())?;
    if let Some(expected) = expected {
        ensure!(
            current.as_ref().map(|v| integer(&v["generation"])) == Some(expected),
            "The target app changed since generation {expected} was accepted"
        );
    }
    let api_name = format!("{}-api", target.prefix);
    let api_package = format!("{}-api", target.image_prefix);
    let api_image = services[&api_name]["image"]
        .as_str()
        .context("missing API image")?;
    let target_format = session.replay_format(api_image)?;
    let target_legacy = target_format == "legacy-v1";
    ensure!(
        rollout::target_supported(
            current.is_some(),
            target_legacy,
            target_format == "keyed-v2"
        ),
        "The target API digest has no supported replay format for this rollout"
    );
    let mut wrote_bridge = false;
    if let Some(view) = &current {
        check_identity(view, target)?;
        let live = &view["spec"]["services"][&api_name];
        let digest = live["image_digest"].as_str().unwrap_or("");
        ensure!(
            policy::live_image(
                live["image"].as_str().map(package) == Some(&api_package),
                digest
                    .strip_prefix("sha256:")
                    .is_some_and(|v| crate::target_policy::sha256_hex(v.as_bytes())),
            ),
            "The current API requires a verified digest in the target registry"
        );
        if rollout::inspect_transition(true, session.verify_only, digests["api"] == digest) {
            let live_image = format!("{api_package}@{digest}");
            let live_format = session.replay_format(&live_image)?;
            let legacy = live_format == "legacy-v1";
            let bridge = live_format == "bridge-v2";
            ensure!(rollout::transition_supported(legacy, bridge, live_format == "keyed-v2", target_legacy),
                "The API replay format for the observed image prevents automatic migration: {live_image}");
            if rollout::bridge_required(legacy, bridge, target_legacy) {
                let image = if legacy {
                    let pinned = format!("{api_package}@{BRIDGE_DIGEST}");
                    ensure!(
                        session.replay_format(&pinned)? == "bridge-v2",
                        "The pinned bridge image does not declare bridge-v2 replay storage"
                    );
                    pinned
                } else {
                    live_image
                };
                let scale = &live["autoscaling"];
                let (min, max) = if scale.is_null() {
                    let replicas = integer(&live["replicas"]);
                    (replicas, replicas)
                } else {
                    (
                        integer(&scale["min_replicas"]),
                        integer(&scale["max_replicas"]),
                    )
                };
                ensure!(rollout::can_bridge(min, max), "Invalid API bridge capacity");
                let desired = json!({(&api_name):{"image":image,"replicas":live["replicas"]}});
                let bridge_spec = update_spec(view, &desired)?;
                let staged = session.roll(
                    Some(view),
                    &desired,
                    &bridge_spec,
                    Duration::from_secs(rollout::rollout_wait_seconds(false)),
                );
                let (bridge_view, bridge_status) = staged.map_err(|e| {
                    if let Some(pending) = e.downcast_ref::<Pending>() {
                        return anyhow!(Pending {
                            generation: pending.generation,
                            bridge: true
                        });
                    }
                    e
                })?;
                let observed = &bridge_status["services"][&api_name];
                let pods = observed["pods"]
                    .as_array()
                    .context("missing bridge API pods")?;
                let target_replicas = required_replicas(
                    &api_name,
                    &bridge_view["spec"]["services"][&api_name],
                    observed,
                )?;
                if !rollout::previous_pods_gone(
                    target_replicas,
                    integer(&observed["replicas"]),
                    i64::try_from(pods.len())?,
                    pods.iter().all(|p| p["ready"] == true),
                ) {
                    return Err(Pending {
                        generation: integer(&bridge_view["generation"]),
                        bridge: true,
                    }
                    .into());
                }
                wrote_bridge = bridge_view["generation"] != view["generation"];
                session.io.report("All API pods run the dual-claim verifier. Allowing old assertions to expire for 66 seconds.");
                session.io.wait(Duration::from_secs(66));
                current = Some(bridge_view);
            }
        }
    }
    let spec = if let Some(current) = &current {
        update_spec(current, &services)?
    } else {
        manifest.clone()
    };
    let (actual, status) = session.roll(
        current.as_ref(),
        &services,
        &spec,
        Duration::from_secs(rollout::rollout_wait_seconds(wrote_bridge)),
    )?;
    let url = Url::parse(actual["url"].as_str().context("missing app URL")?)?;
    ensure!(
        url.scheme() == "https",
        "chrono-cd returned an invalid app URL"
    );
    Ok(
        json!({"project":actual["project"],"app":actual["name"],"generation":actual["generation"],
        "revision":actual["revision"],"url":url.origin().ascii_serialization(),"status":status["phase"]}),
    )
}

// verus-boundary 1837d082ff3207a544737019b167b74fc4dbb6aabd6557dd1d7168434d4e0564 Reads workflow settings and the JSON manifest, configures the HTTP client and writes the verified rollout receipt to Actions outputs.
pub fn run(args: &[String]) -> Result<()> {
    let [manifest] = args else {
        bail!("usage: lean4human-infra deploy app.json");
    };
    let target = deployment_target(
        &env::var("GITHUB_REPOSITORY")?,
        &env::var("CD_PROJECT")?,
        &env::var("CD_APP")?,
        &env::var("CD_ORG").unwrap_or_default(),
    )?;
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()?;
    let manifest = serde_json::from_slice(&fs::read(manifest)?)?;
    let result = deploy(
        &target,
        &env::var("CHRONO_CD_API_KEY").context("Missing CHRONO_CD_API_KEY")?,
        env::var("CD_VERIFY_GENERATION").ok().as_deref(),
        &manifest,
        &mut Live(client),
    )?;
    println!("{}", serde_json::to_string(&result)?);
    let url = result["url"].as_str().context("missing deployment URL")?;
    if let Some(path) = env::var_os("GITHUB_OUTPUT") {
        writeln!(
            OpenOptions::new().append(true).create(true).open(path)?,
            "url={url}\ngeneration={}",
            result["generation"]
        )?;
    }
    if let Some(path) = env::var_os("GITHUB_STEP_SUMMARY") {
        writeln!(
            OpenOptions::new().append(true).create(true).open(path)?,
            "\n## Deployment complete\n\n[{}]({url}) · generation {} · revision {}",
            target.app,
            result["generation"],
            result["revision"]
        )?;
    }
    Ok(())
}
