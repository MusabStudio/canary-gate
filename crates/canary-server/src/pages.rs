//! Server-rendered dashboard pages and embedded static assets.

use crate::VERSION;
use crate::state::AppState;
use askama::Template;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use canary_core::{
    OrgVerdict, OversightReport, ReviewerScore, StoredEvent, build_report, format_canary_catch,
    format_optional_duration_ms, format_optional_percent, format_percent, render_markdown,
    score_reviewer, time_to_decide_ms,
};
use chrono::{DateTime, Utc};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "static/"]
struct Assets;

/// Build the dashboard and static asset routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(overview_page))
        .route("/reviewers", get(reviewers_page))
        .route("/reviewers/{reviewer}", get(reviewer_page))
        .route("/report", get(report_page))
        .route("/static/app.css", get(app_css))
        .route("/static/app.js", get(app_js))
}

async fn app_css() -> Response {
    static_asset("app.css", "text/css; charset=utf-8")
}

async fn app_js() -> Response {
    static_asset("app.js", "text/javascript; charset=utf-8")
}

fn static_asset(name: &str, content_type: &'static str) -> Response {
    match Assets::get(name) {
        Some(asset) => (
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            asset.data.into_owned(),
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "Static asset not found").into_response(),
    }
}

/// Preformatted reviewer row shared by the reviewers, overview, and report pages.
struct ReviewerRow {
    name: String,
    url_name: String,
    decisions: u64,
    approve_rate: String,
    median_time: String,
    fast_rate: String,
    longest_streak: u64,
    canaries: String,
    status_class: &'static str,
    status_label: &'static str,
    reasons: Vec<String>,
    has_reasons: bool,
}

impl ReviewerRow {
    fn from_score(score: &ReviewerScore) -> Self {
        Self {
            name: score.reviewer.clone(),
            url_name: encode_path_segment(&score.reviewer),
            decisions: score.decisions,
            approve_rate: format_percent(score.approve_rate),
            median_time: format_optional_duration_ms(score.median_time_to_decide_ms),
            fast_rate: format_percent(score.fast_rate),
            longest_streak: score.longest_approve_streak,
            canaries: format_canary_catch(score.canary_caught, score.canary_total),
            status_class: if score.flagged { "bad" } else { "ok" },
            status_label: if score.flagged { "RUBBER STAMP" } else { "OK" },
            reasons: score.reasons.clone(),
            has_reasons: !score.reasons.is_empty(),
        }
    }
}

/// Preformatted row for the "last 20 decisions" table.
struct DecisionRow {
    time: String,
    request_id: String,
    action_class: String,
    risk: &'static str,
    proposed_action: String,
    decision: &'static str,
    is_canary: bool,
    time_to_decide: String,
}

impl DecisionRow {
    fn from_event(event: &StoredEvent) -> Self {
        let decision = event.decision.unwrap_or(canary_core::Decision::Timeout);
        Self {
            time: event
                .decided_at
                .as_ref()
                .map(display_time)
                .unwrap_or_else(|| "n/a".to_string()),
            request_id: event.request_id.clone(),
            action_class: event.action_class.clone(),
            risk: event.risk.as_str(),
            proposed_action: event.proposed_action.clone(),
            decision: decision.as_str(),
            is_canary: event.is_canary,
            time_to_decide: format_optional_duration_ms(time_to_decide_ms(event)),
        }
    }
}

fn display_time(timestamp: &DateTime<Utc>) -> String {
    timestamp.format("%Y-%m-%d %H:%M:%S UTC").to_string()
}

fn verdict_class(verdict: OrgVerdict) -> &'static str {
    match verdict {
        OrgVerdict::NoCanaries => "warn",
        OrgVerdict::RubberStamp => "bad",
        OrgVerdict::OversightLooksReal => "ok",
    }
}

