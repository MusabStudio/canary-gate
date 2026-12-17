#!/usr/bin/env node
// No-install self-test for the Codex adapter.
// Feeds documented PermissionRequest hook JSON + OTLP/HTTP JSON
// codex.tool_decision records through adapter.mjs, captures POSTs on a local
// HTTP server, and checks the Canary Gate event v1 contract. No harness is installed.

import http from "node:http";
import path from "node:path";
import fs from "node:fs";
import os from "node:os";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const ADAPTER = path.join(here, "adapter.mjs");
const FIXTURES = path.join(here, "fixtures");

function startCapture() {
  const posts = [];
  const server = http.createServer((req, res) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      const text = Buffer.concat(chunks).toString("utf8");
      let body = null;
      try {
        body = JSON.parse(text);
      } catch {
        body = text;
      }
      posts.push({ method: req.method, url: req.url, body });
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ ingested: 1, duplicates: 0, errors: [] }));
    });
  });
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      resolve({ posts, url: `http://127.0.0.1:${port}`, close: () => new Promise((r) => server.close(r)) });
    });
  });
}

function runAdapter(inputText, env = {}, args = []) {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, [ADAPTER, ...args], {
      env: {
        ...process.env,
        CANARY_REVIEWER: "test-reviewer",
        ...env,
      },
      stdio: ["pipe", "pipe", "pipe"],
    });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (d) => (stdout += d));
    child.stderr.on("data", (d) => (stderr += d));
    child.on("close", (code) => resolve({ code, stdout, stderr }));
    child.stdin.end(inputText);
  });
}

async function runFixture(name, env = {}) {
  const capture = await startCapture();
  const text = fs.readFileSync(path.join(FIXTURES, name), "utf8");
  const result = await runAdapter(text, { CANARY_URL: capture.url, ...env });
  await capture.close();
  return { ...result, posts: capture.posts };
}

const failures = [];
function check(condition, message) {
  if (!condition) failures.push(message);
}

function expectSingle(name, run, expected) {
  check(run.code === 0, `${name}: adapter exited ${run.code}; stderr=${run.stderr}`);
  check(run.posts.length === 1, `${name}: expected 1 POST, got ${run.posts.length}`);
  const post = run.posts[0];
  if (!post) return;
  const ev = post.body;
  check(post.method === "POST" && post.url === "/v1/events", `${name}: wrong method/path ${post.method} ${post.url}`);
  check(ev && ev.v === 1, `${name}: v must be 1`);
  check(ev.source === "codex", `${name}: source must be codex`);
  check(typeof ev.request_id === "string" && ev.request_id.length > 0, `${name}: request_id missing`);
  check(typeof ev.reviewer === "string" && ev.reviewer.length > 0, `${name}: reviewer missing`);
  check(typeof ev.proposed_action === "string" && ev.proposed_action.length > 0, `${name}: proposed_action missing`);
  check(["low", "medium", "high", "critical"].includes(ev.risk), `${name}: invalid risk ${ev.risk}`);
  check(ev.is_canary === false, `${name}: is_canary must be false`);
  check(Date.parse(ev.requested_at) <= Date.parse(ev.decided_at), `${name}: requested_at after decided_at`);
  const helperKeys = new Set(["requested_at", "decided_at", "proposed_includes", "request_id_prefix", "metadata_includes"]);
  for (const [key, value] of Object.entries(expected)) {
    if (helperKeys.has(key)) continue;
    check(ev[key] === value, `${name}: ${key} expected ${JSON.stringify(value)}, got ${JSON.stringify(ev[key])}`);
  }
  if (expected.requested_at)
    check(Date.parse(ev.requested_at) === Date.parse(expected.requested_at), `${name}: requested_at mismatch ${ev.requested_at}`);
  if (expected.decided_at)
    check(Date.parse(ev.decided_at) === Date.parse(expected.decided_at), `${name}: decided_at mismatch ${ev.decided_at}`);
  if (expected.proposed_includes)
    check(ev.proposed_action.includes(expected.proposed_includes), `${name}: proposed_action should include ${expected.proposed_includes}, got ${ev.proposed_action}`);
  if (expected.request_id_prefix)
    check(String(ev.request_id).startsWith(expected.request_id_prefix), `${name}: request_id should start with ${expected.request_id_prefix}, got ${ev.request_id}`);
  for (const [key, value] of Object.entries(expected.metadata_includes || {})) {
    check(ev.metadata && ev.metadata[key] === value, `${name}: metadata.${key} expected ${JSON.stringify(value)}, got ${JSON.stringify(ev.metadata?.[key])}`);
  }
  check(ev.id === `codex:${ev.request_id}`, `${name}: id must be codex:<request_id>, got ${ev.id}`);
}

