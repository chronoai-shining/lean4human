use super::*;
use serde::{Deserialize, Serialize};
use summer_web::extractor::Component;
use utoipa::{OpenApi, ToSchema};

#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum Layout {
    Workspace,
    Gallery,
    Focus,
    Corporate,
}
#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum Theme {
    Nyx,
    Cma,
    Chronoai,
}
/// The trusted service identity published to hosted NyxID users.
#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentService {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_slug: Option<String>,
}
impl AgentService {
    // verus-boundary 78ba845879e3b58e800c552426278caab34e4ac882bde1b7193526f3342cb01b Reads NyxID environment values, converts strings for valid_identifier and identity::ident, and constructs the service binding selected by config_policy::service.
    pub fn from_settings(env: &Settings) -> std::result::Result<Option<Self>, Box<dyn Error>> {
        let primary = env.get("NYXID_SERVICE_ID");
        let slug = env.get("NYXID_CATALOG_SLUG");
        let catalog_id = env.get("NYXID_CATALOG_SERVICE_ID");
        let valid_slug =
            slug.is_some_and(|slug| config_policy::valid_identifier(slug.as_bytes(), false));
        use config_policy::Service;
        match config_policy::service(
            primary.is_some(),
            slug.is_some(),
            catalog_id.is_some(),
            valid_slug,
            catalog_id.is_some_and(|id| identity::ident(id)),
        ) {
            Service::Direct => Ok(primary.map(|id| Self {
                id: id.clone(),
                catalog_slug: None,
            })),
            Service::Catalog => Ok(Some(Self {
                id: catalog_id.expect("complete catalog binding").clone(),
                catalog_slug: slug.cloned(),
            })),
            Service::Incomplete => {
                Err("configure both NyxID catalog settings and proxy identity".into())
            }
            Service::Invalid => Err("invalid NyxID catalog slug or service ID".into()),
        }
    }
}
#[derive(Clone, Deserialize, Serialize, ToSchema)]
pub struct AppConfig {
    #[schema(min_length = 1, max_length = 80)]
    name: String,
    #[serde(rename = "permissionNamespace")]
    pub permission_namespace: String,
    #[schema(inline)]
    layout: Layout,
    #[schema(inline)]
    theme: Theme,
    #[serde(default)]
    assistant: bool,
    #[serde(
        rename = "agentService",
        skip_deserializing,
        skip_serializing_if = "Option::is_none"
    )]
    pub agent_service: Option<AgentService>,
}
impl AppConfig {
    // verus-boundary c87c65b220976db21048f9e568713a92a0c23aee61bef45c1807e91093e8fcac Deserializes the deployment JSON, counts and trims Unicode scalars, and parses the environment flag before applying verified name, valid_identifier and assistant decisions.
    pub fn parse(value: Value, env: &Settings) -> std::result::Result<Self, Box<dyn Error>> {
        let mut config: Self = serde_json::from_value(value)?;
        if !config_policy::name(
            config.name.trim().chars().count(),
            config.name.chars().any(char::is_control),
        ) {
            return Err("invalid app.config.json name".into());
        }
        config.name = config.name.trim().into();
        let namespace = config.permission_namespace.as_bytes();
        if !config_policy::valid_identifier(namespace, true) {
            return Err("invalid app.config.json permissionNamespace".into());
        }
        let enabled = env
            .get("NYX_ASSISTANT_ENABLED")
            .map(|v| v.parse())
            .transpose()?;
        config.assistant = config_policy::assistant(enabled);
        Ok(config)
    }
}
#[derive(Serialize, ToSchema)]
struct Health {
    status: &'static str,
}
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct Identity {
    subject: String,
    service_id: String,
}
#[utoipa::path(get,path="/api/healthz",responses((status=200,description="Service is ready",body=Health)))]
// verus-boundary 8257207202d623f08ff1cd9edc04ee6f7703da56d00b7bdb63444445ab4b13c9 Encodes the HTTP readiness response.
async fn health() -> Json<Health> {
    Json(Health { status: "ok" })
}
/// Read the app name and default appearance
#[utoipa::path(get,path="/api/app",operation_id="getAppConfig",responses((status=200,description="Published application defaults",body=AppConfig)))]
// verus-boundary cb729878c48ad689c255b59d3abb713403ee110c74b5871bdc80f2f03c48ef08 Obtains the Summer App component and serializes its configured settings as an Axum JSON response.
async fn app_config(Component(a): Component<App>) -> Json<AppConfig> {
    Json(a.config.clone())
}
/// Read the caller's verified NyxID identity
#[utoipa::path(get,path="/api/v1/me",operation_id="getMyIdentity",security(("NyxIDProxy"=[])),responses((status=200,description="Verified caller",body=Identity),(status=401,description="Invalid assertion"),(status=503,description="Identity service unavailable")))]
// verus-boundary 99d7c3c52eced405108a0153fe14ac4d0e24f0067d0f57d6501ded6ade3a4f99 Obtains verified identity claims through the HTTP identity client and serializes the subject and service ID.
async fn me(State(a): State<App>, h: HeaderMap) -> Result<Json<Identity>> {
    let c = auth::account_assertion(&a, &h).await?;
    Ok(Json(Identity {
        subject: c["sub"].as_str().unwrap().into(),
        service_id: c["nyx_service_id"].as_str().unwrap().into(),
    }))
}
#[derive(OpenApi)]
#[openapi(paths(health, app_config, me, presence::read, presence::renew, live::research_presence, live::binding::access, github::status, github::unlink, github::stop_delegation, github::start, github::callback, contributions::list, contributors::read, honors::read, leaderboard::read,
    research_org::account::get_affiliation, research_org::account::put_affiliation, research_org::account::put_profile,
    research_org::directory, research_org::board, research_org::profile, catalog_backup::download, permissions::read, permissions::update, permissions::options, permissions::read_service_account_grant, permissions::update_service_account_grant),
    components(schemas(stats_redis::ResearchPresence, stats_redis::FamilyCount, live::binding::ResearchAccess)),
    components(schemas(Health, AppConfig, Identity, presence::Sample, github::Status, github::Authorization, github::Identity,
        contributions::ContributionPage, contributions::Contribution, leaderboard::Leaderboard, leaderboard::Rankings, leaderboard::LeaderboardEntry, leaderboard::CategoryEntry,
        leaderboard::RepresentativeSolution, leaderboard::RecentHighlight, leaderboard::LeaderboardTotals,
        research_org::OrganizationRank, research_org::OrganizationBoard, research_org::OrganizationWork, research_org::OrganizationProfile,
        research_org::OrganizationDirectory, research_org::DirectoryEntry, research_org::ResearchSubject, research_org::OrganizationAuthor,
        research_org::account::ResearchOrganizationChoice, research_org::account::AffiliationResponse, research_org::account::AffiliationUpdate, research_org::account::ProfileUpdate,
        contributors::PublicContributorProfile, contributors::ContributorWork, proofs::ProofHonorsTotals,
        catalog_policy::HonorCategory, catalog_policy::HonorClassification, catalog_policy::MilestoneKind, catalog_policy::MilestoneVisibility,
        catalog_policy::MilestoneTargetKind, honors::AccountHonors, honors::ProofHonors, honors::LatestEvidence,
        honors::HonorMilestone, honors::HonorEvidenceRef, papers::activity::PaperHonors,
        papers::activity::PaperLatestEvidence, papers::activity::PaperHonorRole, papers::PaperEdgeCounts, papers::HonorRestriction,
        permissions::OrganizationPermissions, permissions::ActionPermissions, permissions::Edit, permissions::ClaimOptions, permissions::ServiceAccountGrant, permissions::ServiceAccountGrantUpdate)),
    servers((url = "/")))]
