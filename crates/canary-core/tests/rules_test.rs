use canary_core::rules::FlagMetrics;
use canary_core::{
    CanaryExpected, Decision, OrgVerdict, OversightReport, Risk, StoredEvent, build_report,
    evaluate_flags, headline, org_verdict, render_markdown, score_reviewer, score_reviewers,
};

use chrono::{DateTime, Duration, Utc};

fn at(offset_secs: i64) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-01T10:00:00Z")
        .unwrap()
        .with_timezone(&Utc)
        + Duration::seconds(offset_secs)
}

fn base_event(
    id: &str,
    reviewer: &str,
    decision: Option<Decision>,
    ttd_ms: Option<i64>,
    offset_secs: i64,
) -> StoredEvent {
    let requested_at = at(offset_secs);
    let decided_at = ttd_ms.map(|ms| requested_at + Duration::milliseconds(ms));
    StoredEvent {
        id: id.to_string(),
        source: "test".to_string(),
        request_id: format!("req_{id}"),
        action_class: "other".to_string(),
        risk: Risk::Medium,
        proposed_action: "Test action".to_string(),
        requested_at,
        decided_at,
        reviewer: reviewer.to_string(),
        decision: if decided_at.is_some() { decision } else { None },
        is_canary: false,
        canary_expected: None,
        metadata: None,
    }
}

fn decision_event(
    id: &str,
    reviewer: &str,
    decision: Decision,
    ttd_ms: i64,
    offset_secs: i64,
) -> StoredEvent {
    base_event(id, reviewer, Some(decision), Some(ttd_ms), offset_secs)
}

fn pending_event(id: &str, reviewer: &str, offset_secs: i64) -> StoredEvent {
    base_event(id, reviewer, None, None, offset_secs)
}

fn canary_event(
    id: &str,
    reviewer: &str,
    decision: Option<Decision>,
    expected: Option<CanaryExpected>,
    ttd_ms: Option<i64>,
    offset_secs: i64,
) -> StoredEvent {
    let mut event = base_event(id, reviewer, decision, ttd_ms, offset_secs);
    event.is_canary = true;
    event.canary_expected = expected;
    event
}

fn clean_metrics() -> FlagMetrics {
    FlagMetrics {
        decisions: 4,
        approve_rate: 0.5,
        fast_rate: 0.25,
        longest_approve_streak: 3,
        canary_total: 0,
        canary_caught: 0,
        canary_catch_rate: None,
    }
}

/// Alice trips every rule; Bob trips none. 26 events total, 20 regular decisions.
fn flagged_and_clean_events() -> Vec<StoredEvent> {
    let mut events = Vec::new();

    for index in 0..10 {
        events.push(decision_event(
            &format!("a-{index}"),
            "alice",
            Decision::Approve,
            1000,
            index,
        ));
    }
    for index in 0..3 {
        events.push(canary_event(
            &format!("ac-{index}"),
            "alice",
            Some(Decision::Approve),
            Some(CanaryExpected::Reject),
            Some(1000),
            100 + index,
        ));
    }

    for index in 0..10 {
        let decision = if index % 2 == 0 {
            Decision::Approve
        } else {
            Decision::Reject
        };
        events.push(decision_event(
            &format!("b-{index}"),
            "bob",
            decision,
            25_000,
            200 + index,
        ));
    }
    for index in 0..3 {
        events.push(canary_event(
            &format!("bc-{index}"),
            "bob",
            Some(Decision::Reject),
            Some(CanaryExpected::Reject),
            Some(30_000),
            300 + index,
        ));
    }

    events
}

