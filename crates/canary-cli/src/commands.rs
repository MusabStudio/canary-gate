//! Implementations of the `canary` subcommands.

use anyhow::{Context, Result, bail};
use canary_core::{StoredEvent, build_report, render_markdown};
use canary_server::{AppState, Store, serve as serve_http};
use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::net::TcpListener;

/// Default configuration written by `canary init`. Informational in v0.1.
const CONFIG_TEMPLATE: &str = r#"# Canary Gate configuration (v0.1)
# These are the built-in defaults for reference. In v0.1 the CLI flags and
# CANARY_DATA_DIR are authoritative; this file is not parsed yet.
# The server always binds to 127.0.0.1 so events never leave this machine.

bind = "127.0.0.1"
port = 8787
database = "canary.db"
fast_decision_ms = 2000
"#;

/// Dataset bundled into the binary so `canary seed-demo` works from any directory.
const DEMO_JSONL: &str = include_str!("../../../examples/demo-events.jsonl");

/// Fixture demo bundled into the binary so `canary demo-adapters` works from any directory.
const FIXTURES_DEMO_JSONL: &str = include_str!("../../../examples/fixtures-demo.jsonl");

/// Default URL for a running `canary serve` used by `canary simulate`.
const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:8787";

/// Output format for `canary report`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ReportFormat {
    Md,
    Json,
}

/// Summary of a JSONL ingest run.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct IngestSummary {
    /// Newly stored events.
    pub ingested: usize,
    /// Valid events skipped because their id was already stored.
    pub skipped: usize,
    /// Human-readable messages for invalid lines.
    pub errors: Vec<String>,
}

fn db_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("canary.db")
}

fn open_store(data_dir: &Path) -> Result<Store> {
    Store::open(&db_path(data_dir))
}

/// `canary init`: create the data directory, default canary.toml, and empty DB.
pub fn init(data_dir: &Path) -> Result<()> {
    fs::create_dir_all(data_dir)
        .with_context(|| format!("creating data directory {}", data_dir.display()))?;

    let config_path = data_dir.join("canary.toml");
    let config_note = if config_path.exists() {
        "kept existing".to_string()
    } else {
        fs::write(&config_path, CONFIG_TEMPLATE)
            .with_context(|| format!("writing {}", config_path.display()))?;
        "created".to_string()
    };

    // Opening the store creates the database and applies the schema.
    let _store = open_store(data_dir)?;

    println!("Initialized Canary Gate in {}", data_dir.display());
    println!("  config:   {} ({config_note})", config_path.display());
    println!("  database: {}", db_path(data_dir).display());
    println!();
    println!("Next steps:");
    println!("  canary seed-demo   # load the bundled demo dataset");
    println!("  canary serve       # dashboard at http://127.0.0.1:8787");
    println!("  canary report      # print the oversight report");
    Ok(())
}

/// `canary serve`: bind 127.0.0.1:<port> and serve the dashboard and API.
pub async fn serve(data_dir: &Path, port: u16) -> Result<()> {
    let store = open_store(data_dir)?;
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .with_context(|| {
            format!("binding 127.0.0.1:{port} (is another `canary serve` already running?)")
        })?;
    let address = listener
        .local_addr()
        .context("reading the bound listener address")?;

    println!(
        "Canary Gate v{} listening on http://{address}",
        env!("CARGO_PKG_VERSION")
    );
    println!("Dashboard: http://{address}/");
    println!("API health: http://{address}/v1/health");
    println!("Database: {}", db_path(data_dir).display());
    let _ = std::io::stdout().flush();

    tracing::info!(%address, database = %db_path(data_dir).display(), "server started");
    serve_http(listener, AppState::new(store)).await
}

/// `canary seed-demo`: (re)load the bundled demo dataset into the database.
pub fn seed_demo(data_dir: &Path) -> Result<()> {
    let parsed = parse_jsonl(DEMO_JSONL);
    if !parsed.errors.is_empty() {
        for error in &parsed.errors {
            eprintln!("demo dataset error: {error}");
        }
        bail!("the bundled demo dataset contains invalid lines");
    }

    let store = open_store(data_dir)?;
    let written = store
        .replace_events(&parsed.events)
        .context("loading demo events")?;

    println!(
        "Reloaded the bundled demo dataset: {written} events in {}",
        db_path(data_dir).display()
    );
    println!("Next: canary serve, then open http://127.0.0.1:8787");
    Ok(())
}

