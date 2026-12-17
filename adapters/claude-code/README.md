# Claude Code adapter (Canary Gate)

Dependency-free Node 18+ adapter that converts Claude Code human permission decisions into Canary Gate
[event v1](../../docs/events.md) events. No harness is installed for tests; fixtures come from Claude Code's docs and
the OTLP/HTTP JSON log format.

| File | Purpose |
| --- | --- |
| `hook.mjs` | Original positional-arg demo sender (kept for compatibility) |
| `adapter.mjs` | Real payload consumer: `PreToolUse` hook capture + local OTLP/HTTP JSON receiver + converter |
| `fixtures/*.json` | Fixture pairs of documented `PreToolUse` hook JSON + OTLP `tool_decision` log export |
| `test_adapter.mjs` | No-install self-test with a local capture server |

## Why two signals?

Claude Code hooks alone do **not** report what the human answered:

- `PreToolUse` fires before every tool call, whether or not permission is needed.
- `PermissionRequest` can decide on the human's behalf (then the decision source is `hook`), but does not emit the
  human's later answer.
- `PermissionDenied` fires only for auto-mode classifier denials; it does not fire when a user denies a prompt.
- `PostToolUse` / `tool_result` are not emitted for rejected calls.

The human answer is in the OpenTelemetry log event `claude_code.tool_decision`, which carries `decision` and `source`:

- human: `user_temporary`, `user_permanent`, `user_reject`, `user_abort`
- not human: `config` (rules, flags, modes, classifier), `hook` (a policy hook decided)

The adapter joins `PreToolUse` and `tool_decision` on `tool_use_id`. Only human decisions are posted.

## Payload provenance

Source of truth (read 2026-12-17):

- Hooks reference: <https://code.claude.com/docs/en/hooks>
  - Common fields: `session_id`, `prompt_id`, `transcript_path`, `cwd`, `permission_mode`, `hook_event_name`
  - `PreToolUse` input adds `tool_name`, `tool_input`, `tool_use_id`
  - HTTP hooks send the hook's JSON input as the POST body
- Monitoring / OpenTelemetry: <https://code.claude.com/docs/en/monitoring-usage>
  - "Tool decision event" (`claude_code.tool_decision`): `event.name = "tool_decision"`, `event.timestamp`,
    `tool_name`, `tool_use_id`, `tool_source`, `decision` (`accept` | `reject`), `source` (values above),
    `permission_mode`, `classifier_verdict`, `tool_parameters` (with `OTEL_LOG_TOOL_DETAILS=1`)
  - Standard attributes: `session.id`, `user.email`, `user.account_uuid`, `user.account_id`, `prompt.id`,
    `terminal.type`, `event.sequence`
  - Env configuration: `CLAUDE_CODE_ENABLE_TELEMETRY=1`, `OTEL_LOGS_EXPORTER`, `OTEL_METRICS_EXPORTER`,
    `OTEL_EXPORTER_OTLP_PROTOCOL` (`http/json` supported), `OTEL_EXPORTER_OTLP_LOGS_ENDPOINT`,
    `OTEL_LOG_TOOL_DETAILS=1`

### Verified from docs/source

- Hook input fields and the absence of `tool_use_id` on `PermissionRequest`.
- `PermissionDenied` excludes user denials; `tool_result` is not emitted for rejected calls.
- `tool_decision` attributes, the `source` enum, and the OTLP protocol values.
- HTTP hooks POST the hook JSON input to the configured URL.

### Needs a human with Claude Code installed

- The exact OTLP/JSON body Claude Code posts: attribute value encodings (`stringValue`, `intValue`, …), whether
  `session.id` / `user.email` are resource attributes or record attributes (the adapter merges both), and batching.
  The fixtures use the standard OTLP/HTTP JSON `ExportLogsServiceRequest` envelope (`resourceLogs[].scopeLogs[].logRecords[]`).
- That `PreToolUse` is always delivered before the matching `tool_decision` (the adapter also handles a decision with no
  buffered hook by emitting `requested_at = decided_at`, flagged `requested_at_estimated: true` in metadata).
- That `tool_parameters` contains `full_command` / `bash_command` / `file_path` with `OTEL_LOG_TOOL_DETAILS=1`.
- Behavior of HTTP hooks and OTLP telemetry together on Windows.

## Event mapping

