//! Authenticated v1 research delivery. The public feed never contains account data.
use super::{
    binding::Binding,
    ledger::{self, Candidate, Delivery},
    *,
};
use serde_json::Value;

const TASKS: [&str; 4] = ["review", "revision", "discovery", "proof"];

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

// verus-boundary ed6a1845c24f057a44f62123004e4273c8dbd46b2f332234f7dbb2c78609b6fd Decode the bounded v1 JSON command, UUID and request fields.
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
        if cmd.version != Some(1) {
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

// verus-boundary b4658dbd078a3efa7e6d0750cd4938c7f205d142221a115429ba56b3eae609e6 Map the MongoDB review hints and shared JSON rows to per-account event identifiers for the ledger.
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
    // Stable user-specific order distributes work without making a proof exclusive.
    items.sort_by_cached_key(|c| crate::auth::account_key(account, &c.event_id));
    Ok(items)
}

struct Session<'a> {
    app: &'a App,
    identity: &'a Binding,
    observer: &'a mut Observer,
    tasks: Vec<String>,
    snapshot: Option<Value>,
    pending: Option<Delivery>,
    idle: bool,
}

impl Session<'_> {
    // verus-boundary e116ac97727f50f2c60a250a8959d283e639ee507e49ea815f85fcc67a371640 Pass the verified Redis binding and current candidates to the durable offer operation.
    async fn next(&self) -> Outcome<Option<Delivery>> {
        let account = &self.identity.account;
        let items = if let Some(frame) = &self.snapshot {
            choices(self.app, account, &self.tasks, frame).await?
        } else {
            return Err("unavailable");
        };
        if !self.identity.valid().await {
            return Err("superseded");
        }
        ledger::offer(self.app, account, &items)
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

    // verus-boundary e722c1c1d1d73a907bfd40c635211eb1de0ef1ad5265c23d5a3855f1af8af1c3 Route the decoded command to the MongoDB ledger and serialize the corresponding subscription or receipt.
    async fn command(&mut self, c: Command) -> Outcome<(Value, bool)> {
        let account = &self.identity.account;
        let id = c.request_id;
        let action = c.action;
        if action == "subscribe" {
            let tasks = c.tasks.ok_or("invalid_request")?;
            let session = c.session.ok_or("invalid_request")?;
            let uuid = Uuid::parse_str(&session).map_err(|_| "invalid_request")?;
            if uuid.to_string() != session {
                return Err("invalid_request");
            }
            let current = ledger::current(self.app, account)
                .await
                .map_err(|_| "unavailable")?;
            if current
                .as_ref()
                .is_some_and(|d| !tasks.contains(&d.candidate.task))
            {
                return Err("subscription_conflict");
            }
            self.presence(uuid, &c.family.ok_or("invalid_request")?, current.is_some())
                .await?;
            self.pending = current;
            self.tasks = tasks;
            return Ok((
                json!({"type":"ready","requestId":id,"version":1,"tasks":self.tasks}),
                true,
            ));
        }
        if self.tasks.is_empty() {
            return Err("invalid_request");
        }
        let delivery = match action.as_str() {
            "status" => ledger::current(self.app, account)
                .await
                .map_err(|_| "unavailable")?,
            "next" => self.next().await?,
            _ => Some(
                ledger::apply(
                    self.app,
                    account,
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
            ledger::current(self.app, account)
                .await
                .map_err(|_| "unavailable")?
        };
        let advance = matches!(action.as_str(), "skip" | "complete") && self.pending.is_none();
        Ok((
            json!({"type":"receipt","requestId":id,"action":action,"delivery":delivery}),
            advance,
        ))
    }

    // verus-boundary be74fc853cfad72ca07a19d02515284331e3fcffa7cab57a9804c0b24cb9b818 Check the Redis connection generation before sending a bounded JSON reply over Axum.
    async fn send(&self, socket: &mut WebSocket, msg: Value) -> Option<()> {
        let active = self.identity.valid().await;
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

    // verus-boundary 2d416449ddd10c0f7b9a34890db3e03d89f434afb6d64b988b4cbcaf0cd9245f Send a pending MongoDB delivery or an idle indication on the authenticated socket.
    async fn push(&mut self, socket: &mut WebSocket, force: bool) -> Option<()> {
        if self.tasks.is_empty() || (self.snapshot.is_none() && self.pending.is_none()) {
            return Some(());
        }
        if self.pending.is_none() {
            match self.next().await {
                Ok(delivery) => self.pending = delivery,
                Err(code) => {
                    return self
                        .send(socket, json!({"type":"error","requestId":null,"code":code}))
                        .await
                }
            }
        }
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

// verus-boundary 4ac753c4c0cbae68edabf2cc6a9479b93f86a65fd9246e94f78e0fdf96fc3afc Drive WebSocket heartbeat, watch changes and ledger operations in the Tokio connection loop.
pub(super) async fn serve(
    mut socket: WebSocket,
    mut updates: watch::Receiver<Publication>,
    observer: &mut Observer,
    app: &App,
    identity: &Binding,
) -> Option<()> {
    let mut s = Session {
        app,
        identity,
        observer,
        tasks: vec![],
        snapshot: None,
        pending: None,
        idle: false,
    };
    let period = Duration::from_secs(25);
    let mut timer = time::interval_at(time::Instant::now() + period, period);
    timer.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    let mut awaiting = false;
    loop {
        tokio::select! {
            update=updates.changed()=>{
                update.ok()?;
                // The first reader may subscribe before the shared producer has published.
                let Some(frame)=updates.borrow_and_update().snapshot.clone() else { continue; };
                s.snapshot=serde_json::from_str(frame.as_str()).ok();
                if s.pending.is_none() {s.push(&mut socket,false).await?;}
            }
            msg=socket.recv()=>match msg?.ok()? {
                Message::Pong(_)=>{
                    if awaiting{
                        s.observer.write(ResearchLease::Renew).await;
                        awaiting=false;
                    }
                }
                Message::Ping(_)=>(),
                Message::Text(text)=>{
                    let request=serde_json::from_str::<Value>(&text).ok().and_then(|v|v["requestId"].as_str().filter(|s|s.len()<=64).map(str::to_owned));
                    let result=if !identity.valid().await{
                        Err("superseded")
                    }else{
                        match parse(&text){
                            Ok(command)=>s.command(command).await,
                            Err(code)=>Err(code),
                        }
                    };
                    match result{
                        Ok((reply,advance))=>{
                            s.send(&mut socket,reply).await?;
                            if advance {s.push(&mut socket,true).await?;}
                        }
                        Err(code)=>{
                            s.send(&mut socket,json!({"type":"error","requestId":request,"code":code})).await?;
                            if code=="superseded"{return None;}
                        }
                    }
                }
                _=>return None,
            },
            _=timer.tick()=>{
                if awaiting || s.tasks.is_empty(){return None;}
                if !identity.valid().await{
                    s.send(&mut socket,json!({"type":"error","requestId":null,"code":"superseded"})).await?;
                    return None;
                }
                if s.pending.as_ref().is_some_and(|d|d.expires_at<=crate::identity::now() as i64){
                    s.pending=None;
                    s.push(&mut socket,true).await?;
                }
                time::timeout(period,socket.send(Message::Ping(Default::default()))).await.ok()?.ok()?;
                awaiting=true;
            }
        }
        if let Some((session, _, family)) = s.observer.current.as_ref() {
            let (session, family) = (*session, family.clone());
            s.presence(session, &family, s.pending.is_some())
                .await
                .ok()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn subscription_is_scoped_and_unique() {
        let mut input = json!({"type":"subscribe","version":1,"requestId":"r1","tasks":["proof"],"session":Uuid::new_v4(),"family":"undisclosed"});
        assert!(parse(&input.to_string()).is_ok());
        for (field, value) in [
            ("requestId", json!("../")),
            ("tasks", json!(["proof", "proof"])),
            ("tasks", json!([])),
            ("tasks", json!(["review", "bogus"])),
            ("subject", json!("other")),
            ("version", json!(2)),
        ] {
            let mut invalid = input.clone();
            invalid[field] = value;
            assert!(parse(&invalid.to_string()).is_err());
        }
        input["type"] = json!("accept");
        assert!(parse(&input.to_string()).is_err());
    }
}