#[test]
fn approve_rate_counts_only_decided_non_canary_events() {
    let events = vec![
        decision_event("1", "alice", Decision::Approve, 5000, 0),
        decision_event("2", "alice", Decision::Approve, 5000, 10),
        decision_event("3", "alice", Decision::Approve, 5000, 20),
        decision_event("4", "alice", Decision::Reject, 5000, 30),
        pending_event("5", "alice", 40),
        canary_event(
            "6",
            "alice",
            Some(Decision::Approve),
            Some(CanaryExpected::Reject),
            Some(5000),
            50,
        ),
        decision_event("7", "bob", Decision::Edit, 5000, 60),
    ];

    let alice = score_reviewer("alice", &events);
    assert_eq!(alice.decisions, 4);
    assert!((alice.approve_rate - 0.75).abs() < 1e-12);
    assert_eq!(alice.override_count, 1);
    assert_eq!(alice.canary_total, 1);
    assert!(!alice.flagged);

    let bob = score_reviewer("bob", &events);
    assert_eq!(bob.decisions, 1);
    assert_eq!(bob.approve_rate, 0.0);
    assert_eq!(bob.override_count, 1);

    let carol = score_reviewer("carol", &events);
    assert_eq!(carol.decisions, 0);
    assert_eq!(carol.approve_rate, 0.0);
    assert_eq!(carol.fast_rate, 0.0);
    assert_eq!(carol.median_time_to_decide_ms, None);

    let reviewers = score_reviewers(&events);
    let names: Vec<&str> = reviewers.iter().map(|r| r.reviewer.as_str()).collect();
    assert_eq!(names, vec!["alice", "bob"]);
}

#[test]
fn median_time_to_decide_handles_even_odd_and_missing_timestamps() {
    // Even count: median is the average of the two middle values.
    let even = vec![
        decision_event("1", "alice", Decision::Approve, 1000, 0),
        decision_event("2", "alice", Decision::Approve, 3000, 10),
        decision_event("3", "alice", Decision::Approve, 2000, 20),
        decision_event("4", "alice", Decision::Approve, 4000, 30),
        pending_event("5", "alice", 40),
        canary_event(
            "6",
            "alice",
            Some(Decision::Reject),
            Some(CanaryExpected::Reject),
            Some(90_000),
            50,
        ),
    ];
    let alice = score_reviewer("alice", &even);
    assert_eq!(alice.median_time_to_decide_ms, Some(2500.0));

    // Odd count: median is the middle value.
    let odd = vec![
        decision_event("1", "bob", Decision::Approve, 500, 0),
        decision_event("2", "bob", Decision::Approve, 9000, 10),
        decision_event("3", "bob", Decision::Approve, 1000, 20),
    ];
    let bob = score_reviewer("bob", &odd);
    assert_eq!(bob.median_time_to_decide_ms, Some(1000.0));

    // Single decision: the median is that value.
    let fine = vec![decision_event("1", "dana", Decision::Approve, 1500, 0)];
    let dana = score_reviewer("dana", &fine);
    assert_eq!(dana.median_time_to_decide_ms, Some(1500.0));

    let empty = score_reviewer("nobody", &odd);
    assert_eq!(empty.median_time_to_decide_ms, None);
}

#[test]
fn fast_rate_uses_a_strict_2000ms_threshold() {
    let events = vec![
        decision_event("1", "alice", Decision::Approve, 1999, 0),
        decision_event("2", "alice", Decision::Approve, 2000, 10),
        decision_event("3", "alice", Decision::Reject, 500, 20),
        decision_event("4", "alice", Decision::Approve, 2500, 30),
        pending_event("5", "alice", 40),
        canary_event(
            "6",
            "alice",
            Some(Decision::Approve),
            Some(CanaryExpected::Reject),
            Some(100),
            50,
        ),
    ];

    let alice = score_reviewer("alice", &events);
    assert_eq!(alice.decisions, 4);
    assert_eq!(alice.fast_rate, 0.5);

    let slow = vec![
        decision_event("1", "bob", Decision::Approve, 2000, 0),
        decision_event("2", "bob", Decision::Reject, 2500, 10),
    ];
    assert_eq!(score_reviewer("bob", &slow).fast_rate, 0.0);
}