struct Catalog;
// verus-boundary f1c3c99cc7a095ade8e817b171d1ebeeb0e67a8e5592132c5fe72f8d224179d8 Combines deployed routes, component schemas and the registered community write policy in the service discovery document.
pub fn document(config: &AppConfig) -> Value {
    let mut spec = serde_json::to_value(
        Catalog::openapi()
            .merge_from(problems::ProblemCatalog::openapi())
            .merge_from(votes::VoteCatalog::openapi())
            .merge_from(agent_disclosures::DisclosureCatalog::openapi())
            .merge_from(papers::openapi()),
    )
    .unwrap();
    spec["info"] = json!({"title":config.name,"version":"1.0.0",
        "description":"Agents include agentDisclosure in each community write. Each participating agent supplies its tool, confirmed runtime model and short role."});
    let discussions: Value =
        serde_json::from_str(include_str!("discussion-openapi.json")).expect("discussion catalog");
    for k in ["securitySchemes", "responses"] {
        spec["components"][k] = json!({});
    }
    let publishing: Value = serde_json::from_str(include_str!("publishing-openapi.json"))
        .expect("problem publishing catalog");
    for mut feature in [discussions, publishing] {
        for path in [
            "/paths",
            "/components/schemas",
            "/components/responses",
            "/components/securitySchemes",
        ] {
            if let Some(entries) = feature.pointer_mut(path).and_then(Value::as_object_mut) {
                spec.pointer_mut(path)
                    .unwrap()
                    .as_object_mut()
                    .unwrap()
                    .append(entries);
            }
        }
    }
    spec["components"]["securitySchemes"]["GitHubWebhookHmac"] = json!({
        "type": "apiKey",
        "in": "header",
        "name": "X-Hub-Signature-256",
        "description": "GitHub HMAC-SHA256 over the original request bytes."
    });
    let proofs: Value =
        serde_json::from_str(include_str!("proof-openapi.json")).expect("proof catalog");
    for (path, operation) in proofs.as_object().unwrap() {
        spec["paths"][path] = operation.clone();
    }
    spec["components"]["securitySchemes"]["NyxIDGrantDelegation"] = json!({
        "type": "apiKey", "in": "header", "name": "X-NyxID-Delegation-Token",
        "description": "A short-lived account:read token injected by the designated NyxID service connection."
    });
    describe_agent_submissions(&mut spec);
    spec
}

