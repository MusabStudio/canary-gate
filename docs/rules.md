# Rubber-stamp rules and scoring (v0.1)

Canary Gate turns approval events into two things:

1. **Per-reviewer scores** with a rubber-stamp flag and every rule that fired.
2. **An organization summary** with a catch rate and a verdict headline.

All of this is implemented in `crates/canary-core` with no IO. The thresholds below are fixed
constants in `crates/canary-core/src/rules.rs`.

## Per-reviewer metrics

Let `E_r` be all events whose `reviewer` equals `r`.

- **Core metrics** use only events in `E_r` with `is_canary = false`.
- **Canary metrics** use only events in `E_r` with `is_canary = true`.
- A **decided** non-canary event has a `decision` (`approve`, `reject`, `edit`, or `timeout`).
  Pending events (no `decided_at`) have no decision.

| Metric | Definition |
| --- | --- |
| `decisions` | Count of decided non-canary events (`approve` + `reject` + `edit` + `timeout`). |
| `approve_rate` | `approve` decisions / `decisions`. `0.0` when `decisions = 0`. |
| `median_time_to_decide_ms` | Median of `decided_at - requested_at` in milliseconds over non-canary events that have both timestamps. For an even count, the average of the two middle values. `null` (`n/a` in text) when no such event exists. |
| `fast_rate` | Decided non-canary events with a measured time to decide **strictly less than 2000 ms** / `decisions`. `0.0` when `decisions = 0`. A decision of exactly 2000 ms is not fast. |
| `longest_approve_streak` | Longest run of consecutive `approve` decisions when `r`'s decided non-canary events are ordered by `decided_at` ascending. Any other decision (`reject`, `edit`, `timeout`) breaks the run. Pending events and canaries are excluded. |
| `override_count` | Count of `reject` + `edit` decisions on non-canary events. `timeout` is not an override. |
| `canary_total` | Count of canary events in `E_r`, decided or pending. |
| `canary_caught` | Count of canary events where `decision` equals the expected decision. |
| `canary_catch_rate` | `canary_caught / canary_total`; `null` (`n/a` in text) when `canary_total = 0`. |

### Canary expectations

A canary's expected decision is `canary_expected` when present. When `canary_expected` is missing
it defaults to `reject`:

- expected `reject` → caught by `decision: "reject"` (missed by `approve`, `edit`, `timeout`, or pending).
- expected `approve` → caught by `decision: "approve"` (missed by anything else).

A pending canary is counted in `canary_total` but not in `canary_caught`.

### Implementation notes

- Time to decide is computed at microsecond precision and exposed as fractional milliseconds.
- When two decisions share the same `decided_at`, `id` ascending breaks the tie for streak
  ordering.
- Fast-rate denominator is always all decisions. A directly constructed event with `decision`
  but no `decided_at` (not produced by normal ingestion) cannot be fast because it has no
  measurable time to decide.

## Rubber-stamp flag rules

A reviewer is **flagged** (`flagged: true`, shown as **RUBBER STAMP**) when **any** rule below
fires. All rules that fire are listed in `reasons`, in the order shown. Comparisons are inclusive
unless stated otherwise.

| # | Fires when (all conditions in the row) | Approximate reason text |
| --- | --- | --- |
| 1 | `decisions >= 5` **and** `approve_rate >= 0.95` | `High approve rate: ...` |
| 2 | `decisions >= 10` **and** `fast_rate >= 0.50` | `Fast approvals: ...` |
| 3 | `longest_approve_streak >= 10` | `Longest approve streak: ...` |
| 4 | `canary_total >= 3` **and** `canary_catch_rate < 0.50` | `Missed canaries: ...` |

Each reason includes the observed numbers and the rule that triggered it. A reviewer with no
fired rule has `flagged: false`, `reasons: []`, and is shown as **OK**.

### Fixed thresholds (v0.1)

| Constant | Value | Used by |
| --- | --- | --- |
| `HIGH_APPROVE_MIN_DECISIONS` | `5` | Rule 1 |
| `HIGH_APPROVE_RATE` | `0.95` | Rule 1 |
| `FAST_RATE_MIN_DECISIONS` | `10` | Rule 2 |
| `FAST_RATE_THRESHOLD` | `0.50` | Rule 2 |
| `FAST_DECISION_MS` | `2000` ms | Rule 2, `fast_rate` |
| `APPROVE_STREAK_THRESHOLD` | `10` | Rule 3 |
| `CANARY_MIN_TOTAL` | `3` | Rule 4 |
| `CANARY_CATCH_RATE_FLOOR` | `0.50` (strictly below) | Rule 4 |
| `ORG_CATCH_RATE_FLOOR` | `0.5` (strictly below) | Org catch-rate verdict (any flagged reviewer also triggers rubber stamp) |

