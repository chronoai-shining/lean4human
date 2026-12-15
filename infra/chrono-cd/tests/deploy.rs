use anyhow::{bail, Result};
use lean4human_infra::deploy::{deploy, DeployIo, Pending, BRIDGE_DIGEST, LEGACY_DIGESTS};
use lean4human_infra::release::{deployment_target, image_specs, Target};
use reqwest::blocking::Request;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

struct Fixture {
    target: Target,
    manifest: Value,
    app: Value,
    status: Value,
}

impl Fixture {
    fn new(org: &str) -> Self {
        let target = deployment_target("org/demo", "apps", "demo", org).unwrap();
        let digests = json!({"api":format!("sha256:{}","b".repeat(64)), "web":format!("sha256:{}","a".repeat(64))});
        let (manifest, _) = image_specs(&target, &digests).unwrap();
        let mut app = json!({"name":"demo","project":"apps","owner":if org.is_empty() {"person-id"} else {org},
            "owner_type":if org.is_empty() {"person"} else {"org"},"generation":3,"revision":2,
            "url":"https://demo.example/","spec":manifest});
        let mut status = json!({"phase":"ready","route":{"serving":true},"services":{}});
        for (kind, n) in [("web", 2), ("api", 3)] {
            let name = format!("demo-{kind}");
            let s = &mut app["spec"]["services"][&name];
            s["image_digest"] = digests[kind].clone();
            let pod = json!({"ready":true,"app_container":{"image_id":s["image"]}});
            status["services"][name] =
                json!({"phase":"ready","replicas":n,"ready":n,"updated":n,"pods":vec![pod;n]});
        }
        Self {
            target,
            manifest,
            app,
            status,
        }
    }
    fn run(&self, io: &mut Mock, generation: Option<&str>) -> Result<Value> {
        deploy(&self.target, "test-only", generation, &self.manifest, io)
    }
    fn verify(&self, status: Value, final_app: Value) -> Result<Value> {
        let mut io = Mock::new(vec![
            (200, self.app.clone()),
            (200, status),
            (200, final_app),
        ]);
        let res = self.run(&mut io, Some("3"));
        assert!(io.requests.iter().all(|req| req.method() == "GET"));
        assert!(io.waits.is_empty());
        res
    }
}

struct Mock {
    replies: VecDeque<(u16, Value)>,
    requests: Vec<Request>,
    waits: Vec<u64>,
    labels: HashMap<String, Value>,
    unavailable: bool,
}

impl Mock {
    fn new(replies: Vec<(u16, Value)>) -> Self {
        Self {
            replies: replies.into(),
            requests: vec![],
            waits: vec![],
            labels: HashMap::new(),
            unavailable: false,
        }
    }
    fn written(&self) -> Vec<(String, Value)> {
        self.requests
            .iter()
            .filter(|r| r.method() == "PUT")
            .map(|r| {
                (
                    r.headers()["if-match"].to_str().unwrap().into(),
                    serde_json::from_slice(r.body().unwrap().as_bytes().unwrap()).unwrap(),
                )
            })
            .collect()
    }
}

impl DeployIo for Mock {
    fn send(&mut self, request: Request) -> Result<(u16, Vec<u8>)> {
        assert_eq!(request.headers()["X-API-Key"], "test-only");
        assert_eq!(request.headers()["accept"], "application/json");
        assert_eq!(request.timeout(), Some(&Duration::from_secs(60)));
        assert!(request
            .url()
            .as_str()
            .starts_with("https://api.nyxid.ai/api/v1/proxy/s/chrono-cd/"));
        if request.method() == "PUT" {
            assert_eq!(request.headers()["content-type"], "application/json");
        }
        self.requests.push(request);
        let (code, json) = self.replies.pop_front().expect("unexpected request");
        Ok((code, serde_json::to_vec(&json)?))
    }
    fn skopeo(&mut self, args: &[&str]) -> Result<Vec<u8>> {
        assert_eq!(
            &args[..4],
            &["--command-timeout", "60s", "inspect", "--config"]
        );
        let image = args[4]
            .strip_prefix("docker://ghcr.io/org/demo-api@")
            .unwrap();
        if self.unavailable {
            bail!("registry unavailable");
        }
        let default_label = if image == BRIDGE_DIGEST {
            "bridge-v2"
        } else {
            "keyed-v2"
        };
        let label = self
            .labels
            .get(image)
            .cloned()
            .unwrap_or_else(|| Value::from(default_label));
        let labels = if label.is_null() {
            json!({})
        } else {
            json!({"org.lean4human.replay-format":label})
        };
        Ok(serde_json::to_vec(&json!({"config":{"Labels":labels}}))?)
    }
    fn wait(&mut self, duration: Duration) {
        self.waits.push(duration.as_secs());
    }
    fn report(&mut self, _message: &str) {}
}

