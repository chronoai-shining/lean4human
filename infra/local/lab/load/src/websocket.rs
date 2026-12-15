use crate::{
    client::{Lab, Route, Socket, HOT, RECEIPTS},
    policy,
};
use anyhow::{ensure, Result};
use futures_util::{future::try_join_all, SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{sleep, timeout, timeout_at, Instant};
use tokio_tungstenite::tungstenite::Message;

#[derive(Serialize)]
pub struct Cursor {
    epoch: Option<String>,
    sequence: Option<u64>,
    rows: usize,
}

impl Cursor {
    // verus-boundary 4cf8890c22479dfc9e2c809167dfb7ca3417b2762126a92b0669e140055ec1fe Decode the snapshot JSON and compare the last observed epoch and sequence with receipt_progress.
    pub fn read(route: Route, frame: &Value, previous: Option<&Self>) -> Result<Self> {
        ensure!(route.valid(frame), "invalid first frame");
        let epoch = frame["epoch"].as_str().map(String::from);
        let sequence = frame["sequence"].as_u64();
        if let Some(old) = previous {
            ensure!(
                policy::receipt_progress(
                    old.epoch == epoch,
                    old.sequence.unwrap_or(0),
                    sequence.unwrap_or(0)
                ),
                "receipt epoch changed or sequence regressed"
            );
        }
        let rows = frame[if route == Route::Hot {
            "problems"
        } else {
            "problemIds"
        }]
        .as_array()
        .map_or(0, Vec::len);
        Ok(Self {
            epoch,
            sequence,
            rows,
        })
    }
}

// Do not retry a contradictory snapshot as a transient transport error.
enum Frame {
    Snapshot(Value),
    Disconnected,
    Invalid,
}

// verus-boundary 8fdc054457179720788f653c699bbb6e87c081ae5498a8cc5db682e50b57c711 Consume tungstenite frames, flush automatic pong replies and decode one application message.
async fn frame(socket: &mut Socket) -> Frame {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => {
                return serde_json::from_str(&text)
                    .map(Frame::Snapshot)
                    .unwrap_or(Frame::Invalid)
            }
            Some(Ok(Message::Ping(_))) => {
                if socket.flush().await.is_err() {
                    return Frame::Disconnected;
                }
            }
            Some(Ok(Message::Pong(_))) => (),
            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return Frame::Disconnected,
            _ => return Frame::Invalid,
        }
    }
}

// verus-boundary e81900064412fa6694aa70123e817205e4b5482abcccd1386deb9efdce32ec30 Open one lab TLS connection and read its first data frame.
async fn open(lab: &Lab, route: Route) -> Option<(Socket, Frame)> {
    let path = if route == Route::Hot { HOT } else { RECEIPTS };
    let mut socket = lab.connect(path).await.ok()?;
    let first = frame(&mut socket).await;
    Some((socket, first))
}

struct Subscription {
    id: usize,
    route: Route,
    socket: Socket,
    cursor: Cursor,
    lost: u32,
    attempts: u32,
    recovered: u32,
}

impl Subscription {
    // verus-boundary 5cad9ee4b2f97e950ca06abfec6fd0558fe3def5db46ba0b9052ac29e87daa20 Choose alternating feed URLs and retain the initial verified snapshot and open socket.
    async fn start(lab: &Lab, id: usize) -> Result<Self> {
        let route = if id.is_multiple_of(2) {
            Route::Hot
        } else {
            Route::Receipts
        };
        let Some((socket, Frame::Snapshot(value))) = open(lab, route).await else {
            anyhow::bail!("initial snapshot unavailable for connection {id}");
        };
        Ok(Self {
            id,
            route,
            socket,
            cursor: Cursor::read(route, &value, None)?,
            lost: 0,
            attempts: 0,
            recovered: 0,
        })
    }

