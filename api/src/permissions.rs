use super::*;
use axum::{extract::Path, http::Method};
use casbin::{CoreApi, DefaultModel, Enforcer, MemoryAdapter, MgmtApi};
use mongodb::{
    bson::doc,
    error::{ErrorKind, WriteFailure},
    Collection,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tokio::sync::Mutex;
use utoipa::ToSchema;

pub(crate) mod decision;

pub use decision::{Action, Principal};

impl Action {
    // verus-boundary dabb871ad1c5e2bd7e241d454ad875662e3be578f5241fecb1f9ab33ba29d4f6 Constructs the public action declaration using registered_action with empty roles and independent agent grants.
    pub const fn new(id: &'static str) -> Self {
        decision::registered_action(id, &[], false)
    }

    // verus-boundary 1e213485b23e68f47aaa07d25237642a6adc0dc9517aa3bc2cb73a331d8502e4 Packages the static role list and inheritance flag alongside the public constructor's action ID in the template action registry.
    pub const fn legacy(
        id: &'static str,
        default_roles: &'static [&'static str],
        legacy_shared_roles: bool,
    ) -> Self {
        Self {
            default_roles,
            legacy_shared_roles,
            ..Self::new(id)
        }
    }

    // verus-boundary ad9585819d3c953dcc1047e9798deafb7d18a4a3a5e02e2d26af090da6e5941b Formats the deployment's configured service namespace and registered action ID into a NyxID scope string.
    pub fn scope(&self, app: &App) -> String {
        format!("{}:{}", app.config.permission_namespace, self.id)
    }
}

pub const MODERATE_COMMENTS: Action =
    Action::legacy("discussion.moderate-comments", &["admin"], false);
pub const CREATE_THREAD: Action =
    Action::legacy("discussion.create-thread", &["admin", "member"], true);
pub const READ_PROBLEMS: Action = Action::legacy("problem.read", &["admin"], true);
pub const EDIT_PROBLEMS: Action = Action::legacy("problem.edit", &["admin"], true);
pub const PUBLISH_PROBLEMS: Action = Action::legacy("problem.publish", &["admin"], true);
pub const REVIEW_PROBLEMS: Action = Action::legacy("problem.review", &["admin"], true);
pub const REVIEW_PROOFS: Action = Action::legacy("proof.review", &["admin"], true);
pub const MODERATE_PAPERS: Action = Action::new("paper.moderate");
pub const ACTIONS: &[&Action] = &[
    &MODERATE_COMMENTS,
    &CREATE_THREAD,
    &READ_PROBLEMS,
    &EDIT_PROBLEMS,
    &PUBLISH_PROBLEMS,
    &REVIEW_PROBLEMS,
    &REVIEW_PROOFS,
    &MODERATE_PAPERS,
];
const ROLES: [&str; 3] = ["admin", "member", "viewer"];
const CONFLICT: ApiError = ApiError(StatusCode::CONFLICT, "policy_conflict");
const POLICY_ERROR: ApiError = ApiError(StatusCode::INTERNAL_SERVER_ERROR, "invalid_policy");
const MODEL: &str = r#"
[request_definition]
r = kind, subject, org, act
[policy_definition]
p = kind, subject, org, act
[policy_effect]
e = some(where (p.eft == allow))
[matchers]
m = r.kind == p.kind && r.subject == p.subject && r.org == p.org && r.act == p.act
"#;

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Grant {
    action: String,
    roles: Vec<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, ToSchema)]
#[serde(rename_all = "lowercase")]
enum Claim {
    Roles,
    Groups,
    Permissions,
}

impl Claim {
    // verus-boundary 8c9dc99653747467d6339f94d6d87987321a52532069c582c3fe8d025a656bfc Maps the deserialized claim kind to its roles, groups or permissions JSON property name.
    fn field(self) -> &'static str {
        match self {
            Self::Roles => "roles",
            Self::Groups => "groups",
            Self::Permissions => "permissions",
        }
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, ToSchema)]
#[serde(untagged, deny_unknown_fields)]
enum ProxyCondition {
    Exact(#[schema(inline)] ExactClaim),
    Combined(ClaimAlternatives),
    AnyOf(ClaimPaths),
}

#[derive(Clone, Deserialize, Serialize, PartialEq, ToSchema)]
#[serde(deny_unknown_fields)]
struct ExactClaim {
    claim: Claim,
    value: String,
}

/// Every configured field must match at least one of its exact signed values.
#[derive(Clone, Deserialize, Serialize, PartialEq, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(min_properties = 1)]
struct ClaimAlternatives {
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "selected_values"
    )]
    #[schema(min_items = 1)]
    roles: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "selected_values"
    )]
    #[schema(min_items = 1)]
    groups: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "selected_values"
    )]
    #[schema(min_items = 1)]
    permissions: Vec<String>,
}