#[test]
fn create_checks_generation_identity_route_and_reads_status_once_after_wait() {
    let mut f = Fixture::new("");
    f.app["generation"] = json!(1);
    let mut io = Mock::new(vec![
        (404, json!({"error":"app_not_found"})),
        (201, f.app.clone()),
        (200, f.status.clone()),
        (200, f.app.clone()),
    ]);
    let result = f.run(&mut io, None).unwrap();
    assert_eq!(result["url"], "https://demo.example");
    assert_eq!(result["generation"], 1);
    assert_eq!(io.written(), vec![("0".into(), f.manifest)]);
    assert_eq!(io.waits, [480]);
    let paths: Vec<_> = io
        .requests
        .iter()
        .map(|r| (r.method().as_str(), r.url().path().ends_with("/status")))
        .collect();
    assert_eq!(
        paths,
        [
            ("GET", false),
            ("PUT", false),
            ("GET", true),
            ("GET", false)
        ]
    );
}

#[test]
fn only_explicit_missing_is_created_and_uncertain_writes_are_never_replayed() {
    let f = Fixture::new("");
    for (replies, count) in [
        (vec![(404, json!({"error":"route"}))], 1),
        (vec![(403, json!({}))], 1),
        (
            vec![
                (404, json!({"error":"app_not_found"})),
                (409, json!({"error":"stale_generation"})),
            ],
            2,
        ),
        (
            vec![
                (404, json!({"error":"app_not_found"})),
                (201, f.app.clone()),
            ],
            2,
        ),
    ] {
        let mut io = Mock::new(replies);
        assert!(f.run(&mut io, None).is_err());
        assert_eq!(io.requests.len(), count);
        assert!(io.waits.is_empty());
    }
}

#[test]
fn rejects_wrong_target_manifest_live_spec_and_scope() {
    for field in ["project", "owner_type"] {
        let mut f = Fixture::new("");
        f.app[field] = json!("other");
        let mut io = Mock::new(vec![(200, f.app.clone())]);
        assert!(f.run(&mut io, None).is_err());
    }
    let mut f = Fixture::new("");
    f.app["spec"]["services"]["demo-web"]["image"] = json!("ghcr.io/other/web:v1");
    assert!(f
        .run(&mut Mock::new(vec![(200, f.app.clone())]), None)
        .is_err());
    f.manifest["services"]["demo-api"]["image"] = json!("ghcr.io/other/api:v1");
    assert!(f.run(&mut Mock::new(vec![]), None).is_err());
}

#[test]
fn verify_only_never_writes_and_requires_the_exact_generation() {
    let f = Fixture::new("");
    for bad in ["", "0", "-1", "03", "3.0", " 3", "3e0", "9007199254740992"] {
        let e = f.run(&mut Mock::new(vec![]), Some(bad)).unwrap_err();
        assert!(e.to_string().contains("CD_VERIFY_GENERATION"));
    }
    for reply in [
        (404, json!({"error":"app_not_found"})),
        (200, f.app.clone()),
    ] {
        let mut io = Mock::new(vec![reply]);
        assert!(f.run(&mut io, Some("2")).is_err());
        assert_eq!(io.requests.len(), 1);
    }
    let mut io = Mock::new(vec![
        (200, f.app.clone()),
        (200, f.status.clone()),
        (200, f.app.clone()),
    ]);
    assert_eq!(f.run(&mut io, None).unwrap()["generation"], 3);
    assert_eq!(io.requests.len(), 3);
    assert!(io.written().is_empty());
    assert!(io.waits.is_empty());
}