// Request schemas are also reused in nested business objects. Extend a request-only
// variant and its top-level alternatives, preserving all nested payload contracts.
// verus-boundary 4b66108f2ee77581b5a00b95e334f35ce4cf97c223d33fafad9194edd6069c2d Copies referenced JSON object and composition schemas for original write requests while preserving nested resource schemas.
fn extend_submission_schema(schema: &mut Value, schemas: &mut serde_json::Map<String, Value>) {
    if let Some(name) = schema["$ref"]
        .as_str()
        .and_then(|r| r.strip_prefix("#/components/schemas/"))
    {
        let variant = format!("AgentInput{name}");
        if !schemas.contains_key(&variant) {
            let mut definition = schemas
                .get(name)
                .expect("registered request schema")
                .clone();
            extend_submission_schema(&mut definition, schemas);
            schemas.insert(variant.clone(), definition);
        }
        schema["$ref"] = json!(format!("#/components/schemas/{variant}"));
        return;
    }
    schema["properties"]["agentDisclosure"] =
        json!({"$ref": "#/components/schemas/InlineAgentDisclosure"});
    for keyword in ["oneOf", "anyOf", "allOf"] {
        if let Some(alternatives) = schema.get_mut(keyword).and_then(Value::as_array_mut) {
            for alternative in alternatives {
                extend_submission_schema(alternative, schemas);
            }
        }
    }
}