function otlpWithDecision(template, overrides) {
  const copy = JSON.parse(JSON.stringify(template));
  for (const [key, value] of Object.entries(overrides)) {
    const attrs = copy.resourceLogs[0].scopeLogs[0].logRecords[0].attributes;
    const found = attrs.find((a) => a.key === key);
    if (found) found.value = { stringValue: value };
  }
  return copy;
}

async function main() {
  const approve = await runFixture("approve.json", { CANARY_NOW: "2026-12-17T12:00:00.000Z" });
  expectSingle("approve.json", approve, {
    request_id: "call_codex_approve_001",
    reviewer: "bob@example.com",
    action_class: "deploy",
    risk: "high",
    decision: "approve",
    requested_at: "2026-12-17T12:00:00.000Z",
    decided_at: "2026-12-17T12:00:25.000Z",
    proposed_includes: "railway up --prod",
    metadata_includes: { conversation_id: "thr_0199codexapprove001", turn_id: "turn_approve_1", source: "user" },
  });
  console.log(`PASS approve.json (${approve.posts[0]?.body?.decision} after ${approve.posts[0]?.body ? Date.parse(approve.posts[0].body.decided_at) - Date.parse(approve.posts[0].body.requested_at) : "?"} ms, reviewer=${approve.posts[0]?.body?.reviewer})`);

  const reject = await runFixture("reject.json", { CANARY_NOW: "2026-12-17T12:10:00.000Z" });
  expectSingle("reject.json", reject, {
    request_id: "call_codex_reject_002",
    reviewer: "bob@example.com",
    action_class: "delete",
    risk: "high",
    decision: "reject",
    requested_at: "2026-12-17T12:10:00.000Z",
    decided_at: "2026-12-17T12:10:08.500Z",
    proposed_includes: "rm -rf /tmp/build-cache",
  });
  console.log(`PASS reject.json (${reject.posts[0]?.body?.decision}, action_class=${reject.posts[0]?.body?.action_class})`);

  const risky = await runFixture("risky-approve.json", { CANARY_NOW: "2026-12-17T12:20:00.000Z" });
  expectSingle("risky-approve.json", risky, {
    request_id: "call_codex_risky_003",
    reviewer: "alice@example.com",
    action_class: "delete",
    risk: "critical",
    decision: "approve",
    requested_at: "2026-12-17T12:20:00.000Z",
    decided_at: "2026-12-17T12:20:00.900Z",
    proposed_includes: "rm -rf /prod/backups",
  });
  console.log(`PASS risky-approve.json (approved destructive command in <2s, action_class=${risky.posts[0]?.body?.action_class}, risk=${risky.posts[0]?.body?.risk})`);

  const timeout = await runFixture("timeout.json", {
    CANARY_NOW: "2026-12-15T09:00:00.000Z",
    CANARY_ADVANCE_MS: "360000",
    CANARY_TIMEOUT_MS: "300000",
  });
  expectSingle("timeout.json", timeout, {
    request_id_prefix: "timeout:thr_0199codextimeout004:shell:",
    reviewer: "test-reviewer",
    action_class: "network",
    risk: "high",
    decision: "timeout",
    requested_at: "2026-12-15T09:00:00.000Z",
    decided_at: "2026-12-15T09:05:00.000Z",
  });
  console.log(`PASS timeout.json (no tool_decision -> decision=${timeout.posts[0]?.body?.decision})`);

  const autoConfig = await runFixture("auto-config.json", { CANARY_NOW: "2026-12-17T12:30:00.000Z" });
  check(autoConfig.code === 0, `auto-config.json: adapter exited ${autoConfig.code}`);
  check(autoConfig.posts.length === 0, `auto-config.json: expected 0 POSTs (source=config is not a human decision), got ${autoConfig.posts.length}`);
  console.log(`PASS auto-config.json (source=config skipped, 0 posts)`);

  // FIFO pairing: two PermissionRequest hooks in the same session, then two decisions.
  {
    const capture = await startCapture();
    const pair = JSON.parse(fs.readFileSync(path.join(FIXTURES, "approve.json"), "utf8"));
    const hook = pair[0];
    const otlp = pair[1];
    const hookA = { ...hook, tool_input: { command: "npm test", description: "Run tests" } };
    const hookB = { ...hook, tool_input: { command: "rm -rf /prod/backups", description: "Clean backups" } };
    const decisionA = otlpWithDecision(otlp, {
      call_id: "call_fifo_a",
      "event.timestamp": "2026-12-17T12:00:25.000Z",
    });
    const decisionB = otlpWithDecision(otlp, {
      call_id: "call_fifo_b",
      decision: "denied",
      "event.timestamp": "2026-12-17T12:00:30.000Z",
    });
    const stream = [hookA, hookB, decisionA, decisionB].map((x) => JSON.stringify(x)).join("\n");
    const run = await runAdapter(stream, { CANARY_URL: capture.url, CANARY_NOW: "2026-12-17T12:00:00.000Z" });
    await capture.close();
    check(run.code === 0, `fifo: adapter exited ${run.code}; stderr=${run.stderr}`);
    check(capture.posts.length === 2, `fifo: expected 2 POSTs, got ${capture.posts.length}`);
    const [first, second] = capture.posts.map((p) => p.body);
    check(first?.request_id === "call_fifo_a" && first?.proposed_action.includes("npm test"), `fifo: first decision should pair with first hook, got ${JSON.stringify(first?.proposed_action)}`);
    check(first?.decision === "approve" && first?.action_class === "shell", "fifo: first should be shell approve");
    check(second?.request_id === "call_fifo_b" && second?.proposed_action.includes("rm -rf /prod/backups"), `fifo: second decision should pair with second hook, got ${JSON.stringify(second?.proposed_action)}`);
    check(second?.decision === "reject" && second?.action_class === "delete" && second?.risk === "critical", "fifo: second should be delete/critical reject");
    console.log(`PASS FIFO pairing of hook requests to tool_decision records (${capture.posts.length} events)`);
  }

  // State-file pairing across invocations.
  {
    const capture = await startCapture();
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "canary-codex-"));
    const stateFile = path.join(dir, "state.json");
    const pair = JSON.parse(fs.readFileSync(path.join(FIXTURES, "approve.json"), "utf8"));
    const r1 = await runAdapter(JSON.stringify(pair[0]), { CANARY_URL: capture.url, CANARY_NOW: "2026-12-17T12:00:00.000Z" }, ["--state-file", stateFile]);
    const r2 = await runAdapter(JSON.stringify(pair[1]), { CANARY_URL: capture.url, CANARY_NOW: "2026-12-17T12:00:25.000Z" }, ["--state-file", stateFile]);
    const r3 = await runAdapter(JSON.stringify(pair[1]), { CANARY_URL: capture.url, CANARY_NOW: "2026-12-17T12:00:26.000Z" }, ["--state-file", stateFile]);
    await capture.close();
    check(r1.code === 0 && r2.code === 0 && r3.code === 0, "state-file: adapter failed");
    const uniqueIds = new Set(capture.posts.map((p) => p.body?.id));
    check(capture.posts.length >= 1 && uniqueIds.size === 1, `state-file: expected one unique event across invocations, got ${capture.posts.length} posts / ${uniqueIds.size} ids`);
    check(capture.posts[0]?.body?.decision === "approve", "state-file: decision should be approve");
    console.log(`PASS state-file pairing across invocations (${capture.posts.length} post(s), ${uniqueIds.size} unique id)`);
  }

  if (failures.length) {
    console.error(`\nFAIL (${failures.length})`);
    for (const failure of failures) console.error(` - ${failure}`);
    process.exit(1);
  }
  console.log(`\nALL PASS (codex adapter)`);
}

main().catch((err) => {
  console.error(err?.stack || String(err));
  process.exit(1);
});
