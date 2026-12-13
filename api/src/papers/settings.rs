use super::*;

const SETTINGS_ID: &str = "paper-review";

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ReviewSettings {
    approval_threshold: i32,
}

// verus-boundary e24f843a294afa4daf25d785c612c16acebca15f8b1473efb5566214b458cd65 Reads the optional saved settings from MongoDB and applies the verified threshold selection.
pub(super) async fn approval_threshold(a: &App) -> Result<i32> {
    let saved = a
        .store
        .durable_collection("settings")
        .find_one(doc! {"_id": SETTINGS_ID})
        .await?;
    workflow::threshold(
        saved.is_some(),
        saved
            .as_ref()
            .and_then(|r| r.get_i32("approvalThreshold").ok()),
    )
    .ok_or(DATA)
}

// verus-boundary 19f49e4d15612494512d838b3e51c990b26ab7b4a30fd4e8fc15737010b3eba5 Requires the current organizational administrator and checks the browser's pinned subject at the HTTP boundary.
pub(super) async fn administrator(a: &App, h: &HeaderMap, method: &Method) -> Result<String> {
    let (_, actor) = permissions::administrator(a, h, method).await?;
    auth::expected_subject(h, Some(&actor.user.subject), false, true)?;
    Ok(actor.user.subject)
}

#[utoipa::path(get,path="/api/v1/admin/papers/settings",operation_id="readPaperReviewSettings",
    security(("BrowserSession"=[]),("NyxIDProxy"=[],"NyxIDDelegation"=[])),responses((status=200,body=ReviewSettings,description="Approval threshold for newly submitted paper versions.")))]
// verus-boundary 9f04c0da2629025e1694ce624332c40e6a1ac116a59bad54dcc490b24d141ee1 Authenticates the administrator and renders the saved review settings.
pub(super) async fn read(State(a): State<App>, h: HeaderMap) -> Result<Json<ReviewSettings>> {
    permissions::read_administrator(&a, &h).await?;
    Ok(Json(ReviewSettings {
        approval_threshold: approval_threshold(&a).await?,
    }))
}

#[utoipa::path(put,path="/api/v1/admin/papers/settings",operation_id="updatePaperReviewSettings",
    request_body=ReviewSettings,security(("BrowserSession"=[])),responses((status=200,body=ReviewSettings,description="The saved default for new versions. Existing versions retain their threshold.")))]
// verus-boundary 4954fe97d0c432d8e96b63d97a12d897b361fa444e5e70915262a1db70ea21ec Authenticates the administrator, validates the threshold through workflow::threshold and persists the setting for new rounds.
pub(super) async fn update(
    State(a): State<App>,
    h: HeaderMap,
    Json(settings): Json<ReviewSettings>,
) -> Result<Json<ReviewSettings>> {
    let actor = administrator(&a, &h, &Method::PUT).await?;
    if workflow::threshold(true, Some(settings.approval_threshold)).is_none() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "invalid_paper_review_threshold",
        ));
    }
    let saved=a.store.durable_collection("settings").find_one_and_update(doc!{"_id":SETTINGS_ID},
        doc!{"$set":{"approvalThreshold":settings.approval_threshold,"updatedBy":actor},"$currentDate":{"updatedAt":true}})
        .upsert(true).return_document(ReturnDocument::After).await?.ok_or(DATA)?;
    summer::tracing::info!(
        event = "paper_review_settings_saved",
        approval_threshold = settings.approval_threshold
    );
    Ok(Json(ReviewSettings {
        approval_threshold: saved.get_i32("approvalThreshold").map_err(|_| DATA)?,
    }))
}