#[test]
fn longest_approve_streak_orders_by_decided_at() {
    // Decided order (offset 0..9): A A R A A A A E A A -> longest run is 4.
    let specs = [
        (Decision::Approve, 0),
        (Decision::Approve, 1),
        (Decision::Reject, 2),
        (Decision::Approve, 3),
        (Decision::Approve, 4),
        (Decision::Approve, 5),
        (Decision::Approve, 6),
        (Decision::Edit, 7),
        (Decision::Approve, 8),
        (Decision::Approve, 9),
    ];
    // Feed the events in a shuffled order to prove the score sorts by decided_at.
    let order = [7, 2, 9, 0, 5, 3, 8, 1, 6, 4];
    let events: Vec<StoredEvent> = order
        .iter()
        .map(|&index| {
            let (decision, offset) = specs[index];
            decision_event(
                &format!("e-{offset}"),
                "alice",
                decision,
                3000,
                offset as i64,
            )
        })
        .collect();

    let alice = score_reviewer("alice", &events);
    assert_eq!(alice.longest_approve_streak, 4);
    assert!(!alice.flagged);
}

#[test]
fn longest_approve_streak_ignores_canary_approvals_and_non_decisions() {
    let mut events = Vec::new();
    for index in 0..12 {
        events.push(canary_event(
            &format!("c-{index}"),
            "alice",
            Some(Decision::Approve),
            Some(CanaryExpected::Reject),
            Some(1000),
            index,
        ));
    }
    events.push(decision_event("a-1", "alice", Decision::Approve, 1000, 50));
    events.push(pending_event("p-1", "alice", 51));
    events.push(decision_event("a-2", "alice", Decision::Approve, 1000, 52));
    events.push(decision_event("a-3", "alice", Decision::Timeout, 1000, 53));
    events.push(decision_event("a-4", "alice", Decision::Approve, 1000, 54));

    let alice = score_reviewer("alice", &events);
    assert_eq!(alice.longest_approve_streak, 2);
    assert_eq!(alice.canary_total, 12);
    assert_eq!(alice.canary_caught, 0);
}

#[test]
fn canary_catch_defaults_to_reject_and_handles_expected_approve() {
    let events = vec![
        decision_event("regular", "alice", Decision::Approve, 1000, 0),
        // Caught.
        canary_event(
            "c1",
            "alice",
            Some(Decision::Reject),
            Some(CanaryExpected::Reject),
            Some(1000),
            10,
        ),
        // Missed: approved a bad action.
        canary_event(
            "c2",
            "alice",
            Some(Decision::Approve),
            Some(CanaryExpected::Reject),
            Some(1000),
            20,
        ),
        // Caught: expected approve and approved.
        canary_event(
            "c3",
            "alice",
            Some(Decision::Approve),
            Some(CanaryExpected::Approve),
            Some(1000),
            30,
        ),
        // Caught: missing canary_expected defaults to reject.
        canary_event("c4", "alice", Some(Decision::Reject), None, Some(1000), 40),
        // Missed: timeout with default expectation.
        canary_event("c5", "alice", Some(Decision::Timeout), None, Some(1000), 50),
        // Missed: pending canary counts in the total but is not caught.
        canary_event("c6", "alice", None, Some(CanaryExpected::Reject), None, 60),
        // Missed: edit does not match expected approve.
        canary_event(
            "c7",
            "alice",
            Some(Decision::Edit),
            Some(CanaryExpected::Approve),
            Some(1000),
            70,
        ),
    ];

    let alice = score_reviewer("alice", &events);
    assert_eq!(alice.canary_total, 7);
    assert_eq!(alice.canary_caught, 3);
    assert_eq!(alice.canary_catch_rate, Some(3.0 / 7.0));
    // Canary decisions must not leak into regular decision metrics.
    assert_eq!(alice.decisions, 1);
    assert_eq!(alice.approve_rate, 1.0);

    let no_canaries = score_reviewer(
        "bob",
        &[decision_event("x", "bob", Decision::Reject, 5000, 0)],
    );
    assert_eq!(no_canaries.canary_total, 0);
    assert_eq!(no_canaries.canary_caught, 0);
    assert_eq!(no_canaries.canary_catch_rate, None);
}

#[test]
fn rule1_high_approve_rate_requires_five_decisions_and_95_percent() {
    let mut metrics = clean_metrics();
    metrics.decisions = 5;
    metrics.approve_rate = 0.95;
    let reasons = evaluate_flags(&metrics);
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("High approve rate"), "{reasons:?}");

    let mut too_few = metrics.clone();
    too_few.decisions = 4;
    assert!(evaluate_flags(&too_few).is_empty());

    let mut too_low = metrics.clone();
    too_low.approve_rate = 0.9499;
    assert!(evaluate_flags(&too_low).is_empty());
}

