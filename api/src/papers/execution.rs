//! A verified inventory owns its ordered plan and progress. Each new problem owns
//! its immutable origin and the unique keys that make delivery safe to repeat.
use super::{milestone, workflow};
use crate::publication_policy::{self, paper_execution as policy};
use crate::{problems, publishing, store, ApiError, App, Result, StatusCode};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, oid::ObjectId, Document},
    options::IndexOptions,
    Collection, IndexModel,
};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use summer::tracing;

const INVALID: ApiError = ApiError(StatusCode::CONFLICT, "paper_plan_invalid");
const DUPLICATE: ApiError = ApiError(StatusCode::CONFLICT, "paper_problem_requires_deduplication");
const MISSING_LOCAL: ApiError = ApiError(StatusCode::CONFLICT, "paper_local_problem_unavailable");
const PAUSED: ApiError = ApiError(StatusCode::CONFLICT, "paper_execution_paused");

// verus-boundary c713177817d5b37f9f0778e5fdf1cfe4a930258b0d6e9e3d0ee6d5373a1e1e43 Extracts a required BSON string from the stored materialization plan.
fn field<'a>(row: &'a Document, name: &str) -> Result<&'a str> {
    row.get_str(name).map_err(|_| INVALID)
}

struct Item {
    receipt: Document,
    draft: Option<Document>,
    external: Option<workflow::ExternalEvidence>,
}

