//! One paper assignment mailbox shared by the API replicas. MongoDB publishes
//! the current Kameo reference and fences its ticket writes with server time.
use crate::actor_network::ActorNetwork;
use crate::{logging::timed_result, papers, ApiError, App, Application, Result, StatusCode};
use kameo::prelude::*;
use libp2p::Multiaddr;
use mongodb::{
    bson::{doc, DateTime, Document},
    options::ReturnDocument,
    Collection,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::OnceCell;

const DOWN: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "paper_dispatch_unavailable",
);
const NO_HOST: ApiError = ApiError(
    StatusCode::SERVICE_UNAVAILABLE,
    "paper_dispatch_host_unavailable",
);
const LEASE_MS: i64 = 15_000;
const OWNER: &str = "assignment-owner";

#[derive(Default)]
pub(crate) struct Dispatch {
    node: Arc<OnceCell<Node>>,
}

mod scheduler;
use scheduler::AssignmentActor;
pub(crate) use scheduler::PENDING_LIMIT;

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Assign {
    Legacy(String),
    WithTrees { account: String },
}

#[derive(Serialize, Deserialize)]
struct ReadLoad(String);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Load {
    queued_accounts: usize,
    blocked_accounts: usize,
    busy_workers: usize,
    total_workers: usize,
    pending_accounts: usize,
    account_limit: usize,
    uncertain_accounts: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Failure {
    Restricted,
    Unavailable,
}

impl From<Failure> for ApiError {
    // verus-boundary 2715cbc35df6316749d3e58e106a1fcd98ce8889efcb529596d13f3f47694a2d Maps typed dispatch actor errors into HTTP status and diagnostic responses.
    fn from(error: Failure) -> Self {
        match error {
            Failure::Restricted => {
                ApiError(StatusCode::FORBIDDEN, "paper_participation_restricted")
            }
            Failure::Unavailable => DOWN,
        }
    }
}

impl Dispatch {
    // verus-boundary a8eaca298eb81e0d1ccfbafd3c707f8eccfc0541125e083a6c833dda8be362aa Stops and joins the Kameo worker and lease actors for this app instance.
    pub(crate) async fn shutdown(&self, app: &App) -> Result<()> {
        let Some(node) = self.node.get() else {
            return Ok(());
        };
        let stopped = node.actor.stop_gracefully().await;
        node.actor.wait_for_shutdown().await;
        stopped.map_err(|_| DOWN)?;
        directory(app)
            .delete_one(doc! {"_id":OWNER,"incarnation":&node.incarnation})
            .await?;
        Ok(())
    }
}

// verus-boundary 4d2ab76b81199c712997baa4266530b801167cec51b5da166eff50ce8f308b5a Opens the durable MongoDB collection used to locate the dispatch owner.
fn directory(app: &App) -> Collection<Document> {
    app.store.durable_collection("paperDispatch")
}

// verus-boundary 7b1f0684f0084879cb48f1e29bfe936ae869a15d60d973484b254bd48115bc2a Queries the current owner reference and incarnation from the MongoDB directory.
async fn find_owner(collection: &Collection<Document>) -> mongodb::error::Result<Option<Document>> {
    timed_result(
        "dispatch.owner_lookup",
        collection.find_one(doc! {"_id": OWNER}),
    )
    .await
}

// verus-boundary 93111ac9e750a0462fa7479c4150ece08af9a6c630e5a5f6fb65b0685c66dfde Builds the MongoDB update pipeline using the server's clock to extend the lease.
fn renew() -> Document {
    doc! {"$set":{"until":{"$add":["$$NOW",LEASE_MS]}}}
}

struct Node {
    incarnation: String,
    actor: ActorRef<AssignmentActor>,
    endpoint: Document,
    network: ActorNetwork,
}

impl Node {
    // verus-boundary c4ebc1b70207b7798fec1df95173b69be791a8d3881e14070be9d99afe93cff7 Joins the actor network and registers the lease and assignment workers for the new incarnation.
    async fn start(app: &App) -> Result<Self> {
        let incarnation = uuid::Uuid::new_v4().to_string();
        let network = app.actor_network.clone();
        let peer = network.peer().await.map_err(|_| DOWN)?;
        let actor = AssignmentActor::spawn((Arc::downgrade(app), incarnation.clone()));
        let endpoint = peer.endpoint(&actor).await.map_err(|_| DOWN)?;
        Ok(Self {
            incarnation,
            actor,
            endpoint,
            network,
        })
    }

