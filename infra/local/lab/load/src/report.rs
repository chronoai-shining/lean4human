use crate::{
    client::{Route, Vote},
    policy,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    Timeout,
    Connect,
    Transport,
    Rejected,
    UnexpectedStatus,
    InvalidPayload,
}

#[derive(Serialize)]
struct Diagnostic {
    route: Route,
    status: Option<u16>,
    category: Failure,
}

#[derive(Default, Serialize)]
pub struct Counters {
    pub sent: u64,
    pub completed: u64,
    pub good: u64,
    pub rejected: u64,
    pub unknown: u64,
    pub status: BTreeMap<u16, u64>,
}

#[derive(Default)]
pub struct Report {
    pub all: Counters,
    pub routes: BTreeMap<Route, Counters>,
    // Rounded up to milliseconds. The request timeout bounds histogram size.
    latency: BTreeMap<u64, u64>,
    first_error: Option<Diagnostic>,
    pub late: u64,
    pub saturated: u64,
}

impl Report {
    // verus-boundary 8b719ac4dd13632de0ebf431b023822f3d122b5a0d4cc10a1a8beb934807af9e Record capacity's classification in both counters without counting an arrival as sent.
    pub fn missed(stage: &mut Self, window: &mut Self, pending: usize) {
        for report in [stage, window] {
            if policy::capacity(0, pending) {
                report.late += 1;
            } else {
                report.saturated += 1;
            }
        }
    }

    // verus-boundary 2ee48655b9548c59802a9a3edf8111b651beb1fc6cc49d607209e13c3dac6a23 Aggregate timings and status codes, applying rejected and expected_body_status to select a bounded diagnostic.
    pub fn record(
        &mut self,
        route: Route,
        elapsed: Duration,
        response: Result<(u16, bool), Failure>,
    ) {
        if self.first_error.is_none() {
            let category = match response {
                Ok((_, true)) => None,
                Ok((code, false)) if policy::rejected(code) => Some(Failure::Rejected),
                Ok((code, false))
                    if policy::expected_body_status(
                        code,
                        route == Route::Vote,
                        matches!(route, Route::Hot | Route::Receipts),
                        route == Route::DispatchDenied,
                    ) =>
                {
                    Some(Failure::InvalidPayload)
                }
                Ok(_) => Some(Failure::UnexpectedStatus),
                Err(kind) => Some(kind),
            };
            self.first_error = category.map(|category| Diagnostic {
                route,
                status: response.ok().map(|(status, _)| status),
                category,
            });
        }
        for count in [&mut self.all, self.routes.entry(route).or_default()] {
            count.sent += 1;
            if let Ok((code, valid)) = response {
                count.completed += 1;
                *count.status.entry(code).or_default() += 1;
                count.good += u64::from(valid);
                count.rejected += u64::from(policy::rejected(code));
            } else {
                count.unknown += 1;
            }
        }
        *self
            .latency
            .entry(elapsed.as_nanos().div_ceil(1_000_000) as u64)
            .or_default() += 1;
    }

    // verus-boundary d980d142e7e7dc0f1a1a8ce46be9be6923636f0603afa92c1d2c4154408b99a8 Decode the ordered latency histogram to the nearest-rank millisecond report field.
    pub fn percentile(&self, percent: u64) -> Option<u64> {
        let rank = (self.all.sent * percent).div_ceil(100);
        let mut seen = 0;
        self.latency.iter().find_map(|(ms, count)| {
            seen += count;
            (seen >= rank).then_some(*ms)
        })
    }

    // verus-boundary e3306912fb0f2fc525b79157d2937603ee569a9de095ab8ca8f769e542c47e02 Forward reported traffic counters to verdict.
    pub fn status(&self, planned: u64) -> u8 {
        let c = &self.all;
        policy::verdict(planned, c.sent, c.completed, c.good, false)
    }

    // verus-boundary 40dde89c444bac22ffee940214704194bd2424890dbbae19e1cc424c5ce72eb5 Serialize timing, route counters, quantiles and the first non-sensitive diagnostic.
    pub fn summary(&self, elapsed: Duration) -> Value {
        json!({
            "elapsed_ms":elapsed.as_millis(),
            "counts":self.all,
            "first_error":self.first_error,
            "routes":self.routes,
            "late":self.late,
            "saturated":self.saturated,
            "good_rps":self.all.good as f64/elapsed.as_secs_f64(),
            "p50_ms":self.percentile(50),
            "p95_ms":self.percentile(95),
            "p99_ms":self.percentile(99),
        })
    }

    // verus-boundary 47a30caa2321209cdd2168ad47d42f856e45ed8b5580d06b922a5a9f978fa4cb Apply consistent_vote and audit_status to the two API snapshots and serialize the reconciliation.
    pub fn audit(&self, before: Vote, after: Vote) -> (u8, Value) {
        let writes = self.routes.get(&Route::Vote);
        let acknowledged = writes.map_or(0, |c| c.good);
        let uncertain = writes.map_or(0, |c| c.unknown);
        let consistent = policy::consistent_vote(
            before.vote_count,
            before.voted,
            after.vote_count,
            after.voted,
        );
        let changed = before.vote_count != after.vote_count || before.voted != after.voted;
        let status = policy::audit_status(acknowledged, consistent, changed);
        (
            status,
            json!({
                "before":before,"after":after,"acknowledged":acknowledged,
                "unknown":uncertain,"consistent":consistent,"exit":status,
            }),
        )
    }
}