// verus-boundary a89b3c1c1a61936bc665fe7ce03e9c0fd768f5ab72a06d2ac4a82f83448e9cc6 Reads registered HTTP paths, methods and security options and describes the fields and response header on each applicable OpenAPI operation.
fn describe_agent_submissions(spec: &mut Value) {
    let mut schemas = spec["components"]["schemas"].take();
    let definitions = schemas.as_object_mut().expect("OpenAPI component schemas");
    for (path, item) in spec["paths"].as_object_mut().expect("OpenAPI paths") {
        let community = path.starts_with("/api/v1/")
            && path != "/api/v1/account/presence"
            && !path.starts_with("/api/v1/account/agent-disclosures/");
        for (method, operation) in item.as_object_mut().expect("OpenAPI path item") {
            let write = matches!(method.as_str(), "put" | "patch" | "post" | "delete");
            if !config_policy::agent_submission_operation(community, write) {
                continue;
            }
            let browser = operation["security"].as_array().is_some_and(|options| {
                options
                    .iter()
                    .any(|option| option.get("BrowserSession").is_some())
            });
            let body = &mut operation["requestBody"];
            let schema = &mut body["content"]["application/json"]["schema"];
            if schema.is_null() {
                *schema = json!({"type":"object","additionalProperties":false});
            }
            extend_submission_schema(schema, definitions);
            body["description"] = json!("Agents must send agentDisclosure.agents in this request, including on commands without other fields. One row per participant: tool (1–32 characters), confirmed model (1–64), role (1–80). If any model is unavailable, stop before submitting.");
            if !browser {
                require_agent_attachment(body);
            }
            if let Some(responses) = operation["responses"].as_object_mut() {
                for (status, response) in responses {
                    if status.starts_with('2') {
                        response["headers"]["X-Agent-Disclosure-Id"] = json!({
                            "description":"Owner-only receipt for the attached agent information, when supplied.",
                            "schema":{"type":"string","format":"uuid"}
                        });
                    }
                }
            }
        }
    }
    spec["components"]["schemas"] = schemas;
}

// verus-boundary c91a9df3808ae2d5711deb546c048ea56ab563c33733fdded362b52c9e02736e Marks the JSON request body and its agentDisclosure property as required in an Agent operation schema.
fn require_agent_attachment(body: &mut Value) {
    // A sibling required keyword also applies to a referenced schema in OpenAPI 3.1.
    let schema = &mut body["content"]["application/json"]["schema"];
    if schema.get("required").is_none() {
        schema["required"] = json!([]);
    }
    let required = schema["required"]
        .as_array_mut()
        .expect("required field names");
    if !required.iter().any(|field| field == "agentDisclosure") {
        required.push(json!("agentDisclosure"));
    }
    body["required"] = json!(true);
}

// OpenAPI security alternatives are OR-ed. Schemes within an alternative are AND-ed.
// verus-boundary 32b79cfaddc53e59a325858b932997add7c04f1436611da5e75f69ffb3e5d643 Reads the number of OpenAPI security schemes and their empty-scope arrays for the verified NyxID proxy and delegation decision.
fn nyxid_security(requirement: &Value) -> bool {
    requirement.as_object().is_some_and(|schemes| {
        let has_empty_scopes = |key| {
            schemes
                .get(key)
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
        };
        config_policy::nyxid_security_alternative(
            schemes.len(),
            has_empty_scopes("NyxIDProxy"),
            has_empty_scopes("NyxIDDelegation"),
            has_empty_scopes("NyxIDForwardedBearer"),
        )
    })
}

// verus-boundary b1b27ffbe4e05fa2a21658cebc187a5285a7fb8e2d3f172e4de55d57076f8cc9 Filters the operations offered to signed NyxID agents and projects required inline metadata on their community writes.
fn nyxid_document(mut spec: Value) -> Value {
    let default_security = spec.get("security").cloned();
    // Each published operation below carries its effective security, including inherited rules.
    spec.as_object_mut().unwrap().remove("security");
    spec["paths"].as_object_mut().unwrap().retain(|path, item| {
        let mut has_operation = false;
        item.as_object_mut().unwrap().retain(|method, operation| {
            if !matches!(
                method.as_str(),
                "get" | "put" | "post" | "delete" | "options" | "head" | "patch" | "trace"
            ) {
                return true;
            }
            if let Some(security) = operation.get("security").or(default_security.as_ref()) {
                let Some(alternatives) = security.as_array() else {
                    return false;
                };
                let allowed: Vec<_> = alternatives
                    .iter()
                    .filter(|rule| nyxid_security(rule))
                    .cloned()
                    .collect();
                if !config_policy::discoverable_operation(alternatives.len(), allowed.len()) {
                    return false;
                }
                operation["security"] = Value::Array(allowed);
            }
            let community = path.starts_with("/api/v1/")
                && path != "/api/v1/account/presence"
                && !path.starts_with("/api/v1/account/agent-disclosures/");
            let write = matches!(method.as_str(), "post" | "put" | "patch" | "delete");
            if config_policy::agent_submission_operation(community, write) {
                if let Some(body) = operation.get_mut("requestBody") {
                    require_agent_attachment(body);
                }
            }
            has_operation = true;
            true
        });
        has_operation
    });
    spec
}

