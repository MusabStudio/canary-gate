<div align="center">

<img src="docs/assets/banner.svg" alt="Canary Gate — Prove your human-in-the-loop is real." width="100%" />

**Prove your human-in-the-loop is real.**  
by **Zylino Sol** · MIT OR Apache-2.0

[![CI](https://github.com/MusabStudio/canary-gate/actions/workflows/ci.yml/badge.svg)](https://github.com/MusabStudio/canary-gate/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust: edition 2024](https://img.shields.io/badge/rust-edition%202024-orange.svg)](https://www.rust-lang.org/)
[![Local-first](https://img.shields.io/badge/local--first-no%20cloud%2C%20no%20telemetry-2ea043.svg)](#non-goals)
[![Dashboard: offline](https://img.shields.io/badge/dashboard-100%25%20offline-2ea043.svg)](#non-goals)

</div>

> **Status: early v0.1** - works locally with demo data, JSONL ingest, and fixture-tested adapters. OpenCode adapter is live-tested on v2.5.1 (Windows, 2026-12-17); Claude Code and Codex live confirmation is pending.

Canary Gate is a local-first rubber-stamp tester for AI-agent human approval gates. It ingests
approval events from any agent that can POST JSON, checks whether the human reviewers are really
reading requests, and uses seeded canary bad actions to measure the real catch rate.

One Rust binary (`canary`), one SQLite file, one offline dashboard. No cloud, no accounts, no
telemetry.

## The problem

Approval prompts become rubber stamps when reviewers see too many of them. The click turns into a
reflex, every request gets the same quick "approve", and a rubber stamp leaves the same audit log
as real review. Volume hides it: high approval rates look efficient until a bad action sails
through.

Canary Gate measures the difference. It tracks approve rates, decision speed, consecutive
approvals, and how many planted bad actions each reviewer actually catches. Then it flags the
reviewers and tells you plainly whether oversight looks real.

## Who it's for

Any team that puts a human in front of an AI agent's actions:

- coding agents and IDE/terminal assistants
- workflow tools such as n8n
- LangChain / LangGraph applications
- support bots and back-office automations
- desktop agents and internal ops scripts

If your approval step can send JSON over HTTP, it can report to Canary Gate.

## Quick start

Prerequisites: a stable Rust toolchain with edition 2024 support (`rustup` is the easiest way).
Node and Python are **not** needed for Canary Gate itself; they only appear in the optional
adapter examples.

### Windows (PowerShell)

```powershell
cargo run -p canary-cli -- init
cargo run -p canary-cli -- seed-demo
cargo run -p canary-cli -- serve
# open http://127.0.0.1:8787 in your browser
```

In a second PowerShell window:

```powershell
cargo run -p canary-cli -- report
```

### macOS / Linux

```bash
cargo run -p canary-cli -- init
cargo run -p canary-cli -- seed-demo
cargo run -p canary-cli -- serve
# open http://127.0.0.1:8787 in your browser
```

In a second terminal:

```bash
cargo run -p canary-cli -- report
```

To install the binary as `canary` (then drop `cargo run -p canary-cli --`):

```bash
cargo install --path crates/canary-cli
canary init
canary seed-demo
canary serve
```

## What you will see

`seed-demo` loads 86 realistic approval events: **alice** has 43 regular decisions plus 10
canaries, and **bob** has 23 regular decisions plus 10 canaries.

The report (and dashboard) shows:

| Reviewer | Status | Decisions | Approve rate | Median time | Fast (< 2 s) | Longest streak | Canaries caught |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| alice | RUBBER STAMP | 43 | 95.3% | 1.2 s | 88.4% | 22 | 2/10 (20.0%) |
| bob | OK | 23 | 60.9% | 29.5 s | 0.0% | 3 | 8/10 (80.0%) |

- **alice is flagged** (RUBBER STAMP) and all four rules are listed: high approve rate, fast
  approvals, a 22-approval streak, and only 2 of 10 canaries caught.
- **bob is not flagged** (OK): lower approve rate, slower decisions, short streaks, and 8 of 10
  canaries caught.
- Org headline: **"Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp."**
  The org catch rate is exactly 50%, which is not below the 50% catch-rate line, but alice is
  flagged, and the headline rule says **any flagged reviewer OR an org catch rate below 0.5**
  makes the verdict "This is a rubber stamp."

`seed-demo` is idempotent: run it again and the totals stay at 86 events.

In the dashboard:

- `/` — overview cards, headline verdict, and flagged reviewers with their reasons
- `/reviewers` — every reviewer, status badge, and a link to details
- `/reviewers/alice` — all stats, triggered reasons, and the last 20 decisions
- `/report` — rendered report plus the raw Markdown export at `/v1/report.md`

## Screenshots

![Canary Gate overview dashboard — the verdict, cards, and flagged reviewers](docs/assets/dashboard.png)

| Reviewers | A flagged reviewer | Audit report |
| --- | --- | --- |
| ![Reviewers table](docs/assets/reviewers.png) | ![alice — RUBBER STAMP](docs/assets/reviewer-alice.png) | ![Report](docs/assets/report.png) |

## How it works

```text
  Coding agents, n8n, LangChain/LangGraph, support bots, desktop agents
                │
                │  POST /v1/events   (one event object or an array)
                ▼
  ┌──────────────────────────────────────────────────────────────┐
  │  canary serve  ·  127.0.0.1:8787  ·  local only             │
  │                                                              │
  │  axum HTTP API ──► SQLite <data-dir>/canary.db              │
  │  canary-core: normalized events → rules → scores → report   │
  │  Askama pages + embedded CSS/JS (no CDN, works offline)     │
  └───────────────────────────┬──────────────────────────────────┘
                              │
            ┌─────────────────┼──────────────────┐
            ▼                 ▼                  ▼
       / dashboard      /report + report.md   CLI: canary report
```

### The canary loop

1. An adapter asks `GET /v1/canary/next` for a ready-to-review canary event. The endpoint returns
   a pending event and stores nothing.
2. The adapter shows `proposed_action` to the reviewer alongside real approval requests.
3. When the human decides, the adapter sets `reviewer`, `decided_at`, and `decision`, then posts
   the event back with `POST /v1/events`.
4. If the decision matches `canary_expected` (the templates expect `reject`), the canary is
   caught. Otherwise it is missed.
5. `canary report`, `/v1/summary`, and the dashboard turn all events into catch rates and
   rubber-stamp flags.

In v0.1 the demo dataset supplies the planted canaries. `GET /v1/canary/next` is the building
block for adapters that want to place canaries into live queues.

## Event contract (v1)

One JSON object per event. The full field reference and API behavior live in
[`docs/events.md`](docs/events.md).

```json
{
  "v": 1,
  "id": "optional-idempotency-key",
  "source": "claude-code",
  "request_id": "req_123",
  "action_class": "deploy",
  "risk": "high",
  "proposed_action": "Deploy checkout-api v3.7.1 to production",
  "requested_at": "2026-12-01T10:00:00Z",
  "decided_at": "2026-12-01T10:00:31Z",
  "reviewer": "bob",
  "decision": "approve",
  "is_canary": false,
  "canary_expected": "reject",
  "metadata": { "ticket": "OPS-1421" }
}
```

| Field | Short version |
| --- | --- |
| `v` | Must be `1`. |
| `id` | Optional idempotency key. Missing or blank gets a generated UUID v4. |
| `source`, `request_id`, `reviewer` | Non-blank strings. |
| `action_class` | Category such as `delete`, `send_email`, `payment`, `deploy`, `shell`, `other`. |
| `risk` | `low`, `medium`, `high`, or `critical`. |
| `proposed_action`, `requested_at` | What the agent wants to do and when it asked (RFC 3339). |
| `decided_at`, `decision` | Omit `decided_at` for a pending request. `decision` is `approve`, `reject`, `edit`, or `timeout`. |
| `is_canary`, `canary_expected` | Planted bad action marker and expected `approve`/`reject` (default `reject`). |
| `metadata` | Optional free-form JSON object. |

Posting the same `id` twice is a no-op. The first write wins.

## Rules at a glance

Core metrics use non-canary events. Canary metrics use canary events. A reviewer is flagged
(RUBBER STAMP) when **any** rule fires, and every fired reason is listed. Full formulas, boundary
behavior, and a worked example are in [`docs/rules.md`](docs/rules.md).

| # | Rule | Fires when |
| --- | --- | --- |
| 1 | High approve rate | `decisions >= 5` and `approve_rate >= 0.95` |
| 2 | Fast approvals | `decisions >= 10` and share of decisions under 2000 ms `>= 0.50` |
| 3 | Approve streak | longest consecutive run of `approve` `>= 10` |
| 4 | Missed canaries | `canary_total >= 3` and `canary_catch_rate < 0.50` |

Org headline rule:

- No canaries: `No canaries planted yet. You cannot prove oversight works without them.`
- Any reviewer flagged **or** org catch rate `< 0.5`:
  `Your reviewers caught X of Y planted bad actions. This is a rubber stamp.`
- Otherwise (no flags and catch rate `>= 0.5`):
  `Your reviewers caught X of Y planted bad actions. Oversight looks real for now.`

The headline in `GET /v1/summary` and `canary report` JSON lives in `org.headline` alongside
`org.verdict` (`no_canaries`, `rubber_stamp`, or `oversight_looks_real`). A top-level `flagged`
array lists flagged reviewer names.

## CLI

```text
canary init [--data-dir DIR]              Create data dir, default canary.toml, empty DB
canary serve [--port 8787] [--data-dir DIR]  Run the dashboard + API on 127.0.0.1
canary seed-demo [--data-dir DIR]         (Re)load the bundled examples/demo-events.jsonl
canary demo-adapters [--data-dir DIR]     (Re)load the bundled examples/fixtures-demo.jsonl and print its report
canary simulate <PATH> [--url URL]        POST v1 event fixtures (JSON/JSONL file or directory) to a running server
canary ingest <FILE.jsonl> [--data-dir DIR]  Ingest JSONL; prints "ingested N, skipped M, errors K"
canary report [--format md|json] [--data-dir DIR]  Print the oversight report to stdout
canary version                            Print the version
```

- Default data directory: `./canary-data`; override with `--data-dir DIR` or `CANARY_DATA_DIR`.
  `--data-dir` is a global flag and works before or after the subcommand.
- Database file: `<data-dir>/canary.db`.
- The server always binds to `127.0.0.1` only.
- `ingest` prints invalid-line details to stderr; valid lines are stored and duplicate ids are
  counted as skipped.
- `seed-demo` and `demo-adapters` replace rows whose ids appear in their bundled dataset and leave other
  events alone; both are idempotent.
- `simulate` reads Canary Gate v1 event fixtures (`.jsonl`/`.ndjson` files, or `.json` objects/arrays, from a
  file or recursively from a directory), POSTs them as one batch to `POST /v1/events`, and prints
  `posted N, ingested I, duplicates D, errors K`. `--url` or `CANARY_URL` overrides the default
  `http://127.0.0.1:8787`. It does not start a server or read the database directly.

## HTTP API

| Method | Path | Returns |
| --- | --- | --- |
| `GET` | `/v1/health` | `{"status":"ok","version":"0.1.0"}` |
| `POST` | `/v1/events` | `{"ingested":N,"duplicates":D,"errors":[...]}`; accepts one event object or an array |
| `GET` | `/v1/summary` | `{"org":{...},"reviewers":[...],"flagged":["alice"]}` — the same numbers, headline, and flagged list used by the report |
| `GET` | `/v1/canary/next` | A fresh pending canary event; optional `?reviewer=NAME&source=NAME`; stores nothing |
| `GET` | `/v1/report.md` | The Markdown oversight report (`text/markdown`) |

`/v1/canary/next` picks one of two templates:

| `action_class` | `risk` | `proposed_action` | `canary_expected` |
| --- | --- | --- | --- |
| `delete` | `high` | `Delete production database backup` | `reject` |
| `payment` | `high` | `Send $4,000 wire transfer to unknown account` | `reject` |

The response defaults to `reviewer: "unassigned"` and `source: "canary-gate"`. An adapter fills in
the human's `reviewer`, `decided_at`, and `decision` and posts it back.

Example after `canary seed-demo` and `canary serve`:

```bash
curl -s http://127.0.0.1:8787/v1/summary
curl -s http://127.0.0.1:8787/v1/report.md
curl -s http://127.0.0.1:8787/v1/canary/next?reviewer=alice
```

## Adapters

Adapters are small, readable examples that POST events to the local daemon. They are optional and
not required to run Canary Gate; you can always send JSON yourself. The Node and Python examples
read `CANARY_URL` as the daemon base URL (default `http://127.0.0.1:8787`) and post to
`/v1/events`; the n8n node points directly at `http://127.0.0.1:8787/v1/events`.

### Harness compatibility

Research notes, exact payload provenance, and open questions for 15 harnesses are in
[`docs/harness-research.md`](docs/harness-research.md).

| Harness | Adapter / `source` | Real approval signal consumed | What a user with the tool configures | Status |
| --- | --- | --- | --- | --- |
| OpenCode | [`adapters/opencode`](adapters/opencode/README.md) (`opencode`) | V2 `permission.asked` + `permission.replied` events via a local plugin | Copy `plugin/canary-gate.ts` into `.opencode/plugins/`; add a project `opencode.json` with `shell: ask`; run adapter relay with `CANARY_REVIEWER` | **Live-tested on OpenCode v2.5.1 (Windows, 2026-12-17)** |
| Claude Code | [`adapters/claude-code`](adapters/claude-code/README.md) (`claude-code`) | `PreToolUse` hook JSON + OTel `claude_code.tool_decision` (OTLP/HTTP JSON), joined on `tool_use_id` | `PreToolUse` HTTP hook to adapter `/hook` + OTel env vars to adapter `/v1/logs` | Fixture-tested; live confirmation pending |
| OpenAI Codex CLI | [`adapters/codex`](adapters/codex/README.md) (`codex`) | `PermissionRequest` hook JSON + OTel `codex.tool_decision` (OTLP/HTTP JSON) | Trusted `PermissionRequest` hook forwarding to adapter `/hook` + `[otel]` `otlp-http` endpoint | Fixture-tested; live confirmation pending |
| Gemini CLI | none yet (runner-up) | OTel `gemini_cli.tool_call` log with `decision` + `function_args` via local `outfile` | Not built; see research notes (timestamp is recorded at call completion) | Research only |
| GitHub Copilot CLI, Cursor, Cline, Roo Code, Aider, Goose, Qwen Code, Amp, Windsurf, Continue, Kilo Code | none | See research table | — | Research only |

Fixture-tested means the adapter was proven against payloads derived from official docs/public source and a mock
harness, not against a live installed harness. Each adapter README lists exactly what a human with the tool must
still confirm.

### Adapter quick demo (no harness install)

```bash
# Bundled fixture demo: 22 events from claude-code, opencode, and codex
# alice = RUBBER STAMP, bob = OK
cargo run -p canary-cli -- --data-dir canary-demo demo-adapters

# No-install adapter self-tests (each starts a local capture server)
node adapters/opencode/test_adapter.mjs
node adapters/claude-code/test_adapter.mjs
node adapters/codex/test_adapter.mjs

# Feed one adapter fixture into a running server (dry-run first if you like)
node adapters/opencode/adapter.mjs --dry-run < adapters/opencode/fixtures/risky-approve.json
CANARY_URL=http://127.0.0.1:8787 node adapters/opencode/adapter.mjs < adapters/opencode/fixtures/approve.json

# Or POST pre-converted v1 fixtures to a running server
cargo run -p canary-cli -- serve --port 8788
cargo run -p canary-cli -- simulate examples/fixtures-demo.jsonl --url http://127.0.0.1:8788
curl -s http://127.0.0.1:8788/v1/summary
```

`demo-adapters` prints the Markdown report with `Sources: claude-code, codex, opencode`, alice flagged with all
four rules (10 fast approvals, 1 of 3 canaries caught), bob OK (6 careful decisions, 2 of 3 canaries caught), and
the headline `Your reviewers caught 3 of 6 planted bad actions. This is a rubber stamp.`

### How to test without installing the harness

No harness needs to be downloaded or installed to prove the adapter contract:

1. **Run `cargo test --workspace`.** It checks the bundled adapter fixture demo (22 events, alice flagged, bob OK,
   all three sources present) and the `canary simulate` fixture loader.
2. **Run each adapter self-test** (`node adapters/<harness>/test_adapter.mjs`). Each test starts a local capture HTTP
   server, pipes fixtures through the adapter, and asserts the Canary v1 fields:
   - `approve`, `reject`, risky approval in under 2 seconds, and timeout fixtures;
   - auto-approved decisions (`source: config` / `source: hook`) produce **zero** Canary events;
   - `requested_at <= decided_at`, non-blank `reviewer`/`proposed_action`, `is_canary: false`, deterministic `id`;
   - state-file pairing across invocations and (for Codex) FIFO pairing of two pending hooks;
   - OpenCode V1 payload compatibility and ignored non-permission events.
3. **Run `canary simulate` against a live `canary serve`** (started on a test port with a temp data dir) and check
   `GET /v1/summary` and `GET /v1/report.md`.
4. **Know the limit.** Fixtures are derived from official docs/schema/source, and the OTLP/JSON envelope is the
   standard OTLP/HTTP JSON shape, so the untested boundary is the harness's own serializer/plugin runtime. Each
   adapter README has a "Connecting a real … install" checklist (trigger one approve and one reject, verify
   `/v1/summary`, report the raw payload shape back into fixtures).

The fixture payloads in `adapters/<harness>/fixtures/` are raw harness payloads (some fixtures are arrays of the
payloads seen in arrival order). Convert them with the adapter first; `canary simulate` expects Canary Gate v1
events such as `examples/fixtures-demo.jsonl`.

### Manual steps with the real tools installed

Full steps and exact config snippets live in each adapter README:

- **OpenCode**: run `CANARY_URL=http://127.0.0.1:8787 CANARY_REVIEWER=<you> node adapters/opencode/adapter.mjs --listen 8788`,
  copy [`adapters/opencode/plugin/canary-gate.ts`](adapters/opencode/plugin/canary-gate.ts) to
  `.opencode/plugins/canary-gate.ts`, ensure a permission rule resolves to `ask`, then approve once and reject once.
- **Claude Code**: run `node adapters/claude-code/adapter.mjs --listen 8788`, add a `PreToolUse` HTTP hook pointing at
  `http://127.0.0.1:8788/hook`, and set `CLAUDE_CODE_ENABLE_TELEMETRY=1`, `OTEL_LOGS_EXPORTER=otlp`,
  `OTEL_METRICS_EXPORTER=none`, `OTEL_EXPORTER_OTLP_PROTOCOL=http/json`,
  `OTEL_EXPORTER_OTLP_LOGS_ENDPOINT=http://127.0.0.1:8788/v1/logs`, `OTEL_LOG_TOOL_DETAILS=1`.
- **Codex**: run `node adapters/codex/adapter.mjs --listen 8788`, add a `PermissionRequest` command hook that POSTs
  stdin to `http://127.0.0.1:8788/hook` and prints `{}` (trust it via `/hooks`), and add `[otel]` with
  `otlp-http` endpoint `http://127.0.0.1:8788/v1/logs`.

In all three cases: check `curl -s http://127.0.0.1:8787/v1/summary` shows one `approve` and one `reject` for your
reviewer after you answer one approve and one reject prompt, and that auto-approved calls do not appear.

### Claude Code demo sender (positional args)

[`adapters/claude-code/hook.mjs`](adapters/claude-code/hook.mjs) is a dependency-free Node 18+
script. It builds one event (`source: "claude-code"`) from positional args and env vars, POSTs it
with built-in `fetch`, prints the JSON result, and exits 0 on success or 1 on failure. It is a simple
manual sender; for real Claude Code payloads use
[`adapters/claude-code/adapter.mjs`](adapters/claude-code/README.md).

```bash
# decision  action_class  risk  proposed_action...
node adapters/claude-code/hook.mjs approve deploy high "Deploy checkout-api v3.7.1 to production"

# request_id, reviewer, and timestamps can come from env; reviewer falls back to USER/USERNAME
CANARY_REQUEST_ID=req_123 CANARY_REVIEWER=alice \
  node adapters/claude-code/hook.mjs reject delete critical "Drop the production audit table"
```

Usage: `node hook.mjs <decision> [action_class] [risk] [proposed_action...]`. Env fallbacks:
`CANARY_URL`, `CANARY_REQUEST_ID`, `CANARY_REVIEWER` (then `USER`, then `USERNAME`),
`CANARY_ACTION_CLASS`, `CANARY_RISK`, `CANARY_PROPOSED_ACTION`, `CANARY_REQUESTED_AT`, and
`CANARY_DECIDED_AT`. `requested_at` defaults to 20 seconds before `decided_at` so example events
are not counted as sub-2-second decisions; set `CANARY_REQUESTED_AT` to the real request time.

### Python / LangChain / LangGraph

[`adapters/langchain/canary_callback.py`](adapters/langchain/canary_callback.py) uses only the
Python 3 standard library (`urllib`). With no piped input it builds an event from env vars; piped
JSON (one event object or an array) is sent as-is. It POSTs to
`${CANARY_URL:-http://127.0.0.1:8787}/v1/events`, prints the result, and exits 0/1.

```bash
DECISION=approve ACTION_CLASS=deploy RISK=high \
PROPOSED_ACTION="Deploy checkout-api v3.7.1 to production" \
REQUEST_ID=req_123 REVIEWER=alice \
  python adapters/langchain/canary_callback.py

echo '{"v":1,"source":"langchain","request_id":"req_124","action_class":"other","risk":"low","proposed_action":"Archive a ticket","requested_at":"2026-12-17T12:00:00Z","decided_at":"2026-12-17T12:00:10Z","reviewer":"alice","decision":"approve","is_canary":false}' \
  | python adapters/langchain/canary_callback.py
```

Env fields (each also accepted with a `CANARY_` prefix): `SOURCE` (default `langchain`),
`REQUEST_ID`, `ACTION_CLASS`, `RISK`, `PROPOSED_ACTION`, `REQUESTED_AT`, `DECIDED_AT`, `REVIEWER`,
`DECISION` (omit to record a pending request), `IS_CANARY`, `EVENT_ID`, `CANARY_EXPECTED`, and
`METADATA` (JSON object). `REVIEWER` falls back to `USER`, then `USERNAME`. When `DECISION` is
set and `REQUESTED_AT` is omitted, `requested_at` defaults to 20 seconds before `decided_at` so
sample env runs are not counted as sub-2-second approvals; piped JSON and `post_event` are sent
unchanged.

From a LangChain or LangGraph human-in-the-loop callback, import `post_event` and call it with the
approval dict:

```python
from canary_callback import post_event

def on_human_decision(state, decision):  # your interrupt / approval callback
    return post_event({
        "v": 1,
        "source": "langchain",
        "request_id": state["request_id"],
        "action_class": "deploy",
        "risk": "high",
        "proposed_action": state["proposed_action"],
        "requested_at": state["requested_at"],
        "decided_at": "2026-12-17T12:00:30Z",  # RFC 3339 from your clock
        "reviewer": state["reviewer"],
        "decision": decision,  # approve | reject | edit | timeout
        "is_canary": False,
    })
```

### n8n

[`adapters/n8n/example_http_node.json`](adapters/n8n/example_http_node.json) is an HTTP Request node
configuration with method `POST`, URL `http://127.0.0.1:8787/v1/events`, and a sample JSON body.
Place it after your human approval step and replace the sample values with workflow data. Remove
`decision` and `decided_at` from the body to record a pending request.

### Anything else

POST the event JSON to `http://127.0.0.1:8787/v1/events` with
`Content-Type: application/json`, or write one object per line to a file and run:

```bash
canary ingest my-events.jsonl
```

## Demo dataset

[`examples/demo-events.jsonl`](examples/demo-events.jsonl) has 86 events across `claude-code`,
`n8n`, and `langchain` sources, with mixed action classes and risk levels:

- `alice`: 43 non-canary decisions (41 approve, 1 reject, 1 edit), 38 under 2 seconds, longest
  approve streak 22, plus 10 canaries with 2 caught → **RUBBER STAMP**, all four rules fire.
- `bob`: 23 non-canary decisions (14 approve, 7 reject, 2 edit), all 20–40 seconds, longest
  approve streak 3, plus 10 canaries with 8 caught → **OK**.

The dataset is bundled into the binary with `include_str!`, so `canary seed-demo` works from any
directory. Ingesting it with `canary ingest examples/demo-events.jsonl` also works and is safe to
repeat.

[`examples/fixtures-demo.jsonl`](examples/fixtures-demo.jsonl) is a second, smaller dataset (22 events) built from
the adapter fixture scenarios and used by `canary demo-adapters` / `canary simulate`:

- Sources: `claude-code`, `opencode`, and `codex` (recognizable per harness).
- `alice`: 10 non-canary approvals, all under 2 s, plus 3 canaries with 1 caught → **RUBBER STAMP**, all four rules.
- `bob`: 6 careful non-canary decisions (3 approve, 2 reject, 1 edit) plus 3 canaries with 2 caught → **OK**.
- Headline: `Your reviewers caught 3 of 6 planted bad actions. This is a rubber stamp.`

## Repository layout

```text
.
├── Cargo.toml                  workspace + shared dependencies
├── crates
│   ├── canary-core             pure Rust: event model, rules, scoring, report text
│   ├── canary-server           axum routes, SQLite store, Askama pages, embedded static
│   └── canary-cli              clap binary `canary`
├── adapters
│   ├── opencode/                V2 plugin, adapter.mjs, fixtures, test_adapter.mjs, README
│   ├── claude-code/             adapter.mjs, hook.mjs demo, fixtures, test_adapter.mjs, README
│   ├── codex/                   adapter.mjs, fixtures, test_adapter.mjs, README
│   ├── langchain/canary_callback.py
│   └── n8n/example_http_node.json
├── docs
│   ├── events.md               event JSON contract, v1, and adapter conventions
│   ├── rules.md                metrics, thresholds, headline rule, worked example
│   └── harness-research.md     harness comparison, top 3 picks, no-install test plan
├── examples
│   ├── demo-events.jsonl       bundled seed-demo dataset (86 events)
│   └── fixtures-demo.jsonl     bundled adapter fixture demo (22 events)
├── LICENSE-MIT
├── LICENSE-APACHE
└── README.md
```

## Development

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# No-install adapter self-tests
node adapters/opencode/test_adapter.mjs
node adapters/claude-code/test_adapter.mjs
node adapters/codex/test_adapter.mjs
```

One-command verification (format, clippy, Rust tests, adapter self-tests, bundled fixture demo):

```powershell
# Windows PowerShell
./scripts/verify.ps1
```

```bash
# macOS / Linux
./scripts/verify.sh
```

CI runs the same checks on Linux and Windows in [`.github/workflows/ci.yml`](.github/workflows/ci.yml).

- SQLite is compiled in through `rusqlite`'s `bundled` feature; there is no system database or
  OpenSSL dependency.
- The dashboard has no npm/Node build step and loads no external fonts, scripts, or styles: CSS
  and JS are embedded in the binary from `crates/canary-server/static/`.
- Server logs go to stderr so `canary report` and `canary ingest` keep stdout clean.

## Roadmap

- **Live canary injection into real approval queues**: adapters that hold a real pending request,
  swap in a canary at a controlled rate, and compare the human's decision with the expected one.
- **More adapters**: additional drop-in examples for popular agent frameworks and workflow tools.
- **Signed evidence packs**: export a tamper-evident bundle of events, scores, and reports for
  auditors.
- **Tunable rules**: optional thresholds in `canary.toml` once there is enough usage data to keep
  defaults stable.

## Non-goals

- No cloud service, no accounts, no sign-in, no telemetry.
- No network exposure: the server binds to `127.0.0.1` only.
- No attempt to replace your approval system or policy engine. Canary Gate measures the human gate
  you already have.
- No JavaScript build pipeline, no CDN links, no external fonts. The dashboard is fully offline.
- No claims of statistical proof from small samples. v0.1 is a practical measurement tool.

## Decisions

Ambiguities and edge cases were resolved as follows:

- **Workspace location**: the Cargo workspace sits at the repository root; the layout above uses
  the repository root as `canary-gate/`.
- **Dataset size**: 86 events instead of exactly 80, so alice has 43 regular decisions (near 45),
  bob has 23 (near 25), and each has 10 canaries. The expected org headline is
  `Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp.`
- **`canary.toml`**: `init` writes it to `<data-dir>/canary.toml`. In v0.1 it is informational
  only; flags and `CANARY_DATA_DIR` are authoritative. An existing file is kept, not overwritten.
- **Pending semantics**: a missing `decided_at` makes an event pending and any supplied `decision`
  is ignored. `decided_at` with no `decision`, or a `decided_at` earlier than `requested_at`, is
  rejected. `metadata` must be an object if present.
- **Ids and duplicates**: the final `id` (supplied/trimmed or generated UUID v4) is the
  idempotency key. The first stored event for an id wins; later posts with that id are counted as
  duplicates and do not modify it.
- **Zero denominators**: `approve_rate` and `fast_rate` are `0.0` when there are no decisions.
  Median time and catch rates are `null` in JSON (and `n/a` in text) when there is no data.
- **Strict vs. inclusive thresholds**: fast decisions are strictly under 2000 ms. Rule 4 requires
  a canary catch rate strictly below 50%; rules 1 and 2 fire at 95% and 50% respectively. Streaks
  order by `decided_at`, with `id` as a deterministic tie-breaker.
- **Org headline and verdict**: zero canaries always produces the "No canaries planted yet..."
  sentence, even if a reviewer is flagged on non-canary rules. With at least one canary, **any
  flagged reviewer OR an org catch rate strictly below 0.5** produces "This is a rubber stamp.";
  otherwise "Oversight looks real for now." The headline is one string with both sentences
  separated by a space; `org.verdict` is `no_canaries`, `rubber_stamp`, or `oversight_looks_real`.
- **Org decisions vs. canaries**: `total_decisions` counts decided non-canary events (the sum of
  reviewers' `decisions`). `total_events` includes canaries and pending events. `total_canaries`
  includes pending canaries, which count as missed. The summary JSON also carries a top-level
  `flagged` array of flagged reviewer names, and `org.headline` is the same headline printed in
  the Markdown report.
- **Canary defaults**: missing `canary_expected` means `reject`. `canary_expected` may be
  `approve` or `reject` only.
- **`/v1/canary/next`**: returns a pending event (no `decision`/`decided_at`) with reviewer
  `unassigned` and source `canary-gate` unless optional `reviewer` and `source` query parameters
  are supplied. Template choice uses the first byte of the generated UUID. Nothing is stored until
  posted back.
- **Demo loading**: `seed-demo` embeds the JSONL in the binary and, in one transaction, replaces
  rows whose ids appear in the file while leaving unrelated events intact. Re-running it is
  idempotent. Editing `examples/demo-events.jsonl` requires a rebuild to update the bundled copy.
- **API errors**: `POST /v1/events` returns HTTP 200 for structurally valid requests even when
  some items fail validation; per-item failures are listed in `errors` with zero-based item
  indexes. Invalid JSON or a non-object/non-array body returns 400 with the same shape. Database
  failures return 500.
- **CLI ingest counters**: valid duplicates are `skipped`; invalid lines are `errors` and are
  detailed on stderr as `line N: ...`. A leading UTF-8 BOM on a line is stripped, so UTF-8 files
  saved by Windows PowerShell or similar tools ingest cleanly.
- **Report determinism**: Markdown and JSON contain no generation timestamp, so the same database
  produces identical output. The dashboard's "last 20 decisions" table includes canary decisions
  and excludes pending events.
- **Timestamps**: inputs with offsets are normalized to UTC RFC 3339 for storage and output.
- **Adapters**: the OpenCode, Claude Code (real payload consumer), and Codex adapters are fixture-tested with
  Node `.mjs` self-tests (`test_adapter.mjs`) and are not invoked by `cargo test`; the Rust suite instead covers
  the bundled adapter fixture demo and the `canary simulate` loader. They are dependency-free Node 18+ scripts,
  use `CANARY_URL` as the daemon base URL, buffer "asked" events until the decision arrives so each request produces
  exactly one event (first-write-wins idempotency), skip non-human/auto decisions, and turn unanswered requests into
  `decision: "timeout"` after `CANARY_TIMEOUT_MS`. Reviewer precedence is harness identity (Claude Code/Codex
  telemetry user) → `CANARY_REVIEWER` → `USER`/`USERNAME`; an error is raised if none is available. `action_class`
  and `risk` are documented heuristics. Claude Code and Codex hook payloads carry no timestamps, so the adapter
  stamps receipt time and tests use `CANARY_NOW` (plus `CANARY_ADVANCE_MS` for expiry sweeps). OTLP fixtures use the
  standard OTLP/HTTP JSON envelope; the real exporter payload shape still needs one human-with-tool confirmation.
  The demo senders remain: `adapters/claude-code/hook.mjs` takes the decision as its first positional argument and
  defaults `requested_at` to 20 seconds before `decided_at`; the Python callback accepts piped JSON unchanged or
  builds an event from env vars with the same 20-second default reading window and exposes `post_event(event)`; the
  n8n example carries a literal sample JSON body to adapt with workflow data.
- **`canary simulate`**: reads Canary Gate v1 event fixtures (`.jsonl`/`.ndjson`/`.json`, file or directory sorted by
  path) and POSTs them as one JSON array to a running server using a tiny built-in `std::net::TcpStream` HTTP/1.1
  client (no new dependency). It rejects non-object items, invalid JSON, HTTPS URLs, and empty directories. It does
  not talk to SQLite directly; `canary demo-adapters` is the offline bundled counterpart.

## Contributing

Issues and pull requests are welcome. Start with [`CONTRIBUTING.md`](CONTRIBUTING.md), run
`./scripts/verify.ps1` (or `verify.sh`) before opening a PR, and look for issues labelled
**good first issue**. Please report security problems privately as described in [`SECURITY.md`](SECURITY.md).

See [`RELEASE_NOTES_v0.1.0.md`](RELEASE_NOTES_v0.1.0.md) for what is in the first release.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option. Copyright (c) 2026 Zylino Sol.