    // verus-boundary 7fde5bfa25ec39d3dfc3524d43deff24eee40c13f38e3270f95135f8620ce007 Addresses the matching local Kameo incarnation or forwards the request to its remote actor reference.
    async fn send(&self, owner: &Document, account: &str, trees: bool) -> Result<Value> {
        let msg = if trees {
            Assign::WithTrees {
                account: account.to_owned(),
            }
        } else {
            Assign::Legacy(account.to_owned())
        };
        if owner.get_str("incarnation").ok() == Some(self.incarnation.as_str()) {
            return timed_result("dispatch.local", self.actor.ask(msg))
                .await
                .map_err(|error| match error {
                    kameo::error::SendError::HandlerError(reason) => reason.into(),
                    _ => NO_HOST,
                });
        }
        timed_result("dispatch.remote", self.send_remote(owner, msg)).await
    }

    // verus-boundary 0bc4464d82707335bb3c24332457e79746b4bde3add01a96e738e5e8a1d4b05e Deserializes the stored remote actor reference and connects to its private network peer.
    async fn remote(
        network: &ActorNetwork,
        owner: &Document,
    ) -> Result<RemoteActorRef<AssignmentActor>> {
        // Kameo needs the process swarm to deserialize a remote reference.
        // A monitoring request can be this replica's first actor operation.
        let local = network.peer().await.map_err(|_| DOWN)?;
        let target: RemoteActorRef<AssignmentActor> =
            rmp_serde::from_slice(owner.get_binary_generic("actor").map_err(|_| DOWN)?)
                .map_err(|_| DOWN)?;
        let peer = *target.id().peer_id().ok_or(DOWN)?;
        let address = owner
            .get_str("address")
            .map_err(|_| DOWN)?
            .parse::<Multiaddr>()
            .map_err(|_| DOWN)?;
        local.connect(peer, address).await.map_err(|_| NO_HOST)?;
        Ok(target)
    }

    // verus-boundary 9550b4b6a8123fe3b243c390267a4db23967b50dc8a50c65bcb9fcd63235b0ad Sends an assignment to its connected Kameo actor and maps the reply or error.
    async fn send_remote(&self, owner: &Document, msg: Assign) -> Result<Value> {
        let target = Self::remote(&self.network, owner).await?;
        summer::tracing::info!(event="paper_dispatch_forwarded", entry=%self.incarnation,
            holder=owner.get_str("incarnation").map_err(|_| DOWN)?);
        target.ask(&msg).await.map_err(|error| match error {
            kameo::error::RemoteSendError::HandlerError(reason) => reason.into(),
            // A connected request can outlive its caller; a lost response is not
            // evidence that the node died. The next claim reads its saved ticket.
            _ => DOWN,
        })
    }

