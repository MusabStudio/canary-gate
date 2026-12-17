#!/usr/bin/env node
// Canary Gate adapter for Claude Code (Node 18+, no npm dependencies).
//
// Joins two documented Claude Code signals on tool_use_id:
//   1. PreToolUse hook stdin JSON (request time, tool_name, tool_input, tool_use_id)
//   2. OpenTelemetry log record "claude_code.tool_decision" (decision + source,
//      user.email, event.timestamp, tool_parameters) delivered as OTLP/HTTP JSON
//      to POST /v1/logs (or read from stdin / JSONL).
//
// Only human decisions are emitted: source in {user_temporary, user_permanent,
// user_reject, user_abort}. Decisions with source "config" or "hook" are skipped.
// The "asked" half is buffered and exactly one Canary Gate event v1 is posted per
// tool_use_id when the decision arrives. Pending entries whose TTL elapses
// (CANARY_TIMEOUT_MS, default 300000) are emitted with decision "timeout".
//
// Usage:
//   node adapter.mjs [--dry-run] [--state-file PATH] [--listen PORT] [--url URL]
//   (stdin: PreToolUse hook JSON, OTLP JSON body, or JSONL of either)
// Env: CANARY_URL, CANARY_REVIEWER, CANARY_TIMEOUT_MS, CANARY_NOW (test clock).

import http from "node:http";
import fs from "node:fs";

const SOURCE = "claude-code";
const DEFAULT_URL = "http://127.0.0.1:8787";
const DEFAULT_TIMEOUT_MS = 300000;
const HUMAN_SOURCES = new Set(["user_temporary", "user_permanent", "user_reject", "user_abort"]);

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

function classifyAndRisk(rawToolName, text) {
  const tool = String(rawToolName || "");
  const toolLower = tool.toLowerCase();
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
  if (toolLower === "bash" || toolLower === "powershell") {
    actionClass = deleteish
      ? "delete"
      : deployish
        ? "deploy"
        : networkish || /(^|[\s;&|])(curl|wget|invoke-webrequest)\b/.test(lower)
          ? "network"
          : paymentish
            ? "payment"
            : "shell";
  } else if (["edit", "write", "notebookedit", "multiedit"].includes(toolLower)) {
    actionClass = "file_write";
  } else if (["read", "grep", "glob", "ls"].includes(toolLower)) {
    actionClass = "read";
  } else if (["webfetch", "websearch"].includes(toolLower)) {
    actionClass = "network";
  } else if (toolLower.startsWith("mcp__")) {
    actionClass = "mcp_tool";
  }

  let risk = "medium";
  if (actionClass === "read") risk = "low";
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
  else if (typeof input.file_path === "string") parts.push(input.file_path);
  else if (typeof input.path === "string") parts.push(input.path);
  else if (typeof input.url === "string") parts.push(input.url);
  else if (typeof input.description === "string") parts.push(input.description);
  else parts.push(JSON.stringify(input).slice(0, 240));
  return `${toolName}: ${parts.join(" ")}`.slice(0, 500);
}

function analyze(toolName, input) {
  const text =
    input && typeof input === "object"
      ? [input.command, input.description, input.file_path, input.path, input.url].filter((v) => typeof v === "string").join(" ")
      : typeof input === "string"
        ? input
        : "";
  const { actionClass, risk } = classifyAndRisk(toolName, text);
  return { actionClass, risk, proposed: summarizeInput(toolName, input) };
}

// ---------------------------------------------------------------- pending state

let pending = new Map(); // tool_use_id -> record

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
  fs.writeFileSync(opts.stateFile, JSON.stringify({ pending: Array.from(pending.values()) }, null, 2) + "\n");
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
  // OTLP JSON encodes 64-bit integers as strings. Values beyond 2^53 lose
  // precision; milliseconds are still accurate enough for Canary Gate.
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
    tool_use_id: record.request_id,
    session_id: record.session_id ?? undefined,
    prompt_id: record.prompt_id ?? undefined,
    permission_mode: record.permission_mode ?? undefined,
    cwd: record.cwd ?? undefined,
    source: record.decision_source ?? undefined,
    tool_source: record.tool_source ?? undefined,
    event_sequence: record.event_sequence ?? undefined,
    classifier_verdict: record.classifier_verdict ?? undefined,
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
  if (payload.hook_event_name !== "PreToolUse") return [];
  const toolUseId = String(payload.tool_use_id || "").trim();
  if (!toolUseId) {
    console.error("skipping PreToolUse hook without tool_use_id");
    return [];
  }
  const { actionClass, risk, proposed } = analyze(payload.tool_name, payload.tool_input);
  const requestedMs = nowMs();
  pending.set(toolUseId, {
    request_id: toolUseId,
    session_id: payload.session_id ?? null,
    prompt_id: payload.prompt_id ?? null,
    permission_mode: payload.permission_mode ?? null,
    cwd: payload.cwd ?? null,
    action_class: actionClass,
    risk,
    proposed_action: proposed,
    requested_at_ms: requestedMs,
    expires_at_ms: requestedMs + TIMEOUT_MS,
  });
  saveState();
  return [];
}