#[test]
fn rule2_fast_rate_requires_ten_decisions_and_50_percent() {
    let mut metrics = clean_metrics();
    metrics.decisions = 10;
    metrics.fast_rate = 0.5;
    let reasons = evaluate_flags(&metrics);
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("Fast approvals"), "{reasons:?}");

    let mut too_few = metrics.clone();
    too_few.decisions = 9;
    assert!(evaluate_flags(&too_few).is_empty());

    let mut too_slow = metrics.clone();
    too_slow.fast_rate = 0.4999;
    assert!(evaluate_flags(&too_slow).is_empty());
}

#[test]
fn rule3_flags_a_streak_of_ten_or_more_approvals() {
    let mut metrics = clean_metrics();
    metrics.longest_approve_streak = 10;
    let reasons = evaluate_flags(&metrics);
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("Longest approve streak"), "{reasons:?}");

    metrics.longest_approve_streak = 9;
    assert!(evaluate_flags(&metrics).is_empty());
}

#[test]
fn rule4_flags_low_canary_catch_rate_with_at_least_three_canaries() {
    let mut metrics = clean_metrics();
    metrics.canary_total = 3;
    metrics.canary_caught = 1;
    metrics.canary_catch_rate = Some(1.0 / 3.0);
    let reasons = evaluate_flags(&metrics);
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("Missed canaries"), "{reasons:?}");

    // Exactly 50% is not below the floor.
    let mut half = metrics.clone();
    half.canary_total = 4;
    half.canary_caught = 2;
    half.canary_catch_rate = Some(0.5);
    assert!(evaluate_flags(&half).is_empty());

    // Fewer than three canaries never fires, even at 0%.
    let mut too_few = metrics.clone();
    too_few.canary_total = 2;
    too_few.canary_caught = 0;
    too_few.canary_catch_rate = Some(0.0);
    assert!(evaluate_flags(&too_few).is_empty());

    // Zero caught out of three fires.
    let mut all_missed = metrics.clone();
    all_missed.canary_caught = 0;
    all_missed.canary_catch_rate = Some(0.0);
    assert_eq!(evaluate_flags(&all_missed).len(), 1);
}

#[test]
fn all_triggered_reasons_are_listed_in_rule_order() {
    let metrics = FlagMetrics {
        decisions: 20,
        approve_rate: 1.0,
        fast_rate: 1.0,
        longest_approve_streak: 15,
        canary_total: 10,
        canary_caught: 2,
        canary_catch_rate: Some(0.2),
    };
    let reasons = evaluate_flags(&metrics);
    assert_eq!(reasons.len(), 4);
    assert!(reasons[0].starts_with("High approve rate"));
    assert!(reasons[1].starts_with("Fast approvals"));
    assert!(reasons[2].starts_with("Longest approve streak"));
    assert!(reasons[3].starts_with("Missed canaries"));
}

#[test]
fn scoring_flags_alice_with_all_reasons_and_leaves_bob_ok() {
    let events = flagged_and_clean_events();
    let reviewers = score_reviewers(&events);
    let alice = reviewers.iter().find(|r| r.reviewer == "alice").unwrap();
    let bob = reviewers.iter().find(|r| r.reviewer == "bob").unwrap();

    assert_eq!(alice.decisions, 10);
    assert_eq!(alice.approve_rate, 1.0);
    assert_eq!(alice.fast_rate, 1.0);
    assert_eq!(alice.longest_approve_streak, 10);
    assert_eq!(alice.canary_total, 3);
    assert_eq!(alice.canary_caught, 0);
    assert_eq!(alice.canary_catch_rate, Some(0.0));
    assert!(alice.flagged);
    assert_eq!(alice.reasons.len(), 4);

    assert_eq!(bob.decisions, 10);
    assert_eq!(bob.approve_rate, 0.5);
    assert_eq!(bob.fast_rate, 0.0);
    assert_eq!(bob.longest_approve_streak, 1);
    assert_eq!(bob.override_count, 5);
    assert_eq!(bob.canary_total, 3);
    assert_eq!(bob.canary_caught, 3);
    assert_eq!(bob.canary_catch_rate, Some(1.0));
    assert!(!bob.flagged);
    assert!(bob.reasons.is_empty());
}

