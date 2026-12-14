//! Bounded projections for the review scheduler and idempotent, lease-fenced ticket writes.
use super::community::{authors, check_reviewer, docs, revision, text_field, REVIEWABLE};
use super::*;
use crate::live::history;
use crate::publication_policy::assignment as policy;
use kameo::{
    actor::ActorRef,
    message::{Context, Message},
    Actor,
};
use mongodb::bson::DateTime;
use std::{convert::Infallible, sync::Weak};

const LOST_LEASE: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "paper_dispatch_lease_expired",
);

pub(crate) struct Worker(Weak<Application>);

impl Actor for Worker {
    type Args = Weak<Application>;
    type Error = Infallible;
    // verus-boundary 9508d91ea19965651d240408d4216f72dc5ecab8781d229cf341de2086c290bc Stores the application handle used for MongoDB assignment operations.
    async fn on_start(app: Self::Args, _: ActorRef<Self>) -> std::result::Result<Self, Infallible> {
        Ok(Self(app))
    }
}

pub(crate) struct Inspect {
    pub trees: bool,
    pub account: String,
    pub until: DateTime,
}

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub round: ObjectId,
    pub available: usize,
    guard: Document,
}

#[derive(Debug)]
pub(crate) enum Inspection {
    Existing(Value),
    Candidates(Vec<Candidate>),
}

#[derive(Clone)]
pub(crate) struct Commit {
    pub account: String,
    pub candidate: Candidate,
    pub ticket: ObjectId,
    pub until: DateTime,
}

pub(crate) type Outcome = workflow::CommitReceipt<Value>;

impl Message<Inspect> for Worker {
    type Reply = Result<Inspection>;
    // verus-boundary 8698513bdf5afef3e90be7095011094a189485e97ff8e2ecda9a75c570c01c5f Forwards the Kameo inspection request to the application's MongoDB assignment reader.
    async fn handle(&mut self, query: Inspect, _: &mut Context<Self, Self::Reply>) -> Self::Reply {
        inspect(&self.0.upgrade().ok_or(LOST_LEASE)?, query).await
    }
}

impl Message<Commit> for Worker {
    type Reply = Result<Outcome>;
    // verus-boundary d62d0d06f1fbce3e05a58ae3c28822178465adc190f6f98e065bb9701d96f4b2 Forwards the Kameo reservation request to the MongoDB commit operation.
    async fn handle(&mut self, plan: Commit, _: &mut Context<Self, Self::Reply>) -> Self::Reply {
        commit(&self.0.upgrade().ok_or(LOST_LEASE)?, plan).await
    }
}

// verus-boundary 5a5c9e4761753fd8d68b9eb6ab405f22423491a9175e125dab5cecd890a8773a Reads the caller's existing MongoDB ticket and conditionally reserves a seat according to the verified remaining capacity.
async fn own_assignment(
    rounds: &Collection<Document>,
    key: &str,
    now: DateTime,
    lease_valid: &Document,
) -> Result<Option<Value>> {
    let Some(row)=rounds.find_one(doc!{"status":{"$in":REVIEWABLE.to_vec()},"tickets":{"$elemMatch":{"account":key,"expiresAt":{"$gt":now}}}}).await? else {return Ok(None)};
    let tickets = docs(&row, "tickets")?;
    let ticket = tickets
        .iter()
        .find(|t| t.get_str("account").ok() == Some(key))
        .ok_or(DATA)?;
    if ticket.get_bool("claimed").ok() != Some(true) {
        let claimed = tickets
            .iter()
            .filter(|t| t.get_bool("claimed").ok() == Some(true))
            .count();
        if available(&row, i32::try_from(claimed).map_err(|_| DATA)?)? <= 0 {
            return Ok(Some(assignment(&row, ticket)?));
        }
        // A holder returning from an older release keeps the original ID and expiry.
        // Reserve a current seat if one remains; a live legacy report may still finish either way.
        let mut guard = revision(&row)?;
        guard.insert(
            "tickets",
            doc! {"$elemMatch":{"account":key,"id":text_field(ticket,"id")?,
            "expiresAt":{"$gt":now},"claimed":{"$ne":true}}},
        );
        guard.insert("$expr", lease_valid.clone());
        rounds
            .update_one(
                guard,
                doc! {"$set":{"tickets.$.claimed":true},"$inc":{"reviewRevision":1_i64}},
            )
            .await?;
    }
    Ok(Some(assignment(&row, ticket)?))
}

