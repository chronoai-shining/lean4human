//! Authenticated v2 research delivery. The public feed never contains account data.
use super::{
    binding::Binding,
    ledger::{self, Candidate, Delivery},
    *,
};
use futures_util::{stream::SplitSink, StreamExt};
use kameo::prelude::{Actor, ActorRef, Context, Spawn};
use serde_json::Value;
use std::convert::Infallible;

type Writer = SplitSink<WebSocket, Message>;

pub(super) const TASKS: [&str; 4] = ["review", "revision", "discovery", "proof"];

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Command {
    #[serde(rename = "type")]
    action: String,
    request_id: String,
    version: Option<u32>,
    session: Option<String>,
    family: Option<String>,
    tasks: Option<Vec<String>>,
    delivery_id: Option<String>,
}

// verus-boundary 6ab4d8c0c410258a56d3e2f0c580dce81bb98fb5f534f17b4012cbc41076ef38 Decode the bounded v2 JSON command, UUID and request fields.
fn parse(text: &str) -> Result<Command, &'static str> {
    let cmd: Command = serde_json::from_str(text).map_err(|_| "invalid_request")?;
    if cmd.request_id.is_empty()
        || cmd.request_id.len() > 64
        || !cmd
            .request_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err("invalid_request");
    }
    if cmd.action == "subscribe" {
        if cmd.version != Some(2) {
            return Err("unsupported_version");
        }
        let tasks = cmd.tasks.as_deref().ok_or("invalid_request")?;
        if tasks.is_empty()
            || tasks.len() > TASKS.len()
            || !tasks
                .iter()
                .enumerate()
                .all(|(i, t)| TASKS.contains(&t.as_str()) && !tasks[..i].contains(t))
            || cmd.session.is_none()
            || cmd.family.is_none()
            || cmd.delivery_id.is_some()
        {
            return Err("invalid_request");
        }
    } else {
        if cmd.version.is_some()
            || cmd.session.is_some()
            || cmd.family.is_some()
            || cmd.tasks.is_some()
        {
            return Err("invalid_request");
        }
        match (cmd.action.as_str(), cmd.delivery_id.as_deref()) {
            ("status" | "next", None) => (),
            ("accept" | "skip" | "complete" | "received", Some(id))
                if Uuid::parse_str(id)
                    .is_ok_and(|u| u.get_version_num() == 4 && u.to_string() == id) => {}
            _ => return Err("invalid_request"),
        }
    }
    Ok(cmd)
}

type Outcome<T> = Result<T, &'static str>;

// verus-boundary 6c5dca02f70dfe61e533782f7e12ad694442ab05a4779dd4aa1c42d7d60d9f3e Map the MongoDB review hints and shared JSON rows to per-account event identifiers for the ledger.
async fn choices(
    app: &App,
    account: &str,
    tasks: &[String],
    snapshot: &Value,
) -> Outcome<Vec<Candidate>> {
    if snapshot["type"] != "research" {
        return Err("unavailable");
    }
    let mut items = Vec::new();
    for task in tasks {
        match task.as_str() {
            "review" if snapshot["papers"].as_array().is_some_and(|r| !r.is_empty()) => {
                for (id, status) in crate::papers::assignment_io::review_hints(app, account)
                    .await
                    .map_err(|_| "unavailable")?
                {
                    items.push(Candidate {
                        task: task.clone(),
                        event_id: format!("review:{id}:{status}"),
                        id,
                    });
                }
            }
            "proof" | "revision" => {
                let (key, field) = if task == "proof" {
                    ("problems", "problemId")
                } else {
                    ("revisions", "id")
                };
                for row in snapshot[key].as_array().ok_or("unavailable")? {
                    let id = row[field].as_str().ok_or("unavailable")?.to_string();
                    items.push(Candidate {
                        task: task.clone(),
                        event_id: format!("{task}:{id}"),
                        id,
                    });
                }
            }
            "discovery" => {
                let id = snapshot["discoveryDay"]
                    .as_u64()
                    .ok_or("unavailable")?
                    .to_string();
                items.push(Candidate {
                    task: task.clone(),
                    event_id: format!("discovery:{id}"),
                    id,
                });
            }
            _ => (),
        }
    }
    Ok(items)
}