    // verus-boundary d4e3e71154c3ab5994d1ad1ec33f95d3fcb715eafec9b186dc2215f12689e888 Serializes the actor endpoint, incarnation and lease renewal as a MongoDB update pipeline.
    fn placement(&self) -> Vec<Document> {
        let mut endpoint = self.endpoint.clone();
        endpoint.insert("incarnation", &self.incarnation);
        vec![doc! {"$set":endpoint}, renew()]
    }
}

// verus-boundary ab6a7c6db54bd05e341e67d33ff05ca905fe51bd6610d38710c7460fa9ed155c Sends a read-only Kameo message to the registered local or remote actor without starting a dispatch node.
async fn read_load(app: &App, owner: &Document, incarnation: &str) -> Result<Load> {
    let msg = ReadLoad(incarnation.to_owned());
    if let Some(node) = app
        .paper_dispatch
        .node
        .get()
        .filter(|n| n.incarnation == incarnation)
    {
        return node.actor.ask(msg).await.map_err(|_| DOWN);
    }
    Node::remote(&app.actor_network, owner)
        .await?
        .ask(&msg)
        .await
        .map_err(|_| DOWN)
}

// verus-boundary 2c902dea47cf89c64b5d4d728dd09c12bab424a650322301732e17b9433ae702 Reads the owner and lease against MongoDB server time, then publishes only a generation-checked Kameo reply via dispatch_load.
pub(crate) async fn snapshot(app: &App) -> Result<Value> {
    let collection = directory(app);
    let read_owner = || {
        collection.find_one(doc! {"_id":OWNER})
        .projection(doc! {"incarnation":1, "actor":1, "address":1, "until":1, "live":{"$gt":["$until","$$NOW"]}})
    };
    let unassigned = || serde_json::json!({"state":"unassigned", "leaseUntil":null, "load":null});
    let Some(owner) = read_owner().await? else {
        return Ok(unassigned());
    };
    let incarnation = owner.get_str("incarnation").map_err(|_| DOWN)?;
    let (current, reply) = if owner.get_bool("live").map_err(|_| DOWN)? {
        let reply =
            tokio::time::timeout(Duration::from_secs(2), read_load(app, &owner, incarnation))
                .await
                .ok()
                .and_then(Result::ok);
        let Some(current) = read_owner().await? else {
            return Ok(unassigned());
        };
        (current, reply)
    } else {
        (owner.clone(), None)
    };
    let live = current.get_bool("live").map_err(|_| DOWN)?;
    let same_owner = current.get_str("incarnation").map_err(|_| DOWN)? == incarnation;
    let until = current
        .get_datetime("until")
        .map_err(|_| DOWN)?
        .try_to_rfc3339_string()
        .map_err(|_| DOWN)?;
    let load = crate::publication_policy::paper_workflow::dispatch_load(live, same_owner, reply);
    let state = if !live {
        "expired"
    } else if load.is_some() {
        "available"
    } else {
        "unreachable"
    };
    Ok(serde_json::json!({"state":state,"leaseUntil":until,"load":load}))
}

// verus-boundary c7439b97b8cde56a05ca0bb185baa41f85c7781eb9c4733dcb998dbe79133898 Forward the claim response to the existing per-call observer.
pub(crate) async fn claim(app: &App, account: &str) -> Result<Value> {
    let answer = request(app, account).await;
    crate::live::history::observe_claim(app, account, answer).await
}

// verus-boundary ed66cf78b568e16e3bf579b0743a09e8c5c63bdf667775644f12a7eb37d0b174 Forward tree-capable callers and observe only the reply being returned.
pub(crate) async fn claim_with_options(app: &App, account: &str, trees: bool) -> Result<Value> {
    if !trees {
        return claim(app, account).await;
    }
    let answer = request_with_options(app, account, true).await;
    crate::live::history::observe_claim(app, account, answer).await
}

// verus-boundary 5af16b69269716a67a664d33ed8bdd45b26bb55682cb13172c7f1952551bca89 Project the original response protocol for clients without tree support, including same-account retries.
async fn request(app: &App, account: &str) -> Result<Value> {
    request_with_options(app, account, false).await.map(|task| {
        if task["paper"]["treeScope"].is_object() {
            serde_json::json!({"paper":null})
        } else {
            task
        }
    })
}

// verus-boundary 33137fc2fa7f95a6e1125bb7ebf0ee99e39eb47f0bab494f27541560b0b2062c Read or start the dispatch node and route a request to the lease holder.
async fn request_with_options(app: &App, account: &str, trees: bool) -> Result<Value> {
    // Complete the existing index initialization before publishing or calling a host.
    // Index building on a fresh deployment must not consume message or lease time.
    papers::collection(app).await?;
    let cell = &app.paper_dispatch.node;
    if cell.get().is_none() {
        // A disconnected client cannot cancel startup between global swarm registration
        // and publishing the node to the remaining HTTP handlers.
        let cell = cell.clone();
        let app = app.clone();
        tokio::spawn(async move { cell.get_or_try_init(|| Node::start(&app)).await.map(|_| ()) })
            .await
            .map_err(|_| DOWN)??;
    }
    let node = cell.get().ok_or(DOWN)?;
    let collection = directory(app);
    let owner = find_owner(&collection).await?;
    let previous = match owner {
        Some(ref owner) => match node.send(owner, account, trees).await {
            Ok(result) => return Ok(result),
            Err(error) if error.1 == NO_HOST.1 => {
                Some(owner.get_str("incarnation").map_err(|_| DOWN)?)
            }
            Err(error) => return Err(error),
        },
        None => None,
    };
    // A transport failure cannot revoke a live lease. Losing a concurrent takeover
    // reads its winning reference. Never replace a newer generation on a stale observation.
    let update = if let Some(prior) = previous {
        collection
            .find_one_and_update(
                doc! {"_id":OWNER,"incarnation":prior,"$expr":{"$lte":["$until","$$NOW"]}},
                node.placement(),
            )
            .return_document(ReturnDocument::After)
            .await?
    } else {
        let mut first = node.endpoint.clone();
        first.insert("_id", OWNER);
        first.insert("incarnation", &node.incarnation);
        first.insert("until", DateTime::from_millis(0));
        match collection.insert_one(&first).await {
            Ok(_) => Some(first),
            Err(e) if crate::store::duplicate_key(&e) => None,
            Err(e) => return Err(e.into()),
        }
    };
    let owner = match update {
        Some(owner) => {
            summer::tracing::info!(event="paper_dispatch_owner_selected",holder=%node.incarnation, takeover=previous.is_some());
            owner
        }
        None => {
            let winner = find_owner(&collection).await?.ok_or(DOWN)?;
            if !crate::publication_policy::paper_workflow::takeover_owner(
                previous.is_some(),
                winner.get_str("incarnation").ok() == previous,
            ) {
                return Err(DOWN);
            }
            winner
        }
    };
    node.send(&owner, account, trees).await
}

#[cfg(test)]
#[path = "../tests/paper_dispatch.rs"]
pub(crate) mod tests;