// verus-boundary 030566ecb0f5f28c2fa694d7940c4bad5c5688fdf4478727e704527db49dfbbc Decodes the frozen BSON points, validates statement uniqueness and dependency resolution, obtains reviewed targets and constructs the stored plan and receipts.
fn prepare(round: &Document) -> Result<Vec<Item>> {
    let round_id = round.get_object_id("_id").map_err(|_| INVALID)?;
    let tree = round.get_document("treeScope").ok();
    let identity = round.get_str("paperIdentity").ok();
    let url = round.get_str("sourceUrl").ok();
    if tree.is_none() && (identity.is_none() || url.is_none()) {
        return Err(INVALID);
    }
    let digest = field(round, "sourceSha256")?;
    let points = round.get_array("points").map_err(|_| INVALID)?;
    if points.is_empty() || points.len() > 512 {
        return Err(INVALID);
    }
    let mut items = Vec::with_capacity(points.len());
    let mut locators = HashMap::new();
    let mut statements = HashMap::new();
    let mut targets = HashSet::new();
    let mut dependencies = Vec::with_capacity(points.len());
    for point in points {
        let point = point.as_document().ok_or(INVALID)?;
        let locator = field(point, "locator")?;
        let statement = field(point, "statement")?;
        let decision = point.get_document("disposition").map_err(|_| INVALID)?;
        let kind = field(decision, "kind")?;
        let mut receipt = doc! {"locator":locator, "kind":kind};
        if locators.insert(locator, items.len()).is_some() {
            return Err(INVALID);
        }
        let statement_key =
            crate::auth::sha256(&statement.split_whitespace().collect::<Vec<_>>().join(" "));
        if matches!(kind, "local" | "external" | "create") {
            if let Some(previous) = statements.insert(statement_key.clone(), kind) {
                if !workflow::statement_available(Some(previous == "create"), kind == "create") {
                    return Err(DUPLICATE);
                }
            }
        }
        let mut draft = None;
        let mut parent = None;
        let mut external = None;
        match kind {
            "create" => {
                // The full statement includes the assumptions. A textual match
                // can stop a creation, but cannot establish semantic equivalence.
                let payload = decision.get_document("publication").map_err(|_| INVALID)?;
                let mut row = publishing::paper_publication(
                    payload,
                    round,
                    point,
                    ObjectId::new(),
                    Some(crate::tags::source_form_from_key(field(point, "form")?).ok_or(INVALID)?),
                )?;
                if row.get_str("statement").ok() != Some(statement) {
                    return Err(INVALID);
                }
                let review = publishing::paper_review::attestation(round, point)?;
                if !targets.insert(field(&review, "targetDigest")?.to_owned()) {
                    return Err(DUPLICATE);
                }
                row.insert("paperPreReview", review);

                // Ordinary direct publication keys are serialized JSON arrays.
                let coordinate = if let Some(scope) = tree {
                    serde_json::json!([
                        field(scope, "treeId")?,
                        field(scope, "node")?,
                        field(point, "key")?,
                        field(scope, "reviewDigest")?
                    ])
                } else {
                    serde_json::json!([identity, locator.trim().to_lowercase()])
                };
                let request = format!("paper:{}", crate::auth::sha256(&coordinate.to_string()));
                row.extend(doc!{"publicationRequest":request, "paperStatementKey":statement_key,
                    "paperOrigin": {"roundId":round_id.to_hex(),"paperIdentity":identity,"sourceSha256":digest,
                        "sourceUrl":url,"locator":locator,"quote":field(point,"quote")?,"statement":statement,
                        "form":field(point,"form")?, "disposition":decision}});
                if let Some(scope) = tree {
                    let statements = point.get_document("statements").map_err(|_| INVALID)?;
                    let evidence = serde_json::json!([
                        field(statements, "en")?,
                        field(statements, "zh")?,
                        point.get("assumptions"),
                        point.get("derive"),
                        field(point, "form")?
                    ]);
                    row.insert(
                        "paperPointDigest",
                        crate::auth::sha256(&evidence.to_string()),
                    );
                    let origin = row.get_document_mut("paperOrigin").map_err(|_| INVALID)?;
                    origin.extend(doc!{"treeId":field(scope,"treeId")?,"node":field(scope,"node")?,
                        "revision":scope.get_i64("revision").map_err(|_|INVALID)?,"key":field(point,"key")?});
                }
                draft = Some(row);
            }
            "local" => {
                let target = field(decision, "target")?;
                if !crate::problem_ids::valid(target) {
                    return Err(MISSING_LOCAL);
                }
                receipt.insert("problemId", target);
            }
            "external" => {
                let target = field(decision, "target")?;
                let declaration = decision.get_str("leanDeclaration").ok();
                external = Some(super::external_evidence(target, declaration));
                receipt.insert("target", target);
            }
            "derived" if tree.is_some() => {
                let premises = point.get_array("derive").map_err(|_| INVALID)?;
                if premises.is_empty() {
                    return Err(INVALID);
                }
                receipt.insert("derive", premises.clone());
            }
            "derived" => {
                let target = field(decision, "target")?;
                parent = Some(target);
                receipt.insert("target", target);
            }
            "uncertain" => return Err(ApiError(StatusCode::CONFLICT, "paper_point_unresolved")),
            _ => return Err(INVALID),
        }
        dependencies.push(parent);
        items.push(Item {
            receipt,
            draft,
            external,
        });
    }
    let parents = dependencies
        .into_iter()
        .map(|target| {
            target
                .map(|locator| locators.get(locator).copied().ok_or(INVALID))
                .transpose()
        })
        .collect::<Result<Vec<_>>>()?;
    if !(0..parents.len()).all(|start| policy::resolves(&parents, start)) {
        return Err(INVALID);
    }
    Ok(items)
}