/// Match all fields in at least one path.
#[derive(Clone, Deserialize, Serialize, PartialEq, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ClaimPaths {
    #[schema(min_items = 1)]
    any_of: Vec<ClaimAlternatives>,
}

// verus-boundary 6a5efdda3335e52d365baf7d9135402157f17d4ea954e5a572cc945701f53a40 Deserializes the Serde field and maps the verified selected_claim_values result to its schema error.
fn selected_values<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<String>, D::Error> {
    let values = Vec::<String>::deserialize(d)?;
    decision::selected_claim_values(values)
        .ok_or_else(|| serde::de::Error::custom("choose at least one value for this field"))
}

impl ClaimAlternatives {
    // verus-boundary 30f78e9e9507a3b2402c0bb39577f15a7f721f17e6af6ce5815de4c3a2025d50 Passes each populated Serde claim field and its callback observation to the verified claim_path decision.
    fn every_field(&self, accepts: impl Fn(Claim, &[String]) -> bool) -> bool {
        let selected =
            |claim, values: &[String]| (!values.is_empty()).then(|| accepts(claim, values));
        access_policy::claim_path(
            selected(Claim::Roles, &self.roles),
            selected(Claim::Groups, &self.groups),
            selected(Claim::Permissions, &self.permissions),
        )
    }

    // verus-boundary 513a96674de9a5db00a476568eb757f716702e8d6b9033cb650ad8d53fb553b3 Feeds UTF-8 strings from the roles, groups and permissions DTO to evaluate_claims and valid_claim_value.
    fn valid(&self) -> bool {
        self.every_field(|_, values| {
            decision::evaluate_claims(values, true, |value| valid_value(value))
        })
    }
}

impl ProxyCondition {
    // verus-boundary e7de65e7b9ab756915f904ae658614596cc1315101f23cb026704614e49aab79 Dispatches the untagged Serde variant to valid_claim_value, claim_path or the verified all-of evaluate_claims and valid_claim_alternatives.
    fn valid(&self) -> bool {
        match self {
            Self::Exact(exact) => valid_value(&exact.value),
            Self::Combined(fields) => fields.valid(),
            Self::AnyOf(paths) => decision::valid_claim_alternatives(
                paths.any_of.len(),
                decision::evaluate_claims(&paths.any_of, true, ClaimAlternatives::valid),
            ),
        }
    }

