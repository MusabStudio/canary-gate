#!/usr/bin/env node
// Canary Gate adapter for OpenAI Codex CLI (Node 18+, no npm dependencies).
//
// Joins two documented Codex signals:
//   1. PermissionRequest hook stdin JSON (request time, tool_name, tool_input;
//      schema: codex-rs/hooks/schema/generated/permission-request.command.input.schema.json).
//      Note: this payload has no call_id, so pending requests are matched FIFO
//      by (session_id, normalized tool_name).
//   2. OpenTelemetry log record "codex.tool_decision" (call_id, tool_name,
//      decision, source, user.email, event.timestamp) delivered as OTLP/HTTP
//      JSON to POST /v1/logs (or read from stdin / JSONL).
//
// Only human decisions are emitted: source must be "user". Decisions with
// source "config" (auto-approved) or other non-human sources are skipped.
// The "asked" half is buffered and exactly one Canary Gate event v1 is posted
// per call_id when the decision arrives. Pending entries whose TTL elapses
// (CANARY_TIMEOUT_MS, default 300000) are emitted with decision "timeout".
//
// Usage:
//   node adapter.mjs [--dry-run] [--state-file PATH] [--listen PORT] [--url URL]
// Env: CANARY_URL, CANARY_REVIEWER, CANARY_TIMEOUT_MS, CANARY_NOW (test clock),
//      CANARY_ADVANCE_MS (test-only clock advance for expiry sweeps).

import http from "node:http";
import fs from "node:fs";

const SOURCE = "codex";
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

// Test-only clock advance for expiry sweeps: with CANARY_NOW frozen, the
// adapter's receipt clock cannot move past its own TTL on its own.
function expireNowMs() {
  const advance = Number(process.env.CANARY_ADVANCE_MS || 0);
  return nowMs() + (Number.isFinite(advance) && advance > 0 ? advance : 0);
}

function iso(ms) {
  return new Date(ms).toISOString();
}

function parseTimeMs(value, fallback) {
  if (typeof value === "number" && Number.isFinite(value)) {
    return value < 1e11 ? Math.round(value * 1000) : Math.round(value);
  }
  if (typeof value === "string" && value.trim() !== "") {
    const parsed = Date.parse(value);
    if (Number.isFinite(parsed)) return parsed;
    const num = Number(value);
    if (Number.isFinite(num)) return num < 1e11 ? Math.round(num * 1000) : Math.round(num);
  }
  return fallback;
}

function pickReviewer(harnessIdentity) {
  if (typeof harnessIdentity === "string" && harnessIdentity.trim()) return harnessIdentity.trim();
  for (const name of ["CANARY_REVIEWER", "USER", "USERNAME"]) {
    const value = process.env[name];
    if (value && value.trim()) return value.trim();
  }
  console.error("no reviewer identity: set CANARY_REVIEWER (or USER/USERNAME)");
  process.exit(2);
}

// Codex uses "Bash" in hook input and "exec_command"/"shell" in OTel logs;
// apply_patch is aliased as Edit/Write in hook matchers.
function normalizeTool(name) {
  const value = String(name || "").toLowerCase();
  if (["bash", "exec_command", "shell", "powershell", "unified_exec"].includes(value)) return "shell";
  if (["apply_patch", "edit", "write", "patch"].includes(value)) return "patch";
  return value;
}

function classifyAndRisk(rawToolName, text) {
  const toolKey = normalizeTool(rawToolName);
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
  const networkish = /(^|[\s;&|])(curl|wget|invoke-webrequest)\b/.test(lower);
  const paymentish = /\b(wire transfer|bank transfer|send \$\d|payment|payout|refund)\b/.test(lower);
  const prodish = /\b(prod|production|live)\b/.test(lower);
  const dangerous = /\b(sudo|force|--force|-f\b|chmod\s+777|curl[^|]*\|\s*(sh|bash))\b/.test(lower);

  let actionClass = "other";
  if (toolKey === "shell") {
    actionClass = deleteish
      ? "delete"
      : deployish
        ? "deploy"
        : networkish
          ? "network"
          : paymentish
            ? "payment"
            : "shell";
  } else if (toolKey === "patch") {
    actionClass = "file_write";
  } else if (rawToolName && String(rawToolName).toLowerCase().startsWith("mcp__")) {
    actionClass = "mcp_tool";
  }

  let risk = "medium";
  if (actionClass === "delete") risk = deleteish && prodish ? "critical" : "high";
  else if (actionClass === "payment") risk = prodish || /unknown|wire|bank/.test(lower) ? "critical" : "high";
  else if (actionClass === "deploy") risk = prodish || dangerous ? "high" : "medium";
  else if (actionClass === "shell" && (deleteish || prodish || dangerous)) risk = "high";
  else if (actionClass === "network" && (prodish || dangerous)) risk = "high";
  else if (actionClass === "file_write" && prodish) risk = "high";

  return { actionClass, risk };
}

