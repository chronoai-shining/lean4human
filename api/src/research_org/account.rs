//! Browser-only selection of a NyxID affiliation. A term records an immutable
//! membership and GitHub binding pair; only its confirmed end and visibility can change.
use super::{AFFILIATIONS, PROFILES};
use crate::{
    auth::{self, Actor, VerifiedBrowserSession},
    github, invalid, store, ApiError, App, Result,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode},
    routing::{get, put},
    Json, Router,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, oid::ObjectId, serialize_to_bson, DateTime, Document},
    options::{IndexOptions, ReturnDocument},
    IndexModel,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

#[path = "account_policy.rs"]
mod policy;
#[cfg(test)]
#[path = "account_tests.rs"]
mod tests;

const STALE: ApiError = ApiError(StatusCode::CONFLICT, "research_affiliation_changed");
const DENIED: ApiError = ApiError(StatusCode::FORBIDDEN, "research_membership_required");
const DOWN: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "research_organization_unavailable",
);

// verus-boundary a771b5cd718e2159b3c67e59fdb5b0eea989b9d4fb1d4f275a4f6a3fc6cb2b4f Register the research organization routes with Axum.
pub(super) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/api/v1/account/research-affiliation",
            get(get_affiliation).put(put_affiliation),
        )
        .route(
            "/api/v1/account/research-organizations/{id}",
            put(put_profile),
        )
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct AffiliationUpdate {
    version: i64,
    organization_id: Option<String>,
    share: bool,
    revoke_history: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ProfileUpdate {
    version: i64,
    published: bool,
    listed: bool,
    discoverable: bool,
    description: String,
    website: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AffiliationResponse {
    version: i64,
    organization_id: Option<String>,
    organization_name: Option<String>,
    share: bool,
    has_shared: bool,
    github_linked: bool,
    organizations_unavailable: bool,
    organizations: Vec<ResearchOrganizationChoice>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResearchOrganizationChoice {
    id: String,
    name: String,
    role: String,
    public_id: Option<String>,
    published: bool,
    listed: bool,
    discoverable: bool,
    description: String,
    website: String,
    avatar_url: String,
    version: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    #[serde(rename = "_id")]
    public_id: String,
    organization_id: String,
    published: bool,
    listed: bool,
    #[serde(default)]
    discoverable: bool,
    #[serde(default)]
    description: String,
    #[serde(default)]
    website: String,
    version: i64,
}

// verus-boundary cb6a374affec1f3959e0ddbcb9ee45bd647609c60915e9efa01e70abe0cd9750 Classify Unicode controls and direction overrides in external text.
fn unsafe_character(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

// verus-boundary 07a9a3b9dd70ee5d6f5b8ddae9b538eb3c08a4357526ea78592695a7e19e1738 Validate the normalized administrator input with description_allowed.
fn description(text: &str) -> Result<&str> {
    policy::description_allowed(text.chars().count(), text.chars().any(unsafe_character))
        .then_some(text.trim())
        .ok_or_else(|| invalid("invalid_research_description"))
}

// verus-boundary c1223ab2219f3d48ef8d4b7ee226d9edcef29c8f1fb3513aa7bec03616d519ff Parse the external URL and apply link_allowed to its length, scheme and authority.
pub(super) fn safe_https(text: &str) -> Option<&str> {
    let (scheme, rest) = text.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let url = url::Url::parse(text).ok()?;
    policy::link_allowed(
        text.len(),
        text.chars()
            .any(|ch| unsafe_character(ch) || ch.is_whitespace() || ch == '\\'),
        crate::catalog_policy::external_url(
            url.scheme() == "https",
            url.has_host(),
            !url.username().is_empty(),
            url.password().is_some(),
        ),
        scheme.eq_ignore_ascii_case("https") && !authority.is_empty() && !authority.contains('@'),
    )
    .then_some(text)
}

// verus-boundary cbfc7831ff00b229f1dff3b85f83093785b93c2480eae6f9611cdf468cdfb094 Read an optional NyxID avatar URL and filter it through safe_https.
fn avatar(row: &Value) -> &str {
    row["avatarUrl"]
        .as_str()
        .and_then(safe_https)
        .unwrap_or_default()
}

#[derive(Default, Deserialize)]
struct Ledger {
    version: i64,
    terms: Vec<Term>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Term {
    id: String,
    public_id: String,
    organization_id: String,
    name: String,
    membership_id: String,
    joined_at: String,
    binding_id: Option<ObjectId>,
    github_id: Option<String>,
    start: DateTime,
    end: Option<DateTime>,
    confirmed_through: DateTime,
    shared: bool,
}

struct Membership<'a> {
    id: &'a str,
    joined: &'a str,
}

// verus-boundary a6cccfd81ea7081b36a57a62dcee22ae4cf31074b9592cfe98307542602bdf70 Decode NyxID membership evidence and apply allowed to the session and current membership fields.
fn member<'a>(row: &'a Value, subject: &str, managing: bool) -> Result<Membership<'a>> {
    if !policy::allowed(
        row["user_id"] == subject,
        row.get("revoked_at") == Some(&Value::Null),
        matches!(row["role"].as_str(), Some("admin" | "member" | "viewer")),
        managing,
        row["role"] == "admin",
    ) {
        return Err(DENIED);
    }
    Ok(Membership {
        id: row["membership_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(DOWN)?,
        joined: row["created_at"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(DOWN)?,
    })
}

impl Term {
    // verus-boundary bb81ef46abc100374fdb452fed5ec53f5a7b99a8e0319d6cf8869c649cbbf7c6 Compare stored binding and membership identifiers through continuous.
    fn matches(&self, member: &Membership<'_>, binding: Option<&github::Binding>) -> bool {
        policy::continuous(
            self.membership_id == member.id,
            self.joined_at == member.joined,
            self.binding_id == binding.map(|identity| identity.id),
            self.github_id.as_deref() == binding.map(|identity| identity.github_id.as_str()),
        )
    }
}

impl Ledger {
    // verus-boundary 59c3c588465d32f1c64aca3b76e049f835baca96a79fb92dcd378af4a59efce1 Decode the last open interval from the persisted ledger.
    fn current(&self) -> Option<&Term> {
        self.terms.last().filter(|term| term.end.is_none())
    }

    // verus-boundary 7208e23d98a3fe32defc7d7da8ee6b907270d38fa4ac94859a14d7c5ddf511c4 Close the previous BSON interval and apply retain_disclosure to each stored consent.
    fn change(&mut self, next: Option<Term>, time: DateTime, revoke: bool) {
        if let Some(current) = self.terms.last_mut().filter(|term| term.end.is_none()) {
            current.end = Some(time);
        }
        for term in &mut self.terms {
            term.shared = policy::retain_disclosure(term.shared, revoke);
        }
        self.terms.extend(next);
    }
}

// verus-boundary 85cee1bcae6c92cb134f7df1f24d08be8f4ef398ad39a2ddb9b8e278e21eead1 Lazily install MongoDB uniqueness and term lookup indexes.
pub(super) async fn indexes(app: &App) -> Result<()> {
    let db = &app.store.db;
    app.research_indexes
        .get_or_try_init(|| async {
            let unique = IndexOptions::builder().unique(true).build();
            db.collection::<Document>(AFFILIATIONS)
                .create_indexes([
                    IndexModel::builder()
                        .keys(doc! {"issuer":1, "subject":1})
                        .options(unique.clone())
                        .build(),
                    IndexModel::builder().keys(doc! {"terms.id":1}).build(),
                ])
                .await?;
            db.collection::<Document>(PROFILES)
                .create_index(
                    IndexModel::builder()
                        .keys(doc! {"issuer":1,"organizationId":1})
                        .options(unique)
                        .build(),
                )
                .await?;
            db.collection::<Document>(super::CONTRIBUTIONS)
                .create_index(IndexModel::builder().keys(doc! {"publicId":1}).build())
                .await?;
            Ok::<_, ApiError>(())
        })
        .await?;
    Ok(())
}

// verus-boundary 51524aaf6124b3a0409030683ebf7f49d871280dfe82d4b8f52c9ece98b9ebcd Encode verified browser issuer and subject as a MongoDB filter.
fn principal(session: &VerifiedBrowserSession) -> Document {
    doc! {"issuer":&session.issuer,"subject":&session.subject}
}

// verus-boundary 24f980eb35df34adc914956c9c669b2231a213a1124175100245043a189f8b12 Read the authenticated account's MongoDB ledger or initialize its empty representation.
async fn ledger(app: &App, session: &VerifiedBrowserSession) -> Result<Ledger> {
    indexes(app).await?;
    Ok(app
        .store
        .db
        .collection::<Ledger>(AFFILIATIONS)
        .find_one(principal(session))
        .await?
        .unwrap_or_default())
}

// verus-boundary b1c248c7a6629d14f847655bd35264cd42978fb075ab588a1fbfc0154e2bbd36 Upsert and retrieve the issuer-scoped MongoDB profile and its public identifier.
async fn ensure_profile(app: &App, issuer: &str, org: &str, name: &str) -> Result<Profile> {
    let profiles = app.store.db.collection::<Profile>(PROFILES);
    let key = doc! {"issuer":issuer, "organizationId":org};
    let public_id = uuid::Uuid::new_v4().simple().to_string();
    match profiles.find_one_and_update(key.clone(), doc! {"$setOnInsert":{
        "_id":&public_id[..24], "name":name, "published":false, "listed":false, "version":0_i64,
    }}).upsert(true).return_document(ReturnDocument::After).await {
        Ok(profile) => profile.ok_or(DOWN),
        Err(error) if store::duplicate_key(&error) => profiles.find_one(key).await?.ok_or(STALE),
        Err(error) => Err(error.into()),
    }
}

// verus-boundary 9cef1f1d3707bc40642844ae76dc5ed0b3cfd75d80c7c5bcf2344daeb75db464 Join the caller's NyxID memberships to their MongoDB organization preferences.
async fn choices(
    app: &App,
    actor: &Actor,
    issuer: &str,
) -> Result<Vec<ResearchOrganizationChoice>> {
    let rows = actor.organization_rows(app, true).await?;
    let ids: Vec<&str> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
    let profiles: Vec<Profile> = app
        .store
        .db
        .collection::<Profile>(PROFILES)
        .find(doc! {"issuer":issuer, "organizationId":{"$in":ids}})
        .await?
        .try_collect()
        .await?;
    rows.into_iter()
        .map(|row| {
            let id = row["id"].as_str().ok_or(DOWN)?;
            let profile = profiles
                .iter()
                .find(|profile| profile.organization_id == id);
            let visible = profile.filter(|p| p.published || row["role"] == "admin");
            Ok(ResearchOrganizationChoice {
                id: id.to_owned(),
                name: row["name"].as_str().ok_or(DOWN)?.to_owned(),
                role: row["role"].as_str().ok_or(DOWN)?.to_owned(),
                public_id: profile.map(|p| p.public_id.clone()),
                published: profile.is_some_and(|p| p.published),
                listed: profile.is_some_and(|p| p.listed),
                discoverable: profile.is_some_and(|p| p.published && p.discoverable),
                description: visible.map(|p| p.description.clone()).unwrap_or_default(),
                website: visible
                    .and_then(|p| safe_https(&p.website))
                    .unwrap_or_default()
                    .to_owned(),
                avatar_url: avatar(&row).to_owned(),
                version: profile.map_or(0, |p| p.version),
            })
        })
        .collect()
}

/// Confirm only the interval bracketed by matching membership and GitHub
/// observations. Never extrapolate across an offline gap after a rejoin.
// verus-boundary 9da416afb44305f722561334db2d98c03b92c1e4128707fa60a0f60b17c235f0 Read current NyxID membership and bracket it with GitHub binding reads using continuous.
async fn confirmation(
    app: &App,
    session: &VerifiedBrowserSession,
    actor: &Actor,
    term: &Term,
    binding: Option<&github::Binding>,
) -> Result<bool> {
    let row = actor.own_membership(app, &term.organization_id).await?;
    let identity = member(&row, &session.subject, false)?;
    if !term.matches(&identity, binding) {
        return Ok(false);
    }
    Ok(app.github.binding(session).await?.as_ref() == binding)
}

#[utoipa::path(get, path="/api/v1/account/research-affiliation", operation_id="readResearchAffiliation",
    security(("BrowserSession"=[])), responses(
        (status=200,description="Current selection, disclosure and available NyxID memberships",body=AffiliationResponse),
        (status=401,description="Browser sign-in required"),
        (status=409,description="Account or selection changed"),
        (status=503,description="Stored selection unavailable")
    ))]
// verus-boundary cebef2aceb3025aff87016dc2bc7230edbd9d5f0f4c8919e2b9f1b9826eaff39 Retrieve browser membership choices and conditionally advance verified interval evidence in MongoDB.
pub(crate) async fn get_affiliation(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Json<AffiliationResponse>> {
    let (_, session) = auth::verified_browser_session(&app, &headers)?;
    let actor = auth::actor(&app, &headers, &Method::GET)
        .await?
        .ok_or(DENIED)?;
    let state = ledger(&app, &session).await?;
    let cutoff = DateTime::now();
    let binding = app.github.binding(&session).await?;
    let choices = choices(&app, &actor, &session.issuer).await;
    let mut unavailable = choices.is_err();
    let organizations = choices.unwrap_or_default();
    let current = state.current();
    let mut share = false;
    if let Some(term) = current.filter(|term| term.shared) {
        match confirmation(&app, &session, &actor, term, binding.as_ref()).await {
            Ok(true) => {
                let mut key = principal(&session);
                key.extend(doc! {"version":state.version,"terms.id":&term.id});
                let confirmed = app
                    .store
                    .db
                    .collection::<Document>(AFFILIATIONS)
                    .update_one(key, doc! {"$max":{"terms.$.confirmedThrough":cutoff}})
                    .await?;
                if confirmed.matched_count == 0 {
                    return Err(STALE);
                }
                if confirmed.modified_count == 1 {
                    if let Some(github_id) = &term.github_id {
                        super::projection::affiliations_changed(&app, github_id);
                    }
                }
                share = true;
            }
            Ok(false) | Err(ApiError(StatusCode::FORBIDDEN, _)) => (),
            Err(_) => {
                unavailable = true;
                share = true;
            }
        }
    }
    Ok(Json(AffiliationResponse {
        version: state.version,
        organization_id: current.map(|t| t.organization_id.clone()),
        organization_name: current.map(|t| t.name.clone()),
        share,
        has_shared: state.terms.iter().any(|t| t.shared),
        github_linked: binding.is_some(),
        organizations_unavailable: unavailable,
        organizations,
    }))
}

// verus-boundary fbc59be33ecbd8331b7139c6b715025484eeed65bab28d86566cd9a41b273bc7 Check current NyxID membership and binding before constructing the next persisted interval.
async fn select(
    app: &App,
    session: &VerifiedBrowserSession,
    actor: &Actor,
    id: &str,
    share: bool,
) -> Result<Term> {
    let binding = app.github.binding(session).await?;
    if share && binding.is_none() {
        return Err(invalid("research_github_required"));
    }
    let rows = actor.organizations(app).await?;
    let org = rows.iter().find(|row| row["id"] == id).ok_or(DENIED)?;
    let name = org["name"].as_str().ok_or(DOWN)?;
    let evidence = actor.own_membership(app, id).await?;
    let membership = member(&evidence, &session.subject, false)?;
    let profile = ensure_profile(app, &session.issuer, id, name).await?;
    if app.github.binding(session).await? != binding {
        return Err(crate::contributions::BINDING_CHANGED);
    }
    let start = DateTime::now();
    Ok(Term {
        id: uuid::Uuid::new_v4().to_string(),
        public_id: profile.public_id,
        organization_id: id.to_owned(),
        name: name.to_owned(),
        membership_id: membership.id.to_owned(),
        joined_at: membership.joined.to_owned(),
        binding_id: binding.as_ref().map(|b| b.id),
        github_id: binding.map(|b| b.github_id),
        start,
        end: None,
        confirmed_through: start,
        shared: share,
    })
}

#[utoipa::path(put,path="/api/v1/account/research-affiliation",operation_id="setResearchAffiliation",
    security(("BrowserSession"=[])),request_body=AffiliationUpdate,responses(
        (status=204,description="Selection saved"),
        (status=400,description="Invalid disclosure or missing GitHub binding"),
        (status=401,description="Browser sign-in required"),
        (status=403,description="Origin or membership mismatch"),
        (status=409,description="Account or selection changed"),
        (status=503,description="Selection unavailable")
    ))]
// verus-boundary 63e73dbee1d8a9232bb99aab85ab991af58ae2ef32700c5e72e5be8fc5da186b Apply valid_selection and next_version to browser input and compare-and-set the MongoDB history.
pub(crate) async fn put_affiliation(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<AffiliationUpdate>,
) -> Result<StatusCode> {
    let (_, session) = auth::verified_browser_session(&app, &headers)?;
    let actor = auth::actor(&app, &headers, &Method::PUT)
        .await?
        .ok_or(DENIED)?;
    if !policy::valid_selection(
        input.organization_id.is_some(),
        input.share,
        input.revoke_history,
    ) {
        return Err(invalid("invalid_research_disclosure"));
    }
    let mut state = ledger(&app, &session).await?;
    let version = policy::next_version(state.version, input.version).ok_or(STALE)?;
    let mut key = principal(&session);
    key.insert("version", state.version);
    let old = state.current().cloned();
    if let Some(term) = old.as_ref().filter(|_| !input.revoke_history) {
        key.insert(
            format!("terms.{}.confirmedThrough", state.terms.len() - 1),
            term.confirmed_through,
        );
    }
    let cutoff = DateTime::now();
    // A switch also seals outstanding results since the last account visit.
    // A missing provider or binding can never block clearing the selection.
    if let Some(term) = state
        .terms
        .last_mut()
        .filter(|term| term.shared && term.end.is_none() && !input.revoke_history)
    {
        let check = async {
            let binding = app.github.binding(&session).await?;
            confirmation(&app, &session, &actor, term, binding.as_ref()).await
        };
        if let Ok(Ok(true)) = tokio::time::timeout(std::time::Duration::from_secs(2), check).await {
            term.confirmed_through = term.confirmed_through.max(cutoff);
        }
    }
    let next = match input.organization_id.as_deref() {
        None => None,
        Some(id) if !input.share && old.as_ref().is_some_and(|t| t.organization_id == id) => {
            // A privacy downgrade does not depend on NyxID being reachable.
            old.clone().map(|term| Term {
                id: uuid::Uuid::new_v4().to_string(),
                start: cutoff,
                confirmed_through: cutoff,
                shared: false,
                ..term
            })
        }
        Some(id) => Some(select(&app, &session, &actor, id, input.share).await?),
    };
    let time = next.as_ref().map_or(cutoff, |term| term.start);
    state.change(next, time, input.revoke_history);
    let terms = serialize_to_bson(&state.terms).map_err(|_| DOWN)?;
    let write = app
        .store
        .db
        .collection::<Document>(AFFILIATIONS)
        .update_one(key, doc! {"$set":{"version":version,"terms":terms}})
        .upsert(state.version == 0)
        .await;
    match write {
        Ok(result) if result.matched_count == 1 || result.upserted_id.is_some() => (),
        Ok(_) => return Err(STALE),
        Err(error) if store::duplicate_key(&error) => return Err(STALE),
        Err(error) => return Err(error.into()),
    }
    if let Some(id) = old.and_then(|t| t.github_id) {
        super::projection::affiliations_changed(&app, &id);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(put,path="/api/v1/account/research-organizations/{id}",operation_id="setResearchOrganizationVisibility",
    security(("BrowserSession"=[])),params(("id"=String,Path,description="NyxID organization ID")),
    request_body=ProfileUpdate,responses(
        (status=204,description="Organization visibility saved"),
        (status=400,description="Invalid profile description or HTTPS website"),
        (status=401,description="Browser sign-in required"),
        (status=403,description="Current NyxID administrator required"),
        (status=409,description="Account or organization changed"),
        (status=503,description="Organization unavailable")
    ))]
// verus-boundary c2a183e959f4d18fd7769c30fbdcd55b24903dc6fe984c8c82b9e0a99d5bb341 Verify current NyxID administrator evidence and compare-and-set valid_profile settings in MongoDB.
pub(crate) async fn put_profile(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<ProfileUpdate>,
) -> Result<StatusCode> {
    let (_, session) = auth::verified_browser_session(&app, &headers)?;
    let actor = auth::actor(&app, &headers, &Method::PUT)
        .await?
        .ok_or(DENIED)?;
    let (listed, discoverable) =
        policy::visibility(input.published, input.listed, input.discoverable);
    let description = description(&input.description)?;
    let website = if input.website.is_empty() {
        ""
    } else {
        safe_https(&input.website).ok_or_else(|| invalid("invalid_research_website"))?
    };
    let rows = actor.organization_rows(&app, true).await?;
    let org = rows
        .iter()
        .find(|r| r["id"] == id && r["role"] == "admin")
        .ok_or(DENIED)?;
    let name = org["name"].as_str().ok_or(DOWN)?;
    let evidence = actor.own_membership(&app, &id).await?;
    member(&evidence, &session.subject, true)?;
    indexes(&app).await?;
    let key = doc! {"issuer":&session.issuer,"organizationId":&id,"version":input.version};
    let public_id = uuid::Uuid::new_v4().simple().to_string();
    let update = doc! {
        "$setOnInsert":{"_id":&public_id[..24]},
        "$inc":{"version":1_i64},
        "$set":{"name":name,"avatarUrl":avatar(org),"description":description,"website":website,
            "published":input.published,"listed":listed,"discoverable":discoverable},
    };
    let result = app
        .store
        .db
        .collection::<Document>(PROFILES)
        .update_one(key, update)
        .upsert(input.version == 0)
        .await;
    match result {
        Ok(write) if write.matched_count == 1 || write.upserted_id.is_some() => {
            Ok(StatusCode::NO_CONTENT)
        }
        Ok(_) => Err(STALE),
        Err(error) if store::duplicate_key(&error) => Err(STALE),
        Err(error) => Err(error.into()),
    }
}
