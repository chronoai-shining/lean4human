//! Only a reader's saved queries and position live here. Resolve public events on every read.
use super::*;
use crate::publication_policy::discovery::{advance_read, follow_version};
use mongodb::bson::deserialize_from_document;

const INVALID: ApiError = ApiError(StatusCode::BAD_REQUEST, "invalid_paper_follow");
const CONFLICT: ApiError = ApiError(StatusCode::CONFLICT, "paper_follows_changed");

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    version: i64,
    filters: Vec<String>,
    read_through: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct FollowEdit {
    expected_version: i64,
    /// Public discovery query without the leading question mark. An empty string follows all.
    follow: Option<String>,
    /// Use the canonical query returned by GET.
    unfollow: Option<String>,
    /// A visible position on the latest page. Marks this event and older events read.
    read_through: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Feed {
    locale: Option<String>,
    cursor: Option<String>,
}

// verus-boundary be8601f4875f3d31fe2f54ddcdc9a6743da5ffd417a810a52fa793078bad5d22 Opens the existing Paper session and decodes the issuer-scoped MongoDB document.
async fn load(
    a: &App,
    h: &HeaderMap,
    method: &Method,
) -> Result<(Collection<Document>, String, Saved)> {
    let (issuer, sub, _) = auth::paper_principal(a, h, method, false).await?;
    let key = account_key(&issuer, &sub);
    let c = a.store.durable_collection("paperFollows");
    let state = c
        .find_one(doc! {"_id":&key})
        .await?
        .map(deserialize_from_document::<Saved>)
        .transpose()
        .map_err(|_| DATA)?
        .unwrap_or_default();
    Ok((c, key, state))
}

#[utoipa::path(get,path="/api/v1/account/paper-follows",operation_id="readPaperFollows",
security(("NyxIDProxy"=[]),("BrowserSession"=[])),responses((status=200,description="Own version, canonical filters and readThrough position")))]
// verus-boundary 9a10c10aa703a94d5b36d16db395c55d1679209e3d85c7e29092418c7e392680 Returns the authenticated reader's saved filters as JSON.
pub(super) async fn read(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let (_, _, state) = load(&a, &h, &Method::GET).await?;
    Ok(Json(json!(state)))
}

// verus-boundary d499ab7d51dc7d9aa862983b9dad078f506ef1fb6bf06ea0142b2c3b9b83f094 Decodes an edit and applies advance_read and follow_version using a MongoDB compare-and-set on the authenticated reader.
#[utoipa::path(post,path="/api/v1/account/paper-follows",operation_id="editPaperFollows",request_body=FollowEdit,
security(("NyxIDProxy"=[]),("BrowserSession"=[])),responses((status=200,description="Updated or already applied. Submit exactly one edit at a time."),(status=400,description="Invalid query, read position or more than 32 filters"),(status=409,description="Reload before editing")))]
pub(super) async fn edit(
    State(a): State<App>,
    h: HeaderMap,
    Json(input): Json<FollowEdit>,
) -> Result<Json<Value>> {
    let (c, key, mut state) = load(&a, &h, &Method::POST).await?;
    if input.expected_version < 0 {
        return Err(INVALID);
    }
    let changed = match (input.follow, input.unfollow, input.read_through) {
        (Some(raw), None, None) => {
            let filter = discovery::canonical_follow(&raw)?;
            if state.filters.contains(&filter) {
                false
            } else {
                if state.filters.len() >= 32 {
                    return Err(INVALID);
                }
                state.filters.push(filter);
                true
            }
        }
        (None, Some(raw), None) => {
            let filter = discovery::canonical_follow(&raw)?;
            let n = state.filters.len();
            state.filters.retain(|f| f != &filter);
            n != state.filters.len()
        }
        (None, None, Some(position)) => {
            let newer = state
                .read_through
                .as_ref()
                .is_none_or(|old| old < &position);
            if newer {
                let page = discovery::updates(&a, &state.filters, "en", None).await?;
                let visible = page["events"]
                    .as_array()
                    .ok_or(DATA)?
                    .iter()
                    .any(|e| e["position"] == position);
                if !advance_read(visible, newer) {
                    return Err(INVALID);
                }
                state.read_through = Some(position);
            }
            newer
        }
        _ => return Err(INVALID),
    };
    let previous = state.version;
    state.version = follow_version(previous, input.expected_version, changed).ok_or(CONFLICT)?;
    if changed {
        let document = serialize_to_document(&state).map_err(|_| DATA)?;
        match c
            .update_one(doc! {"_id":key,"version":previous}, doc! {"$set":document})
            .upsert(previous == 0)
            .await
        {
            Ok(r) if r.matched_count == 0 && r.upserted_id.is_none() => return Err(CONFLICT),
            Err(e) if crate::store::duplicate_key(&e) => return Err(CONFLICT),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
    }
    Ok(Json(json!(state)))
}

// verus-boundary 77010a51bff8879d3ca420333dc06fc84f5d9ec13bd183a1798094fbc3a48a42 Serializes a fresh public feed selected by the authenticated reader's saved filters.
#[utoipa::path(get,path="/api/v1/account/paper-follows/updates",operation_id="readFollowedPaperUpdates",
params(("locale"=Option<String>,Query),("cursor"=Option<String>,Query)),
security(("NyxIDProxy"=[]),("BrowserSession"=[])),responses((status=200,description="One page of public events across saved queries with the version and readThrough used")))]
pub(super) async fn updates(
    State(a): State<App>,
    h: HeaderMap,
    Query(q): Query<Feed>,
) -> Result<Json<Value>> {
    let (_, _, state) = load(&a, &h, &Method::GET).await?;
    let locale = LocaleQuery { locale: q.locale }.resolve()?;
    let mut page = discovery::updates(&a, &state.filters, locale, q.cursor.as_deref()).await?;
    page["version"] = json!(state.version);
    page["readThrough"] = json!(state.read_through);
    Ok(Json(page))
}
