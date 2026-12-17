#!/usr/bin/env bash
# One-command verification for Canary Gate on macOS / Linux.
# Runs format check, clippy, Rust tests, adapter self-tests, and the offline fixture demo.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "==> cargo fmt --all -- --check"
cargo fmt --all -- --check

echo "==> cargo clippy --workspace --all-targets -- -D warnings"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> cargo test --workspace"
cargo test --workspace

echo "==> adapter self-tests (no harness install)"
node adapters/opencode/test_adapter.mjs
node adapters/claude-code/test_adapter.mjs
node adapters/codex/test_adapter.mjs

echo "==> bundled fixture demo (offline)"
DEMO_DIR="$(mktemp -d)"
trap 'rm -rf "$DEMO_DIR"' EXIT
cargo run -q -p canary-cli -- --data-dir "$DEMO_DIR" demo-adapters

echo "All checks passed."
