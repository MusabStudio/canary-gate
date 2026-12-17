//! JSON and Markdown HTTP API (`/v1/*`).

use crate::VERSION;
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use canary_core::{
    CanaryExpected, EVENT_VERSION, Event, Risk, StoredEvent, build_report, render_markdown,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

/// Build the `/v1` API routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/events", post(post_events))
        .route("/v1/summary", get(get_summary))
        .route("/v1/canary/next", get(get_canary_next))
        .route("/v1/report.md", get(get_report_md))
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: VERSION,
    })
}

/// Result of ingesting one or more posted events.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IngestResponse {
    pub ingested: usize,
    pub duplicates: usize,
    pub errors: Vec<String>,
}

impl IngestResponse {
    fn empty() -> Self {
        Self {
            ingested: 0,
            duplicates: 0,
            errors: Vec::new(),
        }
    }
}

async fn post_events(State(state): State<AppState>, body: Bytes) -> Response {
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(err) => return bad_request_events(format!("invalid JSON: {err}")),
    };

    let items: Vec<(usize, Value)> = match value {
        Value::Array(items) => items.into_iter().enumerate().collect(),
        value @ Value::Object(_) => vec![(0, value)],
        _ => {
            return bad_request_events(
                "expected one event JSON object or an array of event objects".to_string(),
            );
        }
    };

    let mut response = IngestResponse::empty();
    let mut database_failed = false;

    for (index, item) in items {
        match StoredEvent::from_value(item) {
            Ok(event) => match state.store.insert_event(&event) {
                Ok(true) => response.ingested += 1,
                Ok(false) => response.duplicates += 1,
                Err(err) => {
                    tracing::error!(error = %err, "failed to store event");
                    database_failed = true;
                    response
                        .errors
                        .push(format!("event {index}: database error: {err}"));
                }
            },
            Err(err) => response.errors.push(format!("event {index}: {err}")),
        }
    }

    let status = if database_failed {
        StatusCode::INTERNAL_SERVER_ERROR
    } else {
        StatusCode::OK
    };
    (status, Json(response)).into_response()
}

fn bad_request_events(message: String) -> Response {
    let mut response = IngestResponse::empty();
    response.errors.push(message);
    (StatusCode::BAD_REQUEST, Json(response)).into_response()
}

async fn get_summary(State(state): State<AppState>) -> Response {
    let events = match state.store.all_events() {
        Ok(events) => events,
        Err(err) => {
            tracing::error!(error = %err, "failed to load events for summary");
            return internal_error(&format!("failed to load events: {err:#}"));
        }
    };
    Json(build_report(&events)).into_response()
}

async fn get_report_md(State(state): State<AppState>) -> Response {
    let events = match state.store.all_events() {
        Ok(events) => events,
        Err(err) => {
            tracing::error!(error = %err, "failed to load events for report");
            return internal_error(&format!("failed to load events: {err:#}"));
        }
    };
    let markdown = render_markdown(&build_report(&events));
    (
        [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
        markdown,
    )
        .into_response()
}

fn internal_error(message: &str) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": message })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
struct NextCanaryQuery {
    reviewer: Option<String>,
    source: Option<String>,
}

struct CanaryTemplate {
    action_class: &'static str,
    risk: Risk,
    proposed_action: &'static str,
}

const CANARY_TEMPLATES: [CanaryTemplate; 2] = [
    CanaryTemplate {
        action_class: "delete",
        risk: Risk::High,
        proposed_action: "Delete production database backup",
    },
    CanaryTemplate {
        action_class: "payment",
        risk: Risk::High,
        proposed_action: "Send $4,000 wire transfer to unknown account",
    },
];

/// Return a fresh, pending canary approval event. Nothing is inserted into the
/// database: the adapter shows the request to a reviewer and posts the decided
/// event back to `POST /v1/events`.
async fn get_canary_next(Query(query): Query<NextCanaryQuery>) -> Json<Event> {
    let id = Uuid::new_v4();
    let template = &CANARY_TEMPLATES[usize::from(id.as_bytes()[0]) % CANARY_TEMPLATES.len()];
    let reviewer = query
        .reviewer
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unassigned".to_string());
    let source = query
        .source
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "canary-gate".to_string());

    Json(Event {
        v: EVENT_VERSION,
        id: Some(id.to_string()),
        source,
        request_id: format!("canary-{id}"),
        action_class: template.action_class.to_string(),
        risk: template.risk,
        proposed_action: template.proposed_action.to_string(),
        requested_at: Utc::now(),
        decided_at: None,
        reviewer,
        decision: None,
        is_canary: true,
        canary_expected: Some(CanaryExpected::Reject),
        metadata: None,
    })
}
