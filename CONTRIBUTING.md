# Contributing to Canary Gate

Thanks for helping. Canary Gate is a local-first tool that measures whether human approval gates for
AI agents are real review or rubber stamps. Everything runs on your machine: one Rust binary, one
SQLite file, one offline dashboard. No cloud, no accounts, no telemetry.

## Prerequisites

- A stable Rust toolchain with edition 2024 support (`rustup` is the easiest way)
- Node.js 18+ only for the optional adapter self-tests and adapter scripts
- Git

## Get set up

```bash
cargo run -p canary-cli -- init
cargo run -p canary-cli -- seed-demo
cargo run -p canary-cli -- serve      # open http://127.0.0.1:8787
cargo run -p canary-cli -- report     # in a second terminal
```

## Before you open a pull request

Run the full local check:

```powershell
# Windows PowerShell
./scripts/verify.ps1
```

```bash
# macOS / Linux
./scripts/verify.sh
```

It runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace`, the three adapter self-tests, and the offline fixture demo. CI runs the
same checks on Linux and Windows (`.github/workflows/ci.yml`).

## Ground rules

- **Keep it local-first.** The server binds to `127.0.0.1` only. Do not add network calls, CDN links,
  external fonts, analytics, or telemetry.
- **No new UI build step.** The dashboard is Askama templates plus embedded static CSS/JS. No npm,
  no bundler, no React.
- **No OpenSSL.** Use `rusqlite`'s `bundled` feature and `rustls` if you ever need TLS.
- **Rules and thresholds live in `canary-core`.** Add unit tests in `crates/canary-core/tests/` and
  document any change in `docs/rules.md`.
- **Adapters stay small and dependency-free.** Node scripts use the built-in `fetch`; Python scripts
  use the standard library. Add or update fixtures and `test_adapter.mjs` for every adapter change,
  and say in the adapter README whether the shape is verified from docs/source or still needs a human
  with the real tool.
- **Do not install or download agent harnesses in tests.** Adapter compatibility is proven with
  fixture payloads and a mock capture server.

## Good first issues

- Live-test an adapter with a real OpenCode / Claude Code / Codex install and report the raw payload.
- Add a Gemini CLI adapter based on the research notes in `docs/harness-research.md`.
- Add a signed evidence-pack export for the report.
- Add OS-specific install snippets and release packaging.

## Commit and PR style

- Small, focused pull requests with a clear description of what changed and why.
- Include the commands you ran and their results (tests, clippy, adapter self-tests).
- Link the issue you are fixing when there is one.

## Reporting security issues

Please do not open a public issue for security problems. See [`SECURITY.md`](SECURITY.md).