// verus-boundary 8395221ec0ed805c8f9841d8f8dd9bbd101ef28499a806b8660748d50ad2299d Decodes the stored round and issued ticket into the review task JSON.
fn assignment(row: &Document, ticket: &Document) -> Result<Value> {
    let mut task = json!({"paper":view(row)?,"assignmentId":text_field(ticket,"id")?,
        "expiresAt":ticket.get_datetime("expiresAt").map_err(|_|DATA)?.try_to_rfc3339_string().map_err(|_|DATA)?});
    if community::finding_protocol(row)? {
        let mut pending = Vec::new();
        for finding in docs(row, "findings")? {
            if text_field(finding, "status")? == "pending" {
                pending.push(json!({
                    "id":text_field(finding,"id")?, "locator":text_field(finding,"locator")?,
                    "claim":text_field(finding,"claim")?, "evidence":text_field(finding,"evidence")?,
                }));
            }
        }
        task["reviewProtocol"] = json!(FINDINGS_PROTOCOL);
        task["pendingFindings"] = json!(pending);
    } else {
        task["objection"] = json!(row
            .get_document("objection")
            .ok()
            .and_then(|v| v.get_document("report").ok()));
    }
    Ok(task)
}

// verus-boundary e4084906b6ff8eac938b22af96659876fd667767389380cb68c3598fc8019ecb Builds a MongoDB expression that counts claimed tickets for the seat guard on the same atomic write.
fn claimed_seats() -> Document {
    doc! {"$size":{"$filter":{"input":{"$ifNull":["$tickets",[]]},
    "as":"ticket","cond":{"$eq":["$$ticket.claimed",true]}}}}
}

// Keep the indexed eligibility and random sampling inside MongoDB. Both ticket
// writes authorize their actual reservation from the sampled revision's inputs.
// verus-boundary 944d44f2368b015fdaed7bd0fa3496e03038776854c66474703ba13070e40363 Builds the MongoDB capacity predicate using the verified assignment policy's referee and redundant-seat constants.
fn remaining_seats() -> Document {
    let required = doc! {"$cond":[{"$eq":["$status","adjudicating"]},policy::REFEREES_REQUIRED,
    {"$subtract":[{"$ifNull":["$approvalThreshold",3]},{"$ifNull":["$approvals",0]}]}]};
    doc! {"$subtract":[{"$add":[required,i64::from(policy::REDUNDANT_SEATS)]},claimed_seats()]}
}

// verus-boundary d414ebfa69a90660e5382935d1bb74a3c278d8301056aa754f22d04d5bb86097 Reads stored review phase and counters for the verified remaining-seat calculation.
fn available(row: &Document, claimed: i32) -> Result<i64> {
    Ok(policy::remaining(
        text_field(row, "status")? == "adjudicating",
        row.get_i32("approvalThreshold").unwrap_or(3),
        row.get_i32("approvals").unwrap_or(0),
        claimed,
    ))
}

/// Fold expired tickets into counters before reusing the slots. A ticket ID can match
/// this atomic removal only once. Closing a round and a concurrent sweep may both
/// see the same ticket without producing a second debit.
// verus-boundary 67c0982b7e1e4bf5d5bfb44f80f8a3cfcab6125bd4aa75aad2bc2c81e9e09536 Applies the verified timeout decision by atomically removing the observed ticket and updating its owner's penalty.
async fn collect_expired(
    rounds: &Collection<Document>,
    now: DateTime,
    lease_valid: &Document,
) -> Result<()> {
    let mut expired = rounds
        .find(doc! {"tickets.expiresAt":{"$lte":now},"$expr":lease_valid})
        .projection(
            doc! {"tickets":{"$filter":{"input":"$tickets","as":"ticket",
            "cond":{"$lte":["$$ticket.expiresAt",now]}}}},
        )
        .await?;
    while let Some(row) = expired.try_next().await? {
        let round = row.get_object_id("_id").map_err(|_| DATA)?;
        for ticket in docs(&row, "tickets")? {
            let id = text_field(ticket, "id")?;
            let mut increment = doc! {"reviewRevision":1_i64};
            let deadline = ticket
                .get_datetime("expiresAt")
                .map_err(|_| DATA)?
                .timestamp_millis();
            let marked = ticket.get_i32("timeoutPenalty").ok() == Some(1);
            let Some(debit) =
                policy::collect_timeout(Some(deadline), marked, now.timestamp_millis())
            else {
                continue;
            };
            if debit > 0 {
                let account = text_field(ticket, "account")?;
                increment.insert(format!("reviewTimeouts.{account}"), debit);
            }
            rounds
                .update_one(
                    doc! {"_id":round,"tickets":{"$elemMatch":{"id":id,"expiresAt":{"$lte":now}}},
                    "$expr":lease_valid},
                    doc! {"$pull":{"tickets":{"id":id}},"$inc":increment},
                )
                .await?;
        }
    }
    Ok(())
}

