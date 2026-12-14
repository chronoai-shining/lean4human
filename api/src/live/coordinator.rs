//! Cross-replica Kameo mailbox for authenticated research offers.
use super::ledger::{self, Candidate, Delivery, Route};
use crate::{ApiError, App, Application, Result, StatusCode};
use kameo::prelude::*;
use mongodb::{
    bson::{doc, DateTime, Document},
    options::ReturnDocument,
};
use serde::{Deserialize, Serialize};
use std::{
    convert::Infallible,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::OnceCell;

const DOWN: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "research_dispatch_unavailable",
);
pub(super) const OWNER: &str = "offer-owner-v2";
const LEASE_MS: i64 = 8_000;

#[derive(Clone, Default)]
pub(crate) struct Coordinator(Arc<OnceCell<Node>>);

struct Node {
    id: String,
    endpoint: Document,
    actor: ActorRef<Scheduler>,
}

#[derive(RemoteActor)]
struct Scheduler {
    app: Weak<Application>,
    id: String,
}

// Compact event identifiers keep even the largest public snapshot in one RPC.
#[derive(Serialize, Deserialize)]
struct Request {
    route: Route,
    events: Vec<String>,
}

impl Actor for Scheduler {
    type Args = Self;
    type Error = Infallible;

    // verus-boundary b3614d2da84f9baedb1255f274f468df9ff68f99eedadba105a599f3e5f531b5 Initialize the Kameo mailbox with its weak store handle and host identity.
    async fn on_start(args: Self, _: ActorRef<Self>) -> std::result::Result<Self, Infallible> {
        Ok(args)
    }
}

#[remote_message]
impl Message<Request> for Scheduler {
    type Reply = std::result::Result<Option<Delivery>, ()>;

    // verus-boundary deb29300a01bafbec1111268284ec0b91fc98e1892c17f1238b49c41844f0f9a Renew the conditional MongoDB owner lease and decode Kameo event identifiers for the time-fenced ledger call.
    async fn handle(&mut self, msg: Request, _: &mut Context<Self, Self::Reply>) -> Self::Reply {
        let app = self.app.upgrade().ok_or(())?;
        let row = app
            .store
            .durable_collection("researchDispatch")
            .find_one_and_update(
                doc! {"_id":OWNER,"instance":&self.id,"$expr":{"$gt":["$until","$$NOW"]}},
                // Check ownership on every offer, but avoid a second journaled
                // write for each arrival in a burst while the lease is fresh.
                vec![doc! {"$set":{"until":{"$cond":[
                    {"$lte":["$until",{"$add":["$$NOW",LEASE_MS / 2]}]},
                    {"$add":["$$NOW",LEASE_MS]},"$until"
                ]}}}],
            )
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| ())?
            .ok_or(())?;
        let until = *row.get_datetime("until").map_err(|_| ())?;
        let mut choices = Vec::with_capacity(msg.events.len());
        for event_id in msg.events {
            let mut parts = event_id.split(':');
            let task = parts.next().ok_or(())?.to_owned();
            let id = parts.next().ok_or(())?.to_owned();
            choices.push(Candidate { task, id, event_id });
        }
        ledger::fenced_offer(&app, &msg.route, &choices, until)
            .await
            .map_err(|_| ())
    }
}

impl Coordinator {
    // verus-boundary 4cf585f49fca5e87d42e311e9c7587fedeefa5205d46225098586f9967c2f649 Stop and join this application’s private Kameo mailbox.
    pub(crate) async fn shutdown(&self) -> Result<()> {
        if let Some(node) = self.0.get() {
            let result = node.actor.stop_gracefully().await;
            node.actor.wait_for_shutdown().await;
            // Even an interrupted MongoDB operation remains fenced until its deadline.
            result.map_err(|_| DOWN)?;
        }
        Ok(())
    }
}

impl Node {
    // verus-boundary caebd56904f1e1450aa09e9405f2ef143b7ff894e39b4af22eee05ee1e608696 Prepare the ledger index and publish the private actor reference through the existing Kameo peer.
    async fn start(app: &App) -> Result<Self> {
        ledger::prepare(app).await?;
        let peer = app.actor_network.peer().await.map_err(|_| DOWN)?;
        let id = uuid::Uuid::new_v4().to_string();
        let actor = Scheduler::spawn(Scheduler {
            app: Arc::downgrade(app),
            id: id.clone(),
        });
        let mut endpoint = peer.endpoint(&actor).await.map_err(|_| DOWN)?;
        endpoint.insert("instance", &id);
        endpoint.insert("_id", OWNER);
        endpoint.insert("until", doc! {"$add":["$$NOW", LEASE_MS]});
        Ok(Self {
            id,
            actor,
            endpoint,
        })
    }