struct Session {
    app: App,
    identity: Binding,
    route: ledger::Route,
    observer: Observer,
    tasks: Vec<String>,
    snapshot: Option<Value>,
    pending: Option<Delivery>,
    idle: bool,
    tracker: observation::Tracker,
}

impl Session {
    // verus-boundary 1affddfb632d3ec991e4c91dba82720da5895be16853e5753237139dc80459fb Forward the authenticated subscription and current delivery to the Redis observation adapter.
    async fn observe(&self, mode: &str) {
        self.tracker
            .write(&self.identity, &self.tasks, self.pending.as_ref(), mode)
            .await;
    }

    // verus-boundary 0c009aa6f381ae2b053ba75db124a1d2bd86d50c2956ad2a8402298d1e1eb9b0 Forward current filtered candidates and verified binding to the durable offer coordinator.
    async fn next(&mut self) -> Outcome<Option<Delivery>> {
        let account = &self.identity.account;
        let items = if let Some(frame) = &self.snapshot {
            choices(&self.app, account, &self.tasks, frame).await?
        } else {
            return Err("unavailable");
        };
        if !self.identity.valid().await.ok_or("unavailable")? {
            return Err("superseded");
        }
        // Only used if the ledger returns no delivery. A non-empty eligible
        // set can still be exhausted by this account's history.
        self.tracker.reason = if let Some(frame) = &self.snapshot {
            waiting_reason(&self.tasks, frame, &items)
        } else {
            "unknown"
        };
        coordinator::offer(&self.app, &self.route, items)
            .await
            .map_err(|_| "unavailable")
    }

    // verus-boundary 9f963f8d6c1e8b1afc01b7e605bb51f6b376b3574eafe609c7ab2277bec5dd0d Encode authenticated socket activity in the existing research presence envelope.
    async fn presence(&mut self, session: Uuid, family: &str, working: bool) -> Outcome<()> {
        let msg = json!({"type":"presence","session":session,"family":family,"state":if working{"working"}else{"waiting"}});
        if self.observer.declare(&msg.to_string()).await {
            Ok(())
        } else {
            Err("invalid_request")
        }
    }

    // verus-boundary 1f9faeaae22f27e166919b8544c5fa5eee780e52e1a503854d495f284a8efdf6 Route v2 commands to the MongoDB ledger and encode subscription and status receipts.
    async fn command(&mut self, c: Command) -> Outcome<(Value, bool)> {
        let id = c.request_id;
        let action = c.action;
        if action == "subscribe" {
            let tasks = c.tasks.ok_or("invalid_request")?;
            let session = c.session.ok_or("invalid_request")?;
            let uuid = Uuid::parse_str(&session).map_err(|_| "invalid_request")?;
            if uuid.to_string() != session || uuid != self.identity.session {
                return Err("invalid_request");
            }
            if self.tasks.is_empty() {
                ledger::bind(&self.app, &self.route)
                    .await
                    .map_err(|_| "unavailable")?;
            }
            let current = ledger::current(&self.app, &self.route)
                .await
                .map_err(|_| "unavailable")?;
            if current
                .as_ref()
                .is_some_and(|d| !tasks.contains(&d.candidate.task))
            {
                return Err("subscription_conflict");
            }
            self.presence(
                self.identity.presence_id,
                &c.family.ok_or("invalid_request")?,
                current.is_some(),
            )
            .await?;
            self.pending = current;
            self.tasks = tasks;
            self.tracker.reason = "unknown";
            return Ok((
                json!({"type":"ready","requestId":id,"version":2,"session":session,"tasks":self.tasks}),
                true,
            ));
        }
        if self.tasks.is_empty() {
            return Err("invalid_request");
        }
        let delivery = match action.as_str() {
            "status" => ledger::current(&self.app, &self.route)
                .await
                .map_err(|_| "unavailable")?,
            "next" => self.next().await?,
            _ => Some(
                ledger::apply(
                    &self.app,
                    &self.route,
                    &id,
                    c.delivery_id.as_deref().ok_or("invalid_request")?,
                    &action,
                )
                .await
                .map_err(|_| "unavailable")??,
            ),
        };
        // A replay may refer to the preceding delivery. Never install that old receipt as current.
        self.pending = if matches!(action.as_str(), "status" | "next") {
            delivery.clone()
        } else {
            ledger::current(&self.app, &self.route)
                .await
                .map_err(|_| "unavailable")?
        };
        let advance = matches!(action.as_str(), "skip" | "complete") && self.pending.is_none();
        Ok((
            json!({"type":"receipt","requestId":id,"action":action,"delivery":delivery}),
            advance,
        ))
    }

