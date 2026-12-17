#!/usr/bin/env node
// Canary Gate adapter for OpenCode (Node 18+, no npm dependencies).
//
// Converts OpenCode permission events into Canary Gate event v1 and POSTs them
// to ${CANARY_URL:-http://127.0.0.1:8787}/v1/events.
//
// Accepted inputs (stdin: one JSON object, an array, or JSONL; or POST /event
// in --listen mode):
//   V2: { "id": "evt_...", "created": <number>, "type": "permission.asked",
//         "data": { "id": "per_...", "sessionID": "...", "action": "shell",
//                   "resources": ["..."], "save": [...], "message": "..." } }
//       { "type": "permission.replied", "created": <number>,
//         "data": { "sessionID": "...", "requestID": "per_...",
//                   "reply": "once" | "always" | "reject" } }
//   V1: type "permission.updated" / "permission.replied" with fields under
//       "properties" (id, sessionID, type, title, metadata, time.created).
//
// The "asked" half is buffered; exactly one decided Canary event is emitted
// when the "replied" half arrives. Pending requests whose TTL has elapsed
// (CANARY_TIMEOUT_MS, default 300000) are emitted as decision "timeout".
//
// Usage:
//   node adapter.mjs [--dry-run] [--state-file PATH] [--listen PORT] [--url URL]
// Env: CANARY_URL, CANARY_REVIEWER, CANARY_TIMEOUT_MS, CANARY_NOW (test clock).

import http from "node:http";
import fs from "node:fs";

const SOURCE = "opencode";
const DEFAULT_URL = "http://127.0.0.1:8787";
const DEFAULT_TIMEOUT_MS = 300000;

function parseArgs(argv) {
  const opts = { dryRun: false, stateFile: null, listen: null, url: null };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--dry-run") opts.dryRun = true;
    else if (arg === "--state-file") opts.stateFile = argv[++i];
    else if (arg.startsWith("--state-file=")) opts.stateFile = arg.slice("--state-file=".length);
    else if (arg === "--listen") opts.listen = Number(argv[++i]);
    else if (arg.startsWith("--listen=")) opts.listen = Number(arg.slice("--listen=".length));
    else if (arg === "--url") opts.url = argv[++i];
    else if (arg.startsWith("--url=")) opts.url = arg.slice("--url=".length);
    else if (arg === "--help" || arg === "-h") {
      console.log("Usage: node adapter.mjs [--dry-run] [--state-file PATH] [--listen PORT] [--url URL]");
      process.exit(0);
    } else {
      console.error(`unknown argument: ${arg}`);
      process.exit(2);
    }
  }
  return opts;
}

const opts = parseArgs(process.argv.slice(2));
const CANARY_URL = (opts.url || process.env.CANARY_URL || DEFAULT_URL).replace(/\/+$/, "");
const TIMEOUT_MS = Number(process.env.CANARY_TIMEOUT_MS || DEFAULT_TIMEOUT_MS);
if (!Number.isFinite(TIMEOUT_MS) || TIMEOUT_MS <= 0) {
  console.error("CANARY_TIMEOUT_MS must be a positive number of milliseconds");
  process.exit(2);
}

function nowMs() {
  const frozen = process.env.CANARY_NOW;
  if (frozen) {
    const parsed = Date.parse(frozen);
    if (Number.isFinite(parsed)) return parsed;
  }
  return Date.now();
}

function iso(ms) {
  return new Date(ms).toISOString();
}

// OpenCode timestamps are numeric. Accept epoch ms (>= 1e11) or epoch seconds.
function toMs(value, fallback) {
  if (typeof value === "number" && Number.isFinite(value)) {
    return value < 1e11 ? Math.round(value * 1000) : Math.round(value);
  }
  if (typeof value === "string" && value.trim() !== "") {
    if (/^\d+(\.\d+)?$/.test(value.trim())) return toMs(Number(value), fallback);
    const parsed = Date.parse(value);
    if (Number.isFinite(parsed)) return parsed;
  }
  return fallback;
}

function pickReviewer() {
  for (const name of ["CANARY_REVIEWER", "USER", "USERNAME"]) {
    const value = process.env[name];
    if (value && value.trim()) return value.trim();
  }
  console.error("no reviewer identity: set CANARY_REVIEWER (or USER/USERNAME)");
  process.exit(2);
}