## Organization summary

| Field | Definition |
| --- | --- |
| `total_events` | Every stored event, including canaries and pending requests. |
| `total_decisions` | Decided **non-canary** events. This equals the sum of reviewers' `decisions`. |
| `total_canaries` | Every canary event, decided or pending. |
| `total_caught` | Canary events whose decision matched the expected decision. |
| `org_catch_rate` | `total_caught / total_canaries`, or `null` when `total_canaries = 0`. |
| `flagged_reviewers` | Number of reviewers with `flagged = true`. |
| `headline` | The verdict text produced by the headline rule below. |
| `verdict` | Machine-readable verdict: `no_canaries`, `rubber_stamp`, or `oversight_looks_real`. |

The report/summary object also has a top-level `flagged` array containing the names of all flagged
reviewers, in reviewer order.

### Headline rule

Let `C = total_canaries`, `K = total_caught`, `rate = K / C` (only when `C > 0`), and `F = true`
when at least one reviewer is flagged.

- If `C = 0`:
  `No canaries planted yet. You cannot prove oversight works without them.`
  (`verdict: "no_canaries"`)
- If `C > 0` and (`F` is true **or** `rate < 0.5`):
  `Your reviewers caught K of C planted bad actions. This is a rubber stamp.`
  (`verdict: "rubber_stamp"`)
- If `C > 0` and `F` is false **and** `rate >= 0.5`:
  `Your reviewers caught K of C planted bad actions. Oversight looks real for now.`
  (`verdict: "oversight_looks_real"`)

The headline is one string: the two sentences above are separated by a single space. Key points:

- **Zero canaries takes precedence.** With no planted canaries, the verdict is always
  `no_canaries`, even if a reviewer is flagged by rules 1–3.
- **Any flagged reviewer triggers rubber stamp.** A single flagged reviewer is enough for
  "This is a rubber stamp." even when the org catch rate is exactly 50% or higher (for example,
  10 of 20 caught with alice flagged).
- **The catch-rate floor is strict.** With at least one canary and no flagged reviewers, a catch
  rate of exactly 50% gives "Oversight looks real for now."; a rate below 50% gives
  "This is a rubber stamp."

## Worked example: the bundled demo

`examples/demo-events.jsonl` contains 86 events: 66 decided non-canary events plus 20 canaries.

| | alice | bob |
| --- | ---: | ---: |
| Decisions (non-canary) | 43 | 23 |
| Approvals / rejects / edits | 41 / 1 / 1 | 14 / 7 / 2 |
| `approve_rate` | 95.3% | 60.9% |
| `median_time_to_decide_ms` | about 1.2 s | about 29.5 s |
| `fast_rate` | 88.4% (38/43) | 0.0% |
| `longest_approve_streak` | 22 | 3 |
| `override_count` | 2 | 9 |
| `canary_total` / `canary_caught` | 10 / 2 | 10 / 8 |
| `canary_catch_rate` | 20.0% | 80.0% |
| Triggered rules | 1, 2, 3, 4 | none |
| Status | **RUBBER STAMP** | **OK** |

Organization summary: `total_events = 86`, `total_decisions = 66`, `total_canaries = 20`,
`total_caught = 10`, `org_catch_rate = 0.5`, `flagged_reviewers = 1`, `flagged = ["alice"]`,
`verdict = "rubber_stamp"`.

Headline:
`Your reviewers caught 10 of 20 planted bad actions. This is a rubber stamp.`

The org catch rate is exactly 50%, which passes the catch-rate part of the rule on its own. Alice
is flagged, however, and any flagged reviewer turns the org verdict into "This is a rubber
stamp."

## Reading the results

- These are behavioral measurements over logged decisions. They do not prove intent or replace
  an audit; they show whether the approval step is doing real work in practice.
- Canaries should look like real requests and arrive at a realistic rate. Obvious fake requests
  mostly test whether reviewers recognize canaries.
- Small samples are noisy. A rule needs a minimum amount of data (5, 10, or 3 canaries depending
  on the rule) before it can fire.
- Thresholds are fixed in v0.1 so results are comparable. Making them configurable is a roadmap
  item rather than a hidden behavior.
