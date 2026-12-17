# Security Policy

## Reporting a vulnerability

Please report security issues **privately** using GitHub's private vulnerability reporting:

1. Open the repository's **Security** tab.
2. Click **Report a vulnerability**.
3. Describe the problem, steps to reproduce, affected version/commit, and any suggested fix.

Please do not open a public issue for a security problem before we have had a chance to respond.

## Scope and design notes

Canary Gate is a local-first tool:

- The server binds to `127.0.0.1` only and has no cloud component, accounts, or telemetry.
- Data stays in a local SQLite file under your `--data-dir` (default `./canary-data`).
- `POST /v1/events` accepts event JSON (single object or array). Invalid items are reported per item;
  structurally invalid bodies return HTTP 400. It never executes the content of `proposed_action`.
- `GET /v1/report.md`, the dashboard pages, and `/v1/summary` render event fields as text.
- The dashboard has no external scripts, fonts, or CDN links; CSS/JS are embedded in the binary.
- Adapters are optional example scripts that POST JSON to your local daemon. They are not required to
  run Canary Gate.

If you find a way to escape these boundaries (for example path traversal, SQL injection, XSS in
templates, or the server binding beyond loopback), please report it privately.

## Supported versions

| Version | Supported |
| --- | --- |
| 0.1.x | Yes (current early preview) |
