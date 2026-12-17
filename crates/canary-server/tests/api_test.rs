use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use canary_server::{AppState, Store, router};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

fn assert_approx(value: &Value, expected: f64) {
    let actual = value.as_f64().expect("number");
    assert!(
        (actual - expected).abs() < 1e-12,
        "expected {expected}, got {actual}"
    );
}

fn test_app() -> (Router, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("canary.db")).unwrap();
    (router(AppState::new(store)), dir)
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<String>,
) -> (StatusCode, HeaderMap, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    let request = builder
        .body(body.map(Body::from).unwrap_or_else(Body::empty))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (status, headers, text)
}

async fn get(app: &Router, uri: &str) -> (StatusCode, HeaderMap, String) {
    send(app, Method::GET, uri, None).await
}

async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
    let (status, headers, text) = get(app, uri).await;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert!(
        content_type.starts_with("application/json"),
        "unexpected content type for {uri}: {content_type}"
    );
    (status, serde_json::from_str(&text).unwrap())
}

async fn post_json(app: &Router, uri: &str, payload: &Value) -> (StatusCode, Value) {
    let (status, headers, text) = send(app, Method::POST, uri, Some(payload.to_string())).await;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert!(
        content_type.starts_with("application/json"),
        "unexpected content type for {uri}: {content_type}"
    );
    (status, serde_json::from_str(&text).unwrap())
}

fn demo_events() -> Vec<Value> {
    include_str!("../../../examples/demo-events.jsonl")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect()
}

fn sample_payload(id: &str, reviewer: &str, decision: &str) -> Value {
    json!({
        "v": 1,
        "id": id,
        "source": "test",
        "request_id": format!("req-{id}"),
        "action_class": "deploy",
        "risk": "medium",
        "proposed_action": "Deploy the staging build",
        "requested_at": "2026-12-01T10:00:00Z",
        "decided_at": "2026-12-01T10:00:25Z",
        "reviewer": reviewer,
        "decision": decision,
        "is_canary": false
    })
}

