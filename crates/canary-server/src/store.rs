//! SQLite persistence for Canary Gate.

use anyhow::{Context, Result, anyhow, bail};
use canary_core::{CanaryExpected, Decision, Risk, StoredEvent, parse_timestamp};
use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

const EVENT_COLUMNS: &str = "id, source, request_id, action_class, risk, proposed_action, \
     requested_at, decided_at, reviewer, decision, is_canary, canary_expected, metadata";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    id TEXT PRIMARY KEY,
    source TEXT,
    request_id TEXT,
    action_class TEXT,
    risk TEXT,
    proposed_action TEXT,
    requested_at TEXT,
    decided_at TEXT,
    reviewer TEXT,
    decision TEXT,
    is_canary INTEGER,
    canary_expected TEXT,
    metadata TEXT,
    ingested_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_events_reviewer ON events(reviewer);
CREATE INDEX IF NOT EXISTS idx_events_is_canary ON events(is_canary);
CREATE INDEX IF NOT EXISTS idx_events_decided_at ON events(decided_at);
";

/// Cloneable handle to the local SQLite event store.
#[derive(Clone)]
pub struct Store {
    inner: Arc<Mutex<Connection>>,
}

impl Store {
    /// Open (or create) the SQLite database at `path`, creating parent directories.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("creating data directory {}", parent.display()))?;
        }

        let conn = Connection::open(path)
            .with_context(|| format!("opening database {}", path.display()))?;
        Self::from_connection(conn)
    }

    /// Open a fresh in-memory database (useful for tests).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().context("opening in-memory database")?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .context("setting SQLite busy timeout")?;
        conn.execute_batch(SCHEMA)
            .context("initializing database schema")?;
        Ok(Self {
            inner: Arc::new(Mutex::new(conn)),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>> {
        self.inner
            .lock()
            .map_err(|_| anyhow!("database lock was poisoned"))
    }

    /// Insert one event. Returns `Ok(true)` when inserted and `Ok(false)` when
    /// an event with the same id already exists (the first write wins).
    pub fn insert_event(&self, event: &StoredEvent) -> Result<bool> {
        let conn = self.lock()?;
        let ingested_at = now_rfc3339();
        insert_row(&conn, event, &ingested_at, "INSERT OR IGNORE")
    }

    /// Insert each event in a single transaction and return how many rows were
    /// newly written. Existing rows with the same id are skipped.
    pub fn insert_events(&self, events: &[StoredEvent]) -> Result<usize> {
        let mut conn = self.lock()?;
        let tx = conn.transaction().context("starting insert transaction")?;
        let ingested_at = now_rfc3339();
        let mut inserted = 0;
        for event in events {
            if insert_row(&tx, event, &ingested_at, "INSERT OR IGNORE")? {
                inserted += 1;
            }
        }
        tx.commit().context("committing insert transaction")?;
        Ok(inserted)
    }

    /// Replace the rows whose ids appear in `events` (used by `seed-demo`).
    /// Rows with other ids are left untouched. Returns the number of rows written.
    pub fn replace_events(&self, events: &[StoredEvent]) -> Result<usize> {
        let mut conn = self.lock()?;
        let tx = conn.transaction().context("starting replace transaction")?;
        let ingested_at = now_rfc3339();
        let mut written = 0;
        {
            let mut delete = tx
                .prepare("DELETE FROM events WHERE id = ?1")
                .context("preparing delete statement")?;
            for event in events {
                delete
                    .execute(params![event.id])
                    .context("deleting existing demo event")?;
                if insert_row(&tx, event, &ingested_at, "INSERT OR IGNORE")? {
                    written += 1;
                }
            }
        }
        tx.commit().context("committing replace transaction")?;
        Ok(written)
    }

    /// Return every stored event ordered by request time, then id.
    pub fn all_events(&self) -> Result<Vec<StoredEvent>> {
        let conn = self.lock()?;
        let sql = format!("SELECT {EVENT_COLUMNS} FROM events ORDER BY requested_at ASC, id ASC");
        let mut statement = conn.prepare(&sql).context("preparing event query")?;
        let rows = statement
            .query_map([], row_to_raw)
            .context("querying events")?;
        collect_rows(rows)
    }

    /// Return all events for one reviewer ordered by request time, then id.
    pub fn events_for_reviewer(&self, reviewer: &str) -> Result<Vec<StoredEvent>> {
        let conn = self.lock()?;
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM events WHERE reviewer = ?1 ORDER BY requested_at ASC, id ASC"
        );
        let mut statement = conn
            .prepare(&sql)
            .context("preparing reviewer event query")?;
        let rows = statement
            .query_map(params![reviewer], row_to_raw)
            .context("querying reviewer events")?;
        collect_rows(rows)
    }

    /// Return whether a reviewer has at least one stored event.
    pub fn reviewer_exists(&self, reviewer: &str) -> Result<bool> {
        let conn = self.lock()?;
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM events WHERE reviewer = ?1 LIMIT 1",
                params![reviewer],
                |row| row.get(0),
            )
            .optional()
            .context("checking reviewer existence")?;
        Ok(found.is_some())
    }
}

fn insert_row(
    conn: &Connection,
    event: &StoredEvent,
    ingested_at: &str,
    verb: &str,
) -> Result<bool> {
    let metadata = event
        .metadata
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .context("serializing event metadata")?;
    let sql = format!(
        "{verb} INTO events (id, source, request_id, action_class, risk, proposed_action, \
         requested_at, decided_at, reviewer, decision, is_canary, canary_expected, metadata, ingested_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)"
    );
    let changed = conn
        .execute(
            &sql,
            params![
                event.id,
                event.source,
                event.request_id,
                event.action_class,
                event.risk.as_str(),
                event.proposed_action,
                event.requested_at_rfc3339(),
                event.decided_at_rfc3339(),
                event.reviewer,
                event.decision.map(Decision::as_str),
                i64::from(event.is_canary),
                event.canary_expected.map(CanaryExpected::as_str),
                metadata,
                ingested_at,
            ],
        )
        .with_context(|| format!("storing event {}", event.id))?;
    Ok(changed == 1)
}

