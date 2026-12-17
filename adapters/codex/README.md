# OpenAI Codex CLI adapter (Canary Gate)

Dependency-free Node 18+ adapter that converts Codex CLI human approval decisions into Canary Gate
[event v1](../../docs/events.md) events. No harness is installed for tests; fixtures are derived from Codex's
generated hook schema and OTel source/tests.

| File | Purpose |
| --- | --- |
| `adapter.mjs` | Hook capture + local OTLP/HTTP JSON receiver + converter (`--listen`, stdin, state file) |
| `fixtures/*.json` | Fixture pairs of `PermissionRequest` hook JSON + OTLP `codex.tool_decision` log export |
| `test_adapter.mjs` | No-install self-test with a local capture server |

## Why two signals?

Codex's `PermissionRequest` hook runs in the approval path before the approval UI is shown, and can approve/deny or
decline to decide and let the prompt continue. Declining to decide emits nothing about what the human answered. The
human answer is in the OpenTelemetry log event `codex.tool_decision`, which carries `decision` and `source` (`user` vs
`config`). The adapter buffers `PermissionRequest` hook input for `tool_input` / request time, then emits one Canary
event when `codex.tool_decision` arrives with `source: "user"`.

## Payload provenance

Source of truth (read 2026-12-17):

- Hooks guide: <https://learn.chatgpt.com/docs/hooks> (also <https://developers.openai.com/codex/config-advanced>)
  - `PermissionRequest` input fields: `session_id`, `turn_id`, `transcript_path`, `cwd`, `hook_event_name`, `model`,
    `permission_mode`, `tool_name`, `tool_input` (+ optional `agent_id`, `agent_type`). No `call_id`/`tool_use_id`.
  - `PermissionRequest` output can allow/deny; empty output falls through to the normal approval prompt.
