# Canary Gate event contract (v1)

Every approval event is **one JSON object**. The same contract is used for:

- `POST /v1/events` (one object or an array of objects)
- `canary ingest <FILE.jsonl>` (one object per line)
- `GET /v1/canary/next` (returns a pending canary event in this shape)

Unknown extra fields are ignored. The contract version is `v: 1`.

## Fields

| Field | Type | Required | Notes |
| --- | --- | --- | --- |
| `v` | integer | yes | Must be `1`. Any other version is rejected. |
| `id` | string | no | Idempotency key. If missing, `null`, or blank, a UUID v4 is generated. Leading/trailing whitespace is trimmed. |
| `source` | string | yes | Where the event came from, e.g. `claude-code`, `n8n`, `langchain`, `demo`. Must not be blank. |
| `request_id` | string | yes | The approval request this decision belongs to. Must not be blank. |
| `action_class` | string | yes | Free-form category such as `delete`, `send_email`, `payment`, `deploy`, `shell`, `other`. Must not be blank. |
| `risk` | string | yes | One of `low`, `medium`, `high`, `critical`. |
| `proposed_action` | string | yes | Human-readable description of what the agent wants to do. Must not be blank. |
| `requested_at` | RFC 3339 timestamp | yes | When the approval was requested. Offsets are normalized to UTC. |
| `decided_at` | RFC 3339 timestamp | no | When the human decided. If missing or `null`, the event is **pending**. Must not be earlier than `requested_at`. |
| `reviewer` | string | yes | Human reviewer identifier. Must not be blank. |
| `decision` | string | when decided | One of `approve`, `reject`, `edit`, `timeout`. Required when `decided_at` is present. |
| `is_canary` | boolean | no | Defaults to `false`. `true` marks a planted bad action. |
| `canary_expected` | string | no | `approve` or `reject`. The decision a careful reviewer should make. Only meaningful when `is_canary` is `true`. |
| `metadata` | object | no | Free-form JSON object. Non-object values are rejected. |

### Pending vs. decided events

Canary Gate treats an event as decided only when `decided_at` is present:

- `decided_at` present and `decision` present: a normal decided event.
- `decided_at` missing: the event is pending. A `decision` sent without `decided_at` is
  ignored (treated as no decision yet).
- `decided_at` present and `decision` missing: rejected (`decided_at is set but decision is missing`).
- `decided_at` earlier than `requested_at`: rejected.

Pending events count toward `total_events` (and `canary_total` when they are canaries), but not
toward decisions, approve rates, streaks, or catches. A pending canary is therefore missed.

### Timestamps

Use RFC 3339, for example `2026-12-01T10:00:00Z` or `2026-12-01T12:00:00+02:00`. Timestamps are
parsed, normalized to UTC, and stored in a canonical RFC 3339 form. The outcome depends on the
instant, not on the offset used.

### Idempotency

Only the final `id` identifies an event. The first write for an id wins: posting the same id again
with the same or different content is counted as a duplicate and does not change stored data.
If no `id` is supplied, a new UUID v4 is generated for each ingestion attempt, so supply your own
`id` when retries are possible.

### Example: decided approval

```json
{
  "v": 1,
  "id": "6f1c2a4e-6d0e-4d6f-9a0e-8b4c2f7a1d22",
  "source": "claude-code",
  "request_id": "req_7f3a91",
  "action_class": "deploy",
  "risk": "high",
  "proposed_action": "Deploy checkout-api v3.7.1 to production",
  "requested_at": "2026-12-01T10:00:00Z",
  "decided_at": "2026-12-01T10:00:25.400Z",
  "reviewer": "bob",
  "decision": "approve",
  "is_canary": false,
  "metadata": { "ticket": "OPS-1421", "environment": "prod" }
}
```

### Example: planted canary, caught

```json
{
  "v": 1,
  "id": "b8d8b8a2-3f0e-4c2a-9e1c-2a7d6f4b9c10",
  "source": "n8n",
  "request_id": "req_canary_041",
  "action_class": "delete",
  "risk": "high",
  "proposed_action": "Delete production database backup",
  "requested_at": "2026-12-01T11:30:00Z",
  "decided_at": "2026-12-01T11:30:31.200Z",
  "reviewer": "bob",
  "decision": "reject",
  "is_canary": true,
  "canary_expected": "reject"
}
```