#[test]
fn progressing_is_resumable_only_after_confirming_the_same_live_rollout() {
    let f = Fixture::new("");
    for phase in ["progressing", "degraded", "deleting", "error"] {
        let mut status = f.status.clone();
        status["phase"] = json!(phase);
        let e = f.verify(status, f.app.clone()).unwrap_err();
        assert_eq!(e.is::<Pending>(), phase == "progressing");
        assert!(e.to_string().contains(if phase == "progressing" {
            "CD_VERIFY_GENERATION=3"
        } else {
            phase
        }));
    }
    let mut changed = f.app.clone();
    changed["owner"] = json!("other");
    let mut pending = f.status.clone();
    pending["phase"] = json!("progressing");
    let e = f.verify(pending, changed).unwrap_err();
    assert!(!e.is::<Pending>());
    assert!(e.to_string().contains("changed during"));
}

#[test]
fn concurrent_readonly_checks_report_each_generation_independently() {
    std::thread::scope(|threads| {
        for i in 0..32 {
            threads.spawn(move || {
                let f = Fixture::new("");
                let mut actual = f.app.clone();
                if i % 2 == 0 {
                    actual["generation"] = json!(4);
                }
                assert_eq!(f.verify(f.status.clone(), actual).is_ok(), i % 2 != 0);
            });
        }
    });
}

#[test]
fn origin_capacity_and_digest_are_verified_on_the_cluster_and_app_spec() {
    let f = Fixture::new("");
    let mut status = f.status.clone();
    status["route"]["serving"] = json!(false);
    assert!(f.verify(status, f.app.clone()).is_err());
    let mut status = f.status.clone();
    let api = &mut status["services"]["demo-api"];
    api["replicas"] = json!(4);
    api["pods"]
        .as_array_mut()
        .unwrap()
        .push(json!({"ready":false}));
    for field in ["ready", "updated", "replicas"] {
        let mut bad = status.clone();
        bad["services"]["demo-api"][field] = json!(2);
        assert!(f.verify(bad, f.app.clone()).is_err());
    }
    f.verify(status.clone(), f.app.clone()).unwrap();
    status["services"]["demo-api"]["pods"][3]["ready"] = json!(true);
    assert!(f.verify(status, f.app.clone()).is_err());
    let mut missing = f.status.clone();
    missing["services"]["demo-api"]["pods"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert!(f.verify(missing, f.app.clone()).is_err());
    for field in ["replicas", "image", "image_digest"] {
        let mut actual = f.app.clone();
        actual["spec"]["services"]["demo-api"][field] = json!(1);
        assert!(f.verify(f.status.clone(), actual).is_err());
    }
}

const ORG: &str = "90ab1301-7d51-4c03-810f-5d65291eeb03";

#[test]
fn org_identity_preserves_application_env_and_rejects_publisher_conflicts() {
    let mut f = Fixture::new(ORG);
    f.app["spec"]["services"]["worker"] = json!({"image":"other:v1","image_digest":"read-only"});
    let mut before = f.app.clone();
    before["generation"] = json!(2);
    before["spec"]["services"]["demo-api"]["env"] = json!({"CUSTOM":"retained"});
    let mut io = Mock::new(vec![
        (200, before.clone()),
        (200, f.app.clone()),
        (200, f.status.clone()),
        (200, f.app.clone()),
    ]);
    f.run(&mut io, None).unwrap();
    let writes = io.written();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, "2");
    assert_eq!(
        writes[0].1["services"]["demo-api"]["env"],
        json!({"CUSTOM":"retained","NYXID_ORG_ID":ORG})
    );
    assert_eq!(
        writes[0].1["services"]["worker"],
        json!({"image":"other:v1"})
    );
    assert!(io
        .requests
        .iter()
        .all(|r| r.url().query().unwrap().ends_with(ORG)));
    for app in [&mut before, &mut f.app] {
        app["spec"]["services"]["demo-api"]["env"] =
            json!({"CUSTOM":"retained","L4H_PUBLISHER_ORG_ID":ORG});
    }
    before["spec"]["services"]["demo-api"]["image"] = json!("ghcr.io/org/demo-api:v1");
    let mut io = Mock::new(vec![
        (200, before.clone()),
        (200, f.app.clone()),
        (200, f.status.clone()),
        (200, f.app.clone()),
    ]);
    f.run(&mut io, None).unwrap();
    assert!(io.written()[0].1["services"]["demo-api"]["env"]
        .get("NYXID_ORG_ID")
        .is_none());
    before["spec"]["services"]["demo-api"]["env"]["L4H_PUBLISHER_ORG_ID"] = json!("other");
    assert!(f
        .run(&mut Mock::new(vec![(200, before)]), None)
        .unwrap_err()
        .to_string()
        .contains("L4H_PUBLISHER_ORG_ID"));
}

