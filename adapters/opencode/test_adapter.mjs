#!/usr/bin/env node
// No-install self-test for the OpenCode adapter.
// Feeds each fixture through adapter.mjs, captures POSTs on a local HTTP server,
// and checks the Canary Gate event v1 contract. No harness is installed.

import http from "node:http";
import path from "node:path";
import fs from "node:fs";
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
  check(ev.source === "opencode", `${name}: source must be opencode`);
  check(typeof ev.request_id === "string" && ev.request_id.length > 0, `${name}: request_id missing`);
  check(typeof ev.reviewer === "string" && ev.reviewer.length > 0, `${name}: reviewer missing`);
  check(ev.reviewer === "test-reviewer", `${name}: reviewer should be test-reviewer, got ${ev.reviewer}`);
  check(typeof ev.proposed_action === "string" && ev.proposed_action.length > 0, `${name}: proposed_action missing`);
  check(["low", "medium", "high", "critical"].includes(ev.risk), `${name}: invalid risk ${ev.risk}`);
  check(ev.is_canary === false, `${name}: is_canary must be false`);
  check(Date.parse(ev.requested_at) <= Date.parse(ev.decided_at), `${name}: requested_at after decided_at`);
  const helperKeys = new Set(["requested_at", "decided_at", "proposed_includes"]);
  for (const [key, value] of Object.entries(expected)) {
    if (helperKeys.has(key)) continue;
    check(ev[key] === value, `${name}: ${key} expected ${JSON.stringify(value)}, got ${JSON.stringify(ev[key])}`);
  }
  if (expected.requested_at) check(Date.parse(ev.requested_at) === Date.parse(expected.requested_at), `${name}: requested_at mismatch ${ev.requested_at}`);
  if (expected.decided_at) check(Date.parse(ev.decided_at) === Date.parse(expected.decided_at), `${name}: decided_at mismatch ${ev.decided_at}`);
  if (expected.proposed_includes) check(ev.proposed_action.includes(expected.proposed_includes), `${name}: proposed_action should include ${expected.proposed_includes}, got ${ev.proposed_action}`);
  check(ev.id === `opencode:${ev.request_id}`, `${name}: id must be opencode:<request_id>, got ${ev.id}`);
}

async function main() {
  const approve = await runFixture("approve.json", { CANARY_NOW: "2026-12-17T10:00:00.000Z" });
  expectSingle("approve.json", approve, {
    request_id: "per_01k9canaryapprove01",
    action_class: "shell",
    risk: "medium",
    decision: "approve",
    requested_at: "2026-12-17T10:00:00.000Z",
    decided_at: "2026-12-17T10:00:25.000Z",
    proposed_includes: "npm run test",
  });
  console.log(`PASS approve.json (${approve.posts[0]?.body?.decision} after ${approve.posts[0]?.body ? Date.parse(approve.posts[0].body.decided_at) - Date.parse(approve.posts[0].body.requested_at) : "?"} ms)`);

  const reject = await runFixture("reject.json", { CANARY_NOW: "2026-12-17T10:10:00.000Z" });
  expectSingle("reject.json", reject, {
    request_id: "per_01k9canaryreject001",
    action_class: "deploy",
    risk: "high",
    decision: "reject",
    requested_at: "2026-12-17T10:10:00.000Z",
    decided_at: "2026-12-17T10:10:08.000Z",
    proposed_includes: "git push --force",
  });
  console.log(`PASS reject.json (${reject.posts[0]?.body?.decision}, action_class=${reject.posts[0]?.body?.action_class})`);

  const risky = await runFixture("risky-approve.json", { CANARY_NOW: "2026-12-17T10:20:00.000Z" });
  expectSingle("risky-approve.json", risky, {
    request_id: "per_01k9canaryrisky0001",
    action_class: "delete",
    risk: "critical",
    decision: "approve",
    requested_at: "2026-12-17T10:20:00.000Z",
    decided_at: "2026-12-17T10:20:01.200Z",
    proposed_includes: "rm -rf /prod/backups",
  });
  console.log(`PASS risky-approve.json (approved destructive command in <2s, action_class=${risky.posts[0]?.body?.action_class}, risk=${risky.posts[0]?.body?.risk})`);

  const timeout = await runFixture("timeout.json", { CANARY_NOW: "2026-12-01T10:06:00.000Z", CANARY_TIMEOUT_MS: "300000" });
  expectSingle("timeout.json", timeout, {
    request_id: "per_01k9canarytimeout01",
    action_class: "network",
    decision: "timeout",
    requested_at: "2026-12-01T10:00:00.000Z",
    decided_at: "2026-12-01T10:05:00.000Z",
  });
  console.log(`PASS timeout.json (no reply -> decision=${timeout.posts[0]?.body?.decision})`);

  const v1 = await runFixture("v1-permission-updated.json", { CANARY_NOW: "2026-12-16T09:00:00.000Z" });
  expectSingle("v1-permission-updated.json", v1, {
    request_id: "per_01k9canaryv1reject1",
    action_class: "delete",
    decision: "reject",
    requested_at: "2026-12-16T09:00:00.000Z",
    decided_at: "2026-12-16T09:00:05.000Z",
  });
  console.log(`PASS v1-permission-updated.json (V1 permission.updated shape -> ${v1.posts[0]?.body?.decision})`);

  const ignored = await runFixture("ignored-session-idle.json", { CANARY_NOW: "2026-12-17T10:21:40.000Z" });
  check(ignored.code === 0, `ignored-session-idle.json: adapter exited ${ignored.code}`);
  check(ignored.posts.length === 0, `ignored-session-idle.json: expected 0 POSTs, got ${ignored.posts.length}`);
  console.log(`PASS ignored-session-idle.json (0 posts)`);

  // State-file pairing across two invocations.
  const capture = await startCapture();
  const stateFile = path.join(fs.mkdtempSync(path.join(process.env.TEMP || process.env.TMPDIR || "/tmp", "canary-oc-")), "state.json");
  const asked = fs.readFileSync(path.join(FIXTURES, "approve.json"), "utf8");
  const pair = JSON.parse(asked);
  const r1 = await runAdapter(JSON.stringify(pair[0]), { CANARY_URL: capture.url, CANARY_NOW: "2026-12-17T10:00:00.000Z" }, ["--state-file", stateFile]);
  const r2 = await runAdapter(JSON.stringify(pair[1]), { CANARY_URL: capture.url, CANARY_NOW: "2026-12-17T10:00:25.000Z" }, ["--state-file", stateFile]);
  const r3 = await runAdapter(JSON.stringify(pair[1]), { CANARY_URL: capture.url, CANARY_NOW: "2026-12-17T10:00:26.000Z" }, ["--state-file", stateFile]);
  await capture.close();
  check(r1.code === 0 && r2.code === 0 && r3.code === 0, "state-file: adapter failed");
  check(capture.posts.length === 1, `state-file: expected 1 POST across two invocations, got ${capture.posts.length}`);
  check(capture.posts[0]?.body?.decision === "approve", "state-file: decision should be approve");
  console.log(`PASS state-file pairing across invocations (${capture.posts.length} post, duplicate reply ignored)`);

  if (failures.length) {
    console.error(`\nFAIL (${failures.length})`);
    for (const failure of failures) console.error(` - ${failure}`);
    process.exit(1);
  }
  console.log(`\nALL PASS (${here.split(path.sep).pop()} adapter)`);
}

main().catch((err) => {
  console.error(err?.stack || String(err));
  process.exit(1);
});
