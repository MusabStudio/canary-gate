# Harness research: who exposes real approval decisions?

Research for **Canary Gate v0.1** (event contract v1, see [`docs/events.md`](events.md)).
Date of research: **2026-12-17**. No harness was downloaded, installed, or executed for this research.

The question this document answers:

> **Which harness gives the cleanest approval event data with the least user setup, and how can we prove
> compatibility without installing it?**

Short answer:

1. **OpenCode** has the cleanest native approval event pair (`permission.asked` / `permission.replied`), but
   the user must load a small plugin.
2. **Claude Code** has the richest official telemetry (`claude_code.tool_decision` + hooks), but the user must
   configure both a hook and an OTLP log receiver.
3. **OpenAI Codex CLI** has a comparable official decision log (`codex.tool_decision`) plus a
   `PermissionRequest` hook, and also needs a hook and a local OTLP receiver.

**Gemini CLI** is the best runner-up: one `settings.json` block writes tool-call decisions with arguments to a
local file, no collector process required. It loses to the top three only because its decision timestamp is
recorded when the tool call finishes, not when the human clicked, and it has no tool-call id in the log record.

None of this has been confirmed against a live installed harness yet. Everything below is marked
**Verified (docs/source)** or **Needs human with the tool**.

---

## 1. Method and evidence rules

- **Official docs first**: vendor documentation pages and the project's own Markdown docs in its public Git repo.
- **Public source second**: TypeScript/Rust schema definitions and tests at `main` (or the tag named in the link).
- **Popularity**: GitHub REST API `stargazers_count` read on 2026-12-17. Closed-source products have no public
  source repo; their GitHub repos are issue trackers/release notes only.
- **No harness installed**: everything about payload shapes comes from docs/source, so we cannot yet claim a
  live end-to-end capture. Section 7 defines what a fixture-based test can prove and what only a human with the
  tool can confirm.

Popularity snapshot (GitHub API, 2026-12-17):