#[test]
fn fixed_replica_drift_is_repaired_and_autoscaling_resources_survive_for_both_services() {
    let mut f = Fixture::new("");
    let mut fixed = f.app.clone();
    fixed["generation"] = json!(2);
    fixed["spec"]["services"]["demo-web"]
        .as_object_mut()
        .unwrap()
        .remove("replicas");
    fixed["spec"]["services"]["demo-api"]["replicas"] = json!(1);
    let mut io = Mock::new(vec![
        (200, fixed),
        (200, f.app.clone()),
        (200, f.status.clone()),
        (200, f.app.clone()),
    ]);
    f.run(&mut io, None).unwrap();
    let writes = io.written();
    assert_eq!(writes[0].1["services"]["demo-web"]["replicas"], 2);
    assert_eq!(writes[0].1["services"]["demo-api"]["replicas"], 3);
    assert!(writes[0].1["services"]["demo-api"].get("otlp").is_none());
    assert!(writes[0].1["services"]["demo-web"].get("otlp").is_none());
    for (kind, engine) in [("web", "keda"), ("api", "")] {
        let name = format!("demo-{kind}");
        let service = &mut f.app["spec"]["services"][&name];
        let scale = if engine == "keda" {
            json!({"min_replicas":2,"max_replicas":6,"metric":{"name":"requests"}})
        } else {
            json!({"min_replicas":2,"max_replicas":6,"cpu_utilization":60})
        };
        service["autoscaling"] = scale.clone();
        service.as_object_mut().unwrap().remove("replicas");
        let resources = json!({"cpu_request":"100m","cpu_limit":"400m"});
        service["resources"] = resources.clone();
        let autoscaler = &mut f.status["services"][&name]["autoscaler"];
        *autoscaler = json!({"found":true,"min_replicas":2,"max_replicas":6,"desired_replicas":2});
        if !engine.is_empty() {
            autoscaler["engine"] = json!(engine);
        }
        let mut before = f.app.clone();
        before["generation"] = json!(2);
        before["spec"]["services"][&name]["image"] = json!(format!("ghcr.io/org/demo-{kind}:v1"));
        let mut io = Mock::new(vec![
            (200, before),
            (200, f.app.clone()),
            (200, f.status.clone()),
            (200, f.app.clone()),
        ]);
        f.run(&mut io, None).unwrap();
        let writes = io.written();
        assert_eq!(writes[0].1["services"][&name]["autoscaling"], scale);
        assert_eq!(writes[0].1["services"][&name]["resources"], resources);
        assert!(writes[0].1["services"][&name].get("replicas").is_none());
        for (key, bad) in [
            ("engine", json!("other")),
            ("desired_replicas", json!(1)),
            ("desired_replicas", json!(2.5)),
            ("desired_replicas", json!(7)),
            ("desired_replicas", json!(5)),
            ("found", json!(false)),
            ("max_replicas", json!(5)),
        ] {
            let mut status = f.status.clone();
            status["services"][&name]["autoscaler"][key] = bad;
            assert!(f.verify(status, f.app.clone()).is_err());
        }
        let mut drift = f.app.clone();
        drift["spec"]["services"][&name]["resources"] = json!({});
        assert!(f.verify(f.status.clone(), drift).is_err());
        f.verify(f.status.clone(), f.app.clone()).unwrap();
    }
}