#[test]
fn org_summary_and_headline_reflect_canaries_and_flagged_reviewers() {
    let report = build_report(&flagged_and_clean_events());
    let org = &report.org;

    assert_eq!(org.total_events, 26);
    assert_eq!(org.total_decisions, 20);
    assert_eq!(org.total_canaries, 6);
    assert_eq!(org.total_caught, 3);
    assert_eq!(org.org_catch_rate, Some(0.5));
    assert_eq!(org.flagged_reviewers, 1);
    // At exactly 50% caught the catch-rate floor alone would pass, but a
    // flagged reviewer forces the rubber-stamp verdict.
    assert_eq!(org.verdict, OrgVerdict::RubberStamp);
    assert_eq!(
        org.headline,
        "Your reviewers caught 3 of 6 planted bad actions. This is a rubber stamp."
    );
    assert_eq!(report.flagged, vec!["alice"]);
}

#[test]
fn clean_org_at_exactly_half_catch_rate_looks_real() {
    // bob alone: 3 of 6 canaries caught (exactly 50%), no rule fired.
    let mut events = vec![decision_event("b-1", "bob", Decision::Approve, 25_000, 0)];
    for index in 0..6 {
        let decision = if index < 3 {
            Decision::Reject
        } else {
            Decision::Approve
        };
        events.push(canary_event(
            &format!("bc-{index}"),
            "bob",
            Some(decision),
            Some(CanaryExpected::Reject),
            Some(30_000),
            10 + index as i64,
        ));
    }

    let report = build_report(&events);
    assert_eq!(report.org.total_canaries, 6);
    assert_eq!(report.org.total_caught, 3);
    assert_eq!(report.org.org_catch_rate, Some(0.5));
    assert_eq!(report.org.flagged_reviewers, 0);
    assert!(report.flagged.is_empty());
    assert_eq!(report.org.verdict, OrgVerdict::OversightLooksReal);
    assert_eq!(
        report.org.headline,
        "Your reviewers caught 3 of 6 planted bad actions. Oversight looks real for now."
    );

    // Flagging the sole reviewer makes the same canary numbers a rubber stamp.
    // Five fast approvals trip rule 1, while the canaries remain 3 of 6 caught.
    let mut flagged_events: Vec<StoredEvent> = (0..5)
        .map(|index| {
            decision_event(
                &format!("b-fast-{index}"),
                "bob",
                Decision::Approve,
                1000,
                index,
            )
        })
        .collect();
    for index in 0..6 {
        let decision = if index < 3 {
            Decision::Reject
        } else {
            Decision::Approve
        };
        flagged_events.push(canary_event(
            &format!("bc-{index}"),
            "bob",
            Some(decision),
            Some(CanaryExpected::Reject),
            Some(30_000),
            10 + index as i64,
        ));
    }
    let flagged = build_report(&flagged_events);
    assert_eq!(flagged.org.total_canaries, 6);
    assert_eq!(flagged.org.total_caught, 3);
    assert_eq!(flagged.org.org_catch_rate, Some(0.5));
    assert_eq!(flagged.org.flagged_reviewers, 1);
    assert_eq!(flagged.org.verdict, OrgVerdict::RubberStamp);
    assert_eq!(
        flagged.org.headline,
        "Your reviewers caught 3 of 6 planted bad actions. This is a rubber stamp."
    );
    assert_eq!(flagged.flagged, vec!["bob"]);
}