// An existing draft may already have been edited or published since the initial
// insertion. Compare the stored origin and return its real ID without editing it.
// verus-boundary 11818a4f3e42017c8c2c2f1e82c75e23b35e9b1c19d6f358a9200ec25fab66fd Reads numbered rows and projects their BSON provenance, point, review and frozen content into share_number or exact request replay.
async fn inspect_draft(c: &Collection<Document>, draft: &Document) -> Result<Option<Document>> {
    let request = field(draft, "publicationRequest")?;
    if let Some(own) = c
        .find_one(doc! {"publicationRequest":request})
        .projection(doc! {"paperOrigin":1,"problemId":1,"stage":1,"frozen":1})
        .await?
    {
        let same = own.get("paperOrigin") == draft.get("paperOrigin")
            && own.get("frozen") == draft.get("frozen");
        return match publication_policy::id_collision(Some(own), same) {
            publication_policy::Collision::Replay(issued) => Ok(Some(issued)),
            _ => Err(DUPLICATE),
        };
    }
    let origin = draft.get_document("paperOrigin").map_err(|_| INVALID)?;
    let statement = field(draft, "statement")?;
    let target = field(
        draft.get_document("paperPreReview").map_err(|_| INVALID)?,
        "targetDigest",
    )?;
    let lean = field(
        draft.get_document("frozen").map_err(|_| INVALID)?,
        "leanStatement",
    )?;
    let urls: Vec<_> = ["paperIdentity", "sourceUrl"]
        .iter()
        .filter_map(|k| origin.get_str(k).ok())
        .collect();
    let mut location =
        doc! {"references":{"$elemMatch":{"url":{"$in":urls},"locator":field(origin,"locator")?}}};
    // A locator such as "Theorem 1" is chapter-local in a tree.
    if let Ok(tree) = origin.get_str("treeId") {
        location.insert(
            "$or",
            vec![
                doc! {"paperOrigin.treeId":{"$ne":tree}},
                doc! {"paperOrigin.node":field(origin,"node")?},
            ],
        );
    }
    let mut matches = c.find(doc!{"publicationRequest":{"$ne":request}, "$or":[
        {"paperStatementKey":field(draft,"paperStatementKey")?},
        {"statement":statement}, {"frozen.statement":statement},
        {"paperPreReview.targetDigest":target},{"sourceReview.targetDigest":target},{"target.digest":target},
        {"frozen.leanStatement":lean, "frozen.leanInputKind":draft.get_document("frozen").map_err(|_|INVALID)?.get("leanInputKind")},
        location
    ]}).projection(doc!{"paperOrigin.treeId":1,"paperOrigin.node":1,"paperPointDigest":1,
            "paperPreReview.targetDigest":1,"problemId":1,"stage":1,"frozen":1})
        .limit(2).await?;
    let Some(other) = matches.try_next().await? else {
        return Ok(None);
    };
    let sibling = origin.get_str("treeId").is_ok_and(|tree| {
        other.get_document("paperOrigin").is_ok_and(|stored| {
            stored.get_str("treeId").ok() == Some(tree)
                && stored
                    .get_str("node")
                    .is_ok_and(|node| Some(node) != origin.get_str("node").ok())
        })
    });
    let mut content = draft.get_document("frozen").map_err(|_| INVALID)?.clone();
    let mut saved = other.get_document("frozen").map_err(|_| DUPLICATE)?.clone();
    // Each independent review binds its own citation and chapter locator.
    for frozen in [&mut content, &mut saved] {
        frozen.remove("paperCitation");
        frozen
            .get_document_mut("targetRegistration")
            .map_err(|_| DUPLICATE)?
            .get_document_mut("registration")
            .map_err(|_| DUPLICATE)?
            .remove("locator");
    }
    if !policy::share_number(
        sibling,
        other.get_str("stage").is_ok_and(|s| s != "deleted")
            && other
                .get_str("problemId")
                .is_ok_and(crate::problem_ids::valid),
        draft.contains_key("paperPointDigest")
            && draft.get("paperPointDigest") == other.get("paperPointDigest"),
        other
            .get_document("paperPreReview")
            .is_ok_and(|r| r.get_str("targetDigest").ok() == Some(target)),
        content == saved,
        matches.try_next().await?.is_none(),
    ) {
        return Err(DUPLICATE);
    }
    Ok(Some(other))
}