    // verus-boundary c7c5b4d13f904bf544aa15caf493550a4ce57a95eaac309d3100f1e575a343cc Select the current MongoDB endpoint or atomically replace an expired lease using server time.
    async fn owner(&self, app: &App) -> Result<Document> {
        let directory = app.store.durable_collection("researchDispatch");
        if let Some(row) = directory
            .find_one(doc! {"_id":OWNER,"$expr":{"$gt":["$until","$$NOW"]}})
            .await?
        {
            return Ok(row);
        }
        // A competing insertion may win. Compare the current deadline inside
        // the atomic update, even if an earlier read observed an expired host.
        let claim = doc! {"$replaceWith":{"$cond":[
            {"$lte":[{"$ifNull":["$until",DateTime::from_millis(0)]},"$$NOW"]},
            &self.endpoint,"$$ROOT"
        ]}};
        match directory
            .find_one_and_update(doc! {"_id":OWNER}, vec![claim])
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await
        {
            Ok(row) => row.ok_or(DOWN),
            Err(e) if crate::store::duplicate_key(&e) => {
                directory.find_one(doc! {"_id":OWNER}).await?.ok_or(DOWN)
            }
            Err(e) => Err(e.into()),
        }
    }

    // verus-boundary bdd5876480d2e4bca87faa9ca469a0a2797b034a01367596500fb9ea12bc7667 Send directly or decode and dial the MongoDB-selected Kameo reference and relay the reply.
    async fn send(&self, app: &App, owner: &Document, msg: &Request) -> Result<Option<Delivery>> {
        if owner.get_str("instance").map_err(|_| DOWN)? == self.id {
            return self
                .actor
                .ask(Request {
                    route: msg.route.clone(),
                    events: msg.events.clone(),
                })
                .await
                .map_err(|_| DOWN);
        }
        let peer = app.actor_network.peer().await.map_err(|_| DOWN)?;
        let target: RemoteActorRef<Scheduler> =
            rmp_serde::from_slice(owner.get_binary_generic("actor").map_err(|_| DOWN)?)
                .map_err(|_| DOWN)?;
        let address = owner
            .get_str("address")
            .map_err(|_| DOWN)?
            .parse::<libp2p::Multiaddr>()
            .map_err(|_| DOWN)?;
        peer.connect(*target.id().peer_id().ok_or(DOWN)?, address)
            .await
            .map_err(|_| UNREACHABLE)?;
        target.ask(msg).await.map_err(|_| DOWN)
    }
}

const UNREACHABLE: ApiError =
    ApiError(StatusCode::SERVICE_UNAVAILABLE, "research_host_unreachable");

