# OpenCode adapter (Canary Gate)

Dependency-free Node 18+ adapter that turns OpenCode permission prompts into
Canary Gate [event v1](../../docs/events.md) events. Nothing here downloads or
installs OpenCode; the fixtures are derived from OpenCode's public schema.

| File | Purpose |
| --- | --- |
| `adapter.mjs` | Event converter, HTTP sender, optional relay listener (`--listen`) |
| `plugin/canary-gate.ts` | OpenCode V2 plugin that forwards `permission.asked` / `permission.replied` to the adapter |
| `fixtures/*.json` | Fixture payloads (approve, reject, risky approve, timeout, V1 shape, ignored event) |
| `test_adapter.mjs` | No-install self-test with a local capture server |

## Payload provenance

Source of truth (read 2026-12-17):

- Event schema: [`anomalyco/opencode` `packages/schema/src/permission.ts` at `v2.0.26`](https://github.com/anomalyco/opencode/blob/v2.0.26/packages/schema/src/permission.ts)
  - `permission.asked`: `id`, `sessionID`, `action`, `resources`, optional `save`, `metadata`, `source`, `message`
  - `permission.replied`: `sessionID`, `requestID`, `reply` (`once` | `always` | `reject`)
- Envelope: [`packages/schema/src/event.ts` at `v2.0.26`](https://github.com/anomalyco/opencode/blob/v2.0.26/packages/schema/src/event.ts)
  - `{ id, created, metadata?, type, location?, data }` (fields live under `data`)
- Permissions and replies: <https://opencode.ai/docs/permissions/>
- Plugin API (`setup(ctx)`, `ctx.event.subscribe({ types, signal })`): <https://opencode.ai/docs/build/plugins/server/#events>
- V1 migration (V1 used `permission.updated` / `properties`): <https://opencode.ai/docs/build/plugins/migrate-v1/>

### Verified from docs/source

- Field names and reply values for V2 `permission.asked` / `permission.replied`, and the V1 `permission.updated`
  shape (`id`, `sessionID`, `type`, `title`, `metadata`, `time.created`; `replied` with `properties.requestID`/`reply`).
- `ctx.event.subscribe` is the V2 replacement for the V1 `event` hook.
- Rules with `effect: "allow"` never prompt and therefore produce no `permission.asked`.

### Live-verified (OpenCode v2.5.1, Windows, 2026-12-17)

- A local V2 plugin loads from `.opencode/plugins/canary-gate.ts` with the `@opencode/plugin` import.
- Interactive prompts deliver both `permission.asked` and `permission.replied` to `ctx.event.subscribe`.
- `created` is epoch milliseconds (e.g. `1797521525244`) and the V2 `{ id, created, type, data }` envelope is used.
- **OpenCode's default permission policy is allow-all** (`{ "action": "*", "resource": "*", "effect": "allow" }`),
  so no prompt appears until a project `opencode.json` adds an `ask` rule for `shell` (see step 4 below). After
  that, "Allow once" ran the shell command and "Reject" left the file untouched; both arrived as
  `source: opencode`, `action_class: shell`, `risk: high` decisions for the reviewer.

Still worth checking on other versions: whether reject feedback arrives in another event, and real
`location` / `metadata` variations (both are passed through into Canary `metadata`).

## Event mapping

One Canary event is emitted when `permission.replied` pairs with a buffered `permission.asked`.

| Canary v1 field | OpenCode source | Rule |
| --- | --- | --- |
| `v` | — | `1` |
| `id` | — | `opencode:<request_id>` (idempotency key) |
| `source` | — | `opencode` |
| `request_id` | `asked.data.id` (or V1 `properties.id`) | equals `replied.data.requestID` |
| `action_class` | `action` + `resources` | `shell` refined to `delete` / `deploy` / `network` / `payment` by command text; `edit`/`write`/`patch` → `file_write`; `read`/`glob`/`grep` → `read`; `webfetch` → `network`; MCP → `mcp_tool`; else `other` |
| `risk` | not provided | heuristic: destructive + production/backup → `critical`; delete/deploy/sudo/force/piped script → `high`; write/network/other shell → `medium`; read → `low` |
| `proposed_action` | `message` or `<action>: <resources>` | e.g. `shell: rm -rf /prod/backups` |
| `requested_at` | `asked.created` (or V1 `time.created`) | UTC RFC 3339 |
| `decided_at` | `replied.created` | UTC RFC 3339 |
| `reviewer` | not provided | `CANARY_REVIEWER` → `USER` → `USERNAME`; exits with an error if none is set |
| `decision` | `reply` | `once`/`always` → `approve`; `reject` → `reject`; no reply within TTL → `timeout` |
| `is_canary` | — | `false` |
| `metadata` | session id, action, resources, save, ask event id, ask metadata | plus `reply` / `replied_event_id` / timeout fields when applicable |

The adapter buffers the "asked" half and never posts two events for the same request. A reply for an unknown request is
skipped; the id is deterministic, so a repeated reply cannot create a second event.

## Usage

```bash
# stdin: one payload, an array of payloads, or JSONL
node adapters/opencode/adapter.mjs < adapters/opencode/fixtures/approve.json

# dry run: print the Canary event(s) instead of POSTing
node adapters/opencode/adapter.mjs --dry-run < adapters/opencode/fixtures/risky-approve.json

# pair events across separate processes (e.g. relay restarts)
node adapters/opencode/adapter.mjs --state-file state.json < asked.json
node adapters/opencode/adapter.mjs --state-file state.json < replied.json

# relay mode for the OpenCode plugin (POST /event)
CANARY_URL=http://127.0.0.1:8787 CANARY_REVIEWER=alice \
  node adapters/opencode/adapter.mjs --listen 8788
```

Environment:

- `CANARY_URL` — base URL of `canary serve` (default `http://127.0.0.1:8787`); `--url` overrides.
- `CANARY_REVIEWER` — reviewer name; falls back to `USER` / `USERNAME`.
- `CANARY_TIMEOUT_MS` — TTL for unanswered requests (default `300000` = 5 minutes).
- `CANARY_NOW` — test-only frozen clock (ISO 8601).

## Connecting a real OpenCode install

1. Start Canary Gate: `canary serve` (default `http://127.0.0.1:8787`).
2. Start the relay with your reviewer name:

   ```bash
   CANARY_URL=http://127.0.0.1:8787 CANARY_REVIEWER=alice \
     node adapters/opencode/adapter.mjs --listen 8788
   ```

3. Copy `plugin/canary-gate.ts` to `<project>/.opencode/plugins/canary-gate.ts`, or add a local plugin directory to
   `plugins` in `opencode.jsonc`. The plugin forwards `permission.asked` and `permission.replied` to
   `http://127.0.0.1:8788/event` (override with `CANARY_ADAPTER_URL`).
4. Make sure at least one rule resolves to `ask`. OpenCode's default policy is allow-all, so without this
   no prompt appears. Create `opencode.json` in the project root:

   ```jsonc
   {
     "$schema": "https://opencode.ai/config.json",
     "permissions": [
       { "action": "shell", "resource": "*", "effect": "ask" }
     ]
   }
   ```

   Then run `opencode reload` (or reopen OpenCode).

5. Trigger a prompt and choose "Allow once" once and "Reject" once. Check `curl -s http://127.0.0.1:8787/v1/summary`:
   the reviewer should show two decisions, with `requested_at`/`decided_at` matching how long you took.
6. If nothing arrives, check the OpenCode log for plugin load errors and the relay stderr for forwarded events.

## No-install test

```bash
node adapters/opencode/test_adapter.mjs
```

The test starts a local capture HTTP server, pipes every fixture through `adapter.mjs`, and checks the Canary v1 fields,
human-decision-only filtering, timeout handling, V1 payload compatibility, state-file pairing, and deterministic ids.