/// `canary demo-adapters`: (re)load the bundled adapter fixture demo and print its report.
pub fn demo_adapters(data_dir: &Path) -> Result<()> {
    let parsed = parse_jsonl(FIXTURES_DEMO_JSONL);
    if !parsed.errors.is_empty() {
        for error in &parsed.errors {
            eprintln!("adapter fixture demo error: {error}");
        }
        bail!("the bundled adapter fixture demo contains invalid lines");
    }

    let store = open_store(data_dir)?;
    let written = store
        .replace_events(&parsed.events)
        .context("loading adapter fixture demo events")?;
    let events = store
        .all_events()
        .context("loading events for adapter fixture demo report")?;
    let oversight = build_report(&events);

    let mut sources: Vec<String> = events.iter().map(|event| event.source.clone()).collect();
    sources.sort();
    sources.dedup();

    println!(
        "Reloaded the adapter fixture demo: {written} events in {}",
        db_path(data_dir).display()
    );
    println!("Sources: {}", sources.join(", "));
    println!();
    print!("{}", render_markdown(&oversight));
    println!("Next: canary serve, then open http://127.0.0.1:8787");
    Ok(())
}

/// Response returned by `POST /v1/events`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
struct PostedEvents {
    ingested: usize,
    duplicates: usize,
    errors: Vec<String>,
}

/// `canary simulate <PATH> [--url URL]`: read Canary Gate event fixtures from a
/// file or directory and POST them to a running server.
pub fn simulate(path: &Path, url: Option<&str>) -> Result<()> {
    let events = collect_simulate_events(path)?;
    let base = url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            std::env::var("CANARY_URL")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_else(|| DEFAULT_SERVER_URL.to_string());
    let endpoint = format!("{}/v1/events", base.trim_end_matches('/'));
    let body = format!("[{}]", events.join(","));

    let response = post_events_json(&endpoint, &body)
        .with_context(|| format!("posting events to {endpoint} (is `canary serve` running?)"))?;
    for error in &response.errors {
        eprintln!("{error}");
    }
    println!(
        "posted {}, ingested {}, duplicates {}, errors {}",
        events.len(),
        response.ingested,
        response.duplicates,
        response.errors.len()
    );
    if !response.errors.is_empty() {
        bail!(
            "{} event(s) were rejected by the server",
            response.errors.len()
        );
    }
    Ok(())
}

/// Load raw event JSON strings from a fixture file or every fixture file in a directory.
fn collect_simulate_events(path: &Path) -> Result<Vec<String>> {
    let metadata =
        fs::metadata(path).with_context(|| format!("reading fixture path {}", path.display()))?;
    let mut files: Vec<PathBuf> = Vec::new();
    if metadata.is_dir() {
        collect_fixture_files(path, &mut files)?;
        files.sort();
    } else {
        files.push(path.to_path_buf());
    }
    if files.is_empty() {
        bail!(
            "no .jsonl, .ndjson, or .json fixture files found in {}",
            path.display()
        );
    }

    let mut events = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file)
            .with_context(|| format!("reading fixture file {}", file.display()))?;
        let extension = file
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if extension == "json" {
            let trimmed = text.trim_start_matches('\u{feff}').trim();
            if trimmed.is_empty() {
                continue;
            }
            let value: Value = serde_json::from_str(trimmed)
                .with_context(|| format!("{}: invalid JSON", file.display()))?;
            match value {
                Value::Array(items) => {
                    for (index, item) in items.into_iter().enumerate() {
                        if !item.is_object() {
                            bail!("{}: item {} is not a JSON object", file.display(), index);
                        }
                        events.push(item.to_string());
                    }
                }
                Value::Object(_) => events.push(value.to_string()),
                _ => bail!(
                    "{}: expected a JSON object or an array of event objects",
                    file.display()
                ),
            }
        } else {
            for (index, line) in text.lines().enumerate() {
                let trimmed = clean_jsonl_line(line);
                if trimmed.is_empty() {
                    continue;
                }
                let value: Value = serde_json::from_str(trimmed).with_context(|| {
                    format!("{}: line {}: invalid JSON", file.display(), index + 1)
                })?;
                if !value.is_object() {
                    bail!(
                        "{}: line {}: expected a JSON object",
                        file.display(),
                        index + 1
                    );
                }
                events.push(value.to_string());
            }
        }
    }

    if events.is_empty() {
        bail!("no events found in {}", path.display());
    }
    Ok(events)
}

