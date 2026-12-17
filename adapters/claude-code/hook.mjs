#!/usr/bin/env node
// Canary Gate adapter example for Claude Code hooks (Node 18+, no npm deps).
// Usage: node hook.mjs <decision> [action_class] [risk] [proposed_action...]
// Example: CANARY_REQUEST_ID=req_123 node hook.mjs approve deploy high "Ship checkout v2"
// Env: CANARY_URL (base URL, default http://127.0.0.1:8787), CANARY_REQUEST_ID,
// CANARY_REVIEWER, CANARY_ACTION_CLASS, CANARY_RISK, CANARY_PROPOSED_ACTION,
// CANARY_REQUESTED_AT, CANARY_DECIDED_AT. Reviewer falls back to USER, then USERNAME.
import { randomUUID } from "node:crypto";

const [decision, classArg, riskArg, ...words] = process.argv.slice(2);
if (!decision) {
  console.error("Usage: node hook.mjs <decision> [action_class] [risk] [proposed_action...]");
  process.exit(1);
}
const action_class = classArg || process.env.CANARY_ACTION_CLASS || "other";
const now = Date.now();
const base = (process.env.CANARY_URL || "http://127.0.0.1:8787").replace(/\/+$/, "");
const event = {
  v: 1,
  source: "claude-code",
  request_id: process.env.CANARY_REQUEST_ID || randomUUID(),
  action_class,
  risk: riskArg || process.env.CANARY_RISK || "medium",
  proposed_action: words.join(" ") || process.env.CANARY_PROPOSED_ACTION || `${action_class} request`,
  requested_at: process.env.CANARY_REQUESTED_AT || new Date(now - 20000).toISOString(),
  decided_at: process.env.CANARY_DECIDED_AT || new Date(now).toISOString(),
  reviewer: process.env.CANARY_REVIEWER || process.env.USER || process.env.USERNAME || "unknown",
  decision,
  is_canary: false,
};

const response = await fetch(`${base}/v1/events`, {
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
if (!response.ok || !result || (Array.isArray(result.errors) && result.errors.length > 0)) {
  process.exit(1);
}
