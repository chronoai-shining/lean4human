use lean4human_infra::release::{deployment_target, image_specs, Target};
use lean4human_infra::scope::scope_inputs;
use serde_json::{json, Value};

const ORG: &str = "12345678-1234-4000-8000-000000000001";

fn target(org: &str) -> Target {
    deployment_target("owner/repo", "studio", "sample", org).unwrap()
}
fn spec(target: &Target) -> Value {
    let digest = format!("sha256:{}", "a".repeat(64));
    image_specs(target, &json!({"web":digest,"api":digest}))
        .unwrap()
        .0
}
fn endpoints() -> Value {
    let path = "/api/v1/projects/{project}/apps/{app}";
    json!([{"service_slug":"chrono-cd","operations":[
        {"endpoint_id":"read","path":path,"method":"GET"},
        {"endpoint_id":"put","path":path,"method":"PUT"},
        {"endpoint_id":"status","path":format!("{path}/status"),"method":"GET"}
    ]}])
}
fn current(target: &Target) -> Value {
    json!({"name":target.app,"project":target.project,"owner_type":if target.org.is_empty() {"person"}else{"org"},
        "owner":if target.org.is_empty(){"person-id"}else{&target.org},"generation":1,"spec":spec(target)})
}

#[test]
fn preserves_non_image_fields_and_only_allows_the_registered_operations() {
    let target = target("");
    let mut live = current(&target);
    let services = &mut live["spec"]["services"];
    for (name, min, max) in [("sample-web", 2, 6), ("sample-api", 1, 3)] {
        services[name].as_object_mut().unwrap().remove("replicas");
        services[name]["autoscaling"] =
            json!({"min_replicas":min,"max_replicas":max,"cpu_utilization":65});
        services[name]["image_digest"] = json!("read-only");
    }
    services["sample-api"]["resources"] = json!({"cpu_request":"125m","cpu_limit":"500m"});
    services["sample-api"]["env"] = json!({"CUSTOM":"keep"});
    services["worker"] =
        json!({"image":"ghcr.io/other/worker:current","port":8080,"image_digest":"read-only"});
    let inputs = scope_inputs(&target, &live, &endpoints()).unwrap();
    assert_eq!(inputs.as_object().unwrap().len(), 3);
    for id in ["read", "put", "status"] {
        assert_eq!(
            inputs[id]["path"],
            json!({"project":{"type":"exact","value":"studio"},"app":{"type":"exact","value":"sample"}})
        );
        assert_eq!(inputs[id]["query"], json!({}));
        assert_eq!(inputs[id].get("body").is_some(), id == "put");
    }
    let services = &inputs["put"]["body"]["properties"]["services"];
    assert_eq!(
        services["required"],
        json!(["sample-api", "sample-web", "worker"])
    );
    assert_eq!(
        services["properties"]["worker"],
        json!({"type":"exact","value":{"image":"ghcr.io/other/worker:current","port":8080}})
    );
    for name in ["sample-web", "sample-api"] {
        let fields = &services["properties"][name]["properties"];
        assert_eq!(fields["image"], json!({"type":"string","max_length":512}));
        assert!(fields.get("image_digest").is_none());
        assert!(fields.get("replicas").is_none());
        assert_eq!(
            fields["autoscaling"],
            json!({"type":"exact","value":live["spec"]["services"][name]["autoscaling"]})
        );
    }
    for key in ["env", "resources"] {
        assert_eq!(
            services["properties"]["sample-api"]["properties"][key],
            json!({"type":"exact","value":live["spec"]["services"]["sample-api"][key]})
        );
    }
}

#[test]
fn api_scope_only_pins_otlp_when_configured_on_the_target() {
    let t = target(ORG);
    let mut live = current(&t);
    live["spec"]["services"]["sample-api"]
        .as_object_mut()
        .unwrap()
        .remove("otlp");
    let missing = scope_inputs(&t, &live, &endpoints()).unwrap();
    let field = "/put/body/properties/services/properties/sample-api/properties/otlp";
    assert!(missing.pointer(field).is_none());
    live["spec"]["services"]["sample-api"]["otlp"] = json!({});
    let enabled = scope_inputs(&t, &live, &endpoints()).unwrap();
    assert_eq!(
        enabled.pointer(field),
        Some(&json!({"type":"exact","value":{}}))
    );
}

#[test]
fn rejects_other_targets_packages_and_ambiguous_or_missing_operations() {
    let t = target("");
    let mut live = current(&t);
    live["spec"]["services"]["sample-api"]["image"] = json!("ghcr.io/other/api:wrong");
    assert!(scope_inputs(&t, &live, &endpoints()).is_err());
    live = current(&t);
    live["name"] = json!("different");
    assert!(scope_inputs(&t, &live, &endpoints()).is_err());
    let list = endpoints();
    let service = list[0].clone();
    for bad in [
        json!([]),
        json!([service, service]),
        json!([{"service_slug":"other"}]),
    ] {
        assert!(scope_inputs(&t, &current(&t), &bad).is_err());
    }
    let mut missing = list.clone();
    missing[0]["operations"].as_array_mut().unwrap().pop();
    let mut double = list.clone();
    double[0]["operations"]
        .as_array_mut()
        .unwrap()
        .push(service["operations"][0].clone());
    let mut duplicate_id = list;
    duplicate_id[0]["operations"][2]["endpoint_id"] = json!("put");
    for bad in [missing, double, duplicate_id] {
        assert!(scope_inputs(&t, &current(&t), &bad).is_err());
    }
}

#[test]
fn organization_scope_binds_queries_and_the_first_create_spec_to_the_same_owner() {
    let org = target(ORG);
    let personal = target("");
    let live = current(&org);
    let first = spec(&org);
    let listed = endpoints();
    let scope = scope_inputs(&org, &live, &listed).unwrap();
    assert_eq!(
        scope["put"]["query"],
        json!({"org_id":{"required":true,"rule":{"type":"exact","value":ORG}}})
    );
    assert_eq!(
        scope["put"]["body"]["properties"]["services"]["properties"]["sample-api"]["properties"]
            ["env"]["value"]["NYXID_ORG_ID"],
        ORG
    );
    assert!(scope_inputs(&personal, &live, &listed).is_err());
    assert!(scope_inputs(&org, &current(&personal), &listed).is_err());
    let scope = scope_inputs(&org, &first, &listed).unwrap();
    assert_eq!(
        scope["put"]["body"]["properties"]["target_org_id"],
        json!({"type":"exact","value":ORG})
    );
    assert!(scope_inputs(&personal, &first, &listed).is_err());
    let mut extra = first;
    extra["registry_credential"] = json!({});
    assert!(scope_inputs(&org, &extra, &listed).is_err());
}
