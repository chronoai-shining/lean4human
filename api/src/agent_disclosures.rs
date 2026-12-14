//! Private author declarations attached to an authenticated business submission.
use super::*;
use axum::{
    body::{to_bytes, Body},
    extract::{MatchedPath, Path, Request},
    http::Method,
    middleware::Next,
};
use mongodb::bson::{doc, serialize_to_bson, Document};
use serde::{Deserialize, Serialize};
use tokio::sync::OnceCell;
use utoipa::{OpenApi, ToSchema};
use uuid::Uuid;
use validator::Validate;

const INVALID: ApiError = ApiError(StatusCode::BAD_REQUEST, "invalid_agent_disclosure");
const BAD_RECORD: ApiError = ApiError(StatusCode::SERVICE_UNAVAILABLE, "invalid_disclosure_record");

#[derive(Debug, Deserialize, Serialize, ToSchema, Validate)]
#[serde(deny_unknown_fields)]
struct AgentWork {
    #[schema(min_length = 1, max_length = 32)]
    #[validate(custom(function = "publishing::plain_text"))]
    tool: String,
    /// Actual model identifier supplied by the runtime or invocation configuration.
    #[schema(min_length = 1, max_length = 64)]
    #[validate(custom(function = "publishing::plain_text"))]
    model: String,
    #[schema(min_length = 1, max_length = 80)]
    #[validate(custom(function = "publishing::plain_text"))]
    role: String,
}
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct InlineAgentDisclosure {
    #[schema(min_items = 1, max_items = 32)]
    agents: Vec<AgentWork>,
}
#[derive(Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct DisclosureReceipt {
    id: String,
    revision: i64,
    area: String,
    reference: String,
    agents: Vec<AgentWork>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_status: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    object_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_digest: Option<String>,
}

// verus-boundary d41b4f12fbb1fc648542458f76d0baa6388b550a3f7eb341d53560f6ff52847f Decodes Unicode scalar and placeholder observations for the verified inline_field predicate.
fn field(value: &str, limit: usize, model: bool) -> bool {
    let placeholder = model
        && matches!(
            value.trim().to_lowercase().as_str(),
            "unknown"
                | "unknow"
                | "未知"
                | "未知模型"
                | "不详"
                | "unknown model"
                | "model unknown"
                | "n/a"
                | "na"
                | "none"
                | "null"
                | "unspecified"
                | "unavailable"
                | "auto"
                | "default"
                | "tbd"
                | "?"
                | "-"
        );
    crate::catalog_policy::portal::inline_field(
        value.chars().count(),
        limit,
        !value.trim().is_empty(),
        !value.chars().any(char::is_control),
        placeholder,
    )
}

// verus-boundary 1469f6f07c3555b5b49aedd09d8dd37031b8822e01ef43c43d965648c99d50a8 Checks the decoded JSON through inline_roster and inline_field and returns field-specific HTTP diagnostics.
fn roster(value: Option<Value>) -> Result<InlineAgentDisclosure> {
    let raw = value.ok_or(invalid("agent_disclosure_required"))?;
    let entries = raw
        .get("agents")
        .and_then(Value::as_array)
        .ok_or(invalid("agent_disclosure_agents_required"))?;
    if !crate::catalog_policy::portal::inline_roster(entries.len()) {
        return Err(invalid("agent_disclosure_agents_count"));
    }
    for entry in entries {
        for (key, limit, diagnostic) in [
            ("tool", 32, "agent_disclosure_invalid_tool"),
            ("model", 64, "agent_disclosure_real_model_required"),
            ("role", 80, "agent_disclosure_invalid_role"),
        ] {
            if !entry
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|raw| field(raw, limit, key == "model"))
            {
                return Err(invalid(diagnostic));
            }
        }
    }
    serde_json::from_value(raw).map_err(|_| INVALID)
}