/// Percent-encode a reviewer name for use as one URL path segment.
fn encode_path_segment(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(*byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[derive(Template)]
#[template(path = "overview.html")]
struct OverviewTemplate {
    version: &'static str,
    active: &'static str,
    headline: String,
    verdict_class: &'static str,
    total_events: u64,
    total_decisions: u64,
    total_canaries: u64,
    total_caught: u64,
    catch_rate: String,
    flagged_reviewers: u64,
    total_reviewers: usize,
    flagged: Vec<ReviewerRow>,
    has_flagged: bool,
}

#[derive(Template)]
#[template(path = "reviewers.html")]
struct ReviewersTemplate {
    version: &'static str,
    active: &'static str,
    rows: Vec<ReviewerRow>,
    has_rows: bool,
}

#[derive(Template)]
#[template(path = "reviewer.html")]
struct ReviewerTemplate {
    version: &'static str,
    active: &'static str,
    name: String,
    status_class: &'static str,
    status_label: &'static str,
    flagged: bool,
    decisions: u64,
    approve_rate: String,
    median_time: String,
    fast_rate: String,
    longest_streak: u64,
    override_count: u64,
    canaries: String,
    reasons: Vec<String>,
    has_reasons: bool,
    recent: Vec<DecisionRow>,
    has_recent: bool,
}

#[derive(Template)]
#[template(path = "report.html")]
struct ReportTemplate {
    version: &'static str,
    active: &'static str,
    headline: String,
    verdict_class: &'static str,
    total_events: u64,
    total_decisions: u64,
    total_canaries: u64,
    total_caught: u64,
    catch_rate: String,
    flagged_reviewers: u64,
    total_reviewers: usize,
    rows: Vec<ReviewerRow>,
    has_rows: bool,
    flagged: Vec<ReviewerRow>,
    has_flagged: bool,
    markdown: String,
}

async fn overview_page(State(state): State<AppState>) -> Response {
    let events = match state.store.all_events() {
        Ok(events) => events,
        Err(err) => return page_error("overview", &err),
    };
    let report = build_report(&events);
    let flagged: Vec<ReviewerRow> = report
        .reviewers
        .iter()
        .filter(|score| score.flagged)
        .map(ReviewerRow::from_score)
        .collect();

    let template = OverviewTemplate {
        version: VERSION,
        active: "overview",
        headline: report.org.headline.clone(),
        verdict_class: verdict_class(report.org.verdict),
        total_events: report.org.total_events,
        total_decisions: report.org.total_decisions,
        total_canaries: report.org.total_canaries,
        total_caught: report.org.total_caught,
        catch_rate: format_optional_percent(report.org.org_catch_rate),
        flagged_reviewers: report.org.flagged_reviewers,
        total_reviewers: report.reviewers.len(),
        has_flagged: !flagged.is_empty(),
        flagged,
    };
    render_page(&template)
}

async fn reviewers_page(State(state): State<AppState>) -> Response {
    let events = match state.store.all_events() {
        Ok(events) => events,
        Err(err) => return page_error("reviewers", &err),
    };
    let report = build_report(&events);
    let rows: Vec<ReviewerRow> = report
        .reviewers
        .iter()
        .map(ReviewerRow::from_score)
        .collect();

    let template = ReviewersTemplate {
        version: VERSION,
        active: "reviewers",
        has_rows: !rows.is_empty(),
        rows,
    };
    render_page(&template)
}

async fn reviewer_page(State(state): State<AppState>, Path(reviewer): Path<String>) -> Response {
    let events = match state.store.events_for_reviewer(&reviewer) {
        Ok(events) => events,
        Err(err) => return page_error("reviewer", &err),
    };
    if events.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            "Reviewer not found. Return to /reviewers.",
        )
            .into_response();
    }

    let score = score_reviewer(&reviewer, &events);
    let recent = recent_decisions(&events);
    let template = ReviewerTemplate {
        version: VERSION,
        active: "reviewers",
        name: score.reviewer.clone(),
        status_class: if score.flagged { "bad" } else { "ok" },
        status_label: if score.flagged { "RUBBER STAMP" } else { "OK" },
        flagged: score.flagged,
        decisions: score.decisions,
        approve_rate: format_percent(score.approve_rate),
        median_time: format_optional_duration_ms(score.median_time_to_decide_ms),
        fast_rate: format_percent(score.fast_rate),
        longest_streak: score.longest_approve_streak,
        override_count: score.override_count,
        canaries: format_canary_catch(score.canary_caught, score.canary_total),
        has_reasons: !score.reasons.is_empty(),
        reasons: score.reasons.clone(),
        has_recent: !recent.is_empty(),
        recent,
    };
    render_page(&template)
}

/// The latest 20 decisions for a reviewer, newest `decided_at` first.
fn recent_decisions(events: &[StoredEvent]) -> Vec<DecisionRow> {
    let mut decided: Vec<&StoredEvent> = events
        .iter()
        .filter(|event| event.decision.is_some())
        .collect();
    decided.sort_by(|left, right| {
        right
            .decided_at
            .cmp(&left.decided_at)
            .then_with(|| right.id.cmp(&left.id))
    });
    decided
        .into_iter()
        .take(20)
        .map(DecisionRow::from_event)
        .collect()
}

async fn report_page(State(state): State<AppState>) -> Response {
    let events = match state.store.all_events() {
        Ok(events) => events,
        Err(err) => return page_error("report", &err),
    };
    let report: OversightReport = build_report(&events);
    let rows: Vec<ReviewerRow> = report
        .reviewers
        .iter()
        .map(ReviewerRow::from_score)
        .collect();
    let flagged: Vec<ReviewerRow> = report
        .reviewers
        .iter()
        .filter(|score| score.flagged)
        .map(ReviewerRow::from_score)
        .collect();
    let markdown = render_markdown(&report);

    let template = ReportTemplate {
        version: VERSION,
        active: "report",
        headline: report.org.headline.clone(),
        verdict_class: verdict_class(report.org.verdict),
        total_events: report.org.total_events,
        total_decisions: report.org.total_decisions,
        total_canaries: report.org.total_canaries,
        total_caught: report.org.total_caught,
        catch_rate: format_optional_percent(report.org.org_catch_rate),
        flagged_reviewers: report.org.flagged_reviewers,
        total_reviewers: report.reviewers.len(),
        has_rows: !rows.is_empty(),
        rows,
        has_flagged: !flagged.is_empty(),
        flagged,
        markdown,
    };
    render_page(&template)
}

fn render_page<T: Template>(template: &T) -> Response {
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(err) => {
            tracing::error!(error = %err, "failed to render page template");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Canary Gate could not render this page.",
            )
                .into_response()
        }
    }
}

fn page_error(page: &str, err: &anyhow::Error) -> Response {
    tracing::error!(error = %err, page, "failed to load page data");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "Canary Gate could not load data for this page.",
    )
        .into_response()
}
