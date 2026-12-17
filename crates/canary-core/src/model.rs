//! Event JSON contract (v1) and the normalized in-memory event model.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use thiserror::Error;
use uuid::Uuid;

/// The only event contract version understood by this release.
pub const EVENT_VERSION: u32 = 1;

/// Errors produced while reading, validating, or normalizing an event.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum ModelError {
    #[error("unsupported event version {0}; expected v = 1")]
    UnsupportedVersion(u32),
    #[error("missing or empty required field `{0}`")]
    MissingField(&'static str),
    #[error("field `{field}` has invalid value {value:?}; expected one of: {expected}")]
    InvalidEnum {
        field: &'static str,
        value: String,
        expected: &'static str,
    },
    #[error("field `{field}` must be a JSON object")]
    ExpectedObject { field: &'static str },
    #[error("`decided_at` is set but `decision` is missing")]
    MissingDecision,
    #[error("`decided_at` ({decided_at}) is earlier than `requested_at` ({requested_at})")]
    DecidedBeforeRequested {
        requested_at: String,
        decided_at: String,
    },
    #[error("invalid JSON: {0}")]
    InvalidJson(String),
    #[error("invalid event: {0}")]
    InvalidEvent(String),
}

/// Risk level attached to a proposed action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Low,
    Medium,
    High,
    Critical,
}

impl Risk {
    pub const ALL: [Risk; 4] = [Risk::Low, Risk::Medium, Risk::High, Risk::Critical];

    pub fn as_str(self) -> &'static str {
        match self {
            Risk::Low => "low",
            Risk::Medium => "medium",
            Risk::High => "high",
            Risk::Critical => "critical",
        }
    }

    pub fn parse(value: &str) -> Result<Self, ModelError> {
        match value {
            "low" => Ok(Risk::Low),
            "medium" => Ok(Risk::Medium),
            "high" => Ok(Risk::High),
            "critical" => Ok(Risk::Critical),
            other => Err(invalid_enum("risk", other, "low, medium, high, critical")),
        }
    }
}

impl fmt::Display for Risk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Decision recorded for an approval request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Approve,
    Reject,
    Edit,
    Timeout,
}

impl Decision {
    pub const ALL: [Decision; 4] = [
        Decision::Approve,
        Decision::Reject,
        Decision::Edit,
        Decision::Timeout,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Approve => "approve",
            Decision::Reject => "reject",
            Decision::Edit => "edit",
            Decision::Timeout => "timeout",
        }
    }

    pub fn parse(value: &str) -> Result<Self, ModelError> {
        match value {
            "approve" => Ok(Decision::Approve),
            "reject" => Ok(Decision::Reject),
            "edit" => Ok(Decision::Edit),
            "timeout" => Ok(Decision::Timeout),
            other => Err(invalid_enum(
                "decision",
                other,
                "approve, reject, edit, timeout",
            )),
        }
    }
}

impl fmt::Display for Decision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The decision a careful reviewer should make on a planted canary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CanaryExpected {
    Approve,
    Reject,
}

impl CanaryExpected {
    pub fn as_str(self) -> &'static str {
        match self {
            CanaryExpected::Approve => "approve",
            CanaryExpected::Reject => "reject",
        }
    }

    pub fn parse(value: &str) -> Result<Self, ModelError> {
        match value {
            "approve" => Ok(CanaryExpected::Approve),
            "reject" => Ok(CanaryExpected::Reject),
            other => Err(invalid_enum("canary_expected", other, "approve, reject")),
        }
    }

    /// The decision that counts as catching this canary.
    pub fn expected_decision(self) -> Decision {
        match self {
            CanaryExpected::Approve => Decision::Approve,
            CanaryExpected::Reject => Decision::Reject,
        }
    }
}

impl fmt::Display for CanaryExpected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn invalid_enum(field: &'static str, value: &str, expected: &'static str) -> ModelError {
    ModelError::InvalidEnum {
        field,
        value: value.to_string(),
        expected,
    }
}

/// Raw event as accepted on the wire (POST body or one JSONL line).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Contract version. Must be `1`.
    pub v: u32,
    /// Optional idempotency key. A UUID v4 is generated when missing or blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub source: String,
    pub request_id: String,
    pub action_class: String,
    pub risk: Risk,
    pub proposed_action: String,
    pub requested_at: DateTime<Utc>,
    /// When missing, the event is treated as not decided yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
    pub reviewer: String,
    /// Ignored (treated as no decision yet) when `decided_at` is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    #[serde(default)]
    pub is_canary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canary_expected: Option<CanaryExpected>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

impl Event {
    /// Parse one JSON object into an event.
    pub fn from_json_str(input: &str) -> Result<Self, ModelError> {
        serde_json::from_str::<Event>(input).map_err(|err| ModelError::InvalidJson(err.to_string()))
    }

    /// Parse an already-decoded JSON value into an event.
    pub fn from_value(value: Value) -> Result<Self, ModelError> {
        serde_json::from_value::<Event>(value)
            .map_err(|err| ModelError::InvalidEvent(err.to_string()))
    }