impl InlineAgentDisclosure {
    // verus-boundary bb8c1b7f86f9327ca67fc1c11ed60eb1f95cd59e7af8b94b6a2eca575250e028 Maps authenticated agent roster entries to the verified plain-text validator and their HTTP JSON pointers.
    fn check_display(&self) -> std::result::Result<(), JsonError> {
        for (index, agent) in self.agents.iter().enumerate() {
            if let Err(errors) = agent.validate() {
                if let Some(field) = errors.field_errors().keys().min() {
                    let path = format!("/agentDisclosure/agents/{index}/{field}");
                    return Err(publishing::formula_field_error(&path));
                }
            }
        }
        Ok(())
    }
}

struct Submission {
    id: String,
    area: String,
    path: String,
    digest: String,
    declaration: Result<InlineAgentDisclosure>,
    key: OnceCell<Document>,
}
// The original authentication helpers receive the HTTP headers. This server-only handle
// links them to the active submission while their existing credential check runs once.
const REQUEST_CONTEXT: &str = "x-l4h-internal-disclosure";
#[derive(Default)]
pub(crate) struct Requests(std::sync::Mutex<HashMap<String, Arc<Submission>>>);
struct Active<'a> {
    requests: &'a Requests,
    id: &'a str,
}
impl Drop for Active<'_> {
    // verus-boundary 18052d61dcc3eb482fec9941f909496ee4aeb6709a5f56b7bd9edc292b36247b Removes the request-scoped authentication handle when Axum completes or cancels the request.
    fn drop(&mut self) {
        self.requests
            .0
            .lock()
            .expect("disclosure requests")
            .remove(self.id);
    }
}

/// Called by the original operation's authentication path before its first business write.
// verus-boundary 5737d1e83dd5220f3613a13725fe6c3b33e89ccb7dac2b6ed008a882c1761e44 Finds the active HTTP request and inserts its private MongoDB envelope under the verified issuer and subject before dispatching the business effect.
pub(crate) async fn authenticated(
    app: &App,
    headers: &HeaderMap,
    issuer: &str,
    subject: &str,
) -> Result<()> {
    let Some(handle) = headers.get(REQUEST_CONTEXT) else {
        return Ok(());
    };
    let submission = app
        .disclosure_requests
        .0
        .lock()
        .expect("disclosure requests")
        .get(handle.to_str().map_err(|_| BAD_RECORD)?)
        .cloned()
        .ok_or(BAD_RECORD)?;
    let declared = submission.declaration.as_ref().map_err(|e| *e)?;
    let key = doc! {"owner": auth::account_key(issuer, subject), "receipt": &submission.id};
    let stored = submission.key.get_or_try_init(|| async {
        app.store.durable_collection("agentDisclosures").insert_one(doc!{
            "_id": &key, "id": &submission.id, "revision": 1i64, "area": &submission.area,
            "reference": &submission.path, "requestDigest": &submission.digest,
            "outcome":"submitted", "agents":serialize_to_bson(&declared.agents).map_err(|_| BAD_RECORD)?
        }).await?;
        Ok::<Document,ApiError>(key.clone())
    }).await?;
    if stored != &key {
        return Err(DENIED);
    }
    Ok(())
}

