//! One durable winner per paper decision. Ballots and materialization keep their existing receipts.
use super::*;
use chrono_kameo_es::{Aggregate, CommandError, Entity, Journal, StoreResult};
use kameo::{
    actor::WeakActorRef,
    message::{Context, Message},
    Actor,
};
use std::sync::Mutex;

const DOWN: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "paper_decision_unavailable",
);
#[derive(Default, Serialize, Deserialize)]
struct Selection {
    winner: Option<ObjectId>,
}
#[derive(Serialize, Deserialize)]
enum Event {
    WinnerSelected { version: ObjectId },
}

impl Aggregate for Selection {
    type Event = Event;
    // verus-boundary 738058ffbe65934633c88b5539b71818e9f7d5bbf2e040284a428c399c6e8117 Applies the winner produced by verified paper_selection to the journal aggregate or reports the rejected replay.
    fn apply(&mut self, event: Event) -> StoreResult<()> {
        let Event::WinnerSelected { version } = event;
        let selected = publication_policy::paper_selection(self.winner, Some(version))
            .map_err(|_| "paper decision already closed")?;
        self.winner = Some(selected);
        Ok(())
    }
}

#[derive(Actor)]
struct Decision {
    state: Entity<Selection>,
}
// None reads the authoritative decision through the durable entity's replay-on-rejection path.
struct Choose(Option<ObjectId>);
impl Message<Choose> for Decision {
    type Reply = Result<Option<ObjectId>>;
    // verus-boundary d45929347b5ed534512ef7938f6192eefb940cb95f6595653b3a8aa6ccf68ba3 Runs paper_selection in the durable entity and maps journal and transport status to the actor reply.
    async fn handle(&mut self, cmd: Choose, _: &mut Context<Self, Self::Reply>) -> Self::Reply {
        match self
            .state
            .execute(|state| {
                publication_policy::paper_selection(state.winner, cmd.0)
                    .map(|version| Event::WinnerSelected { version })
            })
            .await
        {
            Ok(_) => Ok(cmd.0),
            Err(CommandError::Rejected(winner)) => Ok(winner),
            Err(CommandError::Unavailable(_)) => Err(DOWN),
        }
    }
}

#[derive(Default)]
pub(crate) struct Decisions(Mutex<HashMap<String, WeakActorRef<Decision>>>);
impl Decisions {
    // verus-boundary 4951b09c1c42611dc5230a379439d3653c9bbf35a604c14b258cff1866aacbda Resolves or opens the MongoDB-backed per-slot Kameo entity and sends it the election request.
    async fn choose(
        &self,
        db: &mongodb::Database,
        slot: &str,
        candidate: Option<ObjectId>,
    ) -> Result<Option<ObjectId>> {
        let actor = {
            let mut actors = self.0.lock().map_err(|_| DOWN)?;
            if let Some(actor) = actors.get(slot).and_then(WeakActorRef::upgrade) {
                actor
            } else {
                actors.retain(|_, actor| actor.upgrade().is_some());
                let journal =
                    Journal::mongo(db, &format!("paper-decision/{slot}")).map_err(|_| DOWN)?;
                let actor = Decision::spawn(Decision {
                    state: Entity::open(journal, false),
                });
                actors.insert(slot.to_owned(), actor.downgrade());
                actor
            }
        };
        actor.ask(Choose(candidate)).await.map_err(|_| DOWN)
    }
}

// verus-boundary 43daac37fe16c1800789f94289f718e6e7bb5560a03dbf858b9b92819d85b2d4 Reads the durable slot decision by forwarding an empty candidate to the per-slot entity.
pub(super) async fn winner(a: &App, slot: &str) -> Result<Option<ObjectId>> {
    a.paper_decisions.choose(&a.store.db, slot, None).await
}

// verus-boundary 16638d2b00360bcfc08161f6f53822829f763f6d8dd03456616735c5b7d3386a Reads the optional decision slot and compares its durable winner with the MongoDB round ID.
pub(super) async fn owns(a: &App, row: &Document) -> Result<bool> {
    let Ok(slot) = row.get_str("decisionSlot") else {
        return Ok(false);
    };
    Ok(winner(a, slot).await? == Some(row.get_object_id("_id").map_err(|_| DATA)?))
}

// verus-boundary 619738de197c50d645666b05cf2a2f9fd3127af125e6940ecd8bb6b6f00759a8 Encodes the indexed MongoDB recovery set for possible winners written before the wider sweep was acknowledged.
pub(super) fn incomplete_archive() -> Document {
    doc! {"decisionSlot":{"$type":"string"},"archiveSweepComplete":mongodb::bson::Bson::Null,
    "status":{"$in":["verified","materializing","completed","blocked","returned"]}}
}

// verus-boundary 321842728d970e32ff28c7e666b74d609327e337c404f66159a664e2f4672904 Builds the conditional retirement update, keeping votes and credits and preserving the origin of a public revision finding.
fn supersede_update(from: Option<&str>) -> Document {
    let now = mongodb::bson::DateTime::now();
    let mut event = milestone("superseded");
    if let Some(from) = from {
        event.insert("from", from);
    }
    doc! {
        "$set":{"status":"superseded","active":false},
        "$pull":{"tickets":community::cancellable_tickets(now)},
        "$push":{"milestones":event,"dispatchEvents":crate::live::history::cancel(None,now)}, "$unset":{"qualifiedCredits":"","decisionWork":""},
        "$inc":{"reviewRevision":1_i64}
    }
}

