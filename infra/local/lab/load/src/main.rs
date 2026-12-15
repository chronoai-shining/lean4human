mod client;
mod policy;
mod report;
mod websocket;

use anyhow::{bail, ensure, Result};
use client::{Lab, Route, TIMEOUT};
use report::{Failure, Report};
use serde_json::json;
use std::{
    env,
    process::ExitCode,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    task::JoinSet,
    time::{sleep_until, timeout, Instant},
};

// verus-boundary 0f5f14c53ef844f20de46e87d5fe65ca2f55ed8aa2534832e801d2bbbf807f61 Parse the CLI profile and expand its fixed sequence after checking within_budget.
fn plan(profile: &str, base: u64, seconds: u64) -> Result<Vec<u64>> {
    ensure!(
        policy::within_budget(base, seconds),
        "base rate must be 1..5000 and stage seconds 1..86400"
    );
    Ok(match profile {
        "steady" | "soak" => vec![base],
        "step" => vec![base, base * 2, base * 4],
        "spike" => vec![base, base * 4, base],
        _ => bail!("unknown profile"),
    })
}

// verus-boundary 95ad30059cd4637fd533a493aace770fec23975f05ac90cc4e03d8803d78e3c8 Schedule monotonic deadlines, refresh credentials, apply capacity and classify Tokio and reqwest transport errors.
async fn stage(
    lab: &mut Arc<Lab>,
    voting: bool,
    rate: u64,
    seconds: u64,
    renew: Option<&str>,
) -> Result<Report> {
    let mut stats = Report::default();
    let mut window = Report::default();
    let mut last_window = Instant::now();
    let mut pending = JoinSet::new();
    let start = Instant::now();
    let mut scheduled = 0;
    let total = rate * seconds;
    while scheduled < total || !pending.is_empty() {
        let next = start + Duration::from_nanos(scheduled * 1_000_000_000 / rate);
        // The entry thread owns arrivals. Runtime workers continue to service
        // requests without relying on timer-wheel wakeups for the soak clock.
        let dedicated = renew.is_some() && scheduled < total;
        if dedicated {
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            while let Some(result) = pending.try_join_next() {
                let (route, time, response) = result?;
                stats.record(route, time, response);
                window.record(route, time, response);
            }
        }
        tokio::select! {
            Some(result) = pending.join_next(), if !pending.is_empty() => {
                let (route, time, response) = result?;
                stats.record(route, time, response);
                window.record(route, time, response);
            }
            _ = async { if !dedicated { sleep_until(next).await; } }, if scheduled < total => {
                if scheduled > 0 && scheduled.is_multiple_of(rate*10) {
                    println!("{}",json!({"event":"window","elapsed_seconds":scheduled/rate,
                        "completed_window":window.summary(last_window.elapsed())}));
                    window=Report::default();
                    last_window=Instant::now();
                }
                if let Some(path)=renew.filter(|_|scheduled > 0 && scheduled.is_multiple_of(rate*60)) {
                    if let Err(error)=Arc::make_mut(lab).renew(path) {
                        eprintln!("stopping arrivals: {error}");
                        break;
                    }
                }
                let route = Route::sample(scheduled, voting);
                scheduled += 1;
                if !policy::capacity(next.elapsed().as_nanos(), pending.len()) {
                    Report::missed(&mut stats, &mut window, pending.len());
                    continue;
                }
                let client = lab.clone();
                pending.spawn(async move {
                    let begin = Instant::now();
                    let response = match timeout(TIMEOUT, client.send(route)).await {
                        Ok(Ok(receipt)) => Ok(receipt),
                        Err(_) => Err(Failure::Timeout),
                        Ok(Err(err)) => match err.downcast_ref::<reqwest::Error>() {
                            Some(e) if e.is_timeout() => Err(Failure::Timeout),
                            Some(e) if e.is_connect() => Err(Failure::Connect),
                            _ => Err(Failure::Transport),
                        }
                    };
                    (route, begin.elapsed(), response)
                });
            }
        }
    }
    while let Some(result) = pending.join_next().await {
        let (route, time, response) = result?;
        stats.record(route, time, response);
    }
    if scheduled == total {
        sleep_until(start + Duration::from_secs(seconds)).await;
    }
    Ok(stats)
}

// verus-boundary 701cb683aa834c7062ae0e7c6a9257ca397fd6c58af796963a9fd1d18cbbc01c Read CLI inputs, dispatch WebSocket or mixed traffic, emit phase reports and combine the results.
async fn run() -> Result<u8> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "websocket") {
        ensure!(
            args.len() == 4,
            "expected websocket, CA, connection count, duration in seconds"
        );
        return websocket::exercise(
            Lab::open(&args[1], None)?,
            args[2].parse()?,
            args[3].parse()?,
        )
        .await;
    }
    ensure!(
        matches!(args.len(), 4 | 5),
        "expected profile, CA, base RPS, stage seconds and optional voter JSON"
    );
    let seconds = args[3].parse()?;
    let rates = plan(&args[0], args[2].parse()?, seconds)?;
    let voter = args.get(4).map(String::as_str);
    let mut lab = Arc::new(Lab::open(&args[1], voter)?);
    let mut before = lab.vote().await?;
    let mut exit = 0;
    for (index, rate) in rates.into_iter().enumerate() {
        let planned = rate * seconds;
        let epoch = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        println!(
            "{}",
            json!({"event":"start","at_ms":epoch,"profile":args[0],"stage":index,"planned":planned,"rps":rate,"seconds":seconds,"voting":before.is_some()})
        );
        let start = Instant::now();
        let stats = stage(
            &mut lab,
            before.is_some(),
            rate,
            seconds,
            voter.filter(|_| args[0] == "soak"),
        )
        .await?;
        let summary = stats.summary(start.elapsed());
        let mut status = stats.status(planned);
        println!(
            "{}",
            json!({"event":"stage","stage":index,"planned":planned,"summary":summary,"exit":status})
        );
        if let Some(initial) = before {
            match lab.vote().await {
                Ok(Some(final_vote)) => {
                    let (audit, detail) = stats.audit(initial, final_vote);
                    println!("{}", json!({"event":"vote","stage":index,"audit":detail}));
                    status = policy::combine(status, audit);
                    before = Some(final_vote);
                }
                _ => {
                    println!(
                        "{}",
                        json!({"event":"vote","stage":index,"error":"readback_unavailable","exit":2})
                    );
                    exit = policy::combine(exit, policy::combine(status, 2));
                    break;
                }
            }
        }
        exit = policy::combine(exit, status);
    }
    println!("{}", json!({"event":"result","exit":exit}));
    Ok(exit)
}

// verus-boundary 474d35b1cbf9edd974705e5df119f2400deb42c6312394e9b1eeaac162b11716 Start Tokio and expose the run status or setup error on the process boundary.
#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            eprintln!("unverified: {err}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
#[path = "../tests/load.rs"]
mod tests;