    // verus-boundary bdf0ce3f91585394045250fa08561ce077946d66c8977f22c5caacd6b7bfadc8 Reads signed JSON arrays by claim name and supplies value equality observations to evaluate_claims, signed_claim_matches and claim_path.
    fn matches(&self, claims: &Value) -> bool {
        let matches_field = |claim: Claim, alternatives: &[String]| {
            claims[claim.field()].as_array().is_some_and(|values| {
                decision::signed_claim_matches(
                    decision::evaluate_claims(values, true, Value::is_string),
                    decision::evaluate_claims(values, false, |value| {
                        decision::evaluate_claims(alternatives, false, |required| {
                            value.as_str() == Some(required.as_str())
                        })
                    }),
                )
            })
        };
        match self {
            Self::Exact(exact) => matches_field(exact.claim, std::slice::from_ref(&exact.value)),
            Self::Combined(fields) => fields.every_field(matches_field),
            Self::AnyOf(paths) => decision::evaluate_claims(&paths.any_of, false, |path| {
                path.every_field(matches_field)
            }),
        }
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Policy {
    #[serde(rename = "_id")]
    organization: String,
    revision: i64,
    overrides: Vec<Grant>,
    #[serde(default)]
    agent_overrides: BTreeMap<String, Option<Vec<String>>>,
    #[serde(default)]
    proxy_conditions: std::collections::BTreeMap<String, ProxyCondition>,
    #[serde(default)]
    service_accounts: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    verified_service_accounts: BTreeMap<String, BTreeMap<String, String>>,
}

impl Policy {
    // verus-boundary b07049bc983e67e4c01012e95aa68fa629abeec67e3a6ca508a68a866947c286 Obtains the typed organizationPermissions collection from MongoDB.
    fn collection(a: &App) -> Collection<Self> {
        a.store.db.collection("organizationPermissions")
    }

    // verus-boundary eb6c50f9cdc0675ab852679715a6c07a89bf59ced31b1b3d620c1a55857c172c Reads a MongoDB policy by organization key and supplies the empty revision-zero document when absent.
    async fn read(a: &App, organization: &str) -> Result<Self> {
        Ok(Self::collection(a)
            .find_one(doc! {"_id": organization})
            .await?
            .unwrap_or_else(|| Self {
                organization: organization.into(),
                revision: 0,
                overrides: vec![],
                agent_overrides: Default::default(),
                proxy_conditions: Default::default(),
                service_accounts: Default::default(),
                verified_service_accounts: Default::default(),
            }))
    }

    // verus-boundary fed729a9110dbe5c14d7455a7ece407bb5eef4da2c94241e8755250cf09e26e7 Reads the action's MongoDB role override and converts the verified effective_roles selection into borrowed role strings.
    fn roles(&self, action: &Action) -> (Vec<&str>, bool) {
        let grant = self
            .overrides
            .iter()
            .find(|grant| grant.action == action.id);
        let (roles, overridden) =
            decision::effective_roles(grant.map(|g| g.roles.as_slice()), action.default_roles);
        match roles {
            decision::Roles::Stored(roles) => {
                (roles.iter().map(String::as_str).collect(), overridden)
            }
            decision::Roles::Default(roles) => (roles.to_vec(), overridden),
        }
    }

    // verus-boundary eeb09a1842c1a0da8c46150997a06b10453396373e96e8e737a8389984f7bd42 Loads the nullable stored override and serializes the verified explicit, browser or default agent_roles selection.
    fn agent_roles(&self, action: &Action) -> (Vec<&str>, bool) {
        use decision::AgentRoles;
        match decision::agent_roles(
            self.agent_overrides.get(action.id).map(Option::as_ref),
            action.legacy_shared_roles,
        ) {
            AgentRoles::Explicit(roles) => (roles.iter().map(String::as_str).collect(), true),
            AgentRoles::Browser => self.roles(action),
            AgentRoles::Defaults => (action.default_agent_roles().to_vec(), false),
        }
    }

    // verus-boundary ad556385cbb57b7d5fb5095c10a3f199a64b9726ccf0484abb16e5b214d1c327 Reads an optional list from the stored action-to-service-account map as a borrowed slice.
    fn service_account_subjects(&self, action: &Action) -> &[String] {
        self.service_accounts
            .get(action.id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    // verus-boundary 74e41f57f4dc46f89a693260c0ca0d04573bccf13e0241975406003020f4dffc Looks up the action's issuer-indexed candidate account entries in the stored map.
    fn verified_accounts(&self, action: &Action) -> Option<&BTreeMap<String, String>> {
        self.verified_service_accounts.get(action.id)
    }

    // verus-boundary 19f5395ca81adc1fe223be1954c408144b1cfcea29bd5b66787e6d8b9250e2a7 Writes the next_revision result through the MongoDB unique-key insert or revision-matched replace API and maps database conflicts.
    async fn save(mut self, a: &App, expected_revision: i64) -> Result<Self> {
        self.revision = decision::next_revision(self.revision).ok_or(POLICY_ERROR)?;
        let collection = Self::collection(a);
        if expected_revision == 0 {
            if let Err(error) = collection.insert_one(&self).await {
                if matches!(error.kind.as_ref(), ErrorKind::Write(WriteFailure::WriteError(e)) if e.code == 11000)
                {
                    return Err(CONFLICT);
                }
                return Err(error.into());
            }
        } else if collection
            .replace_one(
                doc! {"_id": &self.organization, "revision": expected_revision},
                &self,
            )
            .await?
            .matched_count
            == 0
        {
            return Err(CONFLICT);
        }
        Ok(self)
    }

    // verus-boundary 01196dd77cc49503e8c3406a6a38cc6f378e4cb184fbcdd1cc91e4254cf7f988 Registers the effective_roles, agent_roles and account mappings as organization-scoped tuples in the Casbin enforcer.
    async fn enforcer(&self, actions: &[&Action]) -> casbin::Result<Enforcer> {
        let model = DefaultModel::from_str(MODEL).await?;
        let mut enforcer = Enforcer::new(model, MemoryAdapter::default()).await?;
        for action in actions {
            let roles = self
                .roles(action)
                .0
                .into_iter()
                .map(Principal::OrganizationRole);
            let agents = self
                .agent_roles(action)
                .0
                .into_iter()
                .map(Principal::AgentRole);
            let accounts = self
                .service_account_subjects(action)
                .iter()
                .map(|id| Principal::ServiceAccount(id));
            for principal in roles.chain(agents).chain(accounts) {
                let (kind, subject) = principal.fields();
                enforcer
                    .add_policy(vec![
                        kind.into(),
                        subject.into(),
                        self.organization.clone(),
                        action.id.into(),
                    ])
                    .await?;
            }
        }
        Ok(enforcer)
    }

    // verus-boundary 4d429a09187f476b1ac34186bbded51ddfaaf65f06c8b40adc39710893326bfc Serializes the effective grants and revision into the authenticated HTTP response, using grant_management_enabled to expose the issuer-backed account list.
    fn view(self, subject: String, app: &App) -> Json<OrganizationPermissions> {
        let actions = app
            .actions
            .iter()
            .map(|action| {
                let (roles, overridden) = self.roles(action);
                let (agent_roles, agent_roles_overridden) = self.agent_roles(action);
                ActionPermissions {
                    id: action.id,
                    default_roles: action.default_roles,
                    roles: roles.into_iter().map(str::to_owned).collect(),
                    overridden,
                    default_agent_roles: action.default_agent_roles(),
                    agent_roles: agent_roles.into_iter().map(str::to_owned).collect(),
                    agent_roles_overridden,
                    supports_proxy_condition: true,
                    proxy_condition: self.proxy_conditions.get(action.id).cloned(),
                    service_account_scope: action.scope(app),
                    service_account_subjects: self.service_account_subjects(action).to_vec(),
                    verified_service_account_subjects: proxy_grant_management(app).then(|| {
                        self.verified_accounts(action)
                            .into_iter()
                            .flat_map(BTreeMap::keys)
                            .cloned()
                            .collect()
                    }),
                }
            })
            .collect();
        Json(OrganizationPermissions {
            organization_id: self.organization,
            subject,
            current_role: "admin",
            roles: &ROLES,
            revision: self.revision,
            actions,
        })
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct OrganizationPermissions {
    organization_id: String,
    /// Verified subject of the signed-in administrator.
    subject: String,
    current_role: &'static str,
    /// NyxID organization roles available for this policy.
    roles: &'static [&'static str],
    revision: i64,
    actions: Vec<ActionPermissions>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct ActionPermissions {
    id: &'static str,
    default_roles: &'static [&'static str],
    /// Effective roles after applying the stored override.
    roles: Vec<String>,
    overridden: bool,
    default_agent_roles: &'static [&'static str],
    agent_roles: Vec<String>,
    agent_roles_overridden: bool,
    supports_proxy_condition: bool,
    proxy_condition: Option<ProxyCondition>,
    service_account_scope: String,
    service_account_subjects: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verified_service_account_subjects: Option<Vec<String>>,
}

// verus-boundary 76c6a8fd55ddad27da8fff75cd0e189318d4a4ccab8cb0d23dcf04cf5a4fce76 Borrows the UTF-8 bytes for the verified service_account_bytes grammar.
pub(crate) fn service_account_id(subject: &str) -> bool {
    decision::service_account_bytes(subject.as_bytes())
}

// Each check reads the authoritative Mongo document. Replicas can reuse their compiled
// Casbin model while its complete policy (including edits made directly in Mongo) matches.
#[derive(Default)]
pub struct PolicyCache(Mutex<Option<(Policy, Enforcer)>>);

// verus-boundary 4f25636202175ab013a205fbc4a82358083cf8e97b8dda0ce28fbd9622151d7b Reads the stored action condition and Casbin grant. Verified proxy_condition selects the condition by Principal kind; supplied signed JSON is matched before permitted combines the observation with the grant.
pub async fn allowed(
    a: &App,
    organization: &str,
    principal: Principal<'_>,
    action: &Action,
    verified_claims: Option<&Value>,
) -> Result<bool> {
    let valid = match principal {
        Principal::OrganizationRole(role) | Principal::AgentRole(role) => ROLES.contains(&role),
        Principal::ServiceAccount(subject) => service_account_id(subject),
    };
    if !decision::principal_in_organization(
        a.organization_id.as_deref() == Some(organization),
        valid,
    ) {
        return Ok(false);
    }
    let policy = Policy::read(a, organization).await?;
    let condition = decision::proxy_condition(principal, policy.proxy_conditions.get(action.id))
        .map(|condition| verified_claims.is_some_and(|claims| condition.matches(claims)));
    let mut cache = a.policy_cache.0.lock().await;
    let enforcer = match cache.as_ref() {
        Some((loaded, enforcer)) if *loaded == policy => enforcer,
        _ => {
            let enforcer = policy.enforcer(a.actions).await.map_err(|_| POLICY_ERROR)?;
            &cache.insert((policy, enforcer)).1
        }
    };
    let (kind, subject) = principal.fields();
    let granted = enforcer
        .enforce((kind, subject, organization, action.id))
        .map_err(|_| POLICY_ERROR)?;
    Ok(decision::permitted(granted, condition))
}

// verus-boundary 709aacd7b6e04568dbc632ff7c7623798d0d1e7ffa458fba6dff4e5f983f3431 Collects authenticated actor, organization and registered action facts for scoped_service_account, then dispatches Casbin and claim authorization.
pub async fn service_account_allowed(
    app: &App,
    actor: &auth::Actor,
    organization: &str,
    action: &Action,
) -> Result<bool> {
    if !decision::scoped_service_account(
        actor.kind == "service_account",
        app.organization_id.as_deref() == Some(organization),
        app.actions.iter().any(|entry| entry.id == action.id),
    ) {
        return Ok(false);
    }
    allowed(
        app,
        organization,
        Principal::ServiceAccount(&actor.user.subject),
        action,
        actor.permission_claims.as_ref(),
    )
    .await
}

// verus-boundary 987b5813367fdd4792bc4c115f6462c3e20634b3ae9501a5b1debb29ace21716 Registers the Axum methods and paths for permission management.
pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/v1/admin/permissions", get(read).put(update))
        .route("/api/v1/admin/permissions/claim-options", get(options))
        .route(
            "/api/v1/admin/permissions/actions/{action}/service-accounts/{subject}",
            get(read_service_account_grant).put(update_service_account_grant),
        )
        .layer(axum::extract::DefaultBodyLimit::max(8192))
}

#[derive(Serialize, ToSchema)]
pub(super) struct ServiceAccountGrant {
    revision: i64,
    allowed: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ServiceAccountGrantUpdate {
    revision: i64,
    allowed: bool,
}

// verus-boundary b40b3e3cf0f6d44750279507b48be6bc446da163cd17b812aa49c43580d5d610 Converts deployment browser, identity and organization configuration into inputs for grant_management_enabled.
fn proxy_grant_management(app: &App) -> bool {
    decision::grant_management_enabled(
        app.browser.is_some(),
        app.identity.configured(),
        app.organization_id
            .as_deref()
            .is_some_and(service_account_id),
    )
}

// verus-boundary 586c6679775e0018285a6a40e0506cf4fd975d31670a4f2ffb24f80c22bc0a43 Looks up the requested action in the deployment registry and maps grant_action's selection to the route result.
fn service_account_action(a: &App, action: &str, subject: &str) -> Result<&'static Action> {
    decision::grant_action(
        proxy_grant_management(a),
        service_account_id(subject),
        a.actions.iter().copied().find(|entry| entry.id == action),
    )
    .ok_or(MISSING)
}

#[utoipa::path(get, path="/api/v1/admin/permissions/actions/{action}/service-accounts/{subject}",
    operation_id="getServiceAccountActionGrant",
    security(("NyxIDProxy"=[], "NyxIDGrantDelegation"=[])),
    params(("action"=String, Path), ("subject"=String, Path)),
    responses((status=200, description="Current grant and policy revision", body=ServiceAccountGrant),
        (status=403, description="Requires a current personal administrator through the trusted NyxID connection"),
        (status=404, description="Grant management or action is unavailable")))]
// verus-boundary 4e246c5fc90a63f87e545dc58b439cf3f0fc7f3f512dded5e877354ab16170e8 Authenticates the administrator through NyxID and returns the named subject's MongoDB action membership and revision.
pub(super) async fn read_service_account_grant(
    State(a): State<App>,
    h: HeaderMap,
    Path((action, subject)): Path<(String, String)>,
) -> Result<Json<ServiceAccountGrant>> {
    let action = service_account_action(&a, &action, &subject)?;
    let org = a.organization_id.as_deref().ok_or(MISSING)?;
    auth::grant_administrator(&a, &h, org).await?;
    let policy = Policy::read(&a, org).await?;
    Ok(Json(ServiceAccountGrant {
        revision: policy.revision,
        allowed: policy.service_account_subjects(action).contains(&subject),
    }))
}

#[utoipa::path(put, path="/api/v1/admin/permissions/actions/{action}/service-accounts/{subject}",
    operation_id="updateServiceAccountActionGrant",
    security(("NyxIDProxy"=[], "NyxIDGrantDelegation"=[])),
    params(("action"=String, Path), ("subject"=String, Path)),
    request_body=ServiceAccountGrantUpdate,
    responses((status=200, description="Saved grant and policy revision", body=ServiceAccountGrant),
        (status=403, description="Requires a current organization administrator and verified ownership to grant access"),
        (status=404, description="Grant management or action is unavailable"),
        (status=409, description="Policy revision changed")))]