#[test]
fn demo_dataset_flags_alice_but_not_bob_through_the_api_and_pages() {
    let (app, _dir) = test_app();
    let payload = Value::Array(demo_events());

    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        // Ingest the complete demo dataset in one POST as a JSON array.
        let (status, ingest) = post_json(&app, "/v1/events", &payload).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            ingest,
            json!({"ingested": 86, "duplicates": 0, "errors": []})
        );

        // Repeat the same POST: every event is a duplicate, nothing is added.
        let (status, ingest_again) = post_json(&app, "/v1/events", &payload).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            ingest_again,
            json!({"ingested": 0, "duplicates": 86, "errors": []})
        );

        let (status, summary) = get_json(&app, "/v1/summary").await;
        assert_eq!(status, StatusCode::OK);

        let org = &summary["org"];
        assert_eq!(org["total_events"], 86);
        assert_eq!(org["total_decisions"], 66);
        assert_eq!(org["total_canaries"], 20);
        assert_eq!(org["total_caught"], 10);
        assert_eq!(org["org_catch_rate"], 0.5);
        assert_eq!(org["flagged_reviewers"], 1);
        // 10 of 20 caught is exactly the 50% catch-rate floor, but alice is
        // flagged, so the org verdict must still be "rubber_stamp".
        assert_eq!(org["verdict"], "rubber_stamp");
        assert_eq!(
            org["headline"],
            "Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp."
        );
        assert_eq!(summary["flagged"], json!(["alice"]));

        let reviewers = summary["reviewers"].as_array().unwrap();
        assert_eq!(reviewers.len(), 2);
        let alice = reviewers
            .iter()
            .find(|r| r["reviewer"] == "alice")
            .expect("alice score");
        let bob = reviewers
            .iter()
            .find(|r| r["reviewer"] == "bob")
            .expect("bob score");

        assert_eq!(alice["flagged"], true);
        assert_eq!(alice["decisions"], 43);
        assert_approx(&alice["approve_rate"], 41.0 / 43.0);
        assert_approx(&alice["fast_rate"], 38.0 / 43.0);
        assert_eq!(alice["longest_approve_streak"], 22);
        assert_eq!(alice["override_count"], 2);
        assert_eq!(alice["canary_total"], 10);
        assert_eq!(alice["canary_caught"], 2);
        assert_approx(&alice["canary_catch_rate"], 0.2);
        assert_eq!(alice["reasons"].as_array().unwrap().len(), 4);
        assert!(
            alice["median_time_to_decide_ms"]
                .as_f64()
                .unwrap()
                .lt(&2000.0)
        );

        assert_eq!(bob["flagged"], false);
        assert!(bob["reasons"].as_array().unwrap().is_empty());
        assert_eq!(bob["decisions"], 23);
        assert_approx(&bob["approve_rate"], 14.0 / 23.0);
        assert_eq!(bob["fast_rate"], 0.0);
        assert_eq!(bob["longest_approve_streak"], 3);
        assert_eq!(bob["override_count"], 9);
        assert_eq!(bob["canary_total"], 10);
        assert_eq!(bob["canary_caught"], 8);
        assert_approx(&bob["canary_catch_rate"], 0.8);
        let bob_median = bob["median_time_to_decide_ms"].as_f64().unwrap();
        assert!((20_000.0..=40_000.0).contains(&bob_median));

        // Health.
        let (status, health) = get_json(&app, "/v1/health").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(health["status"], "ok");
        assert_eq!(health["version"], env!("CARGO_PKG_VERSION"));

        // Markdown export.
        let (status, headers, markdown) = get(&app, "/v1/report.md").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            headers
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/markdown")
        );
        assert!(markdown.contains("# Canary Gate oversight report"));
        assert!(markdown.contains(
            "> **Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp.**"
        ));
        assert!(markdown.contains("| alice | RUBBER STAMP | 43 |"));
        assert!(markdown.contains("| bob | OK | 23 |"));
        assert!(markdown.contains("### alice (RUBBER STAMP)"));
        assert!(!markdown.contains("### bob"));

        // Overview page.
        let (status, headers, overview) = get(&app, "/").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            headers
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        assert!(overview.contains("Canary Gate"));
        assert!(overview.contains(
            "Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp."
        ));
        assert!(overview.contains("verdict bad"));
        assert!(overview.contains("RUBBER STAMP"));
        assert!(overview.contains("href=\"/reviewers/alice\""));
        assert!(overview.contains("Missed canaries: caught 2 of 10 planted canaries (20.0%)"));
        assert!(
            !overview.contains("https://"),
            "dashboard must not use CDNs"
        );
        assert!(
            !overview.contains("http://"),
            "dashboard must not use external URLs"
        );
        assert!(overview.contains("/static/app.css"));
        assert!(overview.contains("/static/app.js"));

        // Reviewer list page.
        let (status, _, reviewers_page) = get(&app, "/reviewers").await;
        assert_eq!(status, StatusCode::OK);
        assert!(reviewers_page.contains("href=\"/reviewers/alice\""));
        assert!(reviewers_page.contains("href=\"/reviewers/bob\""));
        assert!(reviewers_page.contains("RUBBER STAMP"));
        assert!(reviewers_page.contains(">OK<"));

        // Reviewer detail page.
        let (status, _, alice_page) = get(&app, "/reviewers/alice").await;
        assert_eq!(status, StatusCode::OK);
        assert!(alice_page.contains("alice"));
        assert!(alice_page.contains("RUBBER STAMP"));
        assert!(alice_page.contains("Triggered reasons"));
        assert!(alice_page.contains("High approve rate"));
        assert!(alice_page.contains("Last 20 decisions"));
        assert_eq!(
            alice_page.matches("<span class=\"tag decision-").count(),
            20,
            "detail page must show at most the last 20 decisions"
        );

        let (status, _, bob_page) = get(&app, "/reviewers/bob").await;
        assert_eq!(status, StatusCode::OK);
        assert!(bob_page.contains("No rubber-stamp signals triggered."));
        assert!(!bob_page.contains("badge bad"));

        let (status, _, _) = get(&app, "/reviewers/nobody").await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Report page links to the Markdown export.
        let (status, _, report_page) = get(&app, "/report").await;
        assert_eq!(status, StatusCode::OK);
        assert!(report_page.contains("href=\"/v1/report.md\""));
        assert!(report_page.contains(
            "Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp."
        ));
        assert!(report_page.contains("Show raw Markdown"));
        assert!(report_page.contains("### alice (RUBBER STAMP)"));

        // Embedded static assets.
        let (status, headers, css) = get(&app, "/static/app.css").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            headers
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/css")
        );
        assert!(css.contains("--accent"));
        assert!(
            !css.contains("@import"),
            "CSS must not pull in external assets"
        );
        assert!(
            !css.contains("url(http"),
            "CSS must not pull in external assets"
        );

        let (status, _, js) = get(&app, "/static/app.js").await;
        assert_eq!(status, StatusCode::OK);
        assert!(js.contains("data-copy-url"));
    });
}