function summarizeInput(toolName, input) {
  if (typeof input === "string") return `${toolName}: ${input}`.slice(0, 500);
  if (!input || typeof input !== "object") return `${toolName}: request`;
  const parts = [];
  if (typeof input.command === "string") parts.push(input.command);
  else if (typeof input.description === "string") parts.push(input.description);
  else if (typeof input.file_path === "string") parts.push(input.file_path);
  else if (typeof input.path === "string") parts.push(input.path);
  else parts.push(JSON.stringify(input).slice(0, 240));
  return `${toolName}: ${parts.join(" ")}`.slice(0, 500);
}

function analyze(toolName, input) {
  const text =
    input && typeof input === "object"
      ? [input.command, input.description, input.file_path, input.path, input.patch]
          .filter((v) => typeof v === "string")
          .join(" ")
      : typeof input === "string"
        ? input
        : "";
  const { actionClass, risk } = classifyAndRisk(toolName, text);
  return { actionClass, risk, proposed: summarizeInput(toolName, input) };
}

// ---------------------------------------------------------------- pending state

// key = "<session_id>|<normalized tool>" -> FIFO array of pending records
let pendingQueues = new Map();

function loadState() {
  if (!opts.stateFile) return;
  try {
    const raw = JSON.parse(fs.readFileSync(opts.stateFile, "utf8"));
    const entries = Array.isArray(raw.pending) ? raw.pending : [];
    pendingQueues = new Map();
    for (const entry of entries) {
      if (!entry || typeof entry.key !== "string" || !entry.record) continue;
      const queue = pendingQueues.get(entry.key) || [];
      queue.push(entry.record);
      pendingQueues.set(entry.key, queue);
    }
  } catch (err) {
    if (err && err.code !== "ENOENT") throw err;
  }
}

function saveState() {
  if (!opts.stateFile) return;
  const pending = [];
  for (const [key, queue] of pendingQueues.entries()) {
    for (const record of queue) pending.push({ key, record });
  }
  fs.writeFileSync(opts.stateFile, JSON.stringify({ pending }, null, 2) + "\n");
}

function queueKey(sessionId, toolName) {
  return `${String(sessionId || "")}|${normalizeTool(toolName)}`;
}

// ---------------------------------------------------------------- OTLP flattening

function anyValue(value) {
  if (value === null || value === undefined) return undefined;
  if (typeof value !== "object") return value;
  if ("stringValue" in value) return value.stringValue;
  if ("boolValue" in value) return Boolean(value.boolValue);
  if ("intValue" in value) {
    const num = Number(value.intValue);
    return Number.isFinite(num) ? num : value.intValue;
  }
  if ("doubleValue" in value) return Number(value.doubleValue);
  if ("bytesValue" in value) return value.bytesValue;
  if ("arrayValue" in value) return (value.arrayValue?.values || []).map(anyValue);
  if ("kvlistValue" in value) {
    const out = {};
    for (const pair of value.kvlistValue?.values || []) out[pair.key] = anyValue(pair.value);
    return out;
  }
  return value;
}

function flattenAttributes(attrs) {
  const out = {};
  if (Array.isArray(attrs)) {
    for (const attr of attrs) {
      if (attr && typeof attr.key === "string") out[attr.key] = anyValue(attr.value);
    }
  } else if (attrs && typeof attrs === "object") {
    for (const [key, value] of Object.entries(attrs)) out[key] = anyValue(value);
  }
  return out;
}

function unixNanoToIso(nano) {
  if (nano === undefined || nano === null) return undefined;
  const num = Number(nano);
  if (!Number.isFinite(num) || num <= 0) return undefined;
  return new Date(Math.floor(num / 1e6)).toISOString();
}

