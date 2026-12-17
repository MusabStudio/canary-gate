//! Per-reviewer scoring and organization-level summaries.

use crate::model::{CanaryExpected, Decision, StoredEvent};
use crate::rules::{
    FAST_DECISION_MS, FlagMetrics, OrgVerdict, evaluate_flags, headline, org_verdict,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// All metrics and flag results for one reviewer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewerScore {
    pub reviewer: String,
    /// Number of decisions on non-canary events.
    pub decisions: u64,
    /// `approved / decisions`; `0.0` when there are no decisions.
    pub approve_rate: f64,
    /// Median time to decide, in milliseconds, over non-canary events with both timestamps.
    pub median_time_to_decide_ms: Option<f64>,
    /// Share of decisions on non-canary events made in under 2000 ms.
    pub fast_rate: f64,
    /// Longest run of consecutive `approve` decisions, ordered by `decided_at`.
    pub longest_approve_streak: u64,
    /// Number of `reject` plus `edit` decisions on non-canary events.
    pub override_count: u64,
    /// Number of canary events assigned to this reviewer.
    pub canary_total: u64,
    /// Canary events whose decision matched `canary_expected` (default `reject`).
    pub canary_caught: u64,
    /// `canary_caught / canary_total`, or `None` when no canaries exist.
    pub canary_catch_rate: Option<f64>,
    /// True when at least one rubber-stamp rule fired.
    pub flagged: bool,
    /// Every rubber-stamp rule that fired, in rule order.
    pub reasons: Vec<String>,
}

/// Organization-level numbers plus the report headline and verdict.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrgSummary {
    /// Every event in the store, including canaries and pending requests.
    pub total_events: u64,
    /// Decisions on non-canary events.
    pub total_decisions: u64,
    /// Canary events, decided or not.
    pub total_canaries: u64,
    /// Canary events that were caught.
    pub total_caught: u64,
    /// `total_caught / total_canaries`, or `None` when no canaries exist.
    pub org_catch_rate: Option<f64>,
    /// Number of reviewers with at least one fired flag rule.
    pub flagged_reviewers: u64,
    /// Headline sentence produced by the org-level rule.
    pub headline: String,
    /// Machine-readable verdict behind the headline.
    pub verdict: OrgVerdict,
}

/// Time between request and decision in milliseconds, if both timestamps exist.
pub fn time_to_decide_ms(event: &StoredEvent) -> Option<f64> {
    let decided_at = event.decided_at?;
    let micros = decided_at
        .signed_duration_since(event.requested_at)
        .num_microseconds()?;
    Some(micros as f64 / 1000.0)
}

/// The decision expected of a careful reviewer for this canary.
pub fn expected_canary_decision(event: &StoredEvent) -> Decision {
    event
        .canary_expected
        .unwrap_or(CanaryExpected::Reject)
        .expected_decision()
}

/// Whether a canary event was caught.
pub fn is_canary_caught(event: &StoredEvent) -> bool {
    event.is_canary && event.decision == Some(expected_canary_decision(event))
}

/// Median of an unsorted non-empty slice.
fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }

    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        Some((values[middle - 1] + values[middle]) / 2.0)
    } else {
        Some(values[middle])
    }
}

