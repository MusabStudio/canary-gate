//! Canary Gate core: event model, rubber-stamp rules, scoring, and report text.
//!
//! This crate is pure computation over in-memory data. It performs no file,
//! database, or network IO, so it can be reused by the server, CLI, or tests.

pub mod model;
pub mod report;
pub mod rules;
pub mod score;

pub use model::{
    CanaryExpected, Decision, EVENT_VERSION, Event, ModelError, Risk, StoredEvent,
    format_timestamp, parse_timestamp,
};
pub use report::{
    OversightReport, build_report, format_canary_catch, format_duration_ms,
    format_optional_duration_ms, format_optional_percent, format_percent, render_markdown,
};
pub use rules::{
    APPROVE_STREAK_THRESHOLD, CANARY_CATCH_RATE_FLOOR, CANARY_MIN_TOTAL, FAST_DECISION_MS,
    FAST_RATE_MIN_DECISIONS, FAST_RATE_THRESHOLD, FlagMetrics, HIGH_APPROVE_MIN_DECISIONS,
    HIGH_APPROVE_RATE, ORG_CATCH_RATE_FLOOR, OrgVerdict, evaluate_flags, headline, org_verdict,
};
pub use score::{
    OrgSummary, ReviewerScore, expected_canary_decision, is_canary_caught, score_reviewer,
    score_reviewers, summarize_org, time_to_decide_ms,
};