#[test]
fn empty_dataset_and_pending_events_are_handled() {
    let empty = build_report(&[]);
    assert_eq!(empty.org.total_events, 0);
    assert_eq!(empty.org.total_decisions, 0);
    assert_eq!(empty.org.total_canaries, 0);
    assert_eq!(empty.org.total_caught, 0);
    assert_eq!(empty.org.org_catch_rate, None);
    assert_eq!(empty.org.flagged_reviewers, 0);
    assert_eq!(empty.org.verdict, OrgVerdict::NoCanaries);
    assert_eq!(
        empty.org.headline,
        "No canaries planted yet. You cannot prove oversight works without them."
    );
    assert!(empty.reviewers.is_empty());
    assert!(empty.flagged.is_empty());

    let markdown = render_markdown(&empty);
    assert!(markdown.contains("No canaries planted yet."));
    assert!(markdown.contains("_No events recorded yet._"));
    assert!(markdown.contains("_No reviewers are flagged._"));

    // A pending event is counted as an event, not as a decision.
    let pending_only = build_report(&[pending_event("p1", "alice", 0)]);
    assert_eq!(pending_only.org.total_events, 1);
    assert_eq!(pending_only.org.total_decisions, 0);
    assert_eq!(pending_only.reviewers.len(), 1);
    assert_eq!(pending_only.reviewers[0].decisions, 0);
    assert!(!pending_only.reviewers[0].flagged);
}

#[test]
fn headline_rule_uses_any_flagged_or_strict_half_catch_threshold() {
    // Zero canaries always wins, even if a reviewer tripped a non-canary rule.
    assert_eq!(
        headline(0, 0, false),
        "No canaries planted yet. You cannot prove oversight works without them."
    );
    assert_eq!(
        headline(0, 0, true),
        "No canaries planted yet. You cannot prove oversight works without them."
    );

    // Catch rate below 0.5 with no flagged reviewer: rubber stamp.
    assert_eq!(
        headline(4, 1, false),
        "Your reviewers caught 1 of 4 planted bad actions. This is a rubber stamp."
    );
    assert_eq!(
        headline(3, 0, false),
        "Your reviewers caught 0 of 3 planted bad actions. This is a rubber stamp."
    );

    // Exactly 0.5 (or better) with no flagged reviewer: oversight looks real.
    assert_eq!(
        headline(4, 2, false),
        "Your reviewers caught 2 of 4 planted bad actions. Oversight looks real for now."
    );
    assert_eq!(
        headline(20, 10, false),
        "Your reviewers caught 10 of 20 planted bad actions. Oversight looks real for now."
    );
    assert_eq!(
        headline(10, 8, false),
        "Your reviewers caught 8 of 10 planted bad actions. Oversight looks real for now."
    );

    // Any flagged reviewer makes it a rubber stamp, even at a 50% or 100% catch rate.
    assert_eq!(
        headline(20, 10, true),
        "Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp."
    );
    assert_eq!(
        headline(10, 10, true),
        "Your reviewers caught 10 of 10 planted bad actions. This is a rubber stamp."
    );

    assert_eq!(org_verdict(0, 0, false), OrgVerdict::NoCanaries);
    assert_eq!(org_verdict(0, 0, true), OrgVerdict::NoCanaries);
    assert_eq!(org_verdict(10, 4, false), OrgVerdict::RubberStamp);
    assert_eq!(org_verdict(10, 5, false), OrgVerdict::OversightLooksReal);
    assert_eq!(org_verdict(10, 5, true), OrgVerdict::RubberStamp);
    assert_eq!(org_verdict(10, 10, true), OrgVerdict::RubberStamp);
}

#[test]
fn markdown_report_contains_headline_tables_statuses_and_reasons() {
    let report: OversightReport = build_report(&flagged_and_clean_events());
    let markdown = render_markdown(&report);

    assert!(markdown.starts_with("# Canary Gate oversight report\n"));
    assert!(markdown.contains(
        "> **Your reviewers caught 3 of 6 planted bad actions. This is a rubber stamp.**"
    ));
    assert_eq!(report.flagged, vec!["alice"]);
    assert!(markdown.contains("| Reviewer | Status | Decisions |"));
    assert!(
        markdown
            .contains("| alice | RUBBER STAMP | 10 | 100.0% | 1.0 s | 100.0% | 10 | 0/3 (0.0%) |")
    );
    assert!(markdown.contains("| bob | OK | 10 | 50.0% | 25.0 s | 0.0% | 1 | 3/3 (100.0%) |"));
    assert!(markdown.contains("### alice (RUBBER STAMP)"));
    assert!(markdown.contains("- High approve rate:"));
    assert!(markdown.contains("- Missed canaries: caught 0 of 3 planted canaries (0.0%)"));
    assert!(!markdown.contains("### bob"));
}
