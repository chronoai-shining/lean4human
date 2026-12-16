use super::*;
use client::Vote;

#[test]
fn websocket_recovery_requires_every_live_subscription_to_reconnect() {
    assert!(policy::socket_budget(2, 1));
    assert!(policy::socket_budget(512, 900));
    assert!(!policy::socket_budget(1, 60));
    assert!(!policy::socket_budget(513, 60));
    assert!(!policy::socket_budget(12, 0));
    assert!(!policy::socket_budget(12, 901));
    assert_eq!(policy::socket_exit(0, 0), 2);
    assert_eq!(policy::socket_exit(2, 2), 0);
    assert_eq!(policy::socket_exit(2, 1), 1);
    assert_eq!(policy::socket_exit(4, 4), 1);
    assert_eq!(policy::combine(2, 1), 1);
}

#[test]
fn rolling_restart_preserves_receipt_epoch_and_monotonic_sequence() {
    use websocket::Cursor;
    let current = json!({"epoch":"11223344-5566-4789-beef-00ff11ee22dd","sequence":1,"problemIds":["L4H-20261207-120000-ABCD-Arithmetic"]});
    let previous = Cursor::read(Route::Receipts, &current, None).unwrap();
    let mut next = current.clone();
    assert!(Cursor::read(Route::Receipts, &next, Some(&previous)).is_ok());
    next["problemIds"] = json!([]);
    next["sequence"] = json!(0);
    assert!(Cursor::read(Route::Receipts, &next, Some(&previous)).is_err());
    next = current;
    next["epoch"] = json!("11223344-5566-4789-beef-00ff11ee22de");
    assert!(Cursor::read(Route::Receipts, &next, Some(&previous)).is_err());
    assert!(Cursor::read(Route::Hot, &json!({"type":"unavailable"}), None).is_err());
    assert!(Cursor::read(Route::Hot, &json!({"problems":[]}), None).is_ok());
}

#[test]
fn missed_arrivals_are_visible_in_both_the_window_and_stage() {
    let mut stage = Report::default();
    let mut window = Report::default();
    let late = Miss {
        slot: 202,
        pending: 1,
        prepare_ns: 100,
        wake_lag_ns: 0,
        queue_ns: 25_000_001,
        lag_ns: 25_000_002,
    };
    Report::finish(&mut stage, &mut window, Err(late));
    Report::finish(
        &mut stage,
        &mut window,
        Err(Miss {
            pending: 512,
            ..late
        }),
    );
    for report in [&stage, &window] {
        let summary = report.summary(Duration::from_secs(10));
        assert_eq!(summary["late"], 1);
        assert_eq!(summary["saturated"], 1);
        assert_eq!(summary["first_miss"]["pending"], 1);
        assert_eq!(summary["first_miss"], json!(late));
        assert_eq!(summary["counts"]["sent"], 0);
        assert_eq!(report.status(2), 2);
    }
}

#[test]
fn incomplete_offered_load_never_passes() {
    assert_eq!(policy::verdict(12, 12, 12, 12, false), 0);
    assert_eq!(policy::verdict(12, 11, 11, 11, false), 2);
    assert_eq!(policy::verdict(12, 12, 11, 11, false), 2);
    assert_eq!(policy::verdict(0, 0, 0, 0, false), 2);
    assert_eq!(policy::verdict(12, 12, 12, 11, false), 1);
    assert_eq!(policy::verdict(12, 11, 11, 11, true), 1);
}

#[test]
fn one_account_one_ballot() {
    assert!(policy::consistent_vote(0, false, 1, true));
    assert!(policy::consistent_vote(6, true, 6, true));
    assert!(!policy::consistent_vote(0, false, 2, true));
    assert!(!policy::consistent_vote(1, true, 1, false));
    assert!(!policy::consistent_vote(u64::MAX, false, 0, true));
}

#[test]
fn timing_plans_are_bounded() {
    assert_eq!(plan("steady", 7, 3).unwrap(), [7]);
    assert_eq!(plan("step", 7, 3).unwrap(), [7, 14, 28]);
    assert_eq!(plan("spike", 7, 3).unwrap(), [7, 28, 7]);
    assert_eq!(plan("soak", 7, 86400).unwrap(), [7]);
    assert!(plan("step", u64::MAX, 3).is_err());
    assert!(plan("steady", 1, 0).is_err());
    assert!(plan("steady", 0, 1).is_err());
    assert!(plan("soak", 1, 86401).is_err());
}