struct RawEventRow {
    id: String,
    source: String,
    request_id: String,
    action_class: String,
    risk: String,
    proposed_action: String,
    requested_at: String,
    decided_at: Option<String>,
    reviewer: String,
    decision: Option<String>,
    is_canary: i64,
    canary_expected: Option<String>,
    metadata: Option<String>,
}

fn row_to_raw(row: &Row<'_>) -> rusqlite::Result<RawEventRow> {
    Ok(RawEventRow {
        id: row.get(0)?,
        source: row.get(1)?,
        request_id: row.get(2)?,
        action_class: row.get(3)?,
        risk: row.get(4)?,
        proposed_action: row.get(5)?,
        requested_at: row.get(6)?,
        decided_at: row.get(7)?,
        reviewer: row.get(8)?,
        decision: row.get(9)?,
        is_canary: row.get(10)?,
        canary_expected: row.get(11)?,
        metadata: row.get(12)?,
    })
}

fn collect_rows(
    rows: rusqlite::MappedRows<'_, impl FnMut(&Row<'_>) -> rusqlite::Result<RawEventRow>>,
) -> Result<Vec<StoredEvent>> {
    let mut events = Vec::new();
    for row in rows {
        let raw = row.context("reading event row")?;
        events.push(raw_into_event(raw)?);
    }
    Ok(events)
}

fn raw_into_event(raw: RawEventRow) -> Result<StoredEvent> {
    let risk = Risk::parse(&raw.risk)
        .with_context(|| format!("stored event {} has an invalid risk", raw.id))?;
    let decision = raw
        .decision
        .as_deref()
        .map(Decision::parse)
        .transpose()
        .with_context(|| format!("stored event {} has an invalid decision", raw.id))?;
    let canary_expected = raw
        .canary_expected
        .as_deref()
        .map(CanaryExpected::parse)
        .transpose()
        .with_context(|| format!("stored event {} has an invalid canary_expected", raw.id))?;
    let requested_at = parse_timestamp(&raw.requested_at)
        .with_context(|| format!("stored event {} has an invalid requested_at", raw.id))?;
    let decided_at = raw
        .decided_at
        .as_deref()
        .map(parse_timestamp)
        .transpose()
        .with_context(|| format!("stored event {} has an invalid decided_at", raw.id))?;
    let metadata = raw
        .metadata
        .as_deref()
        .map(serde_json::from_str::<Value>)
        .transpose()
        .with_context(|| format!("stored event {} has invalid metadata", raw.id))?;

    if !matches!(raw.is_canary, 0 | 1) {
        bail!(
            "stored event {} has invalid is_canary value {}",
            raw.id,
            raw.is_canary
        );
    }

    Ok(StoredEvent {
        id: raw.id,
        source: raw.source,
        request_id: raw.request_id,
        action_class: raw.action_class,
        risk,
        proposed_action: raw.proposed_action,
        requested_at,
        decided_at,
        reviewer: raw.reviewer,
        decision,
        is_canary: raw.is_canary != 0,
        canary_expected,
        metadata,
    })
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_event(id: &str) -> StoredEvent {
        StoredEvent::from_json_str(&format!(
            r#"{{
                "v": 1,
                "id": "{id}",
                "source": "test",
                "request_id": "req-{id}",
                "action_class": "shell",
                "risk": "high",
                "proposed_action": "Run a command",
                "requested_at": "2026-12-01T10:00:00Z",
                "decided_at": "2026-12-01T10:00:01Z",
                "reviewer": "alice",
                "decision": "approve",
                "is_canary": false,
                "metadata": {{"ticket": 42}}
            }}"#
        ))
        .unwrap()
    }

    #[test]
    fn insert_is_idempotent_by_id() {
        let store = Store::open_in_memory().unwrap();
        let event = sample_event("one");
        assert!(store.insert_event(&event).unwrap());
        assert!(!store.insert_event(&event).unwrap());

        let mut changed = event.clone();
        changed.proposed_action = "Different payload, same id".to_string();
        assert!(!store.insert_event(&changed).unwrap());

        let stored = store.all_events().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].proposed_action, "Run a command");
        assert_eq!(stored[0].metadata.as_ref().unwrap()["ticket"], 42);
    }

    #[test]
    fn events_round_trip_through_sqlite() {
        let store = Store::open_in_memory().unwrap();
        let event = sample_event("one");
        store.insert_event(&event).unwrap();
        let stored = store.all_events().unwrap();
        assert_eq!(stored, vec![event]);
        assert!(store.reviewer_exists("alice").unwrap());
        assert!(!store.reviewer_exists("bob").unwrap());
        assert_eq!(store.events_for_reviewer("bob").unwrap().len(), 0);
    }

    #[test]
    fn replace_events_overwrites_only_matching_ids() {
        let store = Store::open_in_memory().unwrap();
        let user_event = sample_event("user");
        store.insert_event(&user_event).unwrap();

        let mut demo = sample_event("demo");
        demo.proposed_action = "Old demo text".to_string();
        store.insert_event(&demo).unwrap();

        let mut replacement = sample_event("demo");
        replacement.proposed_action = "New demo text".to_string();
        assert_eq!(store.replace_events(&[replacement.clone()]).unwrap(), 1);

        let stored = store.all_events().unwrap();
        assert_eq!(stored.len(), 2);
        assert!(stored.contains(&user_event));
        assert!(stored.contains(&replacement));
    }
}