// verus-boundary 6de9d5f05138b559dab9770173cb19a05d0778e68a05209bf78e538ebe9ae5e8 Writes a numbered draft using the candidate IDs, reconciles a duplicate-key result against its stored origin and retries supported prefix collisions.
async fn insert_numbered(c: &Collection<Document>, source: &Document) -> Result<Document> {
    let mut row = source.clone();
    let id = row.get_object_id("_id").map_err(|_| INVALID)?;
    for (name, prefix) in crate::problem_ids::candidates(id, field(source, "statementSlug")?) {
        row.insert("problemId", name);
        row.insert("problemIdPrefix", prefix);
        match c.insert_one(&row).await {
            Ok(_) => return Ok(row),
            Err(error) if store::duplicate_key(&error) => {
                if let Some(written) = inspect_draft(c, source).await? {
                    return Ok(written);
                }
                // Only a public number prefix collided. Continue with its longer suffix.
            }
            Err(error) => return Err(error.into()),
        }
    }
    Err(ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "problem_id_unavailable",
    ))
}

// verus-boundary 13aef1a8e917308f16f82e60855c11f490b37fc6653cb6ce6f9ab8bbe4fa67d7 Resolves MongoDB drafts through the insertion decision and writes a local receipt for a separately owned publication.
async fn handle_item(c: &Collection<Document>, item: &Item, commit: bool) -> Result<Document> {
    if item
        .external
        .is_some_and(|e| e != workflow::ExternalEvidence::Lean)
    {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "paper_external_lean_required",
        ));
    }
    let mut receipt = item.receipt.clone();
    if let Some(draft) = &item.draft {
        let found = inspect_draft(c, draft).await?;
        if found.is_none() && !crate::problem_ids::valid_new_slug(field(draft, "statementSlug")?) {
            return Err(crate::invalid("invalid_statement_slug"));
        }
        let row = match policy::draft(found, commit) {
            policy::Draft::Reuse(existing) => Some(existing),
            policy::Draft::Insert => Some(insert_numbered(c, draft).await?),
            policy::Draft::Skip => None,
        };
        if let Some(row) = row {
            receipt.insert("problemId", field(&row, "problemId")?);
            if row.get("paperOrigin") != draft.get("paperOrigin") {
                receipt.insert("kind", "local");
                return Ok(receipt);
            }
            receipt.insert(
                "draftId",
                row.get_object_id("_id").map_err(|_| INVALID)?.to_hex(),
            );
            receipt.insert("publicationStage", field(&row, "stage")?);
        }
    } else if let Ok(id) = receipt.get_str("problemId") {
        let mut ready = problems::ready();
        ready.insert("problemId", id);
        if c.find_one(ready)
            .projection(doc! {"_id":1})
            .await?
            .is_none()
        {
            return Err(MISSING_LOCAL);
        }
    }
    Ok(receipt)
}

// verus-boundary d5b71e458d9dc7d7b9c6128ebddbe8da95974f3eed8ca72419997f00357e86b9 Stores a blocked state and its diagnostic subject to the current execution revision, then emits the resulting event.
async fn hold(
    c: &Collection<Document>,
    filter: Document,
    error: ApiError,
    locator: Option<&str>,
) -> Result<()> {
    // Storage outages are retried by the recovery pass and preserve the intent.
    if error.0.is_server_error() {
        return Err(error);
    }
    let id = filter.get_object_id("_id").map_err(|_| INVALID)?;
    let changed = c.update_one(
        filter,
        doc! {"$set":{"status":"blocked","active":false,"blockedReason":error.1,"blockedLocator":locator},
        "$push":{"milestones":milestone("blocked")},"$unset":{"writingPoint":""}},
    )
    .await?;
    if changed.modified_count == 1 {
        tracing::warn!(event="paper_plan_state", round_id=%id, status="blocked", code=error.1);
    }
    Ok(())
}

// verus-boundary d8adf312bc81a1c95eb8fbde424ad50e70ce79388523d82a5f4875039f1364be Builds the MongoDB predicate for active verified and materializing rounds.
fn executable_rounds() -> Document {
    doc! {"status":{"$in":["verified","materializing"]},"$or":[
        {"treeScope":{"$exists":false},"active":true},
        {"treeScope.children":{"$size":0},"decisionSlot":{"$type":"string"},"pointCount":{"$gt":0}}
    ]}
}