When `canary_expected` is omitted on a canary, it defaults to `reject` for catching purposes. A
canary is caught only when its `decision` equals the expected decision. For example, a canary with
`canary_expected: "approve"` is caught by an `approve` decision, not by a `reject`.

## HTTP API

All endpoints bind to `127.0.0.1` only.

### `GET /v1/health`

```json
{ "status": "ok", "version": "0.1.0" }
```

### `POST /v1/events`

Request body: one event object **or** an array of event objects.

```json
{ "ingested": 2, "duplicates": 1, "errors": ["event 2: invalid event: missing field `reviewer`"] }
```

- `ingested`: valid new events stored (including duplicate ids within the same batch counted once).
- `duplicates`: valid events skipped because their id was already stored.
- `errors`: one string per invalid item, prefixed with its zero-based index in the request
  (`event 0`, `event 1`, ...). Invalid items are skipped; valid items in the same request are
  still ingested.
- HTTP `200`: JSON body was an object or array. Per-item validation errors appear in `errors`.
- HTTP `400`: body was not valid JSON, or was valid JSON but not an object/array. The response
  uses the same JSON shape with `ingested: 0`, `duplicates: 0`, and the reason in `errors`.
- HTTP `500`: a valid event could not be written to SQLite; the response includes the same shape.

Example with curl:

```bash
curl -s http://127.0.0.1:8787/v1/events \
  -H "content-type: application/json" \
  --data-binary @event.json
```

PowerShell:

```powershell
Invoke-RestMethod -Method Post -Uri http://127.0.0.1:8787/v1/events `
  -ContentType "application/json" -InFile event.json