function classifyAndRisk(action, text) {
  const rawAction = String(action || "other").toLowerCase();
  const lower = String(text || "").toLowerCase();
  const deleteish =
    /\brm\s+(-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r|--recursive)\b/.test(lower) ||
    /remove-item[^\n]*-recurse/.test(lower) ||
    /\b(drop|truncate)\s+(table|database)\b/.test(lower) ||
    /\b(mkfs|wipe|destroy)\b/.test(lower);
  const deployish =
    /\bgit\s+push\b/.test(lower) ||
    /\bkubectl\s+apply\b/.test(lower) ||
    /\b(deploy|publish|release|railway\s+up|vercel\s+--prod|terraform\s+apply)\b/.test(lower);
  const networkish =
    /(^|[\s;&|])(curl|wget|invoke-webrequest)\b/.test(lower) ||
    rawAction === "webfetch" ||
    rawAction === "websearch";
  const paymentish = /\b(wire transfer|bank transfer|send \$\d|payment|payout|refund)\b/.test(lower);
  const prodish = /\b(prod|production|live)\b/.test(lower);
  const dangerous = /\b(sudo|force|--force|-f\b|chmod\s+777|curl[^|]*\|\s*(sh|bash))\b/.test(lower);

  let actionClass = "other";
  const isShell =
    rawAction === "shell" || rawAction === "bash" || rawAction === "command" || rawAction === "powershell";
  if (isShell) {
    actionClass = deleteish
      ? "delete"
      : deployish
        ? "deploy"
        : networkish
          ? "network"
          : paymentish
            ? "payment"
            : "shell";
  } else if (["edit", "write", "patch", "file_write"].includes(rawAction)) {
    actionClass = "file_write";
  } else if (["read", "glob", "grep", "list"].includes(rawAction)) {
    actionClass = "read";
  } else if (["webfetch", "websearch", "web_fetch"].includes(rawAction)) {
    actionClass = "network";
  } else if (rawAction === "external_directory" || rawAction === "question" || rawAction === "skill") {
    actionClass = "other";
  } else if (rawAction.includes("_") || rawAction.includes("-")) {
    // OpenCode V2 MCP actions are "<server>_<tool>".
    actionClass = "mcp_tool";
  }

  let risk = "medium";
  if (actionClass === "read") risk = "low";
  if (actionClass === "delete") risk = deleteish && prodish ? "critical" : "high";
  else if (actionClass === "payment") risk = prodish || /unknown|wire|bank/.test(lower) ? "critical" : "high";
  else if (actionClass === "deploy") risk = prodish || dangerous ? "high" : "medium";
  else if (actionClass === "shell" && (deleteish || prodish || dangerous)) risk = "high";
  else if (actionClass === "network" && prodish) risk = "high";
  else if (actionClass === "file_write" && prodish) risk = "high";

  return { actionClass, risk };
}

// ---------------------------------------------------------------- pending state

let pending = new Map(); // request_id -> pending record

function loadState() {
  if (!opts.stateFile) return;
  try {
    const raw = JSON.parse(fs.readFileSync(opts.stateFile, "utf8"));
    const entries = Array.isArray(raw.pending) ? raw.pending : [];
    pending = new Map(entries.map((entry) => [entry.request_id, entry]));
  } catch (err) {
    if (err && err.code !== "ENOENT") throw err;
  }
}

function saveState() {
  if (!opts.stateFile) return;
  const data = { pending: Array.from(pending.values()) };
  fs.writeFileSync(opts.stateFile, JSON.stringify(data, null, 2) + "\n");
}

// ---------------------------------------------------------------- conversion

function fieldsOf(payload) {
  if (payload && typeof payload === "object") {
    if (payload.data && typeof payload.data === "object" && !Array.isArray(payload.data)) return payload.data;
    if (payload.properties && typeof payload.properties === "object" && !Array.isArray(payload.properties))
      return payload.properties;
  }
  return {};
}

function actionFromFields(fields) {
  const action = fields.action ?? fields.type ?? fields.permission ?? "other";
  let resources = [];
  if (Array.isArray(fields.resources)) resources = fields.resources.filter((v) => typeof v === "string");
  for (const candidate of [fields.title, fields.pattern, fields.message, fields.command, fields.metadata?.command]) {
    if (typeof candidate === "string" && candidate.trim() && !resources.includes(candidate))
      resources.push(candidate);
  }
  if (resources.length === 0) resources.push("*");
  const text = resources.join(" ");
  const { actionClass, risk } = classifyAndRisk(action, text);
  const proposed = fields.message
    ? String(fields.message)
    : `${String(action)}: ${resources.join(", ")}`;
  return { actionClass, risk, proposed, resources };
}