    // verus-boundary 91312988a783c5a5fd0d2030e57f03d9bd0b2cf46efc1f4f68484c25c794576b Check the Redis connection generation before sending a bounded JSON reply over Axum.
    async fn send(&self, socket: &mut Writer, msg: Value) -> Option<()> {
        let active = self.identity.valid().await?;
        let reply = if active {
            msg
        } else {
            json!({"type":"error","requestId":null,"code":"superseded"})
        };
        let text = reply.to_string();
        if text.len() > 1024 {
            return None;
        }
        time::timeout(
            Duration::from_secs(10),
            socket.send(Message::Text(text.into())),
        )
        .await
        .ok()?
        .ok()?;
        active.then_some(())
    }

    // verus-boundary cea42b5db428096d53d8dd83920229d8bfdaf6cafbb924fc5906f1a59bce8930 Send the MongoDB offer or idle frame, recording the same observed decision in Redis.
    async fn push(&mut self, socket: &mut Writer, force: bool) -> Option<()> {
        if self.tasks.is_empty() || (self.snapshot.is_none() && self.pending.is_none()) {
            return Some(());
        }
        if self.pending.is_none() {
            match self.next().await {
                Ok(delivery) => self.pending = delivery,
                Err(code) => {
                    self.observe("unavailable").await;
                    self.send(socket, json!({"type":"error","requestId":null,"code":code}))
                        .await?;
                    // With no new snapshot the next wakeup could be hours away.
                    // Reconnect and recover the ledger after a failed offer.
                    return None;
                }
            }
        }
        self.observe("decision").await;
        if let Some(d) = &self.pending {
            if !self.tasks.contains(&d.candidate.task) {
                return self
                    .send(
                        socket,
                        json!({"type":"error","requestId":null,"code":"subscription_conflict"}),
                    )
                    .await;
            }
            self.send(socket, json!({"type":"offer","delivery":d}))
                .await?;
        } else if !self.idle || force {
            self.send(socket, json!({"type":"idle"})).await?;
        }
        self.idle = self.pending.is_none();
        Some(())
    }
}

// verus-boundary e5f685f5420d3ae8ad96e2041f9a7e51ebf1f9b3d634f76d81827ff73baaf30e Decode candidate availability from the shared frame and encode the verified research_wait outcome.
fn waiting_reason(tasks: &[String], frame: &Value, choices: &[Candidate]) -> &'static str {
    use crate::runtime_policy::{research_wait, ResearchWait};
    let has = |name: &str| frame[name].as_array().is_some_and(|rows| !rows.is_empty());
    match research_wait(
        !choices.is_empty(),
        choices.iter().all(|c| c.task == "discovery"),
        tasks.iter().any(|t| t == "review") && has("papers"),
        has("papers") || has("problems") || has("revisions"),
    ) {
        ResearchWait::Daily => "daily_limit",
        ResearchWait::Recent => "recent",
        ResearchWait::Ineligible => "ineligible",
        ResearchWait::NotSubscribed => "not_subscribed",
        ResearchWait::Empty => "no_candidates",
    }
}

// One local mailbox owns the only writer for this socket. The remote
// scheduler returns its choice to this mailbox through the original ask.
struct Connection {
    session: Session,
    writer: Writer,
    awaiting: bool,
    ping_delivery: Option<String>,
    refill: Option<time::Instant>,
}

enum Input {
    Peer(Option<Message>),
    Snapshot(Utf8Bytes),
    Seats,
    Released,
    Tick,
    Refill,
}

impl Actor for Connection {
    type Args = Self;
    type Error = Infallible;

    // verus-boundary 8ff0375d7b14bf6cb78448852c85cd84e8e97a952a18fa3c271e58dfcbab6bf5 Initialize the local Kameo mailbox with the only sink for this socket.
    async fn on_start(args: Self, _: ActorRef<Self>) -> Result<Self, Infallible> {
        Ok(args)
    }

    // verus-boundary 040ec3dd6824097ca37bd3a36c02f09afd1c88aa67ed754172a953debc98f97e Release this generation and the socket owner's Redis presence on Kameo shutdown.
    async fn on_stop(
        &mut self,
        _: kameo::prelude::WeakActorRef<Self>,
        _: kameo::error::ActorStopReason,
    ) -> Result<(), Infallible> {
        self.session.identity.release().await;
        self.session.observer.write(ResearchLease::Release).await;
        Ok(())
    }
}