#[test]
fn overload_drops_and_evidence_have_distinct_outcomes() {
    assert!(policy::capacity(25_000_000, 511));
    assert!(!policy::capacity(25_000_001, 511));
    assert!(!policy::capacity(0, 512));
    assert_eq!(policy::combine(1, 2), 1);
    assert_eq!(policy::combine(2, 0), 2);
    assert_eq!(policy::combine(0, 1), 1);
    let mut report = Report::default();
    assert_eq!(report.percentile(99), None);
    for i in 1..=100 {
        report.record(Route::Problems, Duration::from_millis(i), Ok((200, true)));
    }
    let measured = report.summary(Duration::from_secs(4));
    assert_eq!(measured["p50_ms"], 50);
    assert_eq!(measured["p95_ms"], 95);
    assert_eq!(measured["p99_ms"], 99);
    assert_eq!(measured["good_rps"], 25.0);
    assert_eq!(report.status(101), 2);
    report.record(Route::Vote, Duration::from_secs(1), Err(Failure::Timeout));
    assert_eq!(report.status(101), 2);
    report.record(Route::Search, Duration::from_millis(2), Ok((429, false)));
    assert_eq!(report.status(102), 1);
    assert_eq!(report.all.unknown, 1);
    assert_eq!(report.all.rejected, 1);
    assert_eq!(report.all.completed, 101);
    let details = report.summary(Duration::from_secs(4));
    assert_eq!(details["routes"]["search"]["status"]["429"], 1);
    assert_eq!(
        details["first_error"],
        json!({"route":"vote","status":null,"category":"timeout"})
    );
}

#[test]
fn duplicate_acks_cannot_hide_double_count_or_lost_write() {
    let before = Vote {
        vote_count: 0,
        voted: false,
    };
    let after = Vote {
        vote_count: 1,
        voted: true,
    };
    let mut report = Report::default();
    assert_eq!(report.audit(before, after).0, 2);
    for _ in 0..2 {
        report.record(Route::Vote, Duration::from_millis(4), Ok((204, true)));
    }
    assert_eq!(report.audit(before, after).0, 0);
    assert_eq!(report.audit(after, after).0, 0);
    assert_eq!(report.audit(before, before).0, 1);
    assert_eq!(
        report
            .audit(
                before,
                Vote {
                    vote_count: 2,
                    ..after
                }
            )
            .0,
        1
    );
}

#[test]
fn authenticated_schedule_and_public_snapshot_contracts() {
    let routes = (0..16).map(|n| Route::sample(n, true)).collect::<Vec<_>>();
    assert_eq!(routes.iter().filter(|&&r| r == Route::Vote).count(), 2);
    assert!(!(0..16).any(|n| Route::sample(n, false) == Route::Vote));
    assert!(!Route::Works.valid(&json!({"error":"unavailable"})));
    assert!(Route::Works.valid(&json!({"works":[], "total":0})));
    let mut frame =
        json!({"sequence":0,"problemIds":[],"epoch":"11223344-5566-4789-beef-00ff11ee22dd"});
    assert!(Route::Receipts.valid(&frame));
    frame["sequence"] = json!(1);
    assert!(!Route::Receipts.valid(&frame));
    assert!(!Route::Hot.valid(&json!({"type":"unavailable"})));
    assert!(!Route::Search.valid(&json!({"problems":[]})));
    assert!(Route::Problems
        .valid(&json!({"problems":[{"problemId":"L4H-20261207-120000-ABCD-Arithmetic"}]})));
}

#[test]
fn renewal_keeps_the_initial_ballot_identity() {
    assert!(policy::renewal(true, true, true));
    assert!(!policy::renewal(true, true, false));
    assert!(!policy::renewal(true, false, true));
    assert!(!policy::renewal(false, true, true));
}

#[test]
fn first_failure_reports_only_route_status_and_category() {
    for (route, status, kind) in [
        (Route::Problems, 200, "invalid_payload"),
        (Route::DispatchDenied, 101, "unexpected_status"),
        (Route::Vote, 429, "rejected"),
        (Route::Vote, 200, "unexpected_status"),
        (Route::Receipts, 101, "invalid_payload"),
    ] {
        let mut report = Report::default();
        report.record(route, Duration::from_millis(1), Ok((status, false)));
        report.record(
            Route::Works,
            Duration::from_millis(2),
            Err(Failure::Connect),
        );
        let info = report.summary(Duration::from_secs(1));
        assert_eq!(
            info["first_error"],
            json!({"route":route,"status":status,"category":kind})
        );
    }
}
