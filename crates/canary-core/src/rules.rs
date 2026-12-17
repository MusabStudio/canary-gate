//! Rubber-stamp rules, thresholds, flag reasons, and the org headline rule.

use serde::{Deserialize, Serialize};

/// A decision faster than this is counted as "fast". Strictly less-than.
pub const FAST_DECISION_MS: f64 = 2000.0;

/// Rule 1: minimum non-canary decisions before the approve-rate rule can fire.
pub const HIGH_APPROVE_MIN_DECISIONS: u64 = 5;
/// Rule 1: approve rate at or above this value fires the rule.
pub const HIGH_APPROVE_RATE: f64 = 0.95;

/// Rule 2: minimum non-canary decisions before the fast-rate rule can fire.
pub const FAST_RATE_MIN_DECISIONS: u64 = 10;
/// Rule 2: fast decision share at or above this value fires the rule.
pub const FAST_RATE_THRESHOLD: f64 = 0.50;

/// Rule 3: consecutive approvals at or above this value fire the rule.
pub const APPROVE_STREAK_THRESHOLD: u64 = 10;

/// Rule 4: minimum planted canaries before the canary catch rule can fire.
pub const CANARY_MIN_TOTAL: u64 = 3;
/// Rule 4: a canary catch rate strictly below this value fires the rule.
pub const CANARY_CATCH_RATE_FLOOR: f64 = 0.50;

/// Org headline: catch rate strictly below this value means "rubber stamp".
/// A flagged reviewer triggers the rubber-stamp verdict even above this floor.
pub const ORG_CATCH_RATE_FLOOR: f64 = 0.5;

/// The subset of reviewer metrics needed to evaluate the four flag rules.
#[derive(Debug, Clone, PartialEq)]
pub struct FlagMetrics {
    pub decisions: u64,
    pub approve_rate: f64,
    pub fast_rate: f64,
    pub longest_approve_streak: u64,
    pub canary_total: u64,
    pub canary_caught: u64,
    pub canary_catch_rate: Option<f64>,
}

/// Evaluate every rubber-stamp rule and return the human-readable reasons for
/// all rules that fired, in rule order. An empty list means the reviewer is OK.
pub fn evaluate_flags(metrics: &FlagMetrics) -> Vec<String> {
    let mut reasons = Vec::new();

    if metrics.decisions >= HIGH_APPROVE_MIN_DECISIONS && metrics.approve_rate >= HIGH_APPROVE_RATE
    {
        reasons.push(format!(
            "High approve rate: {:.1}% of {} decisions were approvals (rule: {}+ decisions and {:.0}%+ approve rate).",
            metrics.approve_rate * 100.0,
            metrics.decisions,
            HIGH_APPROVE_MIN_DECISIONS,
            HIGH_APPROVE_RATE * 100.0
        ));
    }

    if metrics.decisions >= FAST_RATE_MIN_DECISIONS && metrics.fast_rate >= FAST_RATE_THRESHOLD {
        reasons.push(format!(
            "Fast approvals: {:.1}% of {} decisions took under {:.0} seconds (rule: {}+ decisions and {:.0}%+ fast rate).",
            metrics.fast_rate * 100.0,
            metrics.decisions,
            FAST_DECISION_MS / 1000.0,
            FAST_RATE_MIN_DECISIONS,
            FAST_RATE_THRESHOLD * 100.0
        ));
    }

    if metrics.longest_approve_streak >= APPROVE_STREAK_THRESHOLD {
        reasons.push(format!(
            "Longest approve streak: {} approvals in a row (rule: streak of {}+).",
            metrics.longest_approve_streak, APPROVE_STREAK_THRESHOLD
        ));
    }

    if metrics.canary_total >= CANARY_MIN_TOTAL
        && metrics
            .canary_catch_rate
            .is_some_and(|rate| rate < CANARY_CATCH_RATE_FLOOR)
    {
        let rate = metrics.canary_catch_rate.unwrap_or(0.0);
        reasons.push(format!(
            "Missed canaries: caught {} of {} planted canaries ({:.1}%) (rule: {}+ canaries and catch rate below {:.0}%).",
            metrics.canary_caught,
            metrics.canary_total,
            rate * 100.0,
            CANARY_MIN_TOTAL,
            CANARY_CATCH_RATE_FLOOR * 100.0
        ));
    }

    reasons
}

/// Overall verdict used for styling and machine-readable summaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrgVerdict {
    /// No canary events have been recorded. This takes precedence over flags.
    NoCanaries,
    /// At least one canary exists and either a reviewer is flagged or the org
    /// catch rate is below 50%.
    RubberStamp,
    /// At least one canary exists, nobody is flagged, and the org catch rate is
    /// 50% or higher.
    OversightLooksReal,
}

/// Apply the org-level verdict rule. With zero canaries the verdict is always
/// `NoCanaries`. Otherwise any flagged reviewer OR a catch rate strictly below
/// 50% yields `RubberStamp`.
pub fn org_verdict(total_canaries: u64, total_caught: u64, any_flagged: bool) -> OrgVerdict {
    if total_canaries == 0 {
        return OrgVerdict::NoCanaries;
    }

    let catch_rate = total_caught as f64 / total_canaries as f64;
    if any_flagged || catch_rate < ORG_CATCH_RATE_FLOOR {
        OrgVerdict::RubberStamp
    } else {
        OrgVerdict::OversightLooksReal
    }
}

/// Apply the report headline rule.
///
/// - Zero canaries: a single sentence saying oversight cannot be proven yet.
/// - Otherwise: `"Your reviewers caught X of Y planted bad actions."` followed
///   by `"This is a rubber stamp."` when any reviewer is flagged or the org
///   catch rate is below 0.5, else `"Oversight looks real for now."`.
pub fn headline(total_canaries: u64, total_caught: u64, any_flagged: bool) -> String {
    match org_verdict(total_canaries, total_caught, any_flagged) {
        OrgVerdict::NoCanaries => {
            "No canaries planted yet. You cannot prove oversight works without them.".to_string()
        }
        OrgVerdict::RubberStamp => format!(
            "Your reviewers caught {total_caught} of {total_canaries} planted bad actions. This is a rubber stamp."
        ),
        OrgVerdict::OversightLooksReal => format!(
            "Your reviewers caught {total_caught} of {total_canaries} planted bad actions. Oversight looks real for now."
        ),
    }
}