// verus-boundary ff621de7fcfa5445eeda2a96f1e457c2a3b6863d12849e3acb438bf3d331a880 Reads the durable election, applies archive_competitors, and acknowledges the winner sweep only after its guarded MongoDB writes.
async fn archive(
    a: &App,
    rounds: &Collection<Document>,
    slot: &str,
    id: ObjectId,
    key: Document,
    explicit_sweep: bool,
) -> Result<()> {
    let chosen = winner(a, slot).await?;
    if workflow::archive_competitors(chosen == Some(id), explicit_sweep).ok_or(DATA)? {
        let mut rivals = doc! {"decisionSlot":slot,"_id":{"$ne":id},"decisionWork":{"$ne":"select"},
        "status":{"$in":community::REVIEWABLE.to_vec()}};
        rounds
            .update_many(rivals.clone(), supersede_update(None))
            .await?;
        rivals.insert("status", "changes-requested");
        rounds
            .update_many(rivals, supersede_update(Some("changes-requested")))
            .await?;
    }
    rounds
        .update_one(
            key,
            doc! {"$set":{"archiveSweepComplete":true},"$unset":{"decisionWork":""}},
        )
        .await?;
    Ok(())
}

// verus-boundary 1b6d66568a1ae72ea0bcd28e8b691180e591d766b18db7862c27b31e42b519c6 Applies the verified election and round_update to its guarded MongoDB round transition and durable journal.
pub(super) async fn apply(a: &App, id: ObjectId) -> Result<()> {
    let rounds = collection(a).await?;
    let Some(row) = rounds
        .find_one(doc! {"_id":id,"decisionSlot":{"$exists":true}})
        .projection(doc!{"status":1,"decisionSlot":1,"decisionWork":1,"qualifiedCredits":1,"approvals":1,"approvalThreshold":1,"treeScope.node":1})
        .await?
    else {
        return Ok(());
    };
    let slot = row.get_str("decisionSlot").map_err(|_| DATA)?;
    let recorded_work = row.get_str("decisionWork").ok();
    let work = recorded_work.unwrap_or("admit");
    let state = row.get_str("status").map_err(|_| DATA)?;
    let mut key = doc! {"_id":id,"status":state};
    if let Some(recorded) = recorded_work {
        key.insert("decisionWork", recorded);
    } else {
        key.insert("decisionWork", doc! {"$exists":false});
    }
    if work == "sweep" {
        return archive(a, rounds, slot, id, key, true).await;
    }
    if !revisions::archive_candidate(Phase::from_stored(state)) {
        if recorded_work.is_some() {
            rounds
                .update_one(key, doc! {"$unset":{"decisionWork":""}})
                .await?;
        }
        return Ok(());
    }
    let selected = match work {
        "admit" => winner(a, slot).await?,
        "select" => {
            if !workflow::elect(
                usize::try_from(row.get_i32("approvals").map_err(|_| DATA)?).ok(),
                community::threshold(&row)?,
            ) {
                return Err(DATA);
            }
            a.paper_decisions
                .choose(&a.store.db, slot, Some(id))
                .await?
        }
        _ => return Err(DATA),
    };
    let mut update = doc! {"$unset":{"decisionWork":""}};
    let changed_to = match workflow::round_update(
        selected.map(|chosen| chosen == id),
        work == "select",
        recorded_work.is_some(),
    ) {
        workflow::RoundUpdate::Verify => {
            // The legacy unique active-source index admits a single entire file.
            // Tree decisions bind a range instead and are never whole-file plans.
            update = doc! {"$set":{"status":"verified","active":!row.contains_key("treeScope"),"credits":row.get_array("qualifiedCredits").map_err(|_|DATA)?,"decisionWork":"sweep"},"$unset":{"qualifiedCredits":""},"$inc":{"reviewRevision":1_i64}};
            update.insert("$push", doc! {"milestones":milestone("verified")});
            Some("verified")
        }
        workflow::RoundUpdate::Supersede => {
            update = supersede_update(Some(state));
            Some("superseded")
        }
        workflow::RoundUpdate::Unchanged => return Ok(()),
        workflow::RoundUpdate::ClearWork => None,
        workflow::RoundUpdate::Invalid => return Err(DATA),
    };
    if rounds.update_one(key, update).await?.modified_count == 1 {
        if let Some(status) = changed_to {
            summer::tracing::info!(event="paper_review_state",round_id=%id,status,approvals=row.get_i32("approvals").map_err(|_|DATA)?,threshold=community::threshold(&row)?);
        }
    }
    Ok(())
}

// verus-boundary cad39ec844fdf54a39df28e518f32e155d71a91c86213fafad07eaba1bfd2591 Scans durable pending decision work and invokes apply for the recorded rounds.
pub(super) async fn recover(a: &App) -> Result<()> {
    let rounds = collection(a).await?;
    let mut work = rounds
        .find(
            doc! {"$or":[{"decisionWork":{"$in":["admit","select","sweep"]}},incomplete_archive()]},
        )
        .projection(doc! {"_id":1,"decisionWork":1,"decisionSlot":1})
        .await?;
    while let Some(row) = work.try_next().await? {
        let id = row.get_object_id("_id").map_err(|_| DATA)?;
        let result = if row.contains_key("decisionWork") {
            apply(a, id).await
        } else {
            let slot = row.get_str("decisionSlot").map_err(|_| DATA)?;
            let key = doc! {"_id":id,"decisionWork":{"$exists":false},"archiveSweepComplete":mongodb::bson::Bson::Null};
            archive(a, rounds, slot, id, key, false).await
        };
        if let Err(error) = result {
            summer::tracing::warn!(event="paper_decision_recovery_failed",round_id=%id,code=error.1);
        }
    }
    Ok(())
}