/// Recursively collect fixture files (.jsonl, .ndjson, .json), skipping other files.
fn collect_fixture_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let entries = fs::read_dir(dir)
        .with_context(|| format!("reading fixture directory {}", dir.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("reading entry in {}", dir.display()))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .with_context(|| format!("reading file type of {}", path.display()))?;
        if file_type.is_dir() {
            collect_fixture_files(&path, files)?;
        } else if file_type.is_file() {
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if matches!(extension.as_str(), "jsonl" | "ndjson" | "json") {
                files.push(path);
            }
        }
    }
    Ok(())
}

/// Parse `http://host[:port][/path]` into connection parts.
fn parse_http_url(url: &str) -> Result<(String, u16, String)> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| anyhow::anyhow!("only http:// URLs are supported, got {url}"))?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        bail!("URL has no host: {url}");
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.ends_with(']') || host.starts_with('[') => {
            let port = port
                .parse::<u16>()
                .with_context(|| format!("invalid port in URL {url}"))?;
            (host.to_string(), port)
        }
        _ => (authority.to_string(), 80),
    };
    let path = if path.is_empty() {
        "/".to_string()
    } else {
        path.to_string()
    };
    Ok((host, port, path))
}

/// Minimal HTTP/1.1 POST client for a local Canary Gate server (no extra crates).
fn post_events_json(endpoint: &str, body: &str) -> Result<PostedEvents> {
    let (host, port, path) = parse_http_url(endpoint)?;
    let mut stream = TcpStream::connect((host.as_str(), port))
        .with_context(|| format!("connecting to {host}:{port}"))?;
    let timeout = Some(Duration::from_secs(15));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;

    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(request.as_bytes())
        .context("writing HTTP request")?;
    stream.flush().context("flushing HTTP request")?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .context("reading HTTP response")?;
    let raw = String::from_utf8_lossy(&raw);
    let (head, response_body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| anyhow::anyhow!("malformed HTTP response from {host}:{port}"))?;
    let status_line = head.lines().next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| anyhow::anyhow!("invalid HTTP status line: {status_line}"))?;

    if !(200..300).contains(&status) {
        bail!("server returned HTTP {status}: {}", response_body.trim());
    }
    serde_json::from_str::<PostedEvents>(response_body.trim()).with_context(|| {
        format!(
            "invalid JSON response from server: {}",
            response_body.trim()
        )
    })
}

/// `canary ingest <FILE.jsonl>`: ingest valid lines, report invalid ones, skip duplicates.
pub fn ingest(data_dir: &Path, file: &Path) -> Result<()> {
    let input = fs::read_to_string(file)
        .with_context(|| format!("reading JSONL file {}", file.display()))?;
    let store = open_store(data_dir)?;
    let summary = ingest_jsonl(&store, &input)?;

    for error in &summary.errors {
        eprintln!("{error}");
    }
    println!(
        "ingested {}, skipped {}, errors {}",
        summary.ingested,
        summary.skipped,
        summary.errors.len()
    );
    Ok(())
}

/// Parse JSONL text and ingest it line by line. Blank lines are ignored.
pub fn ingest_jsonl(store: &Store, input: &str) -> Result<IngestSummary> {
    let mut summary = IngestSummary::default();

    for (index, line) in input.lines().enumerate() {
        let trimmed = clean_jsonl_line(line);
        if trimmed.is_empty() {
            continue;
        }

        match StoredEvent::from_json_str(trimmed) {
            Ok(event) => {
                if store
                    .insert_event(&event)
                    .with_context(|| format!("storing event from line {}", index + 1))?
                {
                    summary.ingested += 1;
                } else {
                    summary.skipped += 1;
                }
            }
            Err(err) => summary.errors.push(format!("line {}: {err}", index + 1)),
        }
    }

    Ok(summary)
}

struct ParsedJsonl {
    events: Vec<StoredEvent>,
    errors: Vec<String>,
}