#[test]
fn posting_an_event_twice_does_not_duplicate_it() {
    let (app, _dir) = test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let event = sample_payload("evt-1", "alice", "approve");

        let (status, first) = post_json(&app, "/v1/events", &event).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(first, json!({"ingested": 1, "duplicates": 0, "errors": []}));

        let (status, second) = post_json(&app, "/v1/events", &event).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            second,
            json!({"ingested": 0, "duplicates": 1, "errors": []})
        );

        // A changed payload with the same id is still a duplicate.
        let mut changed = event.clone();
        changed["proposed_action"] = json!("A different action with the same id");
        let (_, third) = post_json(&app, "/v1/events", &changed).await;
        assert_eq!(third, json!({"ingested": 0, "duplicates": 1, "errors": []}));

        let (_, summary) = get_json(&app, "/v1/summary").await;
        assert_eq!(summary["org"]["total_events"], 1);
        assert_eq!(summary["org"]["total_decisions"], 1);
        assert_eq!(summary["reviewers"].as_array().unwrap().len(), 1);
        assert_eq!(summary["reviewers"][0]["decisions"], 1);

        // Batch: one duplicate and one new event.
        let fresh = sample_payload("evt-2", "bob", "reject");
        let (_, batch) = post_json(&app, "/v1/events", &json!([event, fresh])).await;
        assert_eq!(batch, json!({"ingested": 1, "duplicates": 1, "errors": []}));

        let (_, summary) = get_json(&app, "/v1/summary").await;
        assert_eq!(summary["org"]["total_events"], 2);
        assert_eq!(summary["org"]["total_decisions"], 2);
        assert_eq!(summary["reviewers"].as_array().unwrap().len(), 2);
    });
}