// verus-boundary 3a00146274649d1205eed5d193e928ea15ccc10300180c8240f9726ef81e2810 Loads the durable round and election, applies admitted, step and pending_item, and persists each materialization receipt with a guarded cursor advance.
pub(crate) async fn execute(a: &App, id: ObjectId) -> Result<()> {
    let papers = super::collection(a).await?;
    let mut selection = executable_rounds();
    selection.insert("_id", id);
    let Some(round) = papers.find_one(selection).await? else {
        return Ok(());
    };
    let selected = if round.contains_key("decisionSlot") {
        Some(super::decision::owns(a, &round).await?)
    } else {
        None
    };
    let status = field(&round, "status")?;
    let scope = round.get_document("treeScope").ok();
    if !policy::admitted(
        policy::executable(
            scope.is_some(),
            scope.is_some_and(|s| s.get_array("children").is_ok_and(Vec::is_empty)),
            selected == Some(true),
            round.get_i32("pointCount").is_ok_and(|n| n > 0),
            round.get_bool("active").ok() == Some(true),
        ),
        matches!(status, "verified" | "materializing"),
        selected,
    ) {
        return Err(INVALID);
    }
    let mut base = executable_rounds();
    base.extend(doc! {"_id":id,"status":status});
    let items = match prepare(&round) {
        Ok(items) => items,
        Err(error) => return hold(papers, base, error, None).await,
    };
    let problems = a.store.problems().await?;
    if items.iter().any(|i| i.draft.is_some()) {
        a.store
            .paper_draft_index
            .get_or_try_init(|| async {
                let unique = |key: &str, name: &str| {
                    IndexModel::builder()
                        .keys(doc! {key:1})
                        .options(
                            IndexOptions::builder()
                                .name(name.to_owned())
                                .unique(true)
                                .partial_filter_expression(doc! {key:{"$type":"string"}})
                                .build(),
                        )
                        .build()
                };
                problems
                    .create_indexes([
                        unique("paperStatementKey", "unique_paper_statement"),
                        unique("paperPreReview.targetDigest", "unique_paper_target"),
                    ])
                    .await?;
                Ok::<_, ApiError>(())
            })
            .await?;
    }
    if status == "verified" {
        for item in &items {
            if let Err(error) = handle_item(problems, item, false).await {
                return hold(papers, base, error, item.receipt.get_str("locator").ok()).await;
            }
        }
        let changed = papers
            .update_one(
                base,
                doc! {"$set":{"status":"materializing","planResults":[],"planCursor":0,"deliveryPending":false},"$push":{"milestones":milestone("materializing")}},
            )
            .await?;
        if changed.matched_count == 0 {
            return Ok(());
        }
        tracing::info!(event="paper_plan_state", round_id=%id, status="materializing");
    }
    loop {
        let mut active = executable_rounds();
        active.extend(doc! {"_id":id,"status":"materializing"});
        let Some(state) = papers
            .find_one(active.clone())
            .projection(doc! {"planCursor":1,"writingPoint":1,"pauseRequested":1,
            "receiptCount":{"$cond":[{"$isArray":"$planResults"},{"$size":"$planResults"},-1]}})
            .await?
        else {
            return Ok(());
        };
        let cursor = state.get_i32("planCursor").map_err(|_| INVALID)?;
        let mut progress = active;
        progress.insert("planCursor", cursor);
        let count = state.get_i32("receiptCount").map_err(|_| INVALID)?;
        let intent = match state.get("writingPoint") {
            Some(value) => match value.as_i32() {
                Some(index) => Some(index),
                None => return hold(papers, progress, INVALID, None).await,
            },
            None => None,
        };
        let paused = state.get_bool("pauseRequested").ok() == Some(true);
        if intent.is_none() {
            progress.insert("writingPoint", doc! {"$exists":false});
        }
        let step = policy::step(cursor, count, items.len(), intent, paused);
        // The intention survives a crash between numbering a problem and recording its receipt.
        let next = match step {
            policy::Step::Invalid => return hold(papers, progress, INVALID, None).await,
            policy::Step::Pause => {
                let locator = items
                    .get(cursor as usize)
                    .and_then(|i| i.receipt.get_str("locator").ok());
                return hold(papers, progress, PAUSED, locator).await;
            }
            policy::Step::Complete => {
                progress.insert("pauseRequested", doc! {"$ne":true});
                let completed=papers.update_one(progress, doc! {"$set":{"status":"completed"},"$push":{"milestones":milestone("completed")}}).await?;
                if completed.modified_count == 1 {
                    tracing::info!(event="paper_plan_state", round_id=%id, status="completed");
                }
                return Ok(());
            }
            policy::Step::Reserve(next) => {
                progress.insert("pauseRequested", doc! {"$ne":true});
                if papers
                    .update_one(progress.clone(), doc! {"$set":{"writingPoint":cursor}})
                    .await?
                    .matched_count
                    == 0
                {
                    continue;
                }
                next
            }
            policy::Step::Resume(next) => next,
        };
        progress.remove("pauseRequested");
        progress.insert("writingPoint", cursor);
        let item = policy::pending_item(&items, cursor, next).ok_or(INVALID)?;
        let receipt = match handle_item(problems, item, true).await {
            Ok(receipt) => receipt,
            Err(error) => {
                return hold(
                    papers,
                    progress,
                    error,
                    item.receipt.get_str("locator").ok(),
                )
                .await
            }
        };
        let problem = receipt.get_str("problemId").ok().map(str::to_owned);
        let mut saved = doc! {"planCursor":next};
        let created = receipt.contains_key("draftId");
        if created {
            saved.insert("deliveryPending", true);
        }
        let update =
            doc! {"$push":{"planResults":receipt},"$set":saved,"$unset":{"writingPoint":""}};
        if papers.update_one(progress, update).await?.modified_count == 1 && created {
            if let Some(name) = problem {
                tracing::info!(event="paper_problem_recorded", round_id=%id, problem_id=%name);
            }
        }
    }
}