| Canary v1 field | Claude Code source | Rule |
| --- | --- | --- |
| `v` | — | `1` |
| `id` | — | `claude-code:<tool_use_id>` |
| `source` | — | `claude-code` |
| `request_id` | `tool_use_id` | same value in hook input and `tool_decision` |
| `action_class` | `tool_name` + `tool_input` / `tool_parameters` | `Bash`/`PowerShell` → `shell`, refined to `delete` / `deploy` / `network` / `payment`; `Edit`/`Write`/`NotebookEdit` → `file_write`; `Read`/`Grep`/`Glob` → `read`; `WebFetch`/`WebSearch` → `network`; `mcp__*` → `mcp_tool`; else `other` |
| `risk` | not provided | heuristic (production destructive delete → `critical`; delete/deploy/sudo/force/piped script → `high`; write/network/shell → `medium`; read → `low`) |
| `proposed_action` | hook `tool_input.command` / `file_path` / `description`, else `tool_parameters`, else `tool_name` + summary | e.g. `Bash: rm -rf /prod/backups` |
| `requested_at` | adapter receipt time of `PreToolUse` (static `CANARY_NOW` in tests) | hook payloads have no timestamp |
| `decided_at` | `event.timestamp` of `tool_decision` | UTC RFC 3339 |
| `reviewer` | `user.email` → `user.account_uuid` → `user.id` → `CANARY_REVIEWER` → `USER`/`USERNAME` | error if none |
| `decision` | `decision` + `source` | `user_temporary`/`user_permanent` and `accept` → `approve`; `user_reject` (or `reject`) → `reject`; `user_abort` → `timeout`; `config`/`hook` → skipped |
| `is_canary` | — | `false` |
| `metadata` | tool_use_id, session_id, prompt_id, permission_mode, cwd, source, tool_source, event_sequence, classifier_verdict | `requested_at_estimated` when no hook was buffered |

Non-human decisions (`source: config` or `hook`) are logged to stderr and never posted; a buffered hook entry for the
same `tool_use_id` is discarded so it cannot later turn into a timeout. Unanswered requests time out after
`CANARY_TIMEOUT_MS` (default 5 minutes).

## Usage

```bash
# stdin: hook JSON, OTLP JSON export body, array of either, or JSONL
node adapters/claude-code/adapter.mjs < adapters/claude-code/fixtures/approve.json

# dry run
node adapters/claude-code/adapter.mjs --dry-run < adapters/claude-code/fixtures/reject.json

# state across separate hook / OTLP deliveries
node adapters/claude-code/adapter.mjs --state-file state.json < hook.json
node adapters/claude-code/adapter.mjs --state-file state.json < otlp-export.json

# receiver for real Claude Code traffic: POST /hook and POST /v1/logs
CANARY_URL=http://127.0.0.1:8787 node adapters/claude-code/adapter.mjs --listen 8788
```

Environment: `CANARY_URL` (or `--url`), `CANARY_REVIEWER` (fallback when telemetry has no user identity),
`CANARY_TIMEOUT_MS`, plus test-only `CANARY_NOW` and `CANARY_ADVANCE_MS`.

## Connecting a real Claude Code install

1. Start Canary Gate (`canary serve`) and the adapter receiver:

   ```bash
   CANARY_URL=http://127.0.0.1:8787 node adapters/claude-code/adapter.mjs --listen 8788
   ```

2. Add a `PreToolUse` HTTP hook in `~/.claude/settings.json` (or `.claude/settings.json`); it posts the hook JSON
   directly to the adapter:

   ```json
   {
     "hooks": {
       "PreToolUse": [
         {
           "matcher": "*",
           "hooks": [
             { "type": "http", "url": "http://127.0.0.1:8788/hook", "timeout": 10 }
           ]
         }
       ]
     }
   }
   ```

   If you prefer a command hook, pipe stdin to the same URL, for example on macOS/Linux:
   `curl -s -X POST -H "content-type: application/json" --data-binary @- http://127.0.0.1:8788/hook >/dev/null`
   (PowerShell: `Invoke-RestMethod -Method Post -Uri http://127.0.0.1:8788/hook -ContentType 'application/json' -Body ([Console]::In.ReadToEnd()) | Out-Null`).

3. Enable telemetry in your shell or `~/.claude/settings.json` `env` (project settings ignore exporter variables by design):

   ```bash
   export CLAUDE_CODE_ENABLE_TELEMETRY=1
   export OTEL_LOGS_EXPORTER=otlp
   export OTEL_METRICS_EXPORTER=none
   export OTEL_EXPORTER_OTLP_PROTOCOL=http/json
   export OTEL_EXPORTER_OTLP_LOGS_ENDPOINT=http://127.0.0.1:8788/v1/logs
   export OTEL_LOG_TOOL_DETAILS=1
   ```

4. Start `claude`, ask it to run a harmless command and approve the prompt, then ask it to run another command and
   deny it. Check `curl -s http://127.0.0.1:8787/v1/summary`: two decisions for your `user.email`, with
   `decided_at - requested_at` matching how long you took. Auto-approved calls must not appear.
5. If no events appear, check the adapter stderr for skipped non-human decisions and confirm the hook fired (Claude Code
   `--debug` shows hook execution).

## No-install test

```bash
node adapters/claude-code/test_adapter.mjs
```

Checks approve, reject, risky approve (<2 s), timeout, `source=config` skipping, state-file pairing, and deterministic
ids against a local capture server. The original positional demo still works too:

```bash
node adapters/claude-code/hook.mjs approve deploy high "Deploy checkout-api v3.7.1 to production"
```