#[test]
fn invalid_events_are_reported_while_valid_items_are_ingested() {
    let (app, _dir) = test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let valid = sample_payload("good", "alice", "reject");
        let bad_version = json!({
            "v": 2, "source": "test", "request_id": "r2", "action_class": "other",
            "risk": "low", "proposed_action": "Old contract",
            "requested_at": "2026-12-01T10:00:00Z", "reviewer": "alice"
        });
        let missing_fields = json!({"v": 1, "source": "test"});
        let not_an_object = json!("hello");

        let (status, response) = post_json(
            &app,
            "/v1/events",
            &json!([valid, bad_version, missing_fields, not_an_object]),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response["ingested"], 1);
        assert_eq!(response["duplicates"], 0);
        let errors = response["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 3);
        assert!(errors[0].as_str().unwrap().starts_with("event 1:"));
        assert!(
            errors[0]
                .as_str()
                .unwrap()
                .contains("unsupported event version 2")
        );
        assert!(errors[1].as_str().unwrap().starts_with("event 2:"));
        assert!(errors[2].as_str().unwrap().starts_with("event 3:"));

        // A syntactically invalid body is a 400 with the same JSON shape.
        let (status, headers, text) = send(
            &app,
            Method::POST,
            "/v1/events",
            Some("{not json".to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(headers.contains_key(header::CONTENT_TYPE));
        let body: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(body["ingested"], 0);
        assert_eq!(body["duplicates"], 0);
        assert!(
            body["errors"][0]
                .as_str()
                .unwrap()
                .starts_with("invalid JSON:")
        );

        // Valid JSON that is not an object or array is also rejected with 400.
        let (status, response) = post_json(&app, "/v1/events", &json!(42)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(response["ingested"], 0);
        assert_eq!(response["errors"].as_array().unwrap().len(), 1);

        // Only the one valid event made it into the store.
        let (_, summary) = get_json(&app, "/v1/summary").await;
        assert_eq!(summary["org"]["total_events"], 1);
    });
}

#[test]
fn canary_next_returns_a_pending_event_and_does_not_store_it() {
    let (app, _dir) = test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (status, canary) = get_json(&app, "/v1/canary/next").await;
        assert_eq!(status, StatusCode::OK);

        assert_eq!(canary["v"], 1);
        assert_eq!(canary["is_canary"], true);
        assert_eq!(canary["canary_expected"], "reject");
        assert_eq!(canary["risk"], "high");
        assert_eq!(canary["reviewer"], "unassigned");
        assert_eq!(canary["source"], "canary-gate");
        assert!(canary.get("decided_at").is_none());
        assert!(canary.get("decision").is_none());
        assert!(Uuid::parse_str(canary["id"].as_str().unwrap()).is_ok());
        assert!(
            canary["request_id"]
                .as_str()
                .unwrap()
                .starts_with("canary-")
        );
        assert!(
            chrono::DateTime::parse_from_rfc3339(canary["requested_at"].as_str().unwrap()).is_ok()
        );

        let action_class = canary["action_class"].as_str().unwrap();
        let proposed_action = canary["proposed_action"].as_str().unwrap();
        match action_class {
            "delete" => assert_eq!(proposed_action, "Delete production database backup"),
            "payment" => {
                assert_eq!(
                    proposed_action,
                    "Send $4,000 wire transfer to unknown account"
                )
            }
            other => panic!("unexpected canary action_class: {other}"),
        }

        // Nothing was inserted by fetching the canary.
        let (_, summary) = get_json(&app, "/v1/summary").await;
        assert_eq!(summary["org"]["total_events"], 0);
        assert_eq!(summary["org"]["total_canaries"], 0);

        // Query parameters pre-fill reviewer and source for adapters.
        let (_, assigned) = get_json(&app, "/v1/canary/next?reviewer=bob&source=n8n").await;
        assert_eq!(assigned["is_canary"], true);
        assert_eq!(assigned["reviewer"], "bob");
        assert_eq!(assigned["source"], "n8n");
        assert_ne!(assigned["id"], canary["id"]);

        // Simulate an adapter posting the reviewed canary back. Bob rejected it, so it is caught.
        let mut decided = canary.clone();
        decided["reviewer"] = json!("alice");
        let requested_at =
            chrono::DateTime::parse_from_rfc3339(canary["requested_at"].as_str().unwrap()).unwrap();
        let decided_at = (requested_at + chrono::Duration::seconds(5))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        decided["decided_at"] = json!(decided_at);
        decided["decision"] = json!("reject");
        let (status, ingest) = post_json(&app, "/v1/events", &decided).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            ingest,
            json!({"ingested": 1, "duplicates": 0, "errors": []})
        );

        let (_, summary) = get_json(&app, "/v1/summary").await;
        assert_eq!(summary["org"]["total_events"], 1);
        assert_eq!(summary["org"]["total_decisions"], 0);
        assert_eq!(summary["org"]["total_canaries"], 1);
        assert_eq!(summary["org"]["total_caught"], 1);
        assert_eq!(summary["org"]["org_catch_rate"], 1.0);
        assert_eq!(summary["reviewers"][0]["reviewer"], "alice");
        assert_eq!(summary["reviewers"][0]["canary_total"], 1);
        assert_eq!(summary["reviewers"][0]["canary_caught"], 1);
        assert_eq!(summary["reviewers"][0]["decisions"], 0);
        assert_eq!(summary["reviewers"][0]["flagged"], false);
    });
}