    // verus-boundary fdd273cfdfb38421f5615b04e557cb885f2ec9f6181dee6a5f94ff78f1988637 Receive snapshots until the test deadline, reconnect on transport loss and emit recovery timing and cursor evidence.
    async fn monitor(&mut self, lab: &Lab, start: Instant, end: Instant) -> Result<()> {
        loop {
            match timeout_at(end, frame(&mut self.socket)).await {
                Err(_) => {
                    let _ = timeout(Duration::from_secs(1), self.socket.close(None)).await;
                    return Ok(());
                }
                Ok(Frame::Invalid) => anyhow::bail!("malformed snapshot"),
                Ok(Frame::Snapshot(value)) => {
                    self.cursor = Cursor::read(self.route, &value, Some(&self.cursor))?;
                    continue;
                }
                Ok(Frame::Disconnected) => (),
            }
            let lost_at = Instant::now();
            self.lost += 1;
            println!(
                "{}",
                json!({"event":"disconnect","id":self.id,"route":self.route,
                "elapsed_ms":start.elapsed().as_millis(),"cursor":self.cursor})
            );
            loop {
                ensure!(self.attempts < 3, "reconnect budget exhausted");
                self.attempts += 1;
                sleep(Duration::from_millis(100 * u64::from(self.attempts))).await;
                let Ok(Some((socket, result))) =
                    timeout(Duration::from_secs(5), open(lab, self.route)).await
                else {
                    continue;
                };
                let value = match result {
                    Frame::Snapshot(value) => value,
                    Frame::Disconnected => continue,
                    Frame::Invalid => anyhow::bail!("malformed recovery frame"),
                };
                self.cursor = Cursor::read(self.route, &value, Some(&self.cursor))?;
                self.socket = socket;
                self.recovered += 1;
                println!(
                    "{}",
                    json!({"event":"recovered","id":self.id,"route":self.route,
                    "elapsed_ms":start.elapsed().as_millis(),"recovery_ms":lost_at.elapsed().as_millis(),
                    "attempts":self.attempts,"cursor":self.cursor})
                );
                break;
            }
        }
    }
}

// verus-boundary 9f814d56878eab0e53b6e31b6539acfdfcbf76c355c1290227998c5d57ba8c76 Apply socket_budget, publish readiness after all subscriptions open and aggregate socket_exit across joined tasks.
pub async fn exercise(lab: Lab, connections: usize, seconds: u64) -> Result<u8> {
    ensure!(
        policy::socket_budget(connections, seconds),
        "expected 2..512 sockets and 1..900 seconds"
    );
    let all = timeout(
        Duration::from_secs(20),
        try_join_all((0..connections).map(|id| Subscription::start(&lab, id))),
    )
    .await??;
    let start = Instant::now();
    let end = start + Duration::from_secs(seconds);
    let at_ms = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    println!(
        "{}",
        json!({"event":"ready","connections":connections,"seconds":seconds,"at_ms":at_ms})
    );
    io::stdout().flush()?;
    let mut tasks = tokio::task::JoinSet::new();
    for mut subscriber in all {
        println!(
            "{}",
            json!({"event":"initial","id":subscriber.id,"route":subscriber.route,"cursor":subscriber.cursor})
        );
        let lab = lab.clone();
        tasks.spawn(async move {
            let status = match subscriber.monitor(&lab, start, end).await {
                Ok(()) => policy::socket_exit(subscriber.lost, subscriber.recovered),
                Err(err) => {
                    println!(
                        "{}",
                        json!({"event":"failed","id":subscriber.id,"route":subscriber.route,
                        "elapsed_ms":start.elapsed().as_millis(),"reason":err.to_string()})
                    );
                    1
                }
            };
            (subscriber.lost, subscriber.recovered, status)
        });
    }
    let (mut lost, mut recovered, mut exit) = (0, 0, 0);
    while let Some(result) = tasks.join_next().await {
        match result {
            Ok((l, r, status)) => {
                lost += l;
                recovered += r;
                exit = policy::combine(exit, status);
            }
            Err(_) => exit = 1,
        }
    }
    println!(
        "{}",
        json!({"event":"result","connections":connections,"disconnects":lost,"recovered":recovered,
        "elapsed_ms":start.elapsed().as_millis(),"exit":exit})
    );
    Ok(exit)
}