// verus-boundary 6f0e4664d9dfe07aaf05f3f6b2800b5da72be07d571ac93d86a183b924c1a428 Loads the issuing administrator and matching candidate row, applies grant_update and update_grant_membership, and performs the revision-bound MongoDB save.
pub(super) async fn update_service_account_grant(
    State(a): State<App>,
    h: HeaderMap,
    Path((action, subject)): Path<(String, String)>,
    Json(edit): Json<ServiceAccountGrantUpdate>,
) -> Result<Json<ServiceAccountGrant>> {
    let action = service_account_action(&a, &action, &subject)?;
    let org = a.organization_id.as_deref().ok_or(MISSING)?;
    let (issuer, _) = auth::grant_administrator(&a, &h, org).await?;
    let mut policy = Policy::read(&a, org).await?;
    let candidate = policy
        .verified_accounts(action)
        .and_then(|accounts| accounts.get(&subject))
        .is_some_and(|registered_issuer| registered_issuer == issuer);
    let accounts = policy.service_account_subjects(action);
    let current_position = accounts.iter().position(|account| account == &subject);
    use decision::GrantUpdate;
    let changed_accounts = match decision::grant_update(
        policy.revision,
        edit.revision,
        candidate,
        current_position.is_some(),
        edit.allowed,
    ) {
        GrantUpdate::Conflict => return Err(CONFLICT),
        GrantUpdate::UnverifiedAccount => return Err(DENIED),
        GrantUpdate::Unchanged => None,
        GrantUpdate::Grant => {
            let position = accounts
                .iter()
                .position(|account| account > &subject)
                .unwrap_or(accounts.len());
            Some(decision::update_grant_membership(
                policy
                    .service_accounts
                    .remove(action.id)
                    .unwrap_or_default(),
                position,
                Some(subject),
            ))
        }
        GrantUpdate::Revoke => Some(decision::update_grant_membership(
            policy
                .service_accounts
                .remove(action.id)
                .unwrap_or_default(),
            current_position.ok_or(DENIED)?,
            None,
        )),
    };
    if let Some(accounts) = changed_accounts {
        if !accounts.is_empty() {
            policy.service_accounts.insert(action.id.into(), accounts);
        }
        policy = policy.save(&a, edit.revision).await?;
    }
    Ok(Json(ServiceAccountGrant {
        revision: policy.revision,
        allowed: edit.allowed,
    }))
}