/// Score one reviewer from the full event list. Only events whose `reviewer`
/// matches are considered. Non-canary events drive the core metrics; canary
/// events drive the canary metrics.
pub fn score_reviewer<'a, I>(reviewer: &str, events: I) -> ReviewerScore
where
    I: IntoIterator<Item = &'a StoredEvent>,
{
    let mut decisions: u64 = 0;
    let mut approved: u64 = 0;
    let mut fast_decisions: u64 = 0;
    let mut override_count: u64 = 0;
    let mut canary_total: u64 = 0;
    let mut canary_caught: u64 = 0;
    let mut decision_times: Vec<f64> = Vec::new();
    let mut sequence: Vec<(DateTime<Utc>, &str, Decision)> = Vec::new();

    for event in events {
        if event.reviewer != reviewer {
            continue;
        }

        if event.is_canary {
            canary_total += 1;
            if is_canary_caught(event) {
                canary_caught += 1;
            }
            continue;
        }

        let time_to_decide = time_to_decide_ms(event);
        if let Some(ms) = time_to_decide {
            decision_times.push(ms);
        }

        let Some(decision) = event.decision else {
            continue;
        };

        decisions += 1;
        match decision {
            Decision::Approve => approved += 1,
            Decision::Reject | Decision::Edit => override_count += 1,
            Decision::Timeout => {}
        }

        if let Some(decided_at) = event.decided_at {
            if time_to_decide.is_some_and(|ms| ms < FAST_DECISION_MS) {
                fast_decisions += 1;
            }
            sequence.push((decided_at, event.id.as_str(), decision));
        }
    }

    let approve_rate = if decisions > 0 {
        approved as f64 / decisions as f64
    } else {
        0.0
    };
    let fast_rate = if decisions > 0 {
        fast_decisions as f64 / decisions as f64
    } else {
        0.0
    };
    let median_time_to_decide_ms = median(&mut decision_times);
    let canary_catch_rate = if canary_total > 0 {
        Some(canary_caught as f64 / canary_total as f64)
    } else {
        None
    };

    // Order decisions by decided_at (id breaks exact ties) and find the longest
    // consecutive run of approvals.
    sequence.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.cmp(right.1))
            .then_with(|| left.2.as_str().cmp(right.2.as_str()))
    });
    let mut longest_approve_streak: u64 = 0;
    let mut current_streak: u64 = 0;
    for (_, _, decision) in &sequence {
        if *decision == Decision::Approve {
            current_streak += 1;
            longest_approve_streak = longest_approve_streak.max(current_streak);
        } else {
            current_streak = 0;
        }
    }

    let reasons = evaluate_flags(&FlagMetrics {
        decisions,
        approve_rate,
        fast_rate,
        longest_approve_streak,
        canary_total,
        canary_caught,
        canary_catch_rate,
    });

    ReviewerScore {
        reviewer: reviewer.to_string(),
        decisions,
        approve_rate,
        median_time_to_decide_ms,
        fast_rate,
        longest_approve_streak,
        override_count,
        canary_total,
        canary_caught,
        canary_catch_rate,
        flagged: !reasons.is_empty(),
        reasons,
    }
}

/// Score every reviewer found in the event list, sorted by reviewer name.
pub fn score_reviewers(events: &[StoredEvent]) -> Vec<ReviewerScore> {
    let mut grouped: BTreeMap<&str, Vec<&StoredEvent>> = BTreeMap::new();
    for event in events {
        grouped
            .entry(event.reviewer.as_str())
            .or_default()
            .push(event);
    }

    grouped
        .into_iter()
        .map(|(reviewer, reviewer_events)| score_reviewer(reviewer, reviewer_events))
        .collect()
}

/// Compute the organization-level summary from the events and reviewer scores.
pub fn summarize_org(events: &[StoredEvent], reviewers: &[ReviewerScore]) -> OrgSummary {
    let total_events = events.len() as u64;
    let total_decisions = events
        .iter()
        .filter(|event| !event.is_canary && event.decision.is_some())
        .count() as u64;
    let total_canaries = events.iter().filter(|event| event.is_canary).count() as u64;
    let total_caught = events
        .iter()
        .filter(|event| is_canary_caught(event))
        .count() as u64;
    let org_catch_rate = if total_canaries > 0 {
        Some(total_caught as f64 / total_canaries as f64)
    } else {
        None
    };
    let flagged_reviewers = reviewers.iter().filter(|score| score.flagged).count() as u64;
    let any_flagged = flagged_reviewers > 0;

    OrgSummary {
        total_events,
        total_decisions,
        total_canaries,
        total_caught,
        org_catch_rate,
        flagged_reviewers,
        headline: headline(total_canaries, total_caught, any_flagged),
        verdict: org_verdict(total_canaries, total_caught, any_flagged),
    }
}