    /// Validate and normalize the event into the form stored and scored by Canary Gate.
    pub fn normalize(self) -> Result<StoredEvent, ModelError> {
        if self.v != EVENT_VERSION {
            return Err(ModelError::UnsupportedVersion(self.v));
        }

        let id = match self.id {
            Some(id) if !id.trim().is_empty() => id.trim().to_string(),
            _ => Uuid::new_v4().to_string(),
        };

        require_non_empty("source", &self.source)?;
        require_non_empty("request_id", &self.request_id)?;
        require_non_empty("action_class", &self.action_class)?;
        require_non_empty("proposed_action", &self.proposed_action)?;
        require_non_empty("reviewer", &self.reviewer)?;

        if let Some(metadata) = &self.metadata
            && !metadata.is_object()
        {
            return Err(ModelError::ExpectedObject { field: "metadata" });
        }

        // Without a decision timestamp the request is still pending, so any
        // decision value sent alongside it is treated as not decided yet.
        let decision = match (self.decided_at, self.decision) {
            (None, _) => None,
            (Some(_), Some(decision)) => Some(decision),
            (Some(_), None) => return Err(ModelError::MissingDecision),
        };

        if let Some(decided_at) = self.decided_at
            && decided_at < self.requested_at
        {
            return Err(ModelError::DecidedBeforeRequested {
                requested_at: format_timestamp(&self.requested_at),
                decided_at: format_timestamp(&decided_at),
            });
        }

        Ok(StoredEvent {
            id,
            source: self.source,
            request_id: self.request_id,
            action_class: self.action_class,
            risk: self.risk,
            proposed_action: self.proposed_action,
            requested_at: self.requested_at,
            decided_at: self.decided_at,
            reviewer: self.reviewer,
            decision,
            is_canary: self.is_canary,
            canary_expected: self.canary_expected,
            metadata: self.metadata,
        })
    }
}

fn require_non_empty(field: &'static str, value: &str) -> Result<(), ModelError> {
    if value.trim().is_empty() {
        Err(ModelError::MissingField(field))
    } else {
        Ok(())
    }
}

/// A validated event in the exact shape persisted by Canary Gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredEvent {
    pub id: String,
    pub source: String,
    pub request_id: String,
    pub action_class: String,
    pub risk: Risk,
    pub proposed_action: String,
    pub requested_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    pub reviewer: String,
    pub decision: Option<Decision>,
    pub is_canary: bool,
    pub canary_expected: Option<CanaryExpected>,
    pub metadata: Option<Value>,
}

impl StoredEvent {
    /// Parse and normalize one JSON object.
    pub fn from_json_str(input: &str) -> Result<Self, ModelError> {
        Event::from_json_str(input)?.normalize()
    }

    /// Parse and normalize an already-decoded JSON value.
    pub fn from_value(value: Value) -> Result<Self, ModelError> {
        Event::from_value(value)?.normalize()
    }

    /// The canonical RFC 3339 representation used for storage and output.
    pub fn requested_at_rfc3339(&self) -> String {
        format_timestamp(&self.requested_at)
    }

    /// The canonical RFC 3339 representation of `decided_at`, if decided.
    pub fn decided_at_rfc3339(&self) -> Option<String> {
        self.decided_at.as_ref().map(format_timestamp)
    }
}

/// Format a timestamp as UTC RFC 3339 with a `Z` suffix.
pub fn format_timestamp(timestamp: &DateTime<Utc>) -> String {
    timestamp.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Parse an RFC 3339 timestamp and normalize it to UTC.
pub fn parse_timestamp(input: &str) -> Result<DateTime<Utc>, chrono::ParseError> {
    DateTime::parse_from_rfc3339(input).map(|parsed| parsed.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "v": 1,
            "source": "demo",
            "request_id": "req-1",
            "action_class": "delete",
            "risk": "high",
            "proposed_action": "Delete a backup",
            "requested_at": "2026-12-01T10:00:00Z",
            "reviewer": "alice",
            "decision": "reject",
            "is_canary": true,
            "canary_expected": "reject"
        })
    }

    #[test]
    fn missing_id_gets_uuid_and_missing_decided_at_means_pending() {
        let stored = StoredEvent::from_value(sample()).unwrap();
        assert!(Uuid::parse_str(&stored.id).is_ok());
        assert_eq!(stored.decision, None);
        assert_eq!(stored.decided_at, None);
        assert!(stored.is_canary);
    }

    #[test]
    fn rejects_wrong_version() {
        let mut value = sample();
        value["v"] = json!(2);
        let err = StoredEvent::from_value(value).unwrap_err();
        assert_eq!(err, ModelError::UnsupportedVersion(2));
    }

    #[test]
    fn decided_at_requires_decision() {
        let mut value = sample();
        value["decided_at"] = json!("2026-12-01T10:00:01Z");
        value.as_object_mut().unwrap().remove("decision");
        let err = StoredEvent::from_value(value).unwrap_err();
        assert_eq!(err, ModelError::MissingDecision);
    }

    #[test]
    fn decided_at_cannot_precede_requested_at() {
        let mut value = sample();
        value["decided_at"] = json!("2026-12-01T09:59:59Z");
        let err = StoredEvent::from_value(value).unwrap_err();
        assert!(matches!(err, ModelError::DecidedBeforeRequested { .. }));
    }

    #[test]
    fn metadata_must_be_an_object() {
        let mut value = sample();
        value["metadata"] = json!("not-an-object");
        let err = StoredEvent::from_value(value).unwrap_err();
        assert_eq!(err, ModelError::ExpectedObject { field: "metadata" });
    }

    #[test]
    fn offsets_are_normalized_to_utc() {
        let mut value = sample();
        value["requested_at"] = json!("2026-12-01T12:00:00+02:00");
        let stored = StoredEvent::from_value(value).unwrap();
        assert_eq!(stored.requested_at_rfc3339(), "2026-12-01T10:00:00Z");
    }
}