function handleAsked(payload) {
  const fields = fieldsOf(payload);
  const requestId = String(fields.id ?? fields.requestID ?? "").trim();
  if (!requestId) {
    console.error(`skipping permission request without id: ${JSON.stringify(payload)}`);
    return [];
  }
  const requestedMs = toMs(
    payload.created ?? fields.created ?? fields.time?.created ?? fields.time?.createdAt,
    nowMs(),
  );
  const { actionClass, risk, proposed, resources } = actionFromFields(fields);
  const record = {
    request_id: requestId,
    session_id: fields.sessionID ?? null,
    action_class: actionClass,
    risk,
    proposed_action: proposed,
    requested_at_ms: requestedMs,
    raw_action: fields.action ?? fields.type ?? null,
    raw_resources: resources,
    save: Array.isArray(fields.save) ? fields.save : null,
    ask_source: fields.source ?? null,
    ask_metadata: fields.metadata ?? null,
    asked_event_id: payload.id ?? null,
    expires_at_ms: requestedMs + TIMEOUT_MS,
  };
  pending.set(requestId, record);
  saveState();
  return [];
}

function decisionFromReply(reply) {
  const value = String(reply || "").trim().toLowerCase();
  if (["once", "always", "approve", "approved", "allow"].includes(value)) return "approve";
  if (["reject", "rejected", "deny", "denied"].includes(value)) return "reject";
  if (["timeout", "timed_out"].includes(value)) return "timeout";
  return null;
}

function buildEvent(record, decision, decidedMs, extra = {}) {
  const metadata = {
    session_id: record.session_id ?? undefined,
    action: record.raw_action ?? undefined,
    resources: record.raw_resources ?? undefined,
    save: record.save ?? undefined,
    ask_event_id: record.asked_event_id ?? undefined,
    ...(record.ask_metadata && typeof record.ask_metadata === "object" ? record.ask_metadata : {}),
    ...extra,
  };
  for (const key of Object.keys(metadata)) {
    if (metadata[key] === undefined || metadata[key] === null) delete metadata[key];
  }
  return {
    v: 1,
    id: `${SOURCE}:${record.request_id}`,
    source: SOURCE,
    request_id: record.request_id,
    action_class: record.action_class,
    risk: record.risk,
    proposed_action: record.proposed_action,
    requested_at: iso(record.requested_at_ms),
    decided_at: iso(Math.max(decidedMs, record.requested_at_ms)),
    reviewer: pickReviewer(),
    decision,
    is_canary: false,
    metadata,
  };
}

function handleReplied(payload) {
  const fields = fieldsOf(payload);
  const requestId = String(fields.requestID ?? fields.requestId ?? fields.id ?? "").trim();
  const decision = decisionFromReply(fields.reply ?? fields.response ?? fields.decision);
  if (!requestId || !decision) {
    console.error(`skipping unrecognised permission reply: ${JSON.stringify(payload)}`);
    return [];
  }
  const record = pending.get(requestId);
  if (!record) {
    // The ask was never seen (or already answered/timed out): nothing useful
    // to emit, and posting again would only create a duplicate.
    console.error(`skipping permission.replied for unknown request ${requestId}`);
    return [];
  }
  pending.delete(requestId);
  saveState();
  const decidedMs = toMs(payload.created ?? fields.created ?? fields.time?.created, nowMs());
  return [
    buildEvent(record, decision, decidedMs, {
      reply: fields.reply ?? fields.response ?? undefined,
      replied_event_id: payload.id ?? undefined,
    }),
  ];
}

function detectAndHandle(payload) {
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) return [];
  const type = String(payload.type ?? payload.event ?? "");
  if (type === "permission.asked" || type === "permission.updated") return handleAsked(payload);
  if (type === "permission.replied") return handleReplied(payload);
  return [];
}

// Emit timeouts for pending requests whose TTL has elapsed relative to nowMs().
function expirePending() {
  const now = nowMs();
  const events = [];
  for (const [requestId, record] of Array.from(pending.entries())) {
    if (record.expires_at_ms && record.expires_at_ms <= now) {
      pending.delete(requestId);
      events.push(
        buildEvent(record, "timeout", record.expires_at_ms, {
          timeout_ms: TIMEOUT_MS,
          reason: "no permission.replied event within CANARY_TIMEOUT_MS",
        }),
      );
    }
  }
  if (events.length) saveState();
  return events;
}

