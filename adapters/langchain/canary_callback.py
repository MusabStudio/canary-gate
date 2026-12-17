#!/usr/bin/env python3
"""Canary Gate adapter example for LangChain / LangGraph human-in-the-loop callbacks.

Reads event JSON from stdin or builds it from env vars and POSTs it to
${CANARY_URL:-http://127.0.0.1:8787}/v1/events. Standard library only.
Env: CANARY_URL; SOURCE, REQUEST_ID, ACTION_CLASS, RISK, PROPOSED_ACTION,
REQUESTED_AT, DECIDED_AT, REVIEWER, DECISION, IS_CANARY, EVENT_ID,
CANARY_EXPECTED, METADATA (JSON) -- each also accepted with a CANARY_ prefix.
REVIEWER falls back to USER/USERNAME. Import post_event(event) in a callback.
"""
import json
import os
import sys
import uuid
from datetime import datetime, timedelta, timezone
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

BASE_URL = (os.environ.get("CANARY_URL") or "http://127.0.0.1:8787").rstrip("/")


def env(name, default=None):
    return os.environ.get(f"CANARY_{name}") or os.environ.get(name) or default


def utc_now(offset_seconds=0):
    moment = datetime.now(timezone.utc) + timedelta(seconds=offset_seconds)
    return moment.isoformat(timespec="milliseconds").replace("+00:00", "Z")


def post_event(event, base_url=None):
    """POST one event dict (or a list) and return the decoded JSON result."""
    request = Request(
        (base_url or BASE_URL).rstrip("/") + "/v1/events",
        data=json.dumps(event).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urlopen(request, timeout=10) as response:
        return json.loads(response.read().decode("utf-8"))


def event_from_env():
    now = utc_now()
    decision = env("DECISION")
    # Like the Node hook, default to a 20-second reading window for env-built
    # decisions so sample runs are not counted as sub-2-second approvals.
    default_requested = utc_now(-20) if decision else now
    is_canary = env("IS_CANARY", "false").lower() in ("1", "true", "yes")
    event = {
        "v": 1,
        "source": env("SOURCE", "langchain"),
        "request_id": env("REQUEST_ID", f"req_{uuid.uuid4().hex[:12]}"),
        "action_class": env("ACTION_CLASS", "other"),
        "risk": env("RISK", "medium"),
        "proposed_action": env("PROPOSED_ACTION", "(no proposed_action set)"),
        "requested_at": env("REQUESTED_AT", default_requested),
        "reviewer": env("REVIEWER", os.environ.get("USER") or os.environ.get("USERNAME") or "unknown"),
        "is_canary": is_canary,
    }
    if env("EVENT_ID"):
        event["id"] = env("EVENT_ID")
    if decision:
        event.update(decision=decision, decided_at=env("DECIDED_AT", now))
    if is_canary:
        event["canary_expected"] = env("CANARY_EXPECTED", "reject")
    if env("METADATA"):
        event["metadata"] = json.loads(env("METADATA"))
    return event


def main():
    raw = "" if sys.stdin.isatty() else sys.stdin.read().strip()
    try:
        result = post_event(json.loads(raw) if raw else event_from_env())
    except HTTPError as error:
        print(error.read().decode("utf-8"), file=sys.stderr)
        return 1
    except URLError as error:
        print(f"Canary Gate unreachable at {BASE_URL}: {error.reason}", file=sys.stderr)
        return 1
    print(json.dumps(result))
    return 1 if result.get("errors") else 0


if __name__ == "__main__":
    sys.exit(main())