function parseToolParameters(attrs) {
  const raw = attrs["tool_parameters"];
  if (!raw) return null;
  if (typeof raw === "object") return raw;
  if (typeof raw === "string") {
    try {
      return JSON.parse(raw);
    } catch {
      return null;
    }
  }
  return null;
}

function handleRecord(record) {
  const attrs = record.attrs || {};
  const eventName = String(attrs["event.name"] || "");
  if (eventName !== "tool_decision" && eventName !== "claude_code.tool_decision") return [];

  const toolUseId = String(attrs["tool_use_id"] || "").trim();
  if (!toolUseId) {
    console.error("skipping tool_decision without tool_use_id");
    return [];
  }
  const source = String(attrs["source"] || "").toLowerCase();
  const rawDecision = String(attrs["decision"] || "").toLowerCase();
  const decidedMs = parseTimeMs(attrs["event.timestamp"] || record.timestamp, nowMs());
  const existing = pending.get(toolUseId);
  if (existing) {
    pending.delete(toolUseId);
    saveState();
  }

  if (!HUMAN_SOURCES.has(source)) {
    // Automatic rule/mode decision or a policy hook decision: not a human.
    console.error(`skipping non-human claude-code decision (tool_use_id=${toolUseId}, source=${source || "unknown"})`);
    return [];
  }

  let decision;
  if (source === "user_abort") decision = "timeout";
  else if (source === "user_reject" || rawDecision === "reject") decision = "reject";
  else if (rawDecision === "accept") decision = "approve";
  else {
    console.error(`skipping unknown decision ${JSON.stringify(rawDecision)} for ${toolUseId}`);
    return [];
  }

  const toolName = String(attrs["tool_name"] || existing?.tool_name || "tool");
  let base = existing;
  if (!base) {
    const params = parseToolParameters(attrs);
    const { actionClass, risk, proposed } = analyze(toolName, params || {});
    base = {
      request_id: toolUseId,
      action_class: actionClass,
      risk,
      proposed_action: proposed,
      requested_at_ms: decidedMs,
      requested_at_estimated: true,
    };
  } else {
    base = { ...base };
  }
  base.tool_name = toolName;
  base.session_id = attrs["session.id"] ?? base.session_id ?? null;
  base.prompt_id = attrs["prompt.id"] ?? base.prompt_id ?? null;
  base.permission_mode = attrs["permission_mode"] ?? base.permission_mode ?? null;
  base.decision_source = source;
  base.tool_source = attrs["tool_source"] ?? null;
  base.event_sequence = attrs["event.sequence"] ?? null;
  base.classifier_verdict = attrs["classifier_verdict"] ?? null;

  const reviewer = pickReviewer(attrs["user.email"] || attrs["user.account_uuid"] || attrs["user.id"]);
  const extra = {};
  if (attrs["classification"]) extra.classification = attrs["classification"];
  if (attrs["permission_mode"]) extra.permission_mode = attrs["permission_mode"];

  return [buildEvent(base, decision, decidedMs, reviewer, extra)];
}

function detectAndHandle(payload) {
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) return [];
  // OTLP/HTTP JSON export body.
  if (Array.isArray(payload.resourceLogs)) {
    const events = [];
    for (const record of extractOtlpRecords(payload)) events.push(...handleRecord(record));
    return events;
  }
  // Raw OTLP logRecord-like object with attributes.
  if (payload.hook_event_name === undefined && (Array.isArray(payload.attributes) || typeof payload.attributes === "object")) {
    const attrs = flattenAttributes(payload.attributes);
    if (attrs["event.name"]) {
      return handleRecord({ kind: "otlp-log", attrs, timestamp: attrs["event.timestamp"] });
    }
  }
  if (payload.hook_event_name === "PreToolUse") return handleHook(payload);
  return [];
}

function expirePending() {
  const now = expireNowMs();
  const events = [];
  for (const [toolUseId, record] of Array.from(pending.entries())) {
    if (record.expires_at_ms && record.expires_at_ms <= now) {
      pending.delete(toolUseId);
      events.push(
        buildEvent(record, "timeout", record.expires_at_ms, pickReviewer(null), {
          timeout_ms: TIMEOUT_MS,
          reason: "no claude_code.tool_decision within CANARY_TIMEOUT_MS",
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
        // Both an empty OTLP/HTTP JSON ExportLogsServiceResponse and an empty
        // Claude Code hook output are "{}": the adapter never decides anything.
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
    console.error(`claude-code adapter listening on http://127.0.0.1:${port} (POST /hook and /v1/logs) -> ${CANARY_URL}/v1/events`);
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