// verus-boundary 5d987c247f4365f3bdfe5d916cc17635f74169da783133155a930a08992a5cc4 Initialize a single mailbox, relay offers, and read the durable ledger after an uncertain transport reply.
pub(super) async fn offer(
    app: &App,
    route: &Route,
    choices: Vec<Candidate>,
) -> Result<Option<Delivery>> {
    let cell = &app.research_coordinator.0;
    if cell.get().is_none() {
        let cell = cell.clone();
        let app = app.clone();
        tokio::spawn(async move { cell.get_or_try_init(|| Node::start(&app)).await.map(|_| ()) })
            .await
            .map_err(|_| DOWN)??;
    }
    let node = cell.get().ok_or(DOWN)?;
    let msg = Request {
        route: route.clone(),
        events: choices.into_iter().map(|c| c.event_id).collect(),
    };
    let owner = node.owner(app).await?;
    let result = match node.send(app, &owner, &msg).await {
        // Dial failed before sending anything. Wait out that incarnation's
        // maximum lease exactly once, then use the winning endpoint.
        Err(e) if e.1 == UNREACHABLE.1 => {
            tokio::time::sleep(Duration::from_millis(LEASE_MS as u64)).await;
            node.send(app, &node.owner(app).await?, &msg).await
        }
        other => other,
    };
    match result {
        Ok(delivery) => Ok(delivery),
        Err(e) => ledger::current(app, route).await?.map(Some).ok_or(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paper_dispatch::tests::Peer;
    use mongodb::bson::oid::ObjectId;
    use serde_json::{json, Value};
    use std::{collections::HashSet, io::BufRead, time::Instant};

    fn proofs() -> Vec<Candidate> {
        (0..100)
            .map(|i| Candidate {
                task: "proof".into(),
                id: format!("p{i}"),
                event_id: format!("proof:p{i}"),
            })
            .collect()
    }

    fn serve(database: String) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let env = crate::Settings::from([
            ("MONGODB_DATABASE".into(), database),
            (
                "MONGODB_URI".into(),
                std::env::var("TEST_MONGODB_URI").unwrap(),
            ),
        ]);
        let app = runtime
            .block_on(Application::new(crate::auth::tests::defaults(), &env))
            .unwrap();
        let node = runtime
            .block_on(
                app.research_coordinator
                    .0
                    .get_or_try_init(|| Node::start(&app)),
            )
            .unwrap();
        println!("PEER {}", node.id);
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            if line == "stop" {
                break;
            }
            let data = runtime.block_on(async {
                match line.as_str() {
                    "leader" => json!(
                        node.owner(&app).await.unwrap().get_str("instance").unwrap() == node.id
                    ),
                    "left" | "right" => {
                        let offset = if line == "left" { 0 } else { 50 };
                        let rows = futures_util::future::join_all((offset..offset + 50).map(|i| {
                            let app = &app;
                            async move {
                                let account = format!("user-{i}");
                                let route = ledger::test_route(&account);
                                ledger::register(app, &route, async || Ok(900_000))
                                    .await
                                    .unwrap();
                                let start = Instant::now();
                                let result = offer(app, &route, proofs()).await.unwrap().unwrap();
                                let elapsed = start.elapsed().as_micros();
                                assert_eq!(
                                    ledger::current(app, &route).await.unwrap().as_ref(),
                                    Some(&result)
                                );
                                json!([result.delivery_id, result.candidate.id, elapsed])
                            }
                        }))
                        .await;
                        json!(rows)
                    }
                    "max" => {
                        let mut choices = proofs();
                        choices.truncate(50);
                        for i in 0..4096 {
                            let id = format!("{i:024x}");
                            choices.push(Candidate {
                                task: "review".into(),
                                event_id: format!("review:{id}:adjudicating"),
                                id: id.clone(),
                            });
                            choices.push(Candidate {
                                task: "revision".into(),
                                event_id: format!("revision:{id}"),
                                id,
                            });
                        }
                        // Exercise full-size remote input while recovering a real delivery.
                        json!(
                            offer(&app, &ledger::test_route("user-0"), choices)
                                .await
                                .unwrap()
                                .unwrap()
                                .delivery_id
                        )
                    }
                    account => json!(
                        offer(&app, &ledger::test_route(account), proofs())
                            .await
                            .unwrap()
                            .unwrap()
                            .delivery_id
                    ),
                }
            });
            println!("RESULT {data}");
        }
        runtime
            .block_on(app.research_coordinator.shutdown())
            .unwrap();
        runtime.block_on(app.actor_network.shutdown());
    }

    #[test]
    #[ignore = "requires TEST_MONGODB_URI"]
    fn two_replicas_share_a_mailbox_and_recover_after_owner_exit() {
        if let Ok(database) = std::env::var("L4H_DISPATCH_TEST_PEER") {
            return serve(database);
        }
        const CASE: &str =
            "live::coordinator::tests::two_replicas_share_a_mailbox_and_recover_after_owner_exit";
        let db = format!("research_coordinator_{}", ObjectId::new().to_hex());
        let mut a = Peer::start_with(&db, CASE, &[]);
        let mut b = Peer::start_with(&db, CASE, &[]);
        a.send("left");
        b.send("right");
        let left = a.result();
        let right = b.result();
        let rows: Vec<&Value> = left
            .as_array()
            .unwrap()
            .iter()
            .chain(right.as_array().unwrap())
            .collect();
        let unique = |index: usize| {
            rows.iter()
                .map(|r| r[index].as_str().unwrap())
                .collect::<HashSet<_>>()
                .len()
        };
        assert_eq!((unique(0), unique(1)), (100, 100));
        let mut times: Vec<_> = rows.iter().map(|r| r[2].as_u64().unwrap()).collect();
        times.sort_unstable();
        println!(
            "research actors: 100 accounts, 100 distinct proofs, p95={}us",
            times[94]
        );
        assert!(times[94] < 2_000_000);
        a.send("leader");
        b.send("leader");
        let owner = a.result().as_bool().unwrap();
        assert_ne!(b.result(), owner);
        let (primary, other) = if owner {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        primary.send("user-0");
        other.send("max");
        let id = primary.result();
        assert_eq!(id, rows[0][0]);
        assert_eq!(other.result(), id);
        let start = Instant::now();
        primary.crash();
        other.send("user-0");
        assert_eq!(other.result(), id);
        other.send("leader");
        assert_eq!(other.result(), true);
        println!(
            "research actors: owner takeover and original id in {:?}",
            start.elapsed()
        );
        assert!(start.elapsed() < Duration::from_secs(30));
        other.stop();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let client =
                    mongodb::Client::with_uri_str(std::env::var("TEST_MONGODB_URI").unwrap())
                        .await
                        .unwrap();
                client.database(&db).drop().await.unwrap();
            });
    }
}