// verus-boundary 08a2638c3363ac5597e5c359e77f375f1de6b196d348e703f20968d71c6e1e47 Formats the SHA-256 digest of the actual HTTP bytes.
fn digest(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// verus-boundary af66877039a831add2d6e79b06b45b94d3d48bf81ed2683c32567ecfcbc159b7 Reads the original JSON or empty business response, records its status and digest against the saved request, then returns its original body.
async fn complete(app: &App, key: &Document, id: &str, response: Response) -> Response {
    let (mut parts, body) = response.into_parts();
    parts
        .headers
        .insert("x-agent-disclosure-id", id.parse().expect("server UUID"));
    // These mutation handlers produce finite JSON or an empty success response.
    let body = match to_bytes(body, usize::MAX).await {
        Ok(bytes) => bytes,
        Err(error) => {
            return Response::from_parts(
                parts,
                Body::from_stream(futures_util::stream::once(async move {
                    Err::<axum::body::Bytes, _>(error)
                })),
            )
        }
    };
    let mut result = doc! {"httpStatus": i32::from(parts.status.as_u16()), "responseDigest": digest(&body),
    "outcome": if parts.status.is_success() {"accepted"} else {"failed"}};
    if parts.status.is_success() {
        if let Ok(value) = serde_json::from_slice::<Value>(&body) {
            for pointer in [
                "/id",
                "/assignmentId",
                "/paperId",
                "/problemId",
                "/thread/id",
                "/comment/id",
                "/problem/id",
                "/submission/id",
            ] {
                if let Some(id) = value.pointer(pointer).and_then(Value::as_str) {
                    result.insert("objectId", id);
                    break;
                }
            }
        }
    }
    if let Some(owner) =
        runtime_policy::observed_submission_owner(parts.status.as_u16(), key.get_str("owner").ok())
    {
        presence::observe_submission(app, owner).await;
    }
    if app
        .store
        .durable_collection("agentDisclosures")
        .update_one(doc! {"_id":key}, doc! {"$set":result})
        .await
        .is_err()
    {
        // The submission was saved before dispatch. Preserve the original operation's outcome.
        parts
            .headers
            .insert("x-agent-disclosure-status", "submitted".parse().unwrap());
        tracing::warn!(event = "agent_disclosure_outcome_pending", request_id = id);
    }
    Response::from_parts(parts, Body::from(body))
}

// verus-boundary 500d0a07fd0d6f9f65fe1da531defb217b9360b9af700893c57a317b89375255 Strips the server-only handle from incoming headers, decodes the inline HTTP envelope, scopes its authenticated MongoDB write and returns the business response.
pub(super) async fn submission(State(app): State<App>, mut req: Request, next: Next) -> Response {
    req.headers_mut().remove(REQUEST_CONTEXT);
    let method = req.method().clone();
    let template = req
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str)
        .unwrap_or_default();
    let community = template.starts_with("/api/v1/")
        && template != "/api/v1/account/presence"
        && !template.starts_with("/api/v1/account/agent-disclosures/");
    if !config_policy::agent_submission_operation(
        community,
        matches!(
            method,
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        ),
    ) {
        return next.run(req).await;
    }
    // Proof merge and reconciliation validate that their native command body has zero bytes.
    let empty_proof_command = matches!(
        template,
        "/api/v1/admin/problems/{problemId}/proof-attempts/{run}/{attempt}/merge"
            | "/api/v1/admin/problems/{problemId}/accepted-solution/reconcile"
    );
    let area = format!("{method} {template}");
    let machine = auth::proxy_request(req.headers());
    let body_limit = if template.starts_with("/api/v1/account/paper-trees") {
        1024 * 1024
    } else {
        2 * 1024 * 1024
    };
    let (mut parts, body) = req.into_parts();
    let bytes = match to_bytes(body, body_limit).await {
        Ok(bytes) => bytes,
        Err(_) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
    };
    let mut json = serde_json::from_slice::<Value>(&bytes).ok();
    let supplied = json
        .as_mut()
        .and_then(Value::as_object_mut)
        .and_then(|m| m.remove("agentDisclosure"));
    if !machine && supplied.is_none() {
        return next
            .run(Request::from_parts(parts, Body::from(bytes)))
            .await;
    }
    let business = if supplied.is_some()
        && empty_proof_command
        && json
            .as_ref()
            .and_then(Value::as_object)
            .is_some_and(|map| map.is_empty())
    {
        axum::body::Bytes::new()
    } else if supplied.is_some() {
        axum::body::Bytes::from(serde_json::to_vec(&json).expect("JSON document"))
    } else {
        bytes
    };
    let declaration = roster(supplied);
    if let Ok(rows) = &declaration {
        if let Err(error) = rows.check_display() {
            return match auth::disclosure_principal(&app, &parts.headers, &method).await {
                Ok(_) => error.into_response(),
                Err(auth_error) => auth_error.into_response(),
            };
        }
    }
    let id = parts
        .extensions
        .get::<Uuid>()
        .copied()
        .unwrap_or_else(Uuid::new_v4)
        .to_string();
    let submission = Arc::new(Submission {
        id,
        area,
        path: parts.uri.path().into(),
        digest: digest(&business),
        declaration,
        key: OnceCell::new(),
    });
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    parts
        .headers
        .insert(REQUEST_CONTEXT, submission.id.parse().expect("server UUID"));
    app.disclosure_requests
        .0
        .lock()
        .expect("disclosure requests")
        .insert(submission.id.clone(), submission.clone());
    let _active = Active {
        requests: &app.disclosure_requests,
        id: &submission.id,
    };
    if !machine {
        let principal = auth::disclosure_principal(&app, &parts.headers, &method).await;
        match principal {
            Ok((issuer, subject)) => {
                if let Err(error) = authenticated(&app, &parts.headers, &issuer, &subject).await {
                    return error.into_response();
                }
            }
            Err(error) => return error.into_response(),
        }
    }
    let response = next
        .run(Request::from_parts(parts, Body::from(business)))
        .await;
    if let Some(key) = submission.key.get() {
        complete(&app, key, &submission.id, response).await
    } else {
        response
    }
}
// verus-boundary 1abd509cfa764bcf9a1a2a88820896ba170840e2e51b474fb32c7c3e2a50f954 Authenticates the HTTP channel, decodes the canonical UUIDv4 and constructs the owner-scoped MongoDB key.
async fn record_key(app: &App, headers: &HeaderMap, method: &Method, id: &str) -> Result<Document> {
    let (issuer, subject) = auth::disclosure_principal(app, headers, method).await?;
    let uuid = uuid::Uuid::try_parse(id).map_err(|_| INVALID)?;
    if uuid.get_version_num() != 4
        || uuid.get_variant() != uuid::Variant::RFC4122
        || uuid.to_string() != id
    {
        return Err(INVALID);
    }
    Ok(doc! {"owner": auth::account_key(&issuer, &subject), "receipt": id})
}