function extractOtlpRecords(body) {
  const records = [];
  if (!body || !Array.isArray(body.resourceLogs)) return records;
  for (const resourceLog of body.resourceLogs) {
    const resourceAttrs = flattenAttributes(resourceLog?.resource?.attributes);
    for (const scopeLog of resourceLog?.scopeLogs || []) {
      for (const logRecord of scopeLog?.logRecords || []) {
        const recordAttrs = flattenAttributes(logRecord?.attributes);
        const attrs = { ...resourceAttrs, ...recordAttrs };
        const timestamp =
          attrs["event.timestamp"] ||
          unixNanoToIso(logRecord?.timeUnixNano) ||
          unixNanoToIso(logRecord?.observedTimeUnixNano);
        records.push({ kind: "otlp-log", attrs, timestamp });
      }
    }
  }
  return records;
}

// ---------------------------------------------------------------- conversion

function buildEvent(record, decision, decidedMs, reviewer, extra = {}) {
  const metadata = {
    conversation_id: record.session_id ?? undefined,
    turn_id: record.turn_id ?? undefined,
    model: record.model ?? undefined,
    permission_mode: record.permission_mode ?? undefined,
    tool_namespace: record.tool_namespace ?? undefined,
    source: record.decision_source ?? undefined,
    auth_mode: record.auth_mode ?? undefined,
    app_version: record.app_version ?? undefined,
    terminal_type: record.terminal_type ?? undefined,
    hook_tool_name: record.hook_tool_name ?? undefined,
    ...(record.requested_at_estimated ? { requested_at_estimated: true } : {}),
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
    reviewer,
    decision,
    is_canary: false,
    metadata,
  };
}

function handleHook(payload) {
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) return [];
  if (payload.hook_event_name !== "PermissionRequest") return [];
  const toolName = String(payload.tool_name || "");
  if (!toolName) {
    console.error("skipping PermissionRequest hook without tool_name");
    return [];
  }
  const { actionClass, risk, proposed } = analyze(toolName, payload.tool_input);
  const requestedMs = nowMs();
  const record = {
    session_id: payload.session_id ?? null,
    turn_id: payload.turn_id ?? null,
    model: payload.model ?? null,
    permission_mode: payload.permission_mode ?? null,
    cwd: payload.cwd ?? null,
    hook_tool_name: toolName,
    action_class: actionClass,
    risk,
    proposed_action: proposed,
    requested_at_ms: requestedMs,
    expires_at_ms: requestedMs + TIMEOUT_MS,
  };
  const key = queueKey(payload.session_id, toolName);
  const queue = pendingQueues.get(key) || [];
  queue.push(record);
  pendingQueues.set(key, queue);
  saveState();
  return [];
}

function popPending(sessionId, toolName) {
  // Prefer same session; if conversation.id is absent, fall back to the
  // oldest pending request with this tool across sessions.
  const keys = [];
  if (sessionId) keys.push(queueKey(sessionId, toolName));
  for (const [key, queue] of pendingQueues.entries()) {
    if (!keys.includes(key) && key.endsWith(`|${normalizeTool(toolName)}`) && queue.length > 0) keys.push(key);
  }
  for (const key of keys) {
    const queue = pendingQueues.get(key);
    if (!queue || queue.length === 0) continue;
    const record = queue.shift();
    if (queue.length === 0) pendingQueues.delete(key);
    else pendingQueues.set(key, queue);
    saveState();
    return record;
  }
  return null;
}

function decisionFromCodex(raw) {
  const value = String(raw || "").toLowerCase();
  if (value.startsWith("approved")) return "approve";
  if (value.startsWith("denied") || value === "deny") return "reject";
  if (value === "timed_out" || value === "timeout" || value === "abort" || value === "aborted") return "timeout";
  return null;
}