// verus-boundary cfbb7c9581e099151d7f0bc389f52a9cb93812e4a66118abedda790fa9d1f70e Read existing tickets and sample eligible MongoDB rows for the actor, checking the accepted round and phase first under the same guard.
pub(crate) async fn inspect(app: &App, query: Inspect) -> Result<Inspection> {
    check_reviewer(app, &query.account).await?;
    let rounds = collection(app).await?;
    let now = DateTime::now();
    let lease_valid = doc! {"$lt":["$$NOW",query.until]};
    if let Some(task) = own_assignment(rounds, &query.account, now, &lease_valid).await? {
        history::notice(app, &query.account, "resumed").await;
        return Ok(Inspection::Existing(task));
    }
    collect_expired(rounds, now, &lease_valid).await?;
    // A private delivery is a preference only. Keep the existing random path
    // available if the delivery store is slow or the accepted phase has changed.
    let mut preferred = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        crate::live::ledger::preferred_review(app, &query.account),
    )
    .await
    .ok()
    .and_then(|result| result.ok())
    .flatten()
    .and_then(|(id, phase)| ObjectId::parse_str(id).ok().map(|id| (id, phase)));
    // One more distinct round than all outstanding requests prevents a random
    // sample made entirely of locally reserved candidates from hiding a free round.
    let limit = crate::paper_dispatch::PENDING_LIMIT + 1;
    let mut candidates = Vec::new();
    let mut examined = Vec::new();
    while candidates.len() < limit {
        let mut eligible = candidate_filter(&query.account);
        if !query.trees {
            eligible.insert("treeScope", doc! {"$exists":false});
        }
        let pinned = preferred.is_some();
        let wanted = if let Some((id, phase)) = preferred.take() {
            eligible.insert("_id", id);
            eligible.insert("$and", vec![doc! {"status":phase}]);
            1
        } else {
            if !examined.is_empty() {
                eligible.insert("_id", doc! {"$nin":&examined});
            }
            limit - candidates.len()
        };
        let mut rows = rounds
            .aggregate([
                doc! {"$match":&eligible},
                doc! {"$sample":{"size":wanted as i64}},
                doc! {"$project":{"_id":1,"owner":1,"status":1,"reviewRevision":1,
                "supersedes":1,"decisionSlot":1,"reviewAuthors":1,"approvalThreshold":1,"approvals":1,
                "claimed":claimed_seats(),
                "leaseValid":&lease_valid}},
            ])
            .await?;
        let mut count = 0;
        while let Some(row) = rows.try_next().await? {
            if !row.get_bool("leaseValid").map_err(|_| DATA)? {
                return Err(LOST_LEASE);
            }
            count += 1;
            let round = row.get_object_id("_id").map_err(|_| DATA)?;
            examined.push(round);
            if row.contains_key("decisionSlot")
                && !row.contains_key("reviewAuthors")
                && authors(rounds, &row).await?.contains(&query.account)
            {
                continue;
            }
            let seats = available(&row, row.get_i32("claimed").map_err(|_| DATA)?)?;
            if seats <= 0 {
                continue;
            }
            candidates.push(Candidate {
                round,
                available: usize::try_from(seats).map_err(|_| DATA)?,
                guard: revision(&row)?,
            });
        }
        if !pinned && count < wanted {
            break;
        }
    }
    if candidates.is_empty() {
        if let Some(task) =
            own_assignment(rounds, &query.account, DateTime::now(), &lease_valid).await?
        {
            history::notice(app, &query.account, "resumed").await;
            return Ok(Inspection::Existing(task));
        }
    }
    Ok(Inspection::Candidates(candidates))
}

// verus-boundary 4c5760172c3e49c693b8326b648c46325dd64dea424dc3db22aba58785ac5853 Encode the MongoDB match expression using the original remaining_seats policy.
fn candidate_filter(account: &str) -> Document {
    doc! {"status":{"$in":REVIEWABLE.to_vec()},"decisionWork":{"$ne":"select"},
    "$or":[{"reviewProtocol":{"$exists":false}},{"reviewProtocol":FINDINGS_PROTOCOL}],
    "owner":{"$ne":account},"reviewAuthors":{"$ne":account},
    "tickets.account":{"$ne":account},"votes.account":{"$ne":account},
    "$expr":{"$gt":[remaining_seats(),0]}}
}