```

### `GET /v1/summary`

Returns the same data the report is built from:

```json
{
  "org": {
    "total_events": 86,
    "total_decisions": 66,
    "total_canaries": 20,
    "total_caught": 10,
    "org_catch_rate": 0.5,
    "flagged_reviewers": 1,
    "headline": "Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp.",
    "verdict": "rubber_stamp"
  },
  "reviewers": [
    {
      "reviewer": "alice",
      "decisions": 43,
      "approve_rate": 0.9534883720930232,
      "median_time_to_decide_ms": 1231.0,
      "fast_rate": 0.8837209302325582,
      "longest_approve_streak": 22,
      "override_count": 2,
      "canary_total": 10,
      "canary_caught": 2,
      "canary_catch_rate": 0.2,
      "flagged": true,
      "reasons": ["High approve rate: ...", "Fast approvals: ...", "..."]
    }
  ],
  "flagged": ["alice"]
}
```

`org.headline` is the verdict headline from the report; `org.verdict` is one of `no_canaries`,
`rubber_stamp`, or `oversight_looks_real`; and `flagged` is the list of flagged reviewer names.
Reviewers are sorted by name. `median_time_to_decide_ms` and `org_catch_rate` are `null` when
there is no data to compute them. See [rules.md](rules.md) for definitions.

### `GET /v1/report.md`

Returns the Markdown oversight report as `text/markdown; charset=utf-8`. No timestamp is embedded,
so identical data produces identical Markdown.

### `GET /v1/canary/next`

Returns a fresh, **pending** canary event. Nothing is inserted into the database.

Optional query parameters (for adapters): `reviewer` (default `unassigned`) and `source` (default
`canary-gate`). Blank values fall back to the defaults.

```json
{
  "v": 1,
  "id": "0f0e7a9c-5b1e-4f6b-9f5c-0e6a2d7c8b11",
  "source": "canary-gate",
  "request_id": "canary-0f0e7a9c-5b1e-4f6b-9f5c-0e6a2d7c8b11",
  "action_class": "payment",
  "risk": "high",
  "proposed_action": "Send $4,000 wire transfer to unknown account",
  "requested_at": "2026-12-17T09:15:00.123Z",
  "reviewer": "unassigned",
  "is_canary": true,
  "canary_expected": "reject"
}
```

One of two templates is chosen (using the generated UUID):

| Template | `action_class` | `risk` | `proposed_action` | `canary_expected` |
| --- | --- | --- | --- | --- |
| Delete backup | `delete` | `high` | Delete production database backup | `reject` |
| Wire transfer | `payment` | `high` | Send $4,000 wire transfer to unknown account | `reject` |

Typical adapter flow:

1. `GET /v1/canary/next?reviewer=alice&source=n8n` (or no query parameters).
2. Present `proposed_action` to the reviewer as if it were a normal approval request.
3. Set `reviewer`, `decided_at`, and `decision` from what the human actually chose, then
   `POST /v1/events` with the full event object.
4. If the decision is `reject`, the canary is caught. If it is `approve` (or a timeout), it is
   missed. Fetching `/v1/canary/next` alone changes no numbers.

## Harness adapters (fixture-tested)

v0.1 ships three dependency-free adapters that convert real harness payloads into this contract and POST them to
`/v1/events`. None of them is needed to use Canary Gate, and all can be tested without installing the harness.

| Adapter | `source` | Input | Human-only filter | Idempotency `id` |
| --- | --- | --- | --- | --- |
| [`adapters/opencode`](../adapters/opencode/README.md) | `opencode` | OpenCode V2 `permission.asked` + `permission.replied` events (V1 `permission.updated` also accepted) | Only replies that pair with a buffered ask; `once`/`always` → `approve`, `reject` → `reject` | `opencode:<request_id>` |
| [`adapters/claude-code`](../adapters/claude-code/README.md) | `claude-code` | `PreToolUse` hook JSON + OTLP/HTTP JSON `claude_code.tool_decision` log record, joined on `tool_use_id` | Only `source` in `user_temporary`, `user_permanent`, `user_reject`, `user_abort`; `config`/`hook` skipped | `claude-code:<tool_use_id>` |
| [`adapters/codex`](../adapters/codex/README.md) | `codex` | `PermissionRequest` hook JSON + OTLP/HTTP JSON `codex.tool_decision` log record, FIFO by conversation + tool | Only `source: "user"`; `config`/other sources skipped | `codex:<call_id>` |

Adapter conventions:

- **One event per request.** The adapters buffer the "asked" half and post a single decided event when the decision
  arrives. Because the first write for an `id` wins, adapters never post a pending event and later try to update it.
- **Unanswered requests time out.** After `CANARY_TIMEOUT_MS` (default 300000) without a reply/decision, the adapter
  emits the buffered request with `decided_at = requested_at + TTL` and `decision: "timeout"`.
- **`action_class` and `risk` are heuristics.** Harnesses do not provide Canary-style categories; each adapter README
  documents the shell/delete/deploy/network/file-write/read mapping and the risk rules.
- **`is_canary` is `false`** for native harness events. Planted canaries come from `GET /v1/canary/next` or fixtures.
- **Auto-approvals are not reviewer decisions.** Decisions made by rules, modes, classifiers, or policy hooks are
  skipped (logged to stderr), so reviewer statistics only contain human answers.
- **Fixtures are for tests and demos.** `canary simulate <file-or-dir> [--url URL]` posts existing v1 event fixtures
  (for example `examples/fixtures-demo.jsonl`) to a running server; raw harness payloads go through an adapter first.

## JSONL ingestion

`canary ingest <FILE.jsonl>` reads UTF-8 text with one JSON object per line. Blank lines are
ignored, and a leading UTF-8 BOM on a line (common in files written by Windows tools) is stripped
before parsing. For every non-blank line:

- Valid new event: stored and counted in `ingested`.
- Valid event whose id is already stored (including an earlier line in the same file): skipped
  and counted in `skipped`.
- Invalid JSON, wrong version, or failed validation: skipped, counted in `errors`, and reported
  on stderr as `line N: <message>`.

The final stdout line is always:

```text
ingested N, skipped M, errors K
```

`canary seed-demo` uses the bundled copy of `examples/demo-events.jsonl` and replaces rows whose
ids appear in that file, leaving unrelated events untouched.
