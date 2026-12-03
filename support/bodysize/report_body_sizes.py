#!/usr/bin/env python3
"""Report real Cursor request/response body sizes so route caps are evidence-based.

`docs/2.0-plan.md` Stage 0 asks to "record actual Cursor body-size
distributions before selecting route caps", and section 4 forbids keeping
`usize::MAX` body collection. This script reads a capture database produced by
`support/cursor-capture` and prints per-route percentiles, which is the input a
cap decision needs. The gateway always stores overflow flags and never
truncated bodies, so bytes over the capture limit are reported as a lower
bound, not silently as the real size.

Usage:
    python3 support/bodysize/report_body_sizes.py \
        --db "$HOME/Library/Application Support/crbyok/cursor-proxy-debugger.db"

    # machine-readable output for a report or a diff
    python3 support/bodysize/report_body_sizes.py --db capture.db --json

Exit status is 1 when a route already exceeds a configured suspicion
threshold, so the report can gate a cap change.
"""

from __future__ import annotations

import argparse
import json
import os
import sqlite3
import sys
from collections import defaultdict

# Advisory thresholds: any route routinely above these needs an explicit cap
# decision rather than the current unbounded collection.
SUSPICION_BYTES = {
    "request": 4 * 1024 * 1024,
    "response": 16 * 1024 * 1024,
}


def route_of(path: str) -> str:
    """Group by the Connect RPC or HTTP route, ignoring query strings."""
    path = path.split("?", 1)[0]
    if path.startswith("/__debuger__"):
        return "/__debuger__/*"
    return path or "/"


def percentile(sorted_values: list[int], fraction: float) -> int:
    if not sorted_values:
        return 0
    index = min(len(sorted_values) - 1, int(round(fraction * (len(sorted_values) - 1))))
    return sorted_values[index]


def load(db_path: str) -> list[dict]:
    if not os.path.exists(db_path):
        raise SystemExit(f"capture database not found: {db_path}")
    uri = f"file:{db_path}?mode=ro"
    connection = sqlite3.connect(uri, uri=True)
    try:
        rows = connection.execute(
            "SELECT payload_json FROM exchanges ORDER BY started_at_ms DESC"
        ).fetchall()
    finally:
        connection.close()
    exchanges = []
    for (payload,) in rows:
        entry = json.loads(payload)
        exchanges.append(entry)
    return exchanges


def summarize(exchanges: list[dict]) -> dict:
    routes: dict[str, dict] = defaultdict(
        lambda: {"request": [], "response": [], "truncated": 0, "count": 0}
    )
    for entry in exchanges:
        path = entry.get("path") or route_of(entry.get("url", ""))
        key = route_of(path)
        bucket = routes[key]
        bucket["count"] += 1
        for direction in ("request", "response"):
            payload = entry.get(direction) or {}
            size = int(payload.get("size") or 0)
            bucket[direction].append(size)
            if payload.get("rawTruncated"):
                bucket["truncated"] += 1
    report = {}
    for route, bucket in routes.items():
        report[route] = {"count": bucket["count"], "truncated": bucket["truncated"]}
        for direction in ("request", "response"):
            values = sorted(bucket[direction])
            report[route][direction] = {
                "count": len(values),
                "max": values[-1] if values else 0,
                "p50": percentile(values, 0.50),
                "p95": percentile(values, 0.95),
                "p99": percentile(values, 0.99),
            }
    return report


def render_text(report: dict) -> str:
    lines = []
    header = f"{'route':52} {'dir':8} {'n':>6} {'p50':>10} {'p95':>10} {'p99':>10} {'max':>10}"
    lines.append(header)
    lines.append("-" * len(header))
    for route in sorted(report, key=lambda route: -report[route]["count"]):
        entry = report[route]
        for direction in ("request", "response"):
            values = entry[direction]
            lines.append(
                f"{route[:52]:52} {direction:8} {values['count']:>6} "
                f"{values['p50']:>10} {values['p95']:>10} {values['p99']:>10} {values['max']:>10}"
            )
        if entry["truncated"]:
            lines.append(
                f"{'':52} {'':8} {entry['truncated']:>6} truncated capture(s): "
                "sizes above are lower bounds"
            )
    return "\n".join(lines)


def over_thresholds(report: dict) -> list[str]:
    failures = []
    for route, entry in report.items():
        for direction, limit in SUSPICION_BYTES.items():
            if entry[direction]["p95"] > limit:
                failures.append(
                    f"{route} {direction} p95 {entry[direction]['p95']} > {limit}"
                )
    return failures


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", required=True, help="path to the capture SQLite database")
    parser.add_argument("--json", action="store_true", help="emit JSON instead of a table")
    parser.add_argument(
        "--no-thresholds",
        action="store_true",
        help="report only; do not exit non-zero on an advisory threshold",
    )
    args = parser.parse_args()
    exchanges = load(args.db)
    if not exchanges:
        print("the capture database holds no exchanges yet", file=sys.stderr)
        return 0
    report = summarize(exchanges)
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(render_text(report))
        print()
        print(f"{len(exchanges)} exchange(s) from {args.db}")
    failures = [] if args.no_thresholds else over_thresholds(report)
    for failure in failures:
        print(f"threshold exceeded: {failure}", file=sys.stderr)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