// Reading a notification must never claim an invitation or settle a late ticket.
// verus-boundary 57dc24b15067b9904abc1d0dfa0c5ea19f1431090844be9c75f7822097fb9915 Apply the seat predicate to a read-only MongoDB projection of live tickets at the same observation time.
pub(crate) async fn review_hints(app: &App, account: &str) -> Result<Vec<(String, String)>> {
    match check_reviewer(app, account).await {
        Ok(()) => (),
        Err(ApiError(StatusCode::FORBIDDEN, _)) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    }
    let rounds = collection(app).await?;
    let now = DateTime::now();
    if rounds.find_one(doc!{"status":{"$in":REVIEWABLE.to_vec()},"tickets":{"$elemMatch":{"account":account,"expiresAt":{"$gt":now}}}})
        .projection(doc!{"_id":1}).await?.is_some() {
        return Ok(Vec::new());
    }
    let mut rows = rounds
        .aggregate([
            doc! {"$match":{"status":{"$in":REVIEWABLE.to_vec()},"treeScope":{"$exists":false}}},
            doc! {"$set":{"tickets":{"$filter":{"input":{"$ifNull":["$tickets",[]]},
                "as":"t","cond":{"$gt":["$$t.expiresAt",now]}}}}},
            doc! {"$match":candidate_filter(account)},
            doc! {"$project":{"status":1,"decisionSlot":1,"reviewAuthors":1,"owner":1,"supersedes":1}},
            doc! {"$sort":{"status":1,"_id":-1}},
            doc! {"$limit":4096},
        ])
        .await?;
    let mut hints = Vec::new();
    while let Some(row) = rows.try_next().await? {
        if row.contains_key("decisionSlot")
            && !row.contains_key("reviewAuthors")
            && authors(rounds, &row)
                .await?
                .iter()
                .any(|author| author == account)
        {
            continue;
        }
        hints.push((
            row.get_object_id("_id").map_err(|_| DATA)?.to_hex(),
            text_field(&row, "status")?.to_owned(),
        ));
    }
    Ok(hints)
}

// verus-boundary 633e4f772ba166015c1b5ff51468f03f0c91a620ce51fd4ef55d198053b5ad95 Attempts a lease- and revision-guarded MongoDB ticket write and calls reconcile with the result of the majority receipt lookup.
pub(crate) async fn commit(app: &App, plan: Commit) -> Result<Outcome> {
    let rounds = collection(app).await?;
    check_reviewer(app, &plan.account).await?;
    let id = plan.ticket.to_hex();
    let issued = plan.ticket.timestamp();
    let expires = DateTime::from_millis(policy::expires_at(issued.timestamp_millis()).ok_or(DATA)?);
    let lease_valid = doc! {"$lt":["$$NOW",plan.until]};
    let mut guard = plan.candidate.guard.clone();
    guard.insert(
        "$expr",
        doc! {"$and":[&lease_valid,{"$lt":["$$NOW",expires]}]},
    );
    let ticket = doc! {"account":&plan.account,"id":&id,"claimed":true,"issuedAt":issued,"expiresAt":expires,"timeoutPenalty":1_i32};
    let event = history::push(doc! {"kind":"issued","id":&id,"account":&plan.account,
    "at":DateTime::now(),"due":expires.timestamp_millis()});
    let written = rounds
        .find_one_and_update(
            guard,
            doc! {"$push":{"tickets":&ticket,"dispatchEvents":event},"$inc":{"reviewRevision":1_i64}},
        )
        .return_document(ReturnDocument::After)
        .await;
    let definite_conflict = match written {
        Ok(Some(row)) => {
            return Ok(assignment(&row, &ticket)
                .map(Outcome::Confirmed)
                .unwrap_or(Outcome::Unknown))
        }
        Ok(None) => true,
        Err(e) if store::duplicate_key(&e) => true,
        Err(_) => false,
    };
    // Returning a fresh choice after an ambiguous network failure could
    // race the original write. Reconcile the caller's majority receipt first.
    let receipt = own_assignment(rounds, &plan.account, DateTime::now(), &lease_valid).await;
    Ok(workflow::reconcile(receipt, definite_conflict))
}