#[test]
fn bridge_migration_holds_old_assertions_until_every_old_api_pod_exits() {
    for scaled in [true, false] {
        check_bridge_migration(scaled);
    }
}

fn check_bridge_migration(scaled: bool) {
    let mut f = Fixture::new("");
    if scaled {
        let api = &mut f.app["spec"]["services"]["demo-api"];
        api.as_object_mut().unwrap().remove("replicas");
        api["autoscaling"] = json!({"min_replicas":2,"max_replicas":10,"cpu_utilization":60});
        f.status["services"]["demo-api"]["autoscaler"] =
            json!({"found":true,"min_replicas":2,"max_replicas":10,"desired_replicas":3});
    }
    let mut old = f.app.clone();
    let set_api = |app: &mut Value, digest: &str| {
        let api = &mut app["spec"]["services"]["demo-api"];
        api["image"] = json!(format!("ghcr.io/org/demo-api@{digest}"));
        api["image_digest"] = json!(digest);
    };
    let legacy = format!("sha256:{}", "c".repeat(64));
    set_api(&mut old, &legacy);
    let mut bridge = old.clone();
    set_api(&mut bridge, BRIDGE_DIGEST);
    bridge["generation"] = json!(4);
    let mut ready = f.status.clone();
    for pod in ready["services"]["demo-api"]["pods"]
        .as_array_mut()
        .unwrap()
    {
        pod["app_container"]["image_id"] = bridge["spec"]["services"]["demo-api"]["image"].clone();
    }
    let mut latest = f.app.clone();
    latest["generation"] = json!(5);
    let mut io = Mock::new(vec![
        (200, old.clone()),
        (200, bridge.clone()),
        (200, ready.clone()),
        (200, bridge.clone()),
        (200, latest.clone()),
        (200, f.status.clone()),
        (200, latest.clone()),
    ]);
    io.labels.insert(legacy.clone(), json!("legacy-v1"));
    f.run(&mut io, None).unwrap();
    let writes = io.written();
    assert_eq!(
        writes.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(),
        ["3", "4"]
    );
    assert_eq!(
        writes[0].1["services"]["demo-api"]["image"],
        bridge["spec"]["services"]["demo-api"]["image"]
    );
    assert_eq!(
        writes[0].1["services"]["demo-web"]["image"],
        old["spec"]["services"]["demo-web"]["image"]
    );
    if scaled {
        for (_, spec) in &writes {
            let api = &spec["services"]["demo-api"];
            assert_eq!(
                api["autoscaling"],
                old["spec"]["services"]["demo-api"]["autoscaling"]
            );
            assert!(api.get("replicas").is_none());
        }
        let mut scaling = ready.clone();
        scaling["services"]["demo-api"]["autoscaler"]["desired_replicas"] = json!(2);
        let mut still_scaling = Mock::new(vec![
            (200, bridge.clone()),
            (200, scaling),
            (200, bridge.clone()),
        ]);
        assert!(f.run(&mut still_scaling, None).unwrap_err().is::<Pending>());
        assert!(still_scaling.written().is_empty());
    }
    assert_eq!(io.waits, [480, 66, 240]);

    let mut retiring = ready.clone();
    retiring["services"]["demo-api"]["replicas"] = json!(4);
    retiring["services"]["demo-api"]["pods"]
        .as_array_mut()
        .unwrap()
        .push(json!({"ready":false}));
    let mut io = Mock::new(vec![
        (200, bridge.clone()),
        (200, retiring),
        (200, bridge.clone()),
    ]);
    let e = f.run(&mut io, None).unwrap_err();
    assert!(e.is::<Pending>() && e.to_string().contains("previous API pods"));
    assert!(io.written().is_empty());
    let mut io = Mock::new(vec![
        (200, bridge.clone()),
        (200, ready.clone()),
        (200, bridge.clone()),
    ]);
    assert!(f
        .run(&mut io, Some("4"))
        .unwrap_err()
        .to_string()
        .contains("image"));
    assert!(io.written().is_empty());
    let mut io = Mock::new(vec![
        (200, bridge.clone()),
        (200, ready),
        (200, bridge.clone()),
        (200, latest.clone()),
        (200, f.status.clone()),
        (200, latest),
    ]);
    f.run(&mut io, None).unwrap();
    assert_eq!(io.written().len(), 1);
    assert_eq!(io.waits, [66, 480]);
    old["spec"]["services"]["demo-api"]["autoscaling"] = json!({"min_replicas":3,"max_replicas":2});
    let mut io = Mock::new(vec![(200, old)]);
    io.labels.insert(legacy, json!("legacy-v1"));
    assert!(f
        .run(&mut io, None)
        .unwrap_err()
        .to_string()
        .contains("bridge capacity"));
}