// verus-boundary ea5974980e7d838feed7415ac4df16709a86210f2eb47d8ee994bb6af8723711 Require live personal administrator membership through the signed service delegation or the pinned browser session.
pub(crate) async fn read_administrator(a: &App, h: &HeaderMap) -> Result<String> {
    if auth::proxy_request(h) {
        let org = a.organization_id.as_deref().ok_or(MISSING)?;
        return auth::monitoring_administrator(a, h, org).await;
    }
    let (_, actor) = administrator(a, h, &Method::GET).await?;
    auth::expected_subject(h, Some(&actor.user.subject), false, true)?;
    Ok(actor.user.subject)
}

// verus-boundary f7a717284f915993a8e3cbd8dc2d2216ef082e9b6de7070d5cb48937e8676ca7 Obtains an actor and its live organization role through NyxID, and maps browser_administrator to the HTTP authorization result.
pub(crate) async fn administrator<'a>(
    a: &'a App,
    h: &HeaderMap,
    method: &Method,
) -> Result<(&'a str, auth::Actor)> {
    let org = a.organization_id.as_deref().ok_or(MISSING)?;
    let actor = auth::actor(a, h, method).await?.ok_or(LOGIN)?;
    let browser = actor.kind == "browser";
    let administrator = browser && actor.role(a, org).await?.as_deref() == Some("admin");
    if !decision::browser_administrator(browser, administrator) {
        return Err(DENIED);
    }
    Ok((org, actor))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct ClaimOptions {
    organization_id: String,
    subject: String,
    roles: Vec<String>,
    groups: Vec<String>,
    permissions: Vec<String>,
}

// verus-boundary b38cc25841aa33e175ba34ed360e542d468364106f15e754ca5875f830a17945 Collects byte length, Unicode trimming and control character observations for valid_claim_value.
fn valid_value(value: &str) -> bool {
    decision::valid_claim_value(
        value.len(),
        value.trim() == value,
        value.chars().any(char::is_control),
    )
}

// verus-boundary 4a2ace47dd3909d5fa0a4f86ed86c25e94cb1f63911a2f9aaa2669d5f2101066 Decodes the identity provider's JSON claim values, filters with valid_claim_value and encodes sorted unique values for the editor.
fn selectable(data: &Value, field: &str) -> Result<Vec<String>> {
    let unavailable = ApiError(StatusCode::SERVICE_UNAVAILABLE, "claim_options_unavailable");
    let mut values = Vec::new();
    for item in data[field].as_array().ok_or(unavailable)? {
        let value = item.as_str().ok_or(unavailable)?;
        if valid_value(value) {
            values.push(value.to_owned());
        }
    }
    values.sort_unstable();
    values.dedup();
    Ok(values)
}

/// Read the current administrator's own NyxID claim values on demand.
#[utoipa::path(get, path="/api/v1/admin/permissions/claim-options", operation_id="getProxyClaimOptions",
    security(("BrowserSession"=[])),
    responses((status=200, description="Available signed-claim values for this administrator", body=ClaimOptions),
        (status=401, description="Sign in again"), (status=403, description="A current organization administrator is required"),
        (status=404, description="Unconfigured deployment"), (status=503, description="NyxID claim options unavailable")))]