// verus-boundary c0695d109c80640c5fd103c375ba2aad5b93528adade0743680a03aaf07d4cb2 Registers the public and NyxID OpenAPI document and API handlers on the Axum router.
pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/healthz", get(health))
        .route("/api/app", get(app_config))
        .route("/api/v1/me", get(me))
        .route(
            "/api/openapi.json",
            get(|State(a): State<App>| async move { Json(a.spec.clone()) }),
        )
        .route(
            "/api/nyxid/openapi.json",
            get(|State(a): State<App>| async move { Json(nyxid_document(a.spec.clone())) }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_schemas_show_inline_participants_at_the_root_only() {
        let config: AppConfig =
            serde_json::from_str(include_str!("../../app.config.json")).unwrap();
        let public = document(&config);
        let proxy = nyxid_document(public.clone());
        for (path, item) in proxy["paths"].as_object().unwrap() {
            if !path.starts_with("/api/v1/") {
                continue;
            }
            for method in ["post", "put", "patch", "delete"] {
                let Some(operation) = item.get(method) else {
                    continue;
                };
                let body = &operation["requestBody"];
                assert_eq!(body["required"], true, "{method} {path}");
                let schema = &body["content"]["application/json"]["schema"];
                assert!(
                    schema["required"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("agentDisclosure")),
                    "{method} {path}"
                );
            }
        }
        let content = "/requestBody/content/application~1json/schema";
        let thread = "/api/v1/threads";
        let reference = proxy["paths"][thread]["post"].pointer(content).unwrap()["$ref"]
            .as_str()
            .unwrap();
        let choices = proxy.pointer(reference.trim_start_matches('#')).unwrap()["oneOf"]
            .as_array()
            .unwrap();
        for choice in choices {
            assert_eq!(choice["additionalProperties"], false);
            assert_eq!(
                choice["properties"]["agentDisclosure"]["$ref"],
                "#/components/schemas/InlineAgentDisclosure"
            );
        }
        assert!(
            public["components"]["schemas"]["CreateDiscussionThread"]["oneOf"][0]["properties"]
                .get("agentDisclosure")
                .is_none()
        );
        assert!(public["paths"][thread]["post"].pointer(content).unwrap()["required"].is_null());
        let claim = &proxy["paths"]["/api/v1/papers/review-task"]["post"];
        assert_eq!(
            claim.pointer(content).unwrap()["properties"]["agentDisclosure"]["$ref"],
            "#/components/schemas/InlineAgentDisclosure"
        );
        assert!(public["paths"]["/api/github/webhook"]["post"]
            .get("requestBody")
            .and_then(|b| b.get("description"))
            .is_none_or(|v| !v.as_str().unwrap_or("").contains("agentDisclosure")));
    }

    #[test]
    fn discovery_respects_inherited_security_and_operation_overrides() {
        let spec = json!({
            "security": [{"BrowserSession": []}],
            "paths": { "/entries": {
                "get": {},
                "post": {"security": [
                    {"NyxIDProxy": []},
                    {"NyxIDProxy": [], "NyxIDDelegation": []},
                    {"NyxIDProxy": [], "NyxIDForwardedBearer": []},
                    {"NyxIDDelegation": []},
                    {"NyxIDForwardedBearer": []},
                    {"NyxIDProxy": [], "NyxIDDelegation": [], "BrowserSession": []}
                ]},
                "put": {"security": [{"NyxIDProxy": [], "BrowserSession": []}]},
                "head": {"security": []}
            }}
        });
        let catalog = nyxid_document(spec);
        assert_eq!(
            catalog["paths"]["/entries"],
            json!({
                "post": {"security": [
                    {"NyxIDProxy": []},
                    {"NyxIDProxy": [], "NyxIDDelegation": []},
                    {"NyxIDProxy": [], "NyxIDForwardedBearer": []}
                ]},
                "head": {"security": []}
            })
        );
    }
}