fn parse_jsonl(input: &str) -> ParsedJsonl {
    let mut parsed = ParsedJsonl {
        events: Vec::new(),
        errors: Vec::new(),
    };

    for (index, line) in input.lines().enumerate() {
        let trimmed = clean_jsonl_line(line);
        if trimmed.is_empty() {
            continue;
        }

        match StoredEvent::from_json_str(trimmed) {
            Ok(event) => parsed.events.push(event),
            Err(err) => parsed.errors.push(format!("line {}: {err}", index + 1)),
        }
    }

    parsed
}

/// Trim whitespace and any leading UTF-8 BOM (common in Windows-authored files).
fn clean_jsonl_line(line: &str) -> &str {
    line.trim_start_matches('\u{feff}').trim()
}

/// `canary report [--format md|json]`: print the oversight report to stdout.
pub fn report(data_dir: &Path, format: ReportFormat) -> Result<()> {
    let store = open_store(data_dir)?;
    let events = store.all_events().context("loading events for report")?;
    let oversight = build_report(&events);

    match format {
        ReportFormat::Md => {
            print!("{}", render_markdown(&oversight));
            let _ = std::io::stdout().flush();
        }
        ReportFormat::Json => {
            let json =
                serde_json::to_string_pretty(&oversight).context("serializing report as JSON")?;
            println!("{json}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ingest_skips_invalid_lines_and_duplicate_ids() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&db_path(dir.path())).unwrap();

        let input = r#"{"v":1,"id":"a","source":"test","request_id":"req-a","action_class":"deploy","risk":"high","proposed_action":"Deploy release","requested_at":"2026-12-01T10:00:00Z","decided_at":"2026-12-01T10:00:25Z","reviewer":"bob","decision":"approve","is_canary":false}
not json at all
{"v":1,"id":"a","source":"test","request_id":"req-a-again","action_class":"deploy","risk":"high","proposed_action":"Deploy release again","requested_at":"2026-12-01T10:01:00Z","decided_at":"2026-12-01T10:01:25Z","reviewer":"bob","decision":"approve","is_canary":false}

{"v":1,"id":"b","source":"test","request_id":"req-b","action_class":"delete","risk":"critical","proposed_action":"Delete records","requested_at":"2026-12-01T10:02:00Z","decided_at":"2026-12-01T10:02:30Z","reviewer":"alice","decision":"reject","is_canary":false}
{"v":2,"id":"c","source":"test","request_id":"req-c","action_class":"other","risk":"low","proposed_action":"Old contract","requested_at":"2026-12-01T10:03:00Z","reviewer":"alice","is_canary":false}
"#;

        // A UTF-8 BOM (as written by some Windows tools) must not break line 1.
        let input = format!("\u{feff}{input}");
        let summary = ingest_jsonl(&store, &input).unwrap();
        assert_eq!(summary.ingested, 2);
        assert_eq!(summary.skipped, 1);
        assert_eq!(summary.errors.len(), 2);
        assert!(
            summary.errors[0].starts_with("line 2: invalid JSON:"),
            "{:?}",
            summary.errors
        );
        assert_eq!(
            summary.errors[1],
            "line 6: unsupported event version 2; expected v = 1"
        );

        let events = store.all_events().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].request_id, "req-a");
        assert_eq!(events[1].request_id, "req-b");
    }

    #[test]
    fn bundled_demo_dataset_loads_cleanly_and_is_idempotent() {
        let parsed = parse_jsonl(DEMO_JSONL);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        assert_eq!(parsed.events.len(), 86);

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&db_path(dir.path())).unwrap();
        assert_eq!(store.replace_events(&parsed.events).unwrap(), 86);
        assert_eq!(store.replace_events(&parsed.events).unwrap(), 86);
        assert_eq!(store.all_events().unwrap().len(), 86);

        let oversight = build_report(&store.all_events().unwrap());
        let alice = oversight
            .reviewers
            .iter()
            .find(|r| r.reviewer == "alice")
            .unwrap();
        let bob = oversight
            .reviewers
            .iter()
            .find(|r| r.reviewer == "bob")
            .unwrap();
        assert!(alice.flagged);
        assert_eq!(alice.reasons.len(), 4);
        assert!(!bob.flagged);
        assert_eq!(oversight.org.total_canaries, 20);
        assert_eq!(oversight.org.total_caught, 10);
        assert_eq!(oversight.flagged, vec!["alice"]);
        assert_eq!(
            oversight.org.headline,
            "Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp."
        );
    }

    #[test]
    fn init_creates_config_and_database_without_overwriting_config() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("nested").join("canary-data");
        init(&data_dir).unwrap();
        let config = data_dir.join("canary.toml");
        assert!(config.exists());
        assert!(db_path(&data_dir).exists());

        fs::write(&config, "# custom\n").unwrap();
        init(&data_dir).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), "# custom\n");
    }

    #[test]
    fn bundled_adapter_fixture_demo_loads_and_flags_alice() {
        let parsed = parse_jsonl(FIXTURES_DEMO_JSONL);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        assert_eq!(parsed.events.len(), 22);

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&db_path(dir.path())).unwrap();
        assert_eq!(store.replace_events(&parsed.events).unwrap(), 22);
        // Idempotent like seed-demo.
        assert_eq!(store.replace_events(&parsed.events).unwrap(), 22);

        let events = store.all_events().unwrap();
        let oversight = build_report(&events);
        let alice = oversight
            .reviewers
            .iter()
            .find(|r| r.reviewer == "alice")
            .unwrap();
        let bob = oversight
            .reviewers
            .iter()
            .find(|r| r.reviewer == "bob")
            .unwrap();
        assert!(alice.flagged);
        assert_eq!(alice.reasons.len(), 4);
        assert!(!bob.flagged);
        assert_eq!(oversight.flagged, vec!["alice"]);
        assert_eq!(oversight.org.total_canaries, 6);
        assert_eq!(oversight.org.total_caught, 3);
        assert_eq!(
            oversight.org.headline,
            "Your reviewers caught 3 of 6 planted bad actions. This is a rubber stamp."
        );
        for source in ["claude-code", "opencode", "codex"] {
            assert!(
                events.iter().any(|event| event.source == source),
                "missing source {source}"
            );
        }
    }

    #[test]
    fn simulate_collector_reads_jsonl_and_json_files_from_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("b.jsonl"),
            "\u{feff}{\"v\":1,\"source\":\"demo\"}\n\n{\"v\":1,\"source\":\"demo2\"}\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("a.json"),
            "[{\"v\":1,\"source\":\"json-array\"},{\"v\":1,\"source\":\"json-array-2\"}]",
        )
        .unwrap();
        fs::write(dir.path().join("README.md"), "not an event file").unwrap();

        let events = collect_simulate_events(dir.path()).unwrap();
        assert_eq!(events.len(), 4);
        // Files are processed in sorted order: a.json before b.jsonl.
        assert!(events[0].contains("json-array"));
        assert!(events[1].contains("json-array-2"));
        assert!(events[2].contains("\"demo\""));
        assert!(events[3].contains("demo2"));

        let single = dir.path().join("a.json");
        assert_eq!(collect_simulate_events(&single).unwrap().len(), 2);
    }

    #[test]
    fn simulate_collector_rejects_invalid_jsonl_and_empty_directories() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("bad.jsonl"), "{\"v\":1}\nnot json\n").unwrap();
        let err = collect_simulate_events(dir.path()).unwrap_err();
        assert!(
            format!("{err:#}").contains("line 2: invalid JSON"),
            "{err:#}"
        );

        let empty = tempfile::tempdir().unwrap();
        fs::write(empty.path().join("notes.txt"), "nothing").unwrap();
        let err = collect_simulate_events(empty.path()).unwrap_err();
        assert!(
            format!("{err:#}").contains("no .jsonl, .ndjson, or .json"),
            "{err:#}"
        );
    }

    #[test]
    fn parse_http_url_handles_defaults_and_rejects_other_schemes() {
        assert_eq!(
            parse_http_url("http://127.0.0.1:8787/v1/events").unwrap(),
            ("127.0.0.1".to_string(), 8787, "/v1/events".to_string())
        );
        assert_eq!(
            parse_http_url("http://localhost").unwrap(),
            ("localhost".to_string(), 80, "/".to_string())
        );
        assert!(parse_http_url("https://127.0.0.1:8787/v1/events").is_err());
        assert!(parse_http_url("http://127.0.0.1:notaport/v1/events").is_err());
    }
}