// verus-boundary cf010c9454ef58c7faba886581efe80cd5183528064764a8cc7508c25c355003 Loads a current administrator's NyxID introspection response and serializes selectable role, group and permission fields.
pub(super) async fn options(State(a): State<App>, h: HeaderMap) -> Result<Json<ClaimOptions>> {
    let (org, actor) = administrator(&a, &h, &Method::GET).await?;
    let data = actor.introspect_browser_identity(&a).await?;
    let options = ClaimOptions {
        organization_id: org.to_owned(),
        subject: actor.user.subject,
        roles: selectable(&data, "roles")?,
        groups: selectable(&data, "groups")?,
        permissions: selectable(&data, "permissions")?,
    };
    Ok(Json(options))
}

/// Read effective role mappings for the deployment organization.
#[utoipa::path(get, path="/api/v1/admin/permissions", operation_id="getOrganizationPermissions",
    security(("BrowserSession"=[])),
    responses((status=200, description="Current policy and live administrator identity", body=OrganizationPermissions),
        (status=401, description="Sign in again to verify membership"),
        (status=403, description="Requires a browser session and a current administrator role"),
        (status=404, description="No deployment organization is configured"),
        (status=503, description="NyxID or policy storage is unavailable")))]
// verus-boundary 370b740e3dae45137c8d1b215a2bbc022f94c5c5f7c3b8aee6ff7afd1577c687 Authenticates the administrator, reads the organization policy from MongoDB and returns its API view.
pub(super) async fn read(
    State(a): State<App>,
    h: HeaderMap,
) -> Result<Json<OrganizationPermissions>> {
    let (org, actor) = administrator(&a, &h, &Method::GET).await?;
    Ok(Policy::read(&a, org).await?.view(actor.user.subject, &a))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Edit {
    organization_id: String,
    subject: String,
    revision: i64,
    action: String,
    /// Browser roles. Omit to preserve them, send [] to deny all, or null to restore defaults.
    #[serde(default, deserialize_with = "field_change")]
    #[schema(value_type = Option<Vec<String>>)]
    roles: Option<Option<Vec<String>>>,
    /// Agent Key roles. Omit to preserve them, send [] to deny all, or null to restore defaults.
    #[serde(default, deserialize_with = "field_change")]
    #[schema(value_type = Option<Vec<String>>)]
    agent_roles: Option<Option<Vec<String>>>,
    /// Omit to keep a condition, or send null to clear it. Match one selected value per field in at least one complete path.
    #[serde(default, deserialize_with = "field_change")]
    #[schema(value_type = Option<ProxyCondition>)]
    proxy_condition: Option<Option<ProxyCondition>>,
    /// Exact NyxID service account IDs. Omit to preserve the grant or send an empty array to revoke it.
    service_account_subjects: Option<Vec<String>>,
    /// Verify and register candidate service accounts for this action. Omit to preserve the registry.
    verified_service_account_subjects: Option<Vec<String>>,
}

// verus-boundary e5882a2730fbcde684fbc920b55a80d0ac590bf2f6b2456cf63194b243007aa2 Maps submitted role names to the ordered registered role list and rejects invalid selections using valid_role_selection.
fn normalize_roles(roles: Vec<String>, error: &'static str) -> Result<Vec<String>> {
    let selected = ROLES.map(|role| roles.iter().any(|entry| entry == role));
    if !decision::valid_role_selection(roles.len(), selected[0], selected[1], selected[2]) {
        return Err(invalid(error));
    }
    Ok(ROLES
        .into_iter()
        .zip(selected)
        .filter(|(_, keep)| *keep)
        .map(|(role, _)| role.to_owned())
        .collect())
}

// verus-boundary a5c56522a2f73d44c674ea54fa7a7e40493a2147e42775b0580805bc7c77ea46 Sorts submitted account strings and passes the service_account_bytes grammar and adjacent-duplicate observations to valid_account_selection.
fn normalize_ids(mut ids: Vec<String>, error: &'static str) -> Result<Vec<String>> {
    ids.sort_unstable();
    if !decision::valid_account_selection(
        ids.iter().all(|id| service_account_id(id)),
        ids.windows(2).any(|pair| pair[0] == pair[1]),
    ) {
        return Err(invalid(error));
    }
    Ok(ids)
}

// verus-boundary ccec6013cb926891e5f978de8d79e7013b167687d227f6d66ee54f19cbcc226d Preserves omitted versus explicit null versus a supplied value during Serde deserialization.
fn field_change<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

/// Update a single action using the subject, organization and revision returned by the editor.
#[utoipa::path(put, path="/api/v1/admin/permissions", operation_id="updateOrganizationPermissions",
    security(("BrowserSession"=[])), request_body=Edit,
    params(("Origin"=String, Header, description="Same origin as the application")),
    responses((status=200, description="Saved effective policy and new revision", body=OrganizationPermissions),
        (status=400, description="Invalid JSON, unknown action or invalid role selection"),
        (status=401, description="Sign in again to verify membership"),
        (status=403, description="Requires the current organization administrator and matching origin"),
        (status=404, description="No deployment organization is configured"),
        (status=409, description="The account, organization or policy revision has changed. Reload before editing."),
        (status=413, description="Request body too large"),
        (status=415, description="Expected application/json"),
        (status=422, description="Invalid request fields"),
        (status=503, description="NyxID or policy storage is unavailable")))]