- Exact hook input JSON schema:
  [`codex-rs/hooks/schema/generated/permission-request.command.input.schema.json`](https://github.com/openai/codex/blob/main/codex-rs/hooks/schema/generated/permission-request.command.input.schema.json)
- Hook event source:
  [`codex-rs/hooks/src/events/permission_request.rs`](https://github.com/openai/codex/blob/main/codex-rs/hooks/src/events/permission_request.rs)
- `codex.tool_decision` fields:
  [`codex-rs/otel/src/events/session_telemetry.rs`](https://github.com/openai/codex/blob/main/codex-rs/otel/src/events/session_telemetry.rs)
  plus common attributes in
  [`codex-rs/otel/src/events/shared.rs`](https://github.com/openai/codex/blob/main/codex-rs/otel/src/events/shared.rs):
  `event.name = "codex.tool_decision"`, `tool_name`, `tool_namespace`, `call_id`, `decision`, `source`,
  `event.timestamp`, `conversation.id`, `app.version`, `auth_mode`, `originator`, `user.account_id`, `user.email`,
  `terminal.type`, `model`, `slug`
- Decision strings: `ReviewDecision::to_opaque_string()` in
  [`codex-rs/protocol/src/protocol.rs`](https://github.com/openai/codex/blob/main/codex-rs/protocol/src/protocol.rs):
  `approved`, `approved_with_amendment`, `approved_for_session`, `approved_mcp_policy_amendment`,
  `approved_with_network_policy_allow`, `denied`, `denied_with_network_policy_deny`, `timed_out`, `abort`
- Human vs automatic sources asserted in
  [`codex-rs/core/tests/suite/otel.rs`](https://github.com/openai/codex/blob/main/codex-rs/core/tests/suite/otel.rs):
  `decision=approved source=config` for auto-approve, `decision=approved source=user` for human approval
- OTel config (`[otel] exporter = { otlp-http = { endpoint, protocol = "json" } }`): <https://learn.chatgpt.com/docs/config-file/config-advanced#observability-and-telemetry>
  and <https://github.com/openai/codex/blob/main/codex-rs/otel/README.md>

### Verified from docs/source

- `PermissionRequest` input schema and absence of a call id.
- `codex.tool_decision` attribute names, decision strings, human (`user`) vs automatic (`config`) sources, and the
  OTLP/HTTP JSON exporter option.
- Tool-name alias observed in tests: hook `Bash` vs OTel `exec_command` (`tool_namespace = functions`); the adapter
  normalizes both to `shell`, and `apply_patch`/`Edit`/`Write` to `patch`.

### Needs a human with Codex installed

- The exact OTLP/JSON body from Codex's `otlp-http` exporter with `protocol = "json"` (attribute value encodings,
  resource vs record attributes, batching). Fixtures use the standard OTLP/HTTP JSON
  `ExportLogsServiceRequest` envelope (`resourceLogs[].scopeLogs[].logRecords[]`).
- The full set of `source` values observed in your Codex version for human flows (the adapter only accepts `user`).
- Whether `codex.tool_decision` is emitted for every human prompt and arrives after the `PermissionRequest` hook.
- Hook trust flow with `/hooks` and Windows `commandWindows` execution.

## Event mapping

| Canary v1 field | Codex source | Rule |
| --- | --- | --- |
| `v` | — | `1` |
| `id` | — | `codex:<request_id>` |
| `source` | — | `codex` |
| `request_id` | `call_id` from `codex.tool_decision` | `PermissionRequest` has no call id; pending hooks are matched FIFO by (`conversation.id`/`session_id`, normalized tool name). Timeout requests use `timeout:<session>:<tool>:<requested_ms>`. |
| `action_class` | `tool_name` + `tool_input` | `Bash`/`exec_command`/`shell` → `shell`, refined to `delete` / `deploy` / `network` / `payment`; `apply_patch`/`Edit`/`Write` → `file_write`; `mcp__*` → `mcp_tool`; else `other` |
| `risk` | not provided | heuristic (production destructive delete → `critical`; delete/deploy/sudo/force/piped script → `high`; write/shell → `medium`) |
| `proposed_action` | hook `tool_input.command` / `description`; fallback explains the hook is missing | e.g. `Bash: rm -rf /prod/backups` |
| `requested_at` | adapter receipt time of `PermissionRequest` (static `CANARY_NOW` in tests) | hook payloads have no timestamp; decided-only events estimate it as `decided_at` and set `requested_at_estimated: true` |
| `decided_at` | `event.timestamp` of `codex.tool_decision` | UTC RFC 3339 |
| `reviewer` | `user.email` → `user.account_id` → `CANARY_REVIEWER` → `USER`/`USERNAME` | error if none |
| `decision` | `decision` + `source` | `approved*` with `source: "user"` → `approve`; `denied*` → `reject`; `timed_out`/`abort` → `timeout`; any other source (e.g. `config`) → skipped |
| `is_canary` | — | `false` |
| `metadata` | conversation_id, turn_id, model, permission_mode, tool_namespace, source, auth_mode, app_version, terminal_type, hook_tool_name | plus timeout/estimate flags |

Non-human decisions are logged to stderr and never posted; their buffered hook entries are consumed so they do not
time out later. Unanswered requests time out after `CANARY_TIMEOUT_MS` (default 5 minutes).

## Usage

```bash
# stdin: hook JSON, OTLP JSON export body, array of either, or JSONL
node adapters/codex/adapter.mjs < adapters/codex/fixtures/approve.json

# dry run
node adapters/codex/adapter.mjs --dry-run < adapters/codex/fixtures/risky-approve.json

# state across separate hook / OTLP deliveries
node adapters/codex/adapter.mjs --state-file state.json < hook.json
node adapters/codex/adapter.mjs --state-file state.json < otlp-export.json

# receiver for real Codex traffic: POST /hook and POST /v1/logs
CANARY_URL=http://127.0.0.1:8787 node adapters/codex/adapter.mjs --listen 8788
```

Environment: `CANARY_URL` (or `--url`), `CANARY_REVIEWER` (fallback when telemetry has no user identity),
`CANARY_TIMEOUT_MS`, plus test-only `CANARY_NOW` and `CANARY_ADVANCE_MS`.

## Connecting a real Codex install

1. Start Canary Gate (`canary serve`) and the adapter receiver:

   ```bash
   CANARY_URL=http://127.0.0.1:8787 node adapters/codex/adapter.mjs --listen 8788
   ```

2. Add a `PermissionRequest` hook to `~/.codex/hooks.json` (or inline `[hooks.PermissionRequest]` in
   `~/.codex/config.toml`). Codex command hooks receive the hook JSON on stdin; forward it to the adapter and print
   `{}` so Codex's normal approval prompt continues:

   ```json
   {
     "hooks": {
       "PermissionRequest": [
         {
           "matcher": ".*",
           "hooks": [
             {
               "type": "command",
               "command": "curl -s -X POST -H 'content-type: application/json' --data-binary @- http://127.0.0.1:8788/hook >/dev/null; echo '{}'",
               "commandWindows": "Invoke-RestMethod -Method Post -Uri http://127.0.0.1:8788/hook -ContentType 'application/json' -Body ([Console]::In.ReadToEnd()) | Out-Null; Write-Output '{}'",
               "timeout": 10
             }
           ]
         }
       ]
     }
   }
   ```

   The macOS/Linux command only needs to POST stdin and print `{}`; if `curl` is unsuitable, use any local HTTP client.
   Then open `/hooks` in Codex and trust the hook.

3. Enable OTel log export in `~/.codex/config.toml` (user-level config; project config ignores `otel`):

   ```toml
   [features]
   hooks = true

   [otel]
   environment = "dev"
   exporter = { otlp-http = { endpoint = "http://127.0.0.1:8788/v1/logs", protocol = "json" } }
   ```

   If `protocol = "json"` is rejected by your Codex version, capture one export with the accepted protocol and adjust
   the fixtures/adapter accordingly (the OTLP body shape is the untested boundary).

4. Run `codex` with `approval_policy = "on-request"` and a sandbox that makes a command need approval (e.g.
   `sandbox_mode = "read-only"`). Approve one prompt and deny another. Check
   `curl -s http://127.0.0.1:8787/v1/summary`: two decisions for your `user.email`, with timing matching your clicks.
   Auto-approved commands must not appear.
5. If decisions are missing, look for `skipping non-human codex decision` or missing `codex.tool_decision` in the
   adapter stderr and confirm the OTel endpoint receives requests.

## No-install test

```bash
node adapters/codex/test_adapter.mjs
```

Checks approve, reject, risky approve (<2 s), timeout, `source=config` skipping, FIFO hook-to-decision pairing,
state-file pairing, and deterministic ids against a local capture server.
