use lean4human_infra::release::{deployment_target, image_specs, manifest_digests};
use serde_json::json;

const ORG: &str = "b71c08c8-ed8a-462e-9e05-4b417591a237";

#[test]
fn both_services_use_tested_digests_and_the_selected_owner() {
    let digests = json!({"web":format!("sha256:{}","a".repeat(64)),"api":format!("sha256:{}","b".repeat(64))});
    for org in ["", ORG] {
        let target = deployment_target("OctoCat/Blue-Print", "apps", "team-board", org).unwrap();
        let query = if org.is_empty() {
            String::new()
        } else {
            format!("?org_id={org}")
        };
        assert_eq!(target.image_prefix, "ghcr.io/octocat/blue-print");
        assert_eq!(
            target.app_path,
            format!("api/v1/projects/apps/apps/team-board{query}")
        );
        assert_eq!(
            target.status_path,
            format!("api/v1/projects/apps/apps/team-board/status{query}")
        );
        let (create, update) = image_specs(&target, &digests).unwrap();
        assert_eq!(manifest_digests(&target, &create).unwrap(), digests);
        assert_eq!(create["addons"], json!({"mongodb":{}}));
        assert_eq!(
            create.get("target_org_id").and_then(|x| x.as_str()),
            (!org.is_empty()).then_some(org)
        );
        for (kind, route, health, replicas) in [
            ("web", "/", "/healthz", 2),
            ("api", "/api", "/api/healthz", 3),
        ] {
            let name = format!("team-board-{kind}");
            let image = format!(
                "ghcr.io/octocat/blue-print-{kind}@{}",
                digests[kind].as_str().unwrap()
            );
            let mut new = json!({"image":image,"replicas":replicas,"port":8080,"routes":[route],"health_path":health});
            let mut patch = json!({"image":image});
            if kind == "api" {
                new["env"] = json!({"MONGODB_MAX_POOL_SIZE":"8"});
                new["addon_env"] =
                    json!({"mongodb":{"uri":"MONGODB_URI","database":"MONGODB_DATABASE"}});
                new["otlp"] = json!({});
                patch["otlp"] = json!({});
                if !org.is_empty() {
                    new["env"]["NYXID_ORG_ID"] = json!(org);
                    patch["env"] = json!({"NYXID_ORG_ID":org});
                }
            }
            assert_eq!(create["services"][&name], new);
            assert_eq!(update["services"][&name], patch);
        }
        let mut changed = create.clone();
        changed["surplus"] = json!("unowned");
        assert!(manifest_digests(&target, &changed).is_err());
    }
}

#[test]
fn long_app_and_unsuitable_package_names_use_stable_hashes() {
    let long = "x".repeat(40);
    let second = format!("{}y", "x".repeat(39));
    let mut prefixes = std::collections::BTreeSet::new();
    for app in [&long[..], &second, "tenant-service"] {
        let t = deployment_target("Owner/Repo", "apps", app, "").unwrap();
        assert_eq!(t.prefix.len(), 20);
        assert!(t.prefix.starts_with("app-"));
        assert!(prefixes.insert(t.prefix));
    }
    for repo in ["my--app", "my__app", ".github"] {
        let target = deployment_target(&format!("OctoCat/{repo}"), "apps", "sample", "").unwrap();
        let suffix = target
            .image_prefix
            .strip_prefix("ghcr.io/octocat/app-")
            .unwrap();
        assert_eq!(suffix.len(), 16);
        assert!(suffix.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}

#[test]
fn rejects_invalid_targets_and_mutable_or_incomplete_images() {
    for (repo, project, app, org) in [
        ("owner/repo", "apps", "nyx", ""),
        ("owner/repo", "apps", &"a".repeat(41), ""),
        ("owner/repo", "apps", "a/b", ""),
        ("owner/repo", "P", "ok", ""),
        ("owner/repo", "apps", "ok", "id?org_id=x"),
        ("../example", "apps", "ok", ""),
        ("owner-/repo", "apps", "ok", ""),
        ("owner/repo", "-bad", "ok", ""),
    ] {
        assert!(deployment_target(repo, project, app, org).is_err());
    }
    let target = deployment_target("owner/repo", "apps", "ok", "").unwrap();
    for digests in [
        json!({"web":"latest"}),
        json!({"api":"sha256:ab"}),
        json!({"web":format!("sha256:{}","A".repeat(64))}),
    ] {
        assert!(image_specs(&target, &digests)
            .unwrap_err()
            .to_string()
            .contains("web"));
    }
}