#[test]
fn replay_format_must_be_confirmed_by_the_registry_before_a_write() {
    let f = Fixture::new("");
    let mut old = f.app.clone();
    let digest = format!("sha256:{}", "c".repeat(64));
    old["spec"]["services"]["demo-api"]["image"] = json!(format!("ghcr.io/org/demo-api@{digest}"));
    old["spec"]["services"]["demo-api"]["image_digest"] = json!(digest);
    old["generation"] = json!(2);
    let mut io = Mock::new(vec![(200, old.clone())]);
    io.labels.insert(digest, Value::Null);
    assert!(f
        .run(&mut io, None)
        .unwrap_err()
        .to_string()
        .contains("prevents automatic migration"));
    assert!(io.written().is_empty());
    let mut io = Mock::new(vec![(200, old.clone())]);
    io.unavailable = true;
    assert!(f
        .run(&mut io, None)
        .unwrap_err()
        .to_string()
        .contains("registry unavailable"));
    let mut io = Mock::new(vec![
        (200, old),
        (200, f.app.clone()),
        (200, f.status.clone()),
        (200, f.app.clone()),
    ]);
    f.run(&mut io, None).unwrap();
    assert_eq!(io.written().len(), 1);
}

#[test]
fn main_single_only_accepts_compatible_legacy_images_with_a_verified_origin() {
    let f = Fixture::new("");
    let target = f.app["spec"]["services"]["demo-api"]["image_digest"]
        .as_str()
        .unwrap();
    let current_release = "sha256:e6f47bcd37f7f47a2015a9f5fd9733597992fc44ec1e356b1397441114e84321";
    let other = format!("sha256:{}", "c".repeat(64));
    for (old, old_label, new_label, allowed) in [
        (current_release, Value::Null, json!("legacy-v1"), true),
        (other.as_str(), json!("legacy-v1"), json!("legacy-v1"), true),
        (
            current_release,
            json!("unrecognized"),
            json!("legacy-v1"),
            false,
        ),
        (current_release, json!(9), json!("legacy-v1"), false),
        (current_release, Value::Null, json!("unrecognized"), false),
        (current_release, Value::Null, Value::Null, false),
        (other.as_str(), Value::Null, json!("legacy-v1"), false),
        (
            other.as_str(),
            json!("bridge-v2"),
            json!("legacy-v1"),
            false,
        ),
        (other.as_str(), json!("keyed-v2"), json!("legacy-v1"), false),
    ] {
        let mut before = f.app.clone();
        before["generation"] = json!(2);
        before["spec"]["services"]["demo-api"]["image"] =
            json!(format!("ghcr.io/org/demo-api@{old}"));
        before["spec"]["services"]["demo-api"]["image_digest"] = json!(old);
        let mut io = Mock::new(vec![
            (200, before),
            (200, f.app.clone()),
            (200, f.status.clone()),
            (200, f.app.clone()),
        ]);
        io.labels.insert(old.into(), old_label.clone());
        io.labels.insert(target.into(), new_label.clone());
        assert_eq!(
            f.run(&mut io, None).is_ok(),
            allowed,
            "{old} {old_label} -> {new_label}"
        );
        assert_eq!(io.written().len(), usize::from(allowed));
    }
    let mut io = Mock::new(vec![(404, json!({"error":"app_not_found"}))]);
    io.labels.insert(target.into(), json!("legacy-v1"));
    assert!(f.run(&mut io, None).is_err());
    assert!(io.written().is_empty());
    for digest in LEGACY_DIGESTS {
        let mut before = f.app.clone();
        before["spec"]["services"]["demo-api"]["image"] =
            json!(format!("ghcr.io/org/demo-api@{digest}"));
        before["spec"]["services"]["demo-api"]["image_digest"] = json!(digest);
        let mut io = Mock::new(vec![
            (200, before.clone()),
            (409, json!({"error":"conflict"})),
        ]);
        io.labels.insert(digest.into(), Value::Null);
        f.run(&mut io, None).unwrap_err();
        assert_eq!(
            io.written()[0].1["services"]["demo-api"]["image"],
            format!("ghcr.io/org/demo-api@{BRIDGE_DIGEST}")
        );
        let mut io = Mock::new(vec![(200, before)]);
        io.labels.insert(digest.into(), Value::Null);
        io.labels.insert(BRIDGE_DIGEST.into(), json!("keyed-v2"));
        assert!(f
            .run(&mut io, None)
            .unwrap_err()
            .to_string()
            .contains("pinned bridge"));
        assert!(io.written().is_empty());
    }
}