// ---------------------------------------------------------------- output / POST

async function postEvents(events) {
  let failed = false;
  for (const event of events) {
    if (opts.dryRun) {
      console.log(JSON.stringify(event));
      continue;
    }
    try {
      const response = await fetch(`${CANARY_URL}/v1/events`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(event),
      });
      const text = await response.text();
      let result = null;
      try {
        result = JSON.parse(text);
      } catch {
        result = null;
      }
      console.log(result ? JSON.stringify(result) : text);
      if (!response.ok || !result || (Array.isArray(result.errors) && result.errors.length > 0)) failed = true;
    } catch (err) {
      console.error(`failed to POST to ${CANARY_URL}/v1/events: ${err.message}`);
      failed = true;
    }
  }
  return !failed;
}

// ---------------------------------------------------------------- input parsing

function flattenInput(value) {
  if (Array.isArray(value)) return value.flatMap(flattenInput);
  return [value];
}

function parseInputText(text) {
  const trimmed = text.replace(/^\uFEFF/, "").trim();
  if (!trimmed) return [];
  try {
    return flattenInput(JSON.parse(trimmed));
  } catch {
    const payloads = [];
    const lines = trimmed.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i].trim();
      if (!line) continue;
      try {
        payloads.push(...flattenInput(JSON.parse(line)));
      } catch (err) {
        throw new Error(`line ${i + 1}: invalid JSON: ${err.message}`);
      }
    }
    return payloads;
  }
}

function processPayloads(payloads) {
  const events = [];
  for (const payload of payloads) events.push(...detectAndHandle(payload));
  events.push(...expirePending());
  return events;
}

async function readStdin() {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  return Buffer.concat(chunks).toString("utf8");
}

// ---------------------------------------------------------------- listen mode

function startListener(port) {
  const server = http.createServer((req, res) => {
    if (req.method !== "POST") {
      res.writeHead(405, { "content-type": "application/json" });
      res.end(JSON.stringify({ error: "POST only" }));
      return;
    }
    if (req.url !== "/event" && req.url !== "/v1/events") {
      res.writeHead(404, { "content-type": "application/json" });
      res.end(JSON.stringify({ error: "POST /event" }));
      return;
    }
    const chunks = [];
    let size = 0;
    req.on("data", (chunk) => {
      size += chunk.length;
      if (size > 10 * 1024 * 1024) {
        res.writeHead(413, { "content-type": "application/json" });
        res.end(JSON.stringify({ error: "payload too large" }));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", async () => {
      try {
        const payloads = parseInputText(Buffer.concat(chunks).toString("utf8"));
        for (const payload of payloads) {
          const events = detectAndHandle(payload);
          if (events.length) await postEvents(events);
        }
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ ok: true }));
      } catch (err) {
        console.error(`event error: ${err.message}`);
        res.writeHead(400, { "content-type": "application/json" });
        res.end(JSON.stringify({ ok: false, error: err.message }));
      }
    });
  });

  const sweep = setInterval(async () => {
    const events = expirePending();
    if (events.length) await postEvents(events);
  }, Math.max(250, Math.min(5000, Math.floor(TIMEOUT_MS / 2))));
  sweep.unref?.();

  server.listen(port, "127.0.0.1", () => {
    console.error(`opencode adapter listening on http://127.0.0.1:${port}/event -> ${CANARY_URL}/v1/events`);
  });
}

async function main() {
  loadState();
  const initial = expirePending();
  if (initial.length) await postEvents(initial);

  if (opts.listen !== null) {
    if (!Number.isInteger(opts.listen) || opts.listen <= 0 || opts.listen > 65535) {
      console.error("--listen requires a port number");
      process.exit(2);
    }
    startListener(opts.listen);
    return;
  }

  let payloads;
  try {
    payloads = parseInputText(await readStdin());
  } catch (err) {
    console.error(err.message);
    process.exit(1);
  }
  const events = processPayloads(payloads);
  const ok = await postEvents(events);
  if (!ok) process.exit(1);
}

main().catch((err) => {
  console.error(err?.stack || String(err));
  process.exit(1);
});