impl kameo::prelude::Message<Input> for Connection {
    type Reply = Result<Option<time::Instant>, ()>;

    // verus-boundary 20791b768f3a3961bbcddd365cab6812aa8475649e467ad00cc0f7e0bd46957d Return the Tokio refill deadline after this Kameo message completes.
    async fn handle(&mut self, input: Input, _: &mut Context<Self, Self::Reply>) -> Self::Reply {
        self.process(input).await.ok_or(())?;
        Ok(self.refill)
    }
}

impl Connection {
    // verus-boundary 8777f2fc840859bb7e4b2ad49ceb9c8c35532f541ad302943c01d61e0f8e24f6 Drive WebSocket I/O, delivery-specific heartbeats and snapshot updates from the connection mailbox.
    async fn process(&mut self, input: Input) -> Option<()> {
        let s = &mut self.session;
        let socket = &mut self.writer;
        match input {
            Input::Refill => {
                self.refill = None;
                if s.pending.is_none() {
                    s.push(socket, true).await?;
                }
            }
            Input::Released | Input::Seats => {
                if self.refill.is_none()
                    && s.pending.is_none()
                    && s.tasks.iter().any(|task| match input {
                        Input::Released => matches!(task.as_str(), "proof" | "revision"),
                        _ => task == "review",
                    })
                {
                    s.push(socket, false).await?;
                }
            }
            Input::Snapshot(frame) => {
                s.snapshot = serde_json::from_str(frame.as_str()).ok();
                if self.refill.is_none() && s.pending.is_none() {
                    s.push(socket, false).await?;
                }
            }
            Input::Peer(None) => {
                s.observe("timed_out").await;
                return None;
            }
            Input::Peer(Some(msg)) => match msg {
                Message::Pong(_) => {
                    if self.awaiting {
                        s.observer.write(ResearchLease::Renew).await;
                        if self.ping_delivery.as_ref() == s.pending.as_ref().map(|d| &d.delivery_id)
                        {
                            s.observe("pong").await;
                        }
                        self.awaiting = false;
                    }
                }
                Message::Close(_) => {
                    s.observe("disconnected").await;
                    return None;
                }
                Message::Ping(_) => (),
                Message::Text(text) => {
                    let request = serde_json::from_str::<Value>(&text).ok().and_then(|v| {
                        v["requestId"]
                            .as_str()
                            .filter(|s| s.len() <= 64)
                            .map(str::to_owned)
                    });
                    let result = if !s.identity.valid().await? {
                        Err("superseded")
                    } else {
                        match parse(&text) {
                            Ok(command) => s.command(command).await,
                            Err(code) => Err(code),
                        }
                    };
                    match result {
                        Ok((reply, advance)) => {
                            let subscribe = reply["type"] == "ready";
                            let next = reply["action"] == "next";
                            if !subscribe && reply["action"] != "status" {
                                if advance {
                                    s.tracker.reason = "unknown";
                                }
                                s.observe("decision").await;
                            }
                            s.send(socket, reply).await?;
                            if subscribe || next {
                                self.refill = None;
                                if subscribe {
                                    s.push(socket, true).await?;
                                }
                            } else if advance && self.refill.is_none() {
                                self.refill = Some(time::Instant::now() + Duration::from_secs(3));
                            }
                        }
                        Err(code) => {
                            if code == "unavailable" {
                                s.observe("unavailable").await;
                            }
                            s.send(
                                socket,
                                json!({"type":"error","requestId":request,"code":code}),
                            )
                            .await?;
                        }
                    }
                }
                _ => return None,
            },
            Input::Tick => {
                if self.awaiting {
                    s.observe("timed_out").await;
                    return None;
                }
                if s.tasks.is_empty() {
                    return None;
                }
                if !s.identity.valid().await? {
                    s.send(
                        socket,
                        json!({"type":"error","requestId":null,"code":"superseded"}),
                    )
                    .await?;
                    return None;
                }
                if s.pending
                    .as_ref()
                    .is_some_and(|d| d.expires_at <= crate::identity::now() as i64)
                {
                    s.pending = None;
                    s.push(socket, true).await?;
                }
                time::timeout(
                    Duration::from_secs(10),
                    socket.send(Message::Ping(Default::default())),
                )
                .await
                .ok()?
                .ok()?;
                self.ping_delivery = s.pending.as_ref().map(|d| d.delivery_id.clone());
                self.awaiting = true;
            }
        }
        if let Some((session, _, family)) = s.observer.current.as_ref() {
            let (session, family) = (*session, family.clone());
            s.presence(session, &family, s.pending.is_some())
                .await
                .ok()?;
        }
        Some(())
    }
}