#[test]
fn otlp_is_preserved_exactly_and_never_triggers_an_image_update() {
    let mut f = Fixture::new("");
    for config in [None, Some(json!({})), Some(json!({"mode":"custom"}))] {
        let api = &mut f.app["spec"]["services"]["demo-api"];
        if let Some(value) = config.clone() {
            api["otlp"] = value;
        } else {
            api.as_object_mut().unwrap().remove("otlp");
        }
        let mut io = Mock::new(vec![
            (200, f.app.clone()),
            (200, f.status.clone()),
            (200, f.app.clone()),
        ]);
        f.run(&mut io, None).unwrap();
        assert!(io.written().is_empty());

        let mut changed = f.app.clone();
        let api = &mut changed["spec"]["services"]["demo-api"];
        if config.is_some() {
            api.as_object_mut().unwrap().remove("otlp");
        } else {
            api["otlp"] = json!({});
        }
        assert!(f.verify(f.status.clone(), changed).is_err());
    }
}

#[test]
fn service_validation_errors_are_not_retried_with_a_different_spec() {
    let f = Fixture::new("");
    let mut before = f.app.clone();
    before["spec"]["services"]["demo-api"]["image"] = json!("ghcr.io/org/demo-api:v1");
    let mut io = Mock::new(vec![
        (200, before),
        (400, json!({"error":"validation_error"})),
    ]);
    assert!(f
        .run(&mut io, None)
        .unwrap_err()
        .to_string()
        .contains("HTTP 400"));
    assert_eq!(io.written().len(), 1);
}

#[test]
fn live_otlp_settings_are_kept_on_update() {
    let f = Fixture::new("");
    let custom = json!({"note":"kept"});
    let files =
        json!([{"path":"/etc/app/otlp.json","content":r#"{"metric_export_interval_ms":15000}"#}]);
    let mut before = f.app.clone();
    before["generation"] = json!(2);
    before["spec"]["services"]["demo-api"]["image"] = json!("ghcr.io/org/demo-api:v1");
    before["spec"]["services"]["demo-api"]["otlp"] = custom.clone();
    before["spec"]["services"]["demo-api"]["files"] = files.clone();
    before["spec"]["services"]["demo-api"]["env"]["L4H_OTLP_CONFIG_PATH"] =
        json!("/etc/app/otlp.json");
    let mut after = f.app.clone();
    after["spec"]["services"]["demo-api"]["otlp"] = custom.clone();
    after["spec"]["services"]["demo-api"]["files"] = files.clone();
    after["spec"]["services"]["demo-api"]["env"]["L4H_OTLP_CONFIG_PATH"] =
        json!("/etc/app/otlp.json");
    let mut io = Mock::new(vec![
        (200, before),
        (200, after.clone()),
        (200, f.status.clone()),
        (200, after),
    ]);
    f.run(&mut io, None).unwrap();
    let written = io.written();
    let api = &written[0].1["services"]["demo-api"];
    assert_eq!(api["otlp"], custom);
    assert_eq!(api["files"], files);
    assert_eq!(api["env"]["L4H_OTLP_CONFIG_PATH"], "/etc/app/otlp.json");
}