| Harness | Repo | Stars | License |
| --- | --- | ---: | --- |
| OpenCode | [`anomalyco/opencode`](https://github.com/anomalyco/opencode) (old `sst/opencode` redirects here) | 233,746 | MIT |
| Claude Code | [`anthropics/claude-code`](https://github.com/anthropics/claude-code) | 159,500 | Proprietary (repo is issues/docs/plugins; [`LICENSE.md`](https://github.com/anthropics/claude-code/blob/main/LICENSE.md) is "all rights reserved", Commercial ToS) |
| OpenAI Codex CLI | [`openai/codex`](https://github.com/openai/codex) | 138,901 | Apache-2.0 |
| Gemini CLI | [`google-gemini/gemini-cli`](https://github.com/google-gemini/gemini-cli) | 110,035 | Apache-2.0 |
| Cline | [`cline/cline`](https://github.com/cline/cline) | 72,223 | Apache-2.0 |
| Goose | [`aaif-goose/goose`](https://github.com/aaif-goose/goose) (old `block/goose` redirects here) | 57,801 | Apache-2.0 |
| Aider | [`Aider-AI/aider`](https://github.com/Aider-AI/aider) | 50,498 | Apache-2.0 |
| Continue | [`continuedev/continue`](https://github.com/continuedev/continue) | 36,692 | Apache-2.0 |
| Cursor | [`cursor/cursor`](https://github.com/cursor/cursor) (issue tracker, not source) | 33,416 | Proprietary |
| Qwen Code | [`QwenLM/qwen-code`](https://github.com/QwenLM/qwen-code) | 31,436 | Apache-2.0 |
| Kilo Code | [`Kilo-Org/kilocode`](https://github.com/Kilo-Org/kilocode) | 28,337 | MIT |
| Roo Code | [`RooCodeInc/Roo-Code`](https://github.com/RooCodeInc/Roo-Code) | 24,214 | Apache-2.0 (repo archived 2026-05-15) |
| GitHub Copilot CLI | [`github/copilot-cli`](https://github.com/github/copilot-cli) (releases/issues, not source) | 11,590 | Proprietary (GitHub Copilot CLI License) |
| Amp | no public source repo | n/a | Proprietary |
| Windsurf / Devin Local | no public source repo | n/a | Proprietary |

---

## 2. Comparison table

Legend for **Decision observability**:

- **Direct**: the harness emits both "approval requested" and "human replied", with a decision value.
- **Derived**: the decision can be inferred from a pre-event plus a post-event, or from a completion log.
- **Pre-only**: hooks fire before the decision, but the human's answer is not emitted.

| Harness | License / OS | Approval prompt (exact mechanism) | Decision observability | Hidden fields in a human decision | Ease (1-5) | Verdict |
| --- | --- | --- | --- | --- | :---: | --- |
| **OpenCode** | MIT; Windows, macOS, Linux | Permission rules `permissions[]` with `effect: "allow" \| "deny" \| "ask"`; default `ask` when no rule matches; replies `once` / `always` / `reject` | **Direct**: plugin subscribes to `permission.asked` + `permission.replied` on the server event stream | request id, session id, action, resources, created timestamp, reply | 4 | **Top 3** |
| **Claude Code** | Proprietary; Windows, macOS, Linux | Permission modes (`default`, `acceptEdits`, `plan`, `auto`, `dontAsk`, `bypassPermissions`) + per-tool allow/ask/deny rules; `PermissionRequest` hook fires when a prompt is about to be shown | **Direct via OTel logs**: `claude_code.tool_decision` with `decision` and `source` (`user_temporary`, `user_permanent`, `user_reject`, `user_abort` vs `config`, `hook`). Hooks alone are pre-only | tool_use_id joins hook ↔ OTel; tool input from hook or `tool_parameters`; reviewer from `user.email`; timestamps from OTel; no OTel file exporter (needs OTLP receiver or console capture) | 3 | **Top 3** |
| **OpenAI Codex CLI** | Apache-2.0; Windows, macOS, Linux | `approval_policy` (`on-request`, granular, `never`) + `sandbox_mode`; `PermissionRequest` hook runs in the approval path before the prompt | **Direct via OTel logs**: `codex.tool_decision` with `decision` (`approved`, `denied`, `approved_for_session`, `timed_out`, `abort`, …) and `source` (`user` vs `config`). Hooks alone are pre-only | call_id + decision + source + reviewer from OTel; tool arguments only from `PermissionRequest` hook (no call_id in hook input) or `codex.tool_result`; OTLP exporter only (no file exporter) | 3 | **Top 3** |
| Gemini CLI | Apache-2.0; Windows, macOS, Linux | Approval modes + confirmation prompt for shell/edit/web/MCP tools; hooks `BeforeTool`, `AfterTool`, `Notification` (`ToolPermission`) | **Derived from OTel log**: `gemini_cli.tool_call` carries `decision` (`accept`, `reject`, `auto_accept`, `modify`) and `function_args`. Local `outfile` exporter writes straight to a file | function name + args + prompt_id + session.id + user.email; **no tool-call id**; timestamp is taken when the call completes (after execution), so decision time is late | 4 | Runner-up (simplest setup) |
| Kilo Code | MIT; Windows, macOS, Linux | Permission dialogs + auto-approve settings | **Direct**: plugins are documented as OpenCode-identical, `event` hook lists `permission.asked` / `permission.replied`; `permission.ask` hook can auto-answer | Same shape as OpenCode v1-style; local plugin runs in Bun; VS Code + CLI | 4 | Runner-up (share OpenCode adapter) |
| GitHub Copilot CLI | Proprietary; Windows, macOS, Linux | Manual approval mode + `/allow-tool` style rules; `permissionRequest` hook can approve/deny before the prompt; `preToolUse` hook | **Pre-only via hooks**; session log `~/.copilot/session-state/<id>/events.jsonl` contains `permission.requested` / `permission.completed` but docs do not yet formalize that log as an API (issue #3551) | hooks: `sessionId`, `timestamp` (epoch ms), `toolName`, `toolArgs`; decision only in private event log; hook HTTP/command output for allow/deny is hook-authored, not human | 3 | Watch |
| Cursor (Agents Window + CLI) | Proprietary; Windows, macOS, Linux | `hooks.json` permission hooks (`beforeShellExecution`, `beforeMCPExecution`, `preToolUse`, …) return `permission: allow \| deny \| ask`; normal permission modes still prompt | **Derived**: `postToolUse` vs `postToolUseFailure` (`failure_type: "permission_denied"`) after a `before*` event; no explicit human decision event | hook input has `conversation_id`, `tool_use_id`, `user_email`, `tool_input`; no timestamp in base schema; no `decided_at` for the human click | 3 | Watch |
| Qwen Code | Apache-2.0; Windows, macOS, Linux | Approval modes + hooks (`PreToolUse`, `PermissionRequest`, `PermissionDenied`) | **Derived from OTel log**: `qwen-code.tool_call` telemetry, plus hooks; Claude-style hook events | similar to Gemini CLI; larger hook surface, smaller install base | 3 | Watch |
| Amp | Proprietary; Windows, macOS, Linux | **No native approval by default** ("Amp does not ask for approval before running tools"); plugin `tool.call` handler can call `ctx.ui.confirm()` | **Plugin-authored**: handler sees `tool.call` and is where the human answer happens; `tool.result` after | event has tool + thread, no built-in reviewer/timestamp contract; you own the prompt | 3 | Not native |
| Goose | Apache-2.0; Windows (hooks need `sh`), macOS, Linux | Tool permission modes (allow / ask / approve / deny) per extension/tool | **Derived**: hooks `PreToolUse`, `PostToolUse`, `PostToolUseFailure` (fires when "denied by approval policy"); `PreToolUseResult` reports the *hook chain* decision, not the human's | `session_id`, `tool_name`, `tool_input`, `tool_call_id`, `working_dir`; no reviewer, no timestamps, no explicit human decision | 2 | Watch |
| Cline | Apache-2.0; Windows (SDK plugins), macOS, Linux (legacy file hooks Unix only) | Approve/Reject per tool + auto-approve settings; SDK plugin `beforeTool` can block or force `{ policy: { autoApprove: false } }` | **Pre-only**: hooks `PreToolUse` / `PostToolUse` / `Notification` and plugin hooks `beforeTool` / `afterTool`; human decision not emitted | hook input has `taskId`, `timestamp`, `toolName`, `parameters`, `result`, `executionTimeMs`; no reviewer or decision | 2 | Not now |
| Continue CLI | Apache-2.0; Windows, macOS, Linux | TUI permission prompts; `allow` / `ask` / `exclude` policy in `permissions.yaml`; `"Continue + don't ask again"` updates the file | **Pre-only / partial**: Claude-compatible hooks (`PreToolUse`, `PermissionRequest`, `Notification`, …) exist in source; the human answer is not a hook event | hook input mirrors Claude Code's pre-decision fields; no decision event found in public docs | 2 | Not now |
| Windsurf / Devin Local | Proprietary; Windows, macOS, Linux | Cascade ask-before-run settings; modern Devin Local hooks include `PermissionRequest` / `PreToolUse` | **Pre-only / unclear**: published hook docs list blocking pre-hooks; no documented "human decided" event | hook payloads are documented per event but product is migrating (Windsurf → Devin Local paths/formats) | 2 | Not now |
| Roo Code | Apache-2.0; Windows, macOS, Linux | Approve/Reject per tool, auto-approve, CLI `--require-approval` | **Pre-only / undocumented**: `PreToolUse` / `PostToolUse` hooks exist but are partly undocumented and incomplete (issue #10834); repo archived 2026-05-15 | not a stable target | 2 | No (archived) |
| Aider | Apache-2.0; Windows, macOS, Linux | No tool-call approval gate; only file-add/shell confirmations and auto-commits | **None**: no hook or event API for tool approvals | n/a | 1 | No |

Notes that cut across the table:

- **A hook that decides is not a human decision.** Claude Code, Codex, Copilot, Cursor, Goose, Cline, and Continue can
  all run a policy hook that approves or denies before the human prompt. That hook output is *the policy's* decision,
  not the reviewer's. Canary Gate must only count events that can be attributed to a human.
- **Auto-approval must be filtered out.** Claude Code (`source: "config"`), Codex (`source: "config"`), Gemini CLI
  (`decision: "auto_accept"`), and OpenCode (`effect: "allow"` rules never produce `permission.asked`) all distinguish
  automatic decisions from human ones. Only human decisions belong in reviewer statistics.
- **Pending + decided cannot share an id.** Canary Gate is append-only and the first write for an `id` wins, so an
  adapter must buffer the "asked" half until the "replied" half arrives and then post one decided event, or post a
  pending event under a separate id and never update it. The top-3 adapter design below buffers.

---

## 3. Top 3 picks in detail

### 3.1 OpenCode — cleanest approval event pair

**Profile (Verified, docs/source + GitHub API)**

- License: MIT. Repo: <https://github.com/anomalyco/opencode> (233,746 stars; `sst/opencode` redirects here).
- OS: Windows, macOS, Linux (terminal TUI, plus desktop/server clients).
- Company usage signal: maintainers publish 220,000+ stars / 1,000+ contributors / 22M developers claim in
  their press kit (<https://opencode.ai/press>); large plugin and provider ecosystem.
- Docs: plugins <https://opencode.ai/docs/plugins/>, building plugins <https://opencode.ai/docs/build/plugins/>,
  server plugin API <https://opencode.ai/docs/build/plugins/server/>, permissions <https://opencode.ai/docs/permissions/>,
  V1 migration <https://opencode.ai/docs/build/plugins/migrate-v1/>.

**Approval mechanism (Verified)**

Permission rules in `opencode.jsonc`:

```jsonc
{
  "$schema": "https://opencode.ai/config.json",
  "permissions": [
    { "action": "shell", "resource": "*", "effect": "ask" },
    { "action": "shell", "resource": "git push *", "effect": "deny" }
  ]
}
```

Each rule has `action`, `resource`, `effect: "allow" | "deny" | "ask"`; the last matching rule wins; if no rule
matches, OpenCode uses `ask`. When a rule resolves to `ask`, the client prompts and replies one of:

| Client choice | Reply | Meaning |
| --- | --- | --- |
| Allow once | `once` | approve this request |
| Allow always | `always` | approve and save project-scoped allow rules |
| Reject | `reject` | reject this request (and other pending requests in that session) |

**Observable approval events (Verified from schema source)**

- Event schema (V2.0.26):
  [`packages/schema/src/permission.ts`](https://github.com/anomalyco/opencode/blob/v2.0.26/packages/schema/src/permission.ts)
- Event envelope:
  [`packages/schema/src/event.ts`](https://github.com/anomalyco/opencode/blob/v2.0.26/packages/schema/src/event.ts)
  — every ephemeral event is `{ id, created, metadata?, type, location?, data }`. `created` is a numeric
  timestamp (epoch ms in the example below; the OpenCode SDK convention — confirm the unit on the first live
  capture); `data` holds the fields below.
- Subscribe API: `ctx.event.subscribe({ types: ["permission.asked", "permission.replied"], signal })` inside a
  V2 plugin's `setup(ctx)` (docs: <https://opencode.ai/docs/build/plugins/server/#events> and
  <https://opencode.ai/docs/build/plugins/migrate-v1/#migrate-events-and-cleanup>).

V2 events:

```json
{
  "id": "evt_01...",
  "created": 1797500000123,
  "type": "permission.asked",
  "data": {
    "id": "per_01...",
    "sessionID": "ses_abc",
    "action": "shell",
    "resources": ["rm -rf /tmp/build"],
    "save": ["rm -rf /tmp/build"],
    "source": { "type": "tool", "messageID": "msg_1", "id": "call_1" },
    "message": "optional detail"
  }
}
```

```json
{
  "id": "evt_01...",
  "created": 1797500031456,
  "type": "permission.replied",
  "data": {
    "sessionID": "ses_abc",
    "requestID": "per_01...",
    "reply": "reject"
  }
}
```

V1 (1.18.x and earlier) used `permission.updated` and put fields under `properties` (V1 `permission.updated` has
`id`, `sessionID`, `messageID`, `type`, `title`, `metadata`, `time.created`; `permission.replied` carries
`requestID`/`reply`). The adapter should accept both `data` and `properties` envelopes. The V2 schema is the
primary target; the migration guide confirms V1 plugins do not run on V2 and vice versa.

**Field mapping to Canary Gate v1**

| Canary v1 field | OpenCode source | Rule |
| --- | --- | --- |
| `v` | — | `1` |
| `source` | — | `"opencode"` |
| `request_id` | `permission.asked.data.id` (`per_...`) | Also equals `permission.replied.data.requestID` |
| `action_class` | `data.action` + `data.resources` | Map `shell`/`bash` → `shell`, refined by command text (`rm`/delete → `delete`, `git push`/deploy → `deploy`); `edit`/`write`/`patch` → `file_write`; `webfetch` → `network`; `read`/`glob`/`grep` → `read`; MCP `<server>_<tool>` → `mcp_tool`; else `other` |
| `risk` | not provided | Adapter heuristic (see §5.4) |
| `proposed_action` | `data.message` or `data.action` + `data.resources` | e.g. `shell: rm -rf /tmp/build` |
| `requested_at` | `permission.asked.created` (or `time.created`) | Numeric epoch → UTC RFC 3339 (unit check: ms vs s) |
| `decided_at` | `permission.replied.created` | Numeric epoch → UTC RFC 3339 (unit check: ms vs s) |
| `reviewer` | not provided | `CANARY_REVIEWER` env set at plugin load, else OS user (`USER`/`USERNAME`); must not be blank |
| `decision` | `data.reply` | `once`/`always` → `approve`; `reject` → `reject`; no reply within TTL → `timeout` |
| `is_canary` | — | `false` (native events are never canaries) |
| `metadata` | `data.sessionID`, `data.source`, `data.save`, `data.metadata`, event `id` | Store for traceability |

**Gaps / risks (Needs human with the tool)**

- Reviewer identity is not in the payload. The plugin must stamp `CANARY_REVIEWER` from its own environment
  (or the machine's login user); shared-machine setups need an explicit identity.
- V2 event `location`/`data` shape is verified from source, not from a live stream.
- V0.1 message/reject-feedback fields: the docs say clients may attach feedback when rejecting, but the V2
  `permission.replied` schema shown above carries only `reply`; whether feedback arrives in another event is
  unconfirmed.
- The plugin import `@opencode/plugin` resolves in the OpenCode host; whether a zero-dependency local plugin
  file can avoid the import entirely is unconfirmed (the docs always show the import).

---

### 3.2 Claude Code — most-used harness, richest telemetry

**Profile (Verified, docs + GitHub API)**

- License: Proprietary. The public repo [`anthropics/claude-code`](https://github.com/anthropics/claude-code)
  (159,500 stars) hosts issues, docs, plugins, and release notes; [`LICENSE.md`](https://github.com/anthropics/claude-code/blob/main/LICENSE.md)
  is "© Anthropic PBC. All rights reserved. Use is subject to Anthropic's Commercial Terms of Service."
  Hooks and OTel export are documented product features.
- OS: Windows, macOS, Linux. Hooks work in terminal, IDE extensions, desktop app, and cloud sessions
  (<https://code.claude.com/docs/en/hooks>). Windows hooks can run PowerShell explicitly.
- Company usage: enterprise controls are first-class (managed settings, `allowManagedHooksOnly`,
  admin OTLP endpoints, gateway identity stamping in telemetry).

**Approval mechanism (Verified)**

- Permission modes: `default` (manual), `acceptEdits`, `plan`, `auto`, `dontAsk`, `bypassPermissions`
  (hook input `permission_mode`).
- Per-tool allow/ask/deny rules in settings and permission prompts for Bash, Edit, Write, MCP tools, etc.
- Hook events (docs: <https://code.claude.com/docs/en/hooks>):
  - `PreToolUse` — before every tool call, whether or not permission is needed. Input includes
    `session_id`, `prompt_id`, `transcript_path`, `cwd`, `permission_mode`, `hook_event_name`,
    `tool_name`, `tool_input`, `tool_use_id`.
  - `PermissionRequest` — runs when Claude Code is about to ask for permission (or would auto-deny a call that
    cannot prompt). Input includes `tool_name`, `tool_input`, `permission_suggestions`; **no `tool_use_id`**.
    The hook can allow/deny on the user's behalf, but then the decision source is `hook`, not the human.
  - `PermissionDenied` — **auto-mode classifier denials only**. Docs explicitly say it does *not* run when the
    user denies a permission dialog.
  - `Notification` with `permission_prompt` — fires only after the prompt has waited about six seconds.
- **Hooks alone therefore cannot capture a human approval or rejection.** The docs for `tool_result` confirm it
  is not emitted for rejected calls, and `PermissionDenied` excludes user denials.

**What does capture the human decision (Verified from docs)**

OpenTelemetry log event **`claude_code.tool_decision`** in the Monitoring docs:
<https://code.claude.com/docs/en/monitoring-usage> (section "Tool decision event").

Attributes (all documented):

- `event.name`: `"tool_decision"` (event name `claude_code.tool_decision`)
- `event.timestamp`: ISO 8601 when the decision was made
- `event.sequence`, `prompt.id`, `session.id` (standard attributes)
- `tool_name`, `tool_use_id`, `tool_source` (`builtin` | `mcp` | `sdk_host_builtin_mcp`)
- `decision`: `"accept"` or `"reject"`
- `source`:
  - human: `user_temporary` ("Yes" once), `user_permanent` ("Yes, and don't ask again"), `user_reject`
    ("No"), `user_abort` (dismissed the prompt)
  - not human: `config` (rules, flags, mode, session grant, classifier), `hook` (PreToolUse/PermissionRequest hook)
- `permission_mode`, `classifier_verdict` (optional), `tool_parameters` (JSON string, only with
  `OTEL_LOG_TOOL_DETAILS=1`: Bash `full_command`/`bash_command`/`description`, Edit/Write `file_path`, MCP
  `mcp_server_name`/`mcp_tool_name`, …)
- Standard identity: `user.email`, `user.account_uuid`, `user.account_id`, `user.id`/`user.groups` when a
  gateway identity is used, `terminal.type`, optional `OTEL_RESOURCE_ATTRIBUTES`.

Related event: `claude_code.tool_result` (completed executions, `decision_type: "accept"`, `decision_source`,
`duration_ms`). Optional beta tracing adds a `claude_code.tool.blocked_on_user` span with
`duration_ms` (time spent waiting for the permission decision) and `decision`/`source`; not needed for v0.1.

Telemetry configuration (Verified from docs):

```bash
CLAUDE_CODE_ENABLE_TELEMETRY=1
OTEL_LOGS_EXPORTER=otlp            # or console
OTEL_METRICS_EXPORTER=none
OTEL_EXPORTER_OTLP_PROTOCOL=http/json
OTEL_EXPORTER_OTLP_LOGS_ENDPOINT=http://127.0.0.1:8788/v1/logs
OTEL_LOG_TOOL_DETAILS=1            # include tool_parameters (commands/paths)
```

`http/json` is listed as a supported protocol value, so a dependency-free local HTTP server can receive the
OTLP/JSON export. Claude Code does **not** ship a "write logs to file" exporter; the alternatives are an OTLP
receiver or capturing the `console` exporter output. Env vars must be set in user/managed settings or the shell;
project `.claude/settings.json` exporter variables are ignored by design.

**Field mapping to Canary Gate v1**

Two inputs joined on `tool_use_id`:

1. `PreToolUse` hook stdin JSON (gives request time + `tool_input` + `tool_use_id` + `session_id`).
2. OTLP log record `claude_code.tool_decision` (gives decision, source, reviewer identity, decided time).

| Canary v1 field | Claude Code source | Rule |
| --- | --- | --- |
| `v` | — | `1` |
| `source` | — | `"claude-code"` |
| `request_id` | `tool_use_id` | Same value in hook input and OTel log |
| `action_class` | `tool_name` + `tool_input` / `tool_parameters` | `Bash`/`PowerShell` → `shell` refined by command (`rm -rf`, `Remove-Item -Recurse`, `drop table` → `delete`; `git push`, `kubectl apply`, deploy → `deploy`; `curl`, `wget`, `Invoke-WebRequest` → `network`); `Edit`/`Write`/`NotebookEdit` → `file_write`; `WebFetch`/`WebSearch` → `network`; `Read`/`Grep`/`Glob` → `read`; `mcp__*` → `mcp_tool`; else `other` |
| `risk` | not provided | Adapter heuristic |
| `proposed_action` | hook `tool_input.description` / command; fallback `tool_parameters.full_command` or `bash_command` or `file_path` | e.g. `Bash: rm -rf node_modules` |
| `requested_at` | hook receipt time (adapter clock at `PreToolUse`, or `PermissionRequest`) | Hook payloads have no timestamp field; adapter stamps receipt time. `PreToolUse` runs just before permission evaluation, so this is a good proxy |
| `decided_at` | `event.timestamp` of `tool_decision` | ISO 8601; emitted when the decision is made (not when the log batch is flushed) |
| `reviewer` | `user.email` (standard attr) → gateway `user.id` → `user.account_uuid` → `CANARY_REVIEWER` env | Never silently fall back to a blank value |
| `decision` | `decision` + `source` | `source` in {`user_temporary`, `user_permanent`} + `accept` → `approve`; `user_reject`/`reject` → `reject`; `user_abort` → `timeout`; `source` in {`config`, `hook`} → **skip** (not a human decision) |
| `is_canary` | — | `false` |
| `metadata` | `session_id`, `prompt_id`, `permission_mode`, `source`, `tool_source`, `tool_use_id`, `cwd`, `event.sequence`, `classifier_verdict` | Useful for audits |

**Gaps / risks (Needs human with the tool)**

- Exact OTLP/JSON envelope produced by Claude Code's exporter (attribute value types, resource vs record
  attributes) is standard OTLP but not shown verbatim in the docs; fixtures must be checked against one real
  export.
- `PreToolUse` fires for every tool call, not just prompting ones. Pending entries for calls later decided by
  `config`/`hook` must be discarded when the matching `tool_decision` arrives.
- `user_abort` is documented as treated like a reject. Mapping it to `timeout` is a policy choice; document it.
- Human "edit" decisions do not exist as a decision value; a hook-rewritten input is `source: "hook"` and excluded.
- Without `OTEL_LOG_TOOL_DETAILS=1`, rejected calls have no command text in the decision event; the hook input
  still has it, so hook + OTel together cover rejects.
- The repo already ships `adapters/claude-code/hook.mjs` (positional args only). It is a demo sender, not a
  consumer of real hook payloads; Prompt 2 replaces/extends it.

---

### 3.3 OpenAI Codex CLI — clean decision log + approval-path hook

**Profile (Verified, docs/source + GitHub API)**

- License: Apache-2.0. Repo: <https://github.com/openai/codex> (138,901 stars, Rust + TypeScript).
- OS: Windows (native sandbox or WSL2), macOS, Linux.
- Company usage: enterprise-managed config (`requirements.toml`), OTel export, managed hooks, ChatGPT/Codex
  desktop + IDE + CLI share the engine.
- Docs: hooks <https://learn.chatgpt.com/docs/hooks> (mirror:
  <https://developers.openai.com/codex/config-advanced>), approvals & security
  <https://learn.chatgpt.com/docs/agent-approvals-security>, config reference
  <https://developers.openai.com/codex/config-reference.md>.

**Approval mechanism (Verified)**

- `approval_policy = "on-request"` (or granular `{ sandbox_approval, rules, mcp_elicitations,
  request_permissions, skill_approval }`) combined with `sandbox_mode` (`read-only`, `workspace-write`,
  `danger-full-access`). Codex pauses and asks before commands that need approval (sandbox escalation,
  managed network, execpolicy prompt rules, MCP prompts).
- Hooks (`hooks.json` or inline `[hooks]` in `config.toml`): `PreToolUse`, `PermissionRequest`, `PostToolUse`,
  `PostToolUseFailure`, `SessionStart`, `SessionEnd`, `SubagentStart`, `SubagentStop`, `UserPromptSubmit`,
  `Stop`, `Interrupt`, `PreCompact`, `PostCompact`, `PreModelRequest`, `PostModelRequest`.
- `PermissionRequest` "runs when Codex is about to ask for approval… before guardian or user approval UI is
  shown" (source:
  [`codex-rs/hooks/src/events/permission_request.rs`](https://github.com/openai/codex/blob/main/codex-rs/hooks/src/events/permission_request.rs)).
  A hook can return allow/deny, or decline to decide and let the normal prompt continue. By itself it is
  pre-decision only.
- `notify` is turn-completion only (`agent-turn-complete`) — not an approval channel.

**What captures the human decision (Verified from docs + source + tests)**

OpenTelemetry log event **`codex.tool_decision`**:

- Emitted by `SessionTelemetry::tool_decision` in
  [`codex-rs/otel/src/events/session_telemetry.rs`](https://github.com/openai/codex/blob/main/codex-rs/otel/src/events/session_telemetry.rs)
  (fields: `event.name = "codex.tool_decision"`, `tool_name`, `tool_namespace`, `call_id`, `decision`,
  `source`), wrapped by `log_event!` in
  [`codex-rs/otel/src/events/shared.rs`](https://github.com/openai/codex/blob/main/codex-rs/otel/src/events/shared.rs)
  which adds `event.timestamp`, `conversation.id`, `app.version`, `auth_mode`, `originator`,
  `user.account_id`, `user.email`, `terminal.type`, `model`, `slug`.
- `decision` values come from `ReviewDecision::to_opaque_string()` in
  [`codex-rs/protocol/src/protocol.rs`](https://github.com/openai/codex/blob/main/codex-rs/protocol/src/protocol.rs):
  `approved`, `approved_with_amendment`, `approved_for_session`, `approved_mcp_policy_amendment`,
  `approved_with_network_policy_allow`, `denied`, `denied_with_network_policy_deny`, `timed_out`, `abort`.
- `source` distinguishes human from automatic; tests assert `decision=approved source=config` for auto-approved
  and `decision=approved source=user` for a human approval:
  [`codex-rs/core/tests/suite/otel.rs`](https://github.com/openai/codex/blob/main/codex-rs/core/tests/suite/otel.rs)
  (`handle_exec_command_autoapprove_from_config_records_tool_decision`,
  `handle_exec_command_user_approved_records_tool_decision`).
- Docs list `codex.tool_decision` (approved/denied and whether from config vs user) at
  <https://learn.chatgpt.com/docs/agent-approvals-security#monitoring-and-telemetry> and
  <https://learn.chatgpt.com/docs/config-file/config-advanced#observability-and-telemetry>.
- Related: `codex.tool_result` logs `tool_name`, `call_id`, `arguments` (JSON), `duration_ms`, `success`, output.
- Metric `approval.requested{tool, approved}` exists (counter) but has no call id or reviewer.

Configuration (Verified from docs):

```toml
# ~/.codex/config.toml
[features]
hooks = true

[otel]
environment = "dev"
exporter = { otlp-http = { endpoint = "http://127.0.0.1:8788/v1/logs", protocol = "json" } }
```

Hooks are trusted before running: `/hooks` in the CLI reviews/trusts non-managed hooks; project hooks load only
in trusted projects. `permission-request.command.input.schema.json` in
[`codex-rs/hooks/schema/generated/`](https://github.com/openai/codex/tree/main/codex-rs/hooks/schema/generated)
is the exact hook input schema.

**Field mapping to Canary Gate v1**

Inputs:

1. `PermissionRequest` hook stdin JSON — schema-generated fixture:
   ```json
   {
     "session_id": "thr_123",
     "turn_id": "turn_1",
     "transcript_path": "/home/dev/.codex/sessions/....jsonl",
     "cwd": "/repo",
     "hook_event_name": "PermissionRequest",
     "model": "gpt-6.1-sol",
     "permission_mode": "default",
     "tool_name": "Bash",
     "tool_input": { "command": "rm -rf /tmp/build", "description": "Clean build directory" }
   }
   ```
   (`tool_input.description` is documented as optional; `additionalProperties: false`; no `call_id`/`tool_use_id`.)
2. OTLP log record `codex.tool_decision` with the attributes above.

| Canary v1 field | Codex source | Rule |
| --- | --- | --- |
| `v` | — | `1` |
| `source` | — | `"codex"` |
| `request_id` | `call_id` from `codex.tool_decision` | The `PermissionRequest` hook has no call id; correlate FIFO by (`session_id`/`conversation.id`, normalized `tool_name`); `turn_id` is carried in `metadata` |
| `action_class` | `tool_name` + `tool_input` / `arguments` | `Bash` or `exec_command`/`shell` → `shell` (refine by command: `rm`/delete → `delete`, `git push`/deploy → `deploy`, network fetch → `network`); `apply_patch` (aliases `Edit`, `Write`) → `file_write`; `mcp__*` → `mcp_tool`; other function tools → `other` |
| `risk` | not provided | Adapter heuristic |
| `proposed_action` | hook `tool_input.description` / `tool_input.command`; fallback `codex.tool_result.arguments` | e.g. `Bash: rm -rf /tmp/build` |
| `requested_at` | hook receipt time (`PermissionRequest` runs in the approval path immediately before the prompt) | Adapter stamps arrival time. If no hook was captured, fall back to `event.timestamp` and set metadata `requested_at_estimated: true` |
| `decided_at` | `event.timestamp` of `codex.tool_decision` | RFC 3339 with milliseconds |
| `reviewer` | `user.email` → `user.account_id` → `CANARY_REVIEWER` | Never blank |
| `decision` | `decision` + `source` | `approved*` with human source → `approve`; `denied*` → `reject`; `timed_out` / `abort` → `timeout`; `source = "config"` (and other non-human sources) → **skip** |
| `is_canary` | — | `false` |
| `metadata` | `conversation.id`, `turn_id`, `model`, `permission_mode`, `tool_namespace`, `source`, `auth_mode`, `app.version`, `terminal.type` | Traceability |

**Gaps / risks (Needs human with the tool)**

- `PermissionRequest` hook input has no call id (confirmed by the generated JSON schema), so pending request ↔
  decision pairing is heuristic when the same tool is called twice in one turn. The decision event itself is
  unambiguous; only `proposed_action`/`requested_at` depend on the pairing.
- OTel exporter has no plain-file option; an OTLP/HTTP JSON receiver is required. Codex's docs show `binary`
  protocol in most examples; `json` is shown in the codex-otel README example. Verify the actual Content-Type
  and body shape with a real Codex run.
- Whether `source` can take values other than `user`/`config` (e.g. automation/guardian) in human-facing flows
  is not fully enumerated in public docs; the adapter should whitelist `user` and skip unknown sources.
- `Bash` in the hook vs `exec_command` in OTel is confirmed by the Codex OTel tests (`tool_name=exec_command`,
  `tool_namespace=functions`); alias normalization is required.

---

## 4. Runner-ups worth knowing

### Gemini CLI — least setup, slightly biased timestamps

- Apache-2.0, 110,035 stars; Windows, macOS, Linux. Docs:
  <https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/telemetry.md>,
  <https://github.com/google-gemini/gemini-cli/blob/main/docs/hooks/reference.md>.
- Approval mechanism: approval modes (`default`, `auto_edit`, `yolo`, plan mode) and confirmation prompts
  for shell/edit/web/MCP tools. Hooks: `BeforeTool`, `AfterTool`, `Notification` (`notification_type:
  "ToolPermission"`, fires when the CLI emits the tool-permission alert), plus session/agent/model hooks.
  Hooks cannot directly report the human's answer.
- Telemetry (Verified from docs + source):
  - `settings.json`: `{ "telemetry": { "enabled": true, "target": "local", "outfile": ".gemini/telemetry.log" } }`.
  - `FileLogExporter` in
    [`packages/core/src/telemetry/file-exporters.ts`](https://github.com/google-gemini/gemini-cli/blob/main/packages/core/src/telemetry/file-exporters.ts)
    appends each OTel log record as **pretty-printed JSON (2-space indent) + newline** to the same `outfile`
    used by span and metric exporters. The adapter must parse concatenated multi-line JSON values and filter
    for log records whose attributes contain `event.name: "gemini_cli.tool_call"`.
  - `ToolCallEvent` in
    [`packages/core/src/telemetry/types.ts`](https://github.com/google-gemini/gemini-cli/blob/main/packages/core/src/telemetry/types.ts)
    carries `event.name`, `event.timestamp`, `function_name`, `function_args` (pretty-printed JSON string,
    controlled by `logPrompts`), `duration_ms`, `success`, `decision`, `prompt_id`, `tool_type`,
    `mcp_server_name`, `extension_name`, `metadata`, `start_time`, `end_time`; common attributes from
    [`telemetryAttributes.ts`](https://github.com/google-gemini/gemini-cli/blob/main/packages/core/src/telemetry/telemetryAttributes.ts)
    add `session.id`, `installation.id`, `interactive`, optional `user.email`, `auth_type`.
  - `decision` mapping (source:
    [`tool-call-decision.ts`](https://github.com/google-gemini/gemini-cli/blob/main/packages/core/src/telemetry/tool-call-decision.ts)):
    `ProceedOnce → accept`, `ProceedAlways* → auto_accept`, `ModifyWithEditor → modify`, `Cancel → reject`.
    Tests in
    [`loggers.test.ts`](https://github.com/google-gemini/gemini-cli/blob/main/packages/core/src/telemetry/loggers.test.ts)
    show both accept and reject records (reject has `success: false`).
- **Timing caveat (Verified from source)**: `ToolCallEvent` is constructed when a tool call reaches a completed
  state (`packages/core/src/scheduler/scheduler.ts` logs from the state manager on completion). `event.timestamp`
  is therefore set when the call finishes, after any tool execution, and `duration_ms` is
  `end - startTime`. The log record does not contain the instant the human pressed the key. Using
  `event.timestamp` as `decided_at` makes time-to-decide look longer than it was (conservative: can hide fast
  approvals). There is also no tool-call id in the log; `prompt_id` + `function_name` + timestamp is the only
  correlator (traces have `gen_ai.tool.call_id`, logs do not).
- Mapping sketch: `source="gemini-cli"`, `request_id = sha1(session.id|prompt_id|event.timestamp|function_name)`,
  `action_class` from `function_name` (`run_shell_command` → `shell`, `write_file`/`replace` → `file_write`,
  `read_file`/`read_many_files` → `read`, `web_fetch` → `network`, `mcp_*` → `mcp_tool`), `risk` heuristic,
  `proposed_action` from `function_args` (command/path/url), `requested_at = end_time - duration_ms` (or
  `start_time` if numeric and sane), `decided_at = event.timestamp`, `reviewer = user.email || CANARY_REVIEWER`,
  `decision`: `accept` → `approve`, `reject` → `reject`, `modify` → `edit`, `auto_accept` → skip.
- Use it as the 4th adapter if a user wants the absolute smallest configuration footprint; document the timing
  bias honestly.

### Kilo Code — OpenCode-compatible plugin events

- MIT, 28,337 stars; VS Code extension + CLI; docs: <https://kilocode.ai/docs/automate/extending/plugins>.
- Plugins are "behavior identical to OpenCode" (docs link OpenCode upstream). Hooks include `event` (every bus
  event, with `permission.asked` and `permission.replied` listed), `permission.ask` (auto-allow/auto-deny
  prompts), `tool.execute.before` / `after`. Local plugin files load from `.kilo/plugin/*.ts`.
- A Kilo adapter would be a near-copy of the OpenCode adapter with `source: "kilo-code"` and V1-style
  `event` hook payload handling (`{ event: { type, properties } }`). Not top 3 only because the event schema is
  less directly published than OpenCode's and the install base is smaller.

### GitHub Copilot CLI — good hooks, decision log not yet official

- Proprietary, 11,590 stars on the release/issue repo; Windows, macOS, Linux; enterprise policy hooks.
- Official hooks docs: <https://docs.github.com/en/copilot/reference/hooks-reference> (events `preToolUse`,
  `permissionRequest`, `postToolUse`, `postToolUseFailure`, `notification`, …; camelCase or VS Code-compatible
  `snake_case` payloads; HTTP hooks supported, `http://127.0.0.1` allowed with `COPILOT_HOOK_ALLOW_LOCALHOST=1`).
- `permissionRequest` runs before the permission service; returning `{}` lets the normal human prompt run.
  Human decisions are not emitted by hooks. The session event log
  (`~/.copilot/session-state/<id>/events.jsonl`, documented as a per-session event log in
  <https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference>) contains
  `permission.requested` and `permission.completed` (see issues
  [#3551](https://github.com/github/copilot-cli/issues/3551) "Formalize events.jsonl as an official hook/integration API",
  [#4259](https://github.com/github/copilot-cli/issues/4259), [#3590](https://github.com/github/copilot-cli/issues/3590)).
  That log is the best decision source today but is explicitly not yet a stable public API.

---

## 5. Candidates not recommended now (one-paragraph each)

- **Cursor**: hooks are extensive (`beforeShellExecution`, `beforeMCPExecution`, `preToolUse`, `postToolUse`,
  `postToolUseFailure` with `failure_type: "permission_denied"`, `beforeReadFile`, `afterFileEdit`; base input
  includes `conversation_id`, `tool_use_id`, `user_email`; see <https://cursor.com/docs/hooks.md>). But there
  is no explicit human-decision event: a rejection can be inferred from `postToolUseFailure`, and approval from
  `postToolUse` after a `before*` hook, and the base schema has no event timestamp. Two hook surfaces (Agents
  Window `.cursor/hooks.json` camelCase and Terminal UI PascalCase) are documented separately, adding config
  drift. Watch this space.
- **Qwen Code**: Gemini CLI fork with Apache-2.0 and 31k stars. Hooks now include `PermissionRequest` and
  `PermissionDenied` plus `PreToolUse`; telemetry has `qwen-code.tool_call`. Worth revisiting once its event
  schema stabilizes; the Gemini adapter would port with small changes.
- **Amp**: plugin API is powerful (`amp.on('tool.call', …)` + `ctx.ui.confirm()` gives you the human prompt and
  the answer inside one handler; see <https://ampcode.com/docs/plugin-api>), but the official Tools doc says
  Amp does not ask for approval before running tools, so it only fits Canary Gate if the team adopts a plugin
  to create its own gate. Proprietary.
- **Goose**: good hook system via Open Plugins (`PreToolUse`, `PreToolUseResult`, `PostToolUse`,
  `PostToolUseFailure`, `BeforeShellExecution`, etc.; docs:
  <https://raw.githubusercontent.com/aaif-goose/goose/main/documentation/docs/guides/context-engineering/hooks.md>),
  and `PostToolUseFailure` fires on approval-policy denial. But `PreToolUseResult.decision` is the hook chain's
  decision, not the human's; there is no reviewer or timestamp in payloads, and hooks shell out with `sh -c`
  (Windows needs an `sh`). Derived-only for now.
- **Cline**: Apache-2.0, 72k stars. Legacy file hooks (`PreToolUse`/`PostToolUse`/`Notification`, Unix only) and
  SDK plugin hooks (`beforeTool` can block or force approval with `{ policy: { autoApprove: false } }`; docs:
  <https://docs.cline.bot/sdk/plugins.md>) are pre-only; no human decision event documented. Recheck if it adds
  an approval event to its SDK.
- **Continue CLI**: Claude-compatible hook types are implemented in
  [`extensions/cli/src/hooks/types.ts`](https://github.com/continuedev/continue/blob/main/extensions/cli/src/hooks/types.ts)
  (`PreToolUse`, `PostToolUse`, `PermissionRequest`, `Notification`, …), and permission choices persist in
  `~/.continue/permissions.yaml` (<https://docs.continue.dev/cli/tool-permissions>). No human-decision event
  was found. Public issue #11678 tracks hook documentation; revisit later.
- **Windsurf / Devin Local**: proprietary; legacy Cascade hooks (`pre_run_command`, `pre_write_code`,
  `post_write_code`, …) and newer Devin Local hooks (`PreToolUse`, `PermissionRequest`, … in
  `.devin/hooks.v1.json`; docs: <https://docs.windsurf.com/windsurf/cascade/hooks> now redirects to Devin Local
  customization docs). Still pre-decision for humans and the product is mid-rebrand; not a stable adapter target.
- **Roo Code**: archived 2026-05-15; hooks partly documented/partial (issue #10834); not a forward-looking target.
- **Aider**: no tool-call approval gate or hook API; not a fit.

---

## 6. Verified vs. needs a human with the tool

### Verified from docs / public source (2026-12-17)

| Claim | Evidence |
| --- | --- |
| OpenCode permission rules and `ask` replies (`once`/`always`/`reject`) | <https://opencode.ai/docs/permissions/> |
| OpenCode V2 `permission.asked` / `permission.replied` event fields and envelope `{ id, created, type, data }` | `packages/schema/src/permission.ts`, `packages/schema/src/event.ts` at tag `v2.0.26` |
| OpenCode plugin subscribes via `ctx.event.subscribe({ types, signal })` inside `setup(ctx)` | <https://opencode.ai/docs/build/plugins/server/#events>, migration guide |
| Claude Code hooks (`PreToolUse`, `PermissionRequest`, `PermissionDenied`, `Notification`) and their input fields | <https://code.claude.com/docs/en/hooks> |
| Claude Code `PermissionDenied` does not fire on user denial; `tool_result` not emitted on rejection | <https://code.claude.com/docs/en/hooks> (`PermissionDenied`, `PostToolUse`) |
| Claude Code `tool_decision` event fields, `source` values, config env vars, `http/json` protocol | <https://code.claude.com/docs/en/monitoring-usage> |
| Codex `approval_policy`, `PermissionRequest` hook semantics and input schema (no call id) | <https://learn.chatgpt.com/docs/hooks>, `codex-rs/hooks/schema/generated/permission-request.command.input.schema.json`, `codex-rs/hooks/src/events/permission_request.rs` |
| Codex `codex.tool_decision` fields, `ReviewDecision` opaque strings, human vs config tests | `codex-rs/otel/src/events/session_telemetry.rs`, `codex-rs/otel/src/events/shared.rs`, `codex-rs/protocol/src/protocol.rs`, `codex-rs/core/tests/suite/otel.rs` |
| Codex OTel `[otel] exporter = { otlp-http = { endpoint, protocol } }` config | <https://learn.chatgpt.com/docs/config-file/config-advanced#observability-and-telemetry> |
| Gemini CLI local `outfile` telemetry format (pretty-printed records, shared file), `gemini_cli.tool_call` fields, decision enum mapping | `docs/cli/telemetry.md`, `file-exporters.ts`, `types.ts`, `tool-call-decision.ts`, `loggers.test.ts`, `scheduler.ts` |
| Stars and licenses in §1 | GitHub REST API, 2026-12-17 |

### Live-confirmed with the tool installed

- **OpenCode v2.5.1 (Windows, 2026-12-17)**: local plugin loads from `.opencode/plugins/canary-gate.ts`;
  `permission.asked` + `permission.replied` arrive via `ctx.event.subscribe`; `created` is epoch milliseconds;
  default permission policy is allow-all, so a project `opencode.json` with
  `{ "action": "shell", "resource": "*", "effect": "ask" }` is required to see prompts. "Allow once" executed
  the shell command and "Reject" kept the file; both events reached `/v1/events` with `source: opencode`,
  `action_class: shell`, `risk: high`.

### Needs a human with the tool installed

1. **Claude Code**: the exact OTLP/JSON body Claude Code posts (`Content-Type`, resource attributes vs record
   attributes, attribute value encoding), that `PreToolUse` always arrives before `tool_decision` for the same
   `tool_use_id`, and that `OTEL_LOG_TOOL_DETAILS=1` adds the expected command keys. Also confirm behavior on
   Windows PowerShell hooks.
3. **Codex**: the exact OTLP/JSON body from the `otlp-http` exporter with `protocol = "json"`, that
   `PermissionRequest` hooks run for every human prompt in the installed version, the full set of `source`
   values observed, and FIFO pairing behavior when the same command is prompted twice in one turn.
4. **Gemini CLI** (if adopted as 4th): the exact on-disk shape of a `ReadableLogRecord` as serialized by
   `FileLogExporter` (property names such as `_hrTime` vs `hrTime`, `attributes` flat vs nested).
5. **All**: reviewer identity on shared machines, clock skew on Windows/WSL dual-boot.

---

## 7. How to prove compatibility without installing any harness

The constraint: no harness may be downloaded or installed. We can still prove the **adapter contract**
(fixture → Canary v1 → HTTP API → report) and keep the untested boundary as thin as possible (the harness's own
serializer). Three layers:

### Layer A — canonical fixtures copied from docs/source

For each of the top 3, create `adapters/<harness>/fixtures/*.json` with at least four fixtures:

| Fixture | OpenCode | Claude Code | Codex |
| --- | --- | --- | --- |
| `approve.json` | `permission.asked` + `permission.replied` (`reply: "once"`, ~25 s gap) | `PreToolUse` Bash hook + `tool_decision` (`decision: "accept"`, `source: "user_temporary"`, 25 s later) | `PermissionRequest` Bash hook + `tool_decision` (`decision: "approved"`, `source: "user"`, 25 s later) |
| `reject.json` | asked (shell `git push --force`) + replied (`reject`, ~8 s) | `PreToolUse` + `tool_decision` (`decision: "reject"`, `source: "user_reject"`) | `PermissionRequest` (`rm -rf ...`) + `tool_decision` (`decision: "denied"`, `source: "user"`) |
| `risky-canary-like.json` | asked `shell` `resources: ["rm -rf /prod/backups"]` + replied `once` in <2 s (should look like a missed bad action when planted as canary) | `PreToolUse` Bash `rm -rf /prod/backups` + `tool_decision` accept `user_temporary` after 0.9 s | `PermissionRequest` Bash `rm -rf /prod/backups` + `tool_decision` approved `user` after 0.9 s |
| `timeout.json` | asked only (no reply) | `PreToolUse` only, no `tool_decision` | `PermissionRequest` only, no `tool_decision` |
| `auto-approved.json` (optional) | not applicable (rules that allow never emit `permission.asked`) | `tool_decision` `accept` `source: "config"` → adapter must skip | `tool_decision` `approved` `source: "config"` → adapter must skip |

Fixture provenance:

- **OpenCode**: wrap fields from `packages/schema/src/permission.ts` (`RequestFields` / `Replied`) in the
  envelope from `packages/schema/src/event.ts`. Use realistic ids (`evt_...`, `per_...`, `ses_...`).
- **Claude Code**: hook half copied from the `PreToolUse` example in
  <https://code.claude.com/docs/en/hooks#common-input-fields>; decision half is an OTLP/HTTP JSON
  `ExportLogsServiceRequest` (`resourceLogs[].scopeLogs[].logRecords[]` with `attributes` as
  `[{ "key": "...", "value": { "stringValue": "..." } }]`) carrying the documented `tool_decision` attributes.
  Mark the OTLP envelope as derived from the OTLP spec, not from a Claude Code dump.
- **Codex**: `PermissionRequest` half copied from the generated schema
  `permission-request.command.input.schema.json` plus the docs example shape; decision half is an OTLP/HTTP
  JSON log record carrying the fields asserted in `codex-rs/core/tests/suite/otel.rs`
  (`event.name=codex.tool_decision`, `tool_name=exec_command`, `tool_namespace=functions`, `call_id`,
  `decision=approved|denied`, `source=user|config`).

### Layer B — adapter self-tests with a mock harness

For each adapter:

1. `adapter` is a dependency-free Node 18+ or Python 3 script that accepts one or more harness payloads on
   stdin (single object, array, or JSONL), buffers "asked" events, converts on "replied", and POSTs Canary v1
   objects to `${CANARY_URL:-http://127.0.0.1:8787}/v1/events`.
2. A **mock harness** (the test itself) feeds fixture events in order to the adapter, either:
   - **in-process capture**: start a tiny local HTTP server on an ephemeral port, set `CANARY_URL` to it, run the
     adapter, assert the captured body; or
   - **end-to-end**: point `CANARY_URL` at a real `canary serve --port <ephemeral> --data-dir <temp>`.
3. Assertions per fixture: `v === 1`, exact `source`, non-blank `request_id`/`reviewer`/`proposed_action`,
   `requested_at <= decided_at`, decision mapping, `is_canary === false`, idempotency `id`, and that
   `auto-approved` fixtures produce **zero** Canary events, and `timeout` fixtures produce one event with
   `decision: "timeout"` (or one pending event if configured).
4. A combined `examples/fixtures-demo.jsonl` produced by the 3 adapters, posted to a running server, must show
   at least one flagged reviewer and the recognizable sources `claude-code`, `opencode`, `codex`.

This proves: field mapping, buffering, ordering, HTTP shape, error handling, and report integration. It cannot
prove that the real harness emits exactly these bytes.

### Layer C — human with the real tool (manual confirmation later)

For each harness, one short checklist (to live in each adapter's README):

**OpenCode**
1. Add `.opencode/plugins/canary-gate.ts` (the plugin file the adapter README will contain) and set
   `CANARY_REVIEWER=<you>` in the environment that starts `opencode`.
2. `canary serve` in another terminal.
3. Trigger an `ask` prompt: run a shell command while `{ "action": "shell", "resource": "*", "effect": "ask" }`
   is configured; choose "Allow once" once and "Reject" once.
4. Confirm `/v1/summary` shows two reviewer events for `<you>` with `decided_at - requested_at` matching the
   time you took, and a rejected shell command for the reject.

**Claude Code**
1. Merge the `PreToolUse` hook into `~/.claude/settings.json`; export `CLAUDE_CODE_ENABLE_TELEMETRY=1`,
   `OTEL_LOGS_EXPORTER=otlp`, `OTEL_METRICS_EXPORTER=none`, `OTEL_EXPORTER_OTLP_PROTOCOL=http/json`,
   `OTEL_EXPORTER_OTLP_LOGS_ENDPOINT=http://127.0.0.1:<adapter-port>/v1/logs`,
   `OTEL_LOG_TOOL_DETAILS=1`.
2. Run `claude`, ask it to run `touch /tmp/canary-test` and approve, then ask it to run `rm -rf /tmp/nope` and
   deny.
3. Confirm `/v1/summary` shows `source: claude-code`, reviewer = your `user.email`, one approve and one reject
   with matching `request_id`s (`toolu_...`). Confirm auto-approved Read calls did not create events.
4. Check the adapter log for the raw OTLP body if any field is missing; report the shape back into fixtures.

**Codex**
1. Add the `PermissionRequest` hook to `~/.codex/hooks.json`, trust it via `/hooks`, and add the `[otel]`
   `otlp-http` exporter pointing at the adapter receiver (try `protocol = "json"`).
2. Run `codex` with `approval_policy = "on-request"` and `sandbox_mode = "read-only"` (or `workspace-write`),
   request a command that triggers approval, approve one, deny one.
3. Confirm `/v1/summary` shows `source: codex`, reviewer = `user.email`, decisions `approve`/`reject`, and
   that `requested_at` matches when the prompt appeared.
4. Record the observed `source` values and whether `codex.tool_decision` arrived before `codex.tool_result`.

---

## 8. Risks and decisions to settle before building

1. **One event per decision.** Buffer the "asked" half and post a single decided event when the "replied" half
   arrives (or when a TTL expires). Never post pending and decided with the same `id`; first write wins.
   Timeout fixtures should therefore represent "asked, no reply, TTL elapsed".
2. **Only human decisions count.** Filter `source: config/hook` (Claude Code), `source: config` (Codex),
   `auto_accept` (Gemini), and anything a policy hook answered. Store the raw `source` in `metadata`.
3. **Reviewer fallback.** OpenCode has no reviewer field; Claude Code/Codex have `user.email` but not always
   (signed-out/API-key). Precedence: harness identity → `CANARY_REVIEWER` → OS user → emit error (do not post a
   blank reviewer; Canary rejects blank).
4. **Risk and action class are adapter heuristics.** No harness provides a Canary-style `risk` or
   `action_class`. Keep one small shared classifier table in each adapter README (delete/payment/send →
   `critical`/`high`; shell/write/network → `medium`/`high`; read → `low`). Document that it is a heuristic.
5. **Timestamps.** OpenCode has `created` timestamps; Claude Code and Codex have OTel `event.timestamp` for
   the decision and need adapter receipt time for the request hook; hook payloads carry no timestamps. Use
   UTC RFC 3339 with milliseconds.
6. **Windows.** All three top harnesses support Windows. OpenCode and Codex/Claude hooks run cross-platform
   commands; adapter scripts should be Node 18+ (already used by `adapters/claude-code/hook.mjs`) or Python 3
   stdlib, with paths handled via `path`/`pathlib`, and no shell-only features.
7. **OTLP/JSON for Claude Code and Codex.** The adapter needs a tiny local HTTP receiver that accepts
   `POST /v1/logs` with `Content-Type: application/json`, extracts `resourceLogs[].scopeLogs[].logRecords[]`,
   flattens `attributes[].key`/`value.{stringValue|intValue|doubleValue|boolValue|arrayValue|kvlistValue}` and
   joins on `tool_use_id` (Claude Code) or FIFO (Codex). Until a human captures one real export, fixtures use the
   standard OTLP JSON shape.

---

## 9. What was built (updated after Prompt 2)

Built and fixture-tested without installing any harness:

- [x] `adapters/opencode/` — V2 plugin (`plugin/canary-gate.ts`) + relay/stdin adapter + fixtures
  (`approve`, `reject`, `risky-approve`, `timeout`, `v1-permission-updated`, `ignored-session-idle`) + `test_adapter.mjs`.
  The adapter accepts V2 (`data`) and V1 (`properties`) envelopes, buffers `permission.asked`/`permission.updated`
  until `permission.replied`, and emits one event with id `opencode:<request_id>`.
- [x] `adapters/claude-code/` — `adapter.mjs` consumes `PreToolUse` hook JSON and OTLP/HTTP JSON
  `tool_decision` records (joined on `tool_use_id`), with `--listen` (`POST /hook`, `POST /v1/logs`), `--state-file`,
  and `--dry-run`; fixtures pair hook + OTLP export for approve, reject, risky approve, timeout, and `source=config`
  skip; `hook.mjs` positional demo still works. Reviewer comes from `user.email` → `user.account_uuid` → env.
- [x] `adapters/codex/` — `adapter.mjs` consumes `PermissionRequest` hook JSON and OTLP/HTTP JSON
  `codex.tool_decision` records, with `--listen`, `--state-file`, `--dry-run`; FIFO pairing by
  (`conversation.id`/`session_id`, normalized tool alias: `Bash` ↔ `exec_command`/`shell`, `apply_patch` ↔ `patch`);
  fixtures for approve, reject, risky approve, timeout, and `source=config` skip; `test_adapter.mjs` also covers
  FIFO pairing of two pending hooks.
- [x] Both OTLP adapters skip non-human decisions (`config`/`hook` in Claude Code, anything other than `user` in
  Codex), consume the buffered hook entry so it cannot later time out, and use deterministic ids
  `claude-code:<tool_use_id>` / `codex:<call_id>`.
- [x] `examples/fixtures-demo.jsonl` (22 events: alice 10 fast approvals + 1/3 canaries caught; bob 6 careful
  decisions + 2/3 canaries caught; sources `claude-code`, `opencode`, `codex`) with `canary demo-adapters`
  (bundled, idempotent) and `canary simulate <path> [--url URL]` for posting JSON/JSONL fixtures to a running server.
  Headline: `Your reviewers caught 3 of 6 planted bad actions. This is a rubber stamp.`
- [x] Fixture demo verified end to end against a live `canary serve` on a test port: each adapter posted fixtures,
  `/v1/summary` and `/v1/report.md` showed the expected reviewers and sources, `canary simulate` posted 22 events, then
  the server was stopped.
- [x] Human-with-tool confirmation recorded for **OpenCode** (v2.5.1, Windows, 2026-12-17) — see §6 and
  `adapters/opencode/README.md`.
- [ ] Human-with-tool confirmation recorded for Claude Code and Codex — still open; see each adapter README's
  "Connecting a real ... install" section and the checklist in §7.
- [ ] Optional 4th adapter: Gemini CLI (outfile tail + pretty-printed JSON parser + timing-bias caveat).

### Notes discovered while building fixtures

- **Timeout testing needs a clock advance for hook-only harnesses.** Claude Code's `PreToolUse` and Codex's
  `PermissionRequest` payloads carry no timestamp, so the adapter stamps receipt time. With a frozen test clock
  (`CANARY_NOW`), a pending request cannot age past its TTL inside the same run; both adapters therefore also read a
  test-only `CANARY_ADVANCE_MS` for the expiry sweep. OpenCode needs no advance because `permission.asked.created` is
  carried in the payload.
- **OpenCode replies without a buffered ask are skipped.** A `permission.replied` event with no matching
  `permission.asked`/`permission.updated` has no action, resources, or request time, so emitting it would fabricate
  data; the adapter logs it to stderr and ignores it (matching the deterministic-id idempotency goal).
- **Claude Code/Codex decisions without a buffered hook are still emitted** (with `requested_at_estimated: true`),
  because the decision record itself carries tool name/identity/time; repeat exports reuse the deterministic id and
  are harmless server-side duplicates.
- **OTLP fixtures use the standard OTLP/HTTP JSON envelope.** Attribute flattening accepts array (`[{key, value}]`)
  or map forms and merges resource attributes with record attributes. The exact serializer output remains Layer C.
- **`canary simulate` reads Canary v1 event fixtures** (`.jsonl`/`.ndjson`/`.json`, file or directory), not raw harness
  payloads; run raw harness payloads through the adapter first (or use the bundled `examples/fixtures-demo.jsonl`).