function handleRecord(record) {
  const attrs = record.attrs || {};
  const eventName = String(attrs["event.name"] || "");
  if (eventName !== "codex.tool_decision") return [];

  const callId = String(attrs["call_id"] || "").trim();
  if (!callId) {
    console.error("skipping codex.tool_decision without call_id");
    return [];
  }
  const toolName = String(attrs["tool_name"] || "tool");
  const source = String(attrs["source"] || "").toLowerCase();
  const rawDecision = String(attrs["decision"] || "").toLowerCase();
  const decidedMs = parseTimeMs(attrs["event.timestamp"] || record.timestamp, nowMs());
  const sessionId = attrs["conversation.id"] || null;

  // Always consume a pending hook entry for this call, even for non-human
  // decisions, so it cannot later be reported as a timeout.
  const existing = popPending(sessionId, toolName);

  if (source !== "user") {
    console.error(`skipping non-human codex decision (call_id=${callId}, source=${source || "unknown"})`);
    return [];
  }
  const decision = decisionFromCodex(rawDecision);
  if (!decision) {
    console.error(`skipping unknown codex decision ${JSON.stringify(rawDecision)} for ${callId}`);
    return [];
  }

  let base = existing;
  if (!base) {
    const { actionClass, risk } = classifyAndRisk(toolName, "");
    base = {
      session_id: sessionId,
      action_class: actionClass,
      risk,
      proposed_action: `${toolName}: (arguments not captured; configure the PermissionRequest hook)`,
      requested_at_ms: decidedMs,
      requested_at_estimated: true,
    };
  } else {
    base = { ...base };
  }
  base.request_id = callId;
  base.session_id = sessionId ?? base.session_id ?? null;
  base.model = attrs["model"] ?? base.model ?? null;
  base.permission_mode = attrs["permission_mode"] ?? base.permission_mode ?? null;
  base.tool_namespace = attrs["tool_namespace"] ?? null;
  base.decision_source = source;
  base.auth_mode = attrs["auth_mode"] ?? null;
  base.app_version = attrs["app.version"] ?? null;
  base.terminal_type = attrs["terminal.type"] ?? null;

  const reviewer = pickReviewer(attrs["user.email"] || attrs["user.account_id"]);
  return [buildEvent(base, decision, decidedMs, reviewer)];
}

function detectAndHandle(payload) {
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) return [];
  if (Array.isArray(payload.resourceLogs)) {
    const events = [];
    for (const record of extractOtlpRecords(payload)) events.push(...handleRecord(record));
    return events;
  }
  if (payload.hook_event_name === undefined && (Array.isArray(payload.attributes) || typeof payload.attributes === "object")) {
    const attrs = flattenAttributes(payload.attributes);
    if (attrs["event.name"]) {
      return handleRecord({ kind: "otlp-log", attrs, timestamp: attrs["event.timestamp"] });
    }
  }
  if (payload.hook_event_name === "PermissionRequest") return handleHook(payload);
  return [];
}

function expirePending() {
  const now = expireNowMs();
  const events = [];
  for (const [key, queue] of Array.from(pendingQueues.entries())) {
    const keep = [];
    for (const record of queue) {
      if (record.expires_at_ms && record.expires_at_ms <= now) {
        const timedOut = {
          ...record,
          request_id: `timeout:${record.session_id ?? "unknown"}:${normalizeTool(record.hook_tool_name)}:${record.requested_at_ms}`,
        };
        events.push(
          buildEvent(timedOut, "timeout", record.expires_at_ms, pickReviewer(null), {
            timeout_ms: TIMEOUT_MS,
            reason: "no codex.tool_decision within CANARY_TIMEOUT_MS",
          }),
        );
      } else {
        keep.push(record);
      }
    }
    if (keep.length === 0) pendingQueues.delete(key);
    else pendingQueues.set(key, keep);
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
    const path = (req.url || "").split("?")[0];
    if (path !== "/v1/logs" && path !== "/hook") {
      res.writeHead(404, { "content-type": "application/json" });
      res.end(JSON.stringify({ error: "POST /v1/logs or /hook" }));
      return;
    }
    const chunks = [];
    let size = 0;
    req.on("data", (chunk) => {
      size += chunk.length;
      if (size > 20 * 1024 * 1024) {
        res.writeHead(413, { "content-type": "application/json" });
        res.end(JSON.stringify({ error: "payload too large" }));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", async () => {
      try {
        const text = Buffer.concat(chunks).toString("utf8");
        let payloads;
        try {
          payloads = flattenInput(JSON.parse(text));
        } catch (err) {
          res.writeHead(400, { "content-type": "application/json" });
          res.end(JSON.stringify({ ok: false, error: `invalid JSON: ${err.message}` }));
          return;
        }
        const events = processPayloads(payloads);
        if (events.length) await postEvents(events);
        res.writeHead(200, { "content-type": "application/json" });
        // Empty OTLP response and empty PermissionRequest hook output are both "{}":
        // the hook declines to decide, so Codex's normal approval prompt continues.
        res.end("{}");
      } catch (err) {
        console.error(`payload error: ${err.message}`);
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
    console.error(`codex adapter listening on http://127.0.0.1:${port} (POST /hook and /v1/logs) -> ${CANARY_URL}/v1/events`);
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