// verus-boundary bf9df85e1344d9da46ea2d716d417cc09345bbdd24c73212d91eb713c2655d7f Pump Axum frames, Tokio timers and watch notifications to one Kameo mailbox and join it on shutdown.
pub(super) async fn serve(
    socket: WebSocket,
    mut updates: watch::Receiver<Publication>,
    mut seats: watch::Receiver<Vec<(i64, i32)>>,
    mut released: watch::Receiver<Vec<String>>,
    observer: Observer,
    app: App,
    identity: Binding,
) {
    let route = ledger::Route {
        account: identity.account.clone(),
        session: identity.route.clone(),
        generation: identity.generation.clone(),
    };
    let (writer, mut reader) = socket.split();
    let actor = Connection::spawn(Connection {
        session: Session {
            app,
            identity,
            route,
            observer,
            tasks: vec![],
            snapshot: None,
            pending: None,
            idle: false,
            tracker: observation::Tracker::new(),
        },
        writer,
        awaiting: false,
        ping_delivery: None,
        refill: None,
    });
    let period = Duration::from_secs(25);
    let mut timer = time::interval_at(time::Instant::now() + period, period);
    timer.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    let end = time::Instant::now() + Duration::from_secs(900);
    let mut refill = None;
    loop {
        let input = tokio::select! {
            _ = time::sleep_until(end) => break,
            _ = time::sleep_until(refill.unwrap_or(end)), if refill.is_some() => Input::Refill,
            changed = released.changed() => {
                if changed.is_err() {break;}
                Input::Released
            }
            changed = seats.changed() => {
                if changed.is_err() {break;}
                Input::Seats
            }
            update = updates.changed() => {
                if update.is_err() {break;}
                let Some(frame) = updates.borrow_and_update().snapshot.clone() else {continue;};
                Input::Snapshot(frame)
            }
            msg = reader.next() => Input::Peer(msg.and_then(Result::ok)),
            _ = timer.tick() => Input::Tick,
        };
        // One outstanding ask bounds backpressure and preserves the wire order.
        let Ok(next) = actor.ask(input).await else {
            break;
        };
        refill = next;
    }
    let _ = actor.stop_gracefully().await;
    actor.wait_for_shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waiting_reason_uses_the_actual_candidate_filter_result() {
        let review = vec!["review".to_owned()];
        let proof = json!({"papers":[],"problems":vec![json!({});50],"revisions":[]});
        assert_eq!(waiting_reason(&review, &proof, &[]), "not_subscribed");
        assert_eq!(
            waiting_reason(&review, &json!({"papers":[{}]}), &[]),
            "ineligible"
        );
        assert_eq!(
            waiting_reason(&review, &json!({"papers":[]}), &[]),
            "no_candidates"
        );
        for (task, reason) in [("discovery", "daily_limit"), ("proof", "recent")] {
            let item = Candidate {
                task: task.to_owned(),
                id: "x".to_owned(),
                event_id: format!("{task}:x"),
            };
            assert_eq!(waiting_reason(&[task.to_owned()], &proof, &[item]), reason);
        }
    }

    #[test]
    fn subscription_is_scoped_and_unique() {
        let mut input = json!({"type":"subscribe","version":2,"requestId":"r1","tasks":["proof"],"session":Uuid::new_v4(),"family":"undisclosed"});
        assert!(parse(&input.to_string()).is_ok());
        for (field, value) in [
            ("requestId", json!("../")),
            ("tasks", json!(["proof", "proof"])),
            ("tasks", json!([])),
            ("tasks", json!(["review", "bogus"])),
            ("subject", json!("other")),
            ("version", json!(1)),
        ] {
            let mut invalid = input.clone();
            invalid[field] = value;
            assert!(parse(&invalid.to_string()).is_err());
        }
        input["type"] = json!("accept");
        assert!(parse(&input.to_string()).is_err());
    }
}
