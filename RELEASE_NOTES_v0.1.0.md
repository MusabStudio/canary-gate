# Canary Gate v0.1.0 — release notes

**Prove your human-in-the-loop is real.** First public base of Canary Gate by Zylino Sol.

Canary Gate is a local-first rubber-stamp tester for AI-agent human approval gates. It ingests
approval events from any agent that can POST JSON, measures whether reviewers are really reading
requests, and uses planted "canary" bad actions to measure the real catch rate.

## What is in this release

- **One Rust binary (`canary`)**: `init`, `serve`, `seed-demo`, `ingest`, `report`, `simulate`,
  `demo-adapters`, `version`.
- **Local API**: `GET /v1/health`, `POST /v1/events`, `GET /v1/summary`, `GET /v1/canary/next`,
  `GET /v1/report.md`.
- **Offline dashboard** (no CDN, no npm build step): Overview, Reviewers, reviewer detail, Report.
- **SQLite storage** with idempotent inserts by event `id`.
- **Four rubber-stamp rules** and canary catch rate:
  - 5+ decisions and 95%+ approve rate
  - 10+ decisions and 50%+ decisions under 2 seconds
  - approve streak of 10+
  - 3+ canaries and catch rate below 50%
- **Report headline** based on flagged reviewers or org catch rate:
  - Demo dataset: *"Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp."*
  - Adapter fixture demo: *"Your reviewers caught 3 of 6 planted bad actions. This is a rubber stamp."*
- **Demo data**: 86 events (`alice` = RUBBER STAMP with all four reasons, `bob` = OK) and
  22 fixture-demo events across `claude-code`, `opencode`, and `codex`.
- **No-install adapters and fixtures** for OpenCode, Claude Code, and Codex, plus example adapters
  for LangChain/LangGraph and n8n. Each adapter has a self-test and README. No harness needs to be
  installed to run the tests.
- **Docs**: README, `docs/events.md`, `docs/rules.md`, `docs/harness-research.md`, adapter READMEs,
  `CONTRIBUTING.md`, `SECURITY.md`, release notes, and MIT OR Apache-2.0 licenses.

## Verified

- `cargo fmt --all -- --check` — clean
- `cargo clippy --workspace --all-targets -- -D warnings` — clean
- `cargo test --workspace` — pass
- `node adapters/opencode/test_adapter.mjs` — pass
- `node adapters/claude-code/test_adapter.mjs` — pass
- `node adapters/codex/test_adapter.mjs` — pass
- Live local server check: dashboard pages and API endpoints return HTTP 200; `demo-adapters` and
  `simulate` produce the expected report.
- No OpenSSL, no CDN, no network calls from the binary; binds to `127.0.0.1` only.

## Known limits (v0.1)

- **Early preview.** Adapters are fixture-tested against payloads derived from official docs and
  public source. Live confirmation with an installed harness is still pending for all three.
- **Canary injection is manual.** `GET /v1/canary/next` returns a ready canary event and stores
  nothing; placing it in a live queue and posting the reviewer decision back is still up to the
  adapter. The demo datasets supply the planted canaries.
- **No statistical guarantees** from small samples; this is a practical measurement tool.
- **Single local user.** No accounts, teams, or cloud sync.
- No prebuilt binaries yet — build from source with `cargo install --path crates/canary-cli`.

## Run it

```bash
cargo run -p canary-cli -- init
cargo run -p canary-cli -- seed-demo
cargo run -p canary-cli -- serve      # open http://127.0.0.1:8787
cargo run -p canary-cli -- report     # in a second terminal
```

Or install it as `canary`:

```bash
cargo install --path crates/canary-cli
canary init
canary seed-demo
canary serve
```

## What's next

- Live canary injection into real approval queues
- Live adapter confirmation for OpenCode, Claude Code, and Codex
- More adapters (for example Gemini CLI)
- Signed evidence packs for auditors
- Tunable rule thresholds in `canary.toml`