// verus-boundary 0753b2981a2ebb3cf43bff725bec25747d24af2165e38819255444ee35a95f8a Schedules the periodic worker and reports operational failures through tracing.
pub(crate) async fn run_pending(a: &App) {
    loop {
        if let Err(error) = run_due_plans(a).await {
            tracing::error!(event = "paper_plan_recovery_failed", code = error.1);
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

// verus-boundary 36133905a6b27d4d2778fbf7587b7851d4e1e8b96748b9d3807cf2e3aba56fbe Scans due MongoDB execution rounds and runs their guarded plans.
async fn run_due_plans(a: &App) -> Result<()> {
    super::decision::recover(a).await?;
    let mut rows = super::collection(a)
        .await?
        .find(executable_rounds())
        .projection(doc! {"_id":1})
        .await?;
    while let Some(row) = rows.try_next().await? {
        let id = row.get_object_id("_id").map_err(|_| INVALID)?;
        if let Err(error) = execute(a, id).await {
            tracing::error!(event = "paper_plan_execution_failed", round_id=%id, code = error.1);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) async fn run_due(a: &App) -> Result<()> {
    run_due_plans(a).await?;
    if a.problem_provisioner.configured() {
        deliver_pending(a).await?;
    }
    Ok(())
}

// Publication delivery is recoverable independently of issue-number allocation.
// A blocked or returned inventory still owes delivery for every number it issued.
// verus-boundary 9a699c5866c9513198e10d969d56aa806222d7b0328e77ce729c633d2b917d07 Scans saved delivery receipts, checks publication progress and conditionally records the delivery stage.
pub(crate) async fn deliver_pending(a: &App) -> Result<()> {
    let papers = super::collection(a).await?;
    let mut plans = papers
        .find(doc! {"status":{"$in":["completed","blocked","returned"]},"deliveryPending":true})
        .projection(doc! {"planResults":1})
        .await?;
    while let Some(plan) = plans.try_next().await? {
        let round = plan.get_object_id("_id").map_err(|_| INVALID)?;
        let results = plan.get_array("planResults").map_err(|_| INVALID)?;
        let mut finished = true;
        for result in results {
            let receipt = result.as_document().ok_or(INVALID)?;
            if field(receipt, "kind")? != "create" {
                continue;
            }
            let id = ObjectId::parse_str(field(receipt, "draftId")?).map_err(|_| INVALID)?;
            let name = field(receipt, "problemId")?;
            let outcome = advance_publication(a, id, name, round).await;
            if crate::provisioning::publisher_retry_at().is_some() {
                return Ok(());
            }
            match outcome {
                Ok(stage) => {
                    finished &= matches!(delivery(&stage), policy::Delivery::Done);
                    if receipt.get_str("publicationStage").ok() != Some(&stage) {
                        let changed = papers.update_one(doc!{"_id":round,"deliveryPending":true,"planResults":{"$elemMatch":{"draftId":id.to_hex(),"publicationStage":receipt.get("publicationStage")}}},
                            doc!{"$set":{"planResults.$.publicationStage":&stage}}).await?;
                        if changed.modified_count == 1 {
                            tracing::info!(event="paper_target_state",round_id=%round,problem_id=name,status=%stage);
                        }
                    }
                }
                Err(error) => {
                    finished = false;
                    tracing::error!(event = "paper_target_delivery_failed", round_id=%round, problem_id=name, code = error.1);
                }
            }
        }
        if finished {
            papers
                .update_one(
                    doc! {"_id":round,"deliveryPending":true,"planResults":{"$not":{"$elemMatch":{"kind":"create","publicationStage":{"$nin":["ready","deleted"]}}}}},
                    doc! {"$set":{"deliveryPending":false}},
                )
                .await?;
        }
    }
    Ok(())
}

// verus-boundary dadd2bd9a9ac2dcbcdf2f17eb72fb9af41c2444c44c48cc8dda73dbf8d5aae04 Decodes the MongoDB publication stage into the verified delivery decision.
fn delivery(stage: &str) -> policy::Delivery {
    policy::delivery(stage == "ready", stage == "deleted", stage == "queued")
}

// verus-boundary 3366dc6b32810c479662cc9f2a5ccc6733c8b6eeb271b6d224ef9c57e607a96d Reads the frozen problem and dispatches the verified delivery step to the publication or provisioning provider.
async fn advance_publication(a: &App, id: ObjectId, name: &str, round: ObjectId) -> Result<String> {
    let collection = a.store.problems().await?;
    let filter = doc! {"_id":id,"problemId":name,"paperOrigin.roundId":round.to_hex()};
    let row = collection.find_one(filter.clone()).await?.ok_or(INVALID)?;
    let stage = field(&row, "stage")?;
    let action = delivery(stage);
    if matches!(action, policy::Delivery::Done) {
        return Ok(stage.to_owned());
    }
    let awaiting = row
        .get_document("provisioning")
        .ok()
        .and_then(|p| p.get_str("step").ok())
        == Some("awaiting_target");
    if awaiting && !row.contains_key("sourceReview") {
        publishing::paper_review::advance(a, &row).await?;
    }
    use crate::provisioning::ResumeError;
    let progress = if matches!(action, policy::Delivery::Start) {
        a.problem_provisioner.start(id).await
    } else {
        a.problem_provisioner.resume_paper(id).await
    };
    if matches!(progress, Err(ResumeError::Database)) {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "paper_publication_unavailable",
        ));
    }
    let current = collection
        .find_one(filter)
        .projection(doc! {"stage":1})
        .await?
        .ok_or(INVALID)?;
    Ok(field(&current, "stage")?.to_owned())
}
