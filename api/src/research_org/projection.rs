//! Consume public receipt invalidations independently of the board timer and the proof writer.
use super::{AFFILIATIONS, CONTRIBUTIONS};
use crate::{catalog_policy::HonorCategory, live::receipts::Window, proofs, App, Result, CHANGED};
use chrono_kameo_es::projection::{MongoProjection, ProjectionStore};
use futures_util::{stream, StreamExt, TryStreamExt};
use mongodb::{
    bson::{doc, oid::ObjectId, DateTime},
    options::ReturnDocument,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio::time::Instant;

#[path = "projection_policy.rs"]
mod policy;

#[derive(Deserialize)]
struct Account {
    terms: Vec<Term>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Term {
    id: String,
    public_id: String,
    github_id: Option<String>,
    binding_id: Option<ObjectId>,
    start: DateTime,
    end: Option<DateTime>,
    confirmed_through: DateTime,
    shared: bool,
}

// verus-boundary f504a9240a4b7ec5bd0079e92f1caa81c465c9d21df56d72bfffac553e170cba Pass projected BSON intervals through covers and unique to resolve one term.
fn selected(terms: &[Term], at: i64) -> Option<&Term> {
    let mut found = terms.iter().filter(|term| {
        policy::covers(
            term.binding_id.is_some(),
            term.shared,
            term.start.timestamp_millis(),
            term.end.map(|t| t.timestamp_millis()),
            term.confirmed_through.timestamp_millis(),
            at,
        )
    });
    policy::unique(found.next(), found.next().is_some())
}

// verus-boundary d1078512d6ce404f4ec271cafa4cb6ad0c3d4fdf38132484033946a828cba5bb Serialize the verified receipt ObjectId and timestamp for MongoProjection.
fn receipt_fields(id: ObjectId) -> Value {
    json!({"receiptId": id, "verifiedAt": id.timestamp()})
}

// verus-boundary 93cc85946b8716fb81c7d2badd75b05d7da2994c2575cce48f934d2bb837f9ae Encode the existing accepted catalog row and verified term as an organization projection.
fn contribution(row: &proofs::CatalogRow, terms: &HashMap<String, Vec<Term>>) -> Option<Value> {
    let receipt = row.accepted.as_ref()?;
    let author = receipt.author()?;
    let term = selected(
        terms.get(&author.github_id)?,
        receipt.id.timestamp().timestamp_millis(),
    )?;
    let category = match proofs::projected_category(&row.problem).category {
        HonorCategory::Formalization => "formalizations",
        HonorCategory::OpenResolution => "openResolutions",
        HonorCategory::Uncategorized => "other",
    };
    let mut fields = receipt_fields(receipt.id);
    fields.as_object_mut()?.extend(
        json!({
            "publicId":term.public_id, "termId":term.id,
            "githubId":author.github_id, "login":author.login,
            "category":category, "verdict":receipt.record.verdict,
            "title":row.problem.get_str("title").ok()?,
            "titleZh":proofs::projected_title(&row.problem, "zh"),
            "titleEn":proofs::projected_title(&row.problem, "en")
        })
        .as_object()?
        .clone(),
    );
    Some(fields)
}

enum Scope<'a> {
    Problem(&'a str),
    Author(&'a str),
    All,
}

/// Allocate before reading. A delayed worker cannot restore a withdrawn verdict over
/// a newer receipt, even when several API replicas receive the same notification.
// verus-boundary 9e0679b5cd36c72141245687919e5a1d2b3a2d011edc0c47af4b9f9e9607e16b Read persistent sources, allocate a revision and apply MongoProjection writes by problem.
async fn update(app: &App, scope: Scope<'_>) -> Result<()> {
    let source = &app.store;
    let projection = MongoProjection(source.durable_collection(CONTRIBUTIONS));
    let ticket = projection
        .0
        .find_one_and_update(doc! {"_id":"revision"}, doc! {"$inc":{"value":1_i64}})
        .upsert(true)
        .return_document(ReturnDocument::After)
        .await?
        .ok_or(CHANGED)?;
    let revision = ticket.get_i64("value").map_err(|_| CHANGED)?;
    let mut changes = HashMap::new();
    let mut filter = doc! {"terms.shared":true};
    let mut rows = Vec::new();
    match scope {
        Scope::Problem(id) => {
            changes.insert(id.to_owned(), json!({}));
            if let Some(row) = proofs::project_problem(source, id).await? {
                if let Some(author) = row.accepted.as_ref().and_then(|r| r.author()) {
                    filter.insert("terms.githubId", &author.github_id);
                    rows.push(row);
                }
            }
        }
        Scope::Author(id) => {
            filter.insert("terms.githubId", id);
            rows = proofs::author_catalog(source, id, None).await?.1;
        }
        Scope::All => {
            let old = proofs::flat_find(
                &projection.0,
                doc! {"termId":{"$exists":true}},
                doc! {"_id":1},
            )
            .await?;
            for row in old {
                changes.insert(
                    row.get_str("_id").map_err(|_| CHANGED)?.to_owned(),
                    json!({}),
                );
            }
        }
    }
    let mut terms: HashMap<String, Vec<Term>> = HashMap::new();
    let mut accounts = source
        .durable_collection(AFFILIATIONS)
        .clone_with_type::<Account>()
        .find(filter)
        .await?;
    while let Some(account) = accounts.try_next().await? {
        for term in account.terms {
            if let Some(id) = term.github_id.clone() {
                terms.entry(id).or_default().push(term);
            }
        }
    }
    if matches!(scope, Scope::All) && !terms.is_empty() {
        rows = proofs::project_catalog(source, true).await?;
    }
    for row in rows {
        if let Some(value) = contribution(&row, &terms) {
            changes.insert(row.problem_id().to_owned(), value);
        }
    }
    stream::iter(changes).map(Ok).try_for_each_concurrent(4, |(id, fields)| {
        let target = &projection;
        async move {
            target.put(&id, revision, fields).await.map_err(|error| {
                summer::tracing::warn!(event="organization_contribution_failed", problem_id=id, %error);
                CHANGED
            })
        }
    }).await
}

/// The window contains the latest 128 ids, potentially including repeats.
// verus-boundary fbc1c33758d74a79d5051e1a397a8d75ef725008ee8824249553cdfe8ef80df7 Apply suffix to the watch frame and reload the affected durable problem records.
async fn advance(app: &App, previous: Option<&Window>, next: Option<&Window>) -> Result<()> {
    let Some((previous, next)) = previous.zip(next) else {
        return update(app, Scope::All).await;
    };
    let Some(count) = policy::suffix(
        previous.epoch == next.epoch,
        previous.sequence,
        next.sequence,
        next.problem_ids.len(),
    ) else {
        return update(app, Scope::All).await;
    };
    let mut seen = HashSet::new();
    for id in next.problem_ids.iter().rev().take(count) {
        if seen.insert(id) {
            update(app, Scope::Problem(id)).await?;
        }
    }
    Ok(())
}

// verus-boundary 87cc5f8b4561f66f74d7c76844c4738d119a135d2bf335902b4a5a8baaf40aba Notify local projection subscribers of the newly confirmed GitHub account.
pub(super) fn affiliations_changed(app: &App, github_id: &str) {
    let _ = app.research_affiliation_changes.send(github_id.to_owned());
}

// verus-boundary eb7ac5b74931b63b0968821a0d37ad1d455191fba123f8ed11033903a0181bbf Consume receipt and account notifications and schedule independent repair reads with Tokio.
pub(crate) async fn run(app: &App) {
    let changes = app.public_problems.receipts.windows();
    tokio::pin!(changes);
    let mut authors = app.research_affiliation_changes.subscribe();
    let mut cursor = None;
    let mut repair = Instant::now() + Duration::from_secs(600);
    loop {
        let result = tokio::select! {
            Some(next) = changes.next() => {
                let result = advance(app, cursor.as_ref(), next.as_ref()).await;
                if result.is_ok() { cursor = next; }
                result
            }
            changed = authors.recv() => match changed {
                Ok(id) => update(app, Scope::Author(&id)).await,
                Err(_) => update(app, Scope::All).await,
            },
            _ = tokio::time::sleep_until(repair) => {
                let result = update(app, Scope::All).await;
                repair = Instant::now() + Duration::from_secs(600);
                result
            }
        };
        if let Err(error) = result {
            summer::tracing::warn!(event = "organization_projection_failed", code = error.1);
        }
    }
}

#[cfg(test)]
#[path = "projection_tests.rs"]
mod tests;