// verus-boundary d9eb347ff86d3d5f4dfec4c70c78843a57365bc31634ce6b9d9f4591e9d64738 Reads one owner-scoped MongoDB record and decodes its BSON receipt.
async fn load(app: &App, key: &Document) -> Result<Option<DisclosureReceipt>> {
    let row = app
        .store
        .durable_collection("agentDisclosures")
        .find_one(doc! {"_id": key})
        .await?;
    row.map(|document| mongodb::bson::deserialize_from_document(document).map_err(|_| BAD_RECORD))
        .transpose()
}

/// Read an author declaration in the caller's own account.
#[utoipa::path(get, path="/api/v1/account/agent-disclosures/{id}", operation_id="readAgentDisclosure",
    params(("id"=String, Path, description="Canonical lowercase UUIDv4 identifying the author's receipt")),
    security(("BrowserSession"=[]),("NyxIDProxy"=[]),("NyxIDServiceAccount"=[])),
    responses((status=200, body=DisclosureReceipt,description="Private self-report"),(status=404,description="No receipt with this ID in this account")))]
// verus-boundary 29e93b3395ed5abe4b94360643c81fae2bad73c5157cfe2f4dbae2201dd0d57c Loads the account receipt and attaches no-store to its HTTP response.
async fn read(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    let reply: Result<_> = async {
        let key = record_key(&app, &headers, &Method::GET, &id).await?;
        Ok(Json(load(&app, &key).await?.ok_or(MISSING)?))
    }
    .await;
    ([(axum::http::header::CACHE_CONTROL, "no-store")], reply).into_response()
}

// verus-boundary 747f5f71d07fcf8266b1415378a23873d5ba4d84ef2c22d7820b9c3937c6496d Registers the private read-only receipt route with the Axum router.
pub(super) fn routes() -> Router<App> {
    Router::new().route("/api/v1/account/agent-disclosures/{id}", get(read))
}

#[derive(OpenApi)]
#[openapi(
    paths(read),
    components(schemas(AgentWork, InlineAgentDisclosure, DisclosureReceipt))
)]
pub(super) struct DisclosureCatalog;