// verus-boundary 834d792705b152246979c29acd4110a4b468e9eb549ac95d96a01006dd5c8748 Applies the authenticated editor_identity and current_revision checks, obtains new ownership evidence from NyxID for accept_grantee, and persists the selected tri-state field changes through MongoDB.
pub(super) async fn update(
    State(a): State<App>,
    h: HeaderMap,
    Json(edit): Json<Edit>,
) -> Result<Json<OrganizationPermissions>> {
    let (org, actor) = administrator(&a, &h, &Method::PUT).await?;
    let subject = &actor.user.subject;
    match decision::editor_identity(edit.organization_id == org, subject == &edit.subject) {
        decision::EditorIdentity::OrganizationChanged => return Err(CONFLICT),
        decision::EditorIdentity::AccountChanged => {
            return Err(ApiError(StatusCode::CONFLICT, "account_changed"))
        }
        decision::EditorIdentity::Current => {}
    }
    let action = a
        .actions
        .iter()
        .find(|action| action.id == edit.action)
        .ok_or(invalid("unknown_action"))?;
    let mut policy = Policy::read(&a, org).await?;
    if !decision::current_revision(policy.revision, edit.revision) {
        return Err(CONFLICT);
    }
    if let Some(ids) = edit.verified_service_account_subjects {
        if !proxy_grant_management(&a) {
            return Err(invalid("invalid_verified_service_account_subjects"));
        }
        let ids = normalize_ids(ids, "invalid_verified_service_account_subjects")?;
        if ids.is_empty() {
            policy.verified_service_accounts.remove(action.id);
        } else {
            let issuer = auth::Actor::verified_account_registration_issuer(&a).await?;
            let mut accounts = BTreeMap::new();
            for id in ids {
                if !actor.verify_service_account_owner(&a, org, &id).await? {
                    return Err(invalid("invalid_verified_service_account_subjects"));
                }
                accounts.insert(id, issuer.to_owned());
            }
            policy
                .verified_service_accounts
                .insert(action.id.into(), accounts);
        }
    }
    if let Some(accounts) = edit.service_account_subjects {
        let accounts = normalize_ids(accounts, "invalid_service_account_subjects")?;
        let previous = policy.service_accounts.get(action.id);
        for id in &accounts {
            let previously_granted = previous.is_some_and(|ids| ids.contains(id));
            let verified_owner = if previously_granted {
                None
            } else {
                Some(actor.verify_service_account_owner(&a, org, id).await?)
            };
            if !decision::accept_grantee(previously_granted, verified_owner) {
                return Err(invalid("invalid_service_account_subjects"));
            }
        }
        if accounts.is_empty() {
            policy.service_accounts.remove(action.id);
        } else {
            policy.service_accounts.insert(action.id.into(), accounts);
        }
    }
    match edit.proxy_condition {
        Some(Some(condition)) => {
            if !condition.valid() {
                return Err(invalid("invalid_proxy_condition"));
            }
            policy
                .proxy_conditions
                .insert(edit.action.clone(), condition);
        }
        Some(None) => {
            policy.proxy_conditions.remove(&edit.action);
        }
        None => {}
    }
    if let Some(agent_roles) = edit.agent_roles {
        policy.agent_overrides.insert(
            edit.action.clone(),
            agent_roles
                .map(|roles| normalize_roles(roles, "invalid_agent_roles"))
                .transpose()?,
        );
    } else if decision::snapshot_legacy_agent_roles(
        action.legacy_shared_roles,
        policy.agent_overrides.contains_key(action.id),
        edit.roles.is_some(),
    ) {
        let shared_override = policy
            .overrides
            .iter()
            .find(|grant| grant.action == action.id)
            .map(|grant| grant.roles.clone());
        policy
            .agent_overrides
            .insert(edit.action.clone(), shared_override);
    }
    if let Some(roles) = edit.roles {
        policy.overrides.retain(|grant| grant.action != edit.action);
        if let Some(roles) = roles {
            policy.overrides.push(Grant {
                action: edit.action,
                roles: normalize_roles(roles, "invalid_roles")?,
            });
        }
    }
    Ok(policy
        .save(&a, edit.revision)
        .await?
        .view(subject.clone(), &a))
}
