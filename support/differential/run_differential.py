#!/usr/bin/env python3
"""Replay identical Cursor scenarios through a v1 and a v2 server and diff them.

`docs/2.0-plan.md` Stage 0 asks for a "v1 vs v2 differential replay harness"
using the `v1.0.5` release binary as the test oracle, and section 6 requires
comparing "observable frames, provider requests, tool actions, and terminal
logical state" after normalizing timestamps, UUIDs and ports.

This script is the harness:

  * it starts a chosen server binary against a throwaway data root and a local
    provider fixture;
  * it replays every scenario file listed in `scenarios/`;
  * it records a normalized observation set per scenario;
  * with `--record` it writes the observations to `recorded/<build>/`; with
    `--compare` it diffs two recorded directories and exits non-zero on any
    difference.

Usage:
    python3 support/differential/run_differential.py --server <v1 server> --record build v1
    python3 support/differential/run_differential.py --server <v2 server> --record build v2
    python3 support/differential/run_differential.py --compare build v1 build v2

Record files are committed for the v1.0.5 oracle so a v2 run can be checked
without a v1 binary present.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)

from harness.server import Server  # noqa: E402
from harness.upstream import Upstream  # noqa: E402
from harness import normalize  # noqa: E402

SCENARIO_DIR = os.path.join(HERE, "scenarios")
RECORDED_DIR = os.path.join(HERE, "recorded")


def load_scenarios() -> list[dict]:
    scenarios = []
    for name in sorted(os.listdir(SCENARIO_DIR)):
        if not name.endswith(".json"):
            continue
        with open(os.path.join(SCENARIO_DIR, name), encoding="utf-8") as handle:
            scenario = json.load(handle)
        scenario.setdefault("name", name[: -len(".json")])
        scenarios.append(scenario)
    return scenarios


def run_scenario(server: Server, upstream: Upstream, scenario: dict) -> dict:
    """Replays one scenario and returns its normalized observation."""
    upstream.reset()
    for call in scenario.get("models", []):
        server.create_model(call)
    if scenario.get("enable_external_api"):
        server.enable_external_api(scenario.get("external_api_key", "gateway-key"))

    requests = scenario.get("requests", [])
    responses = []
    for request in requests:
        responses.append(server.send(request))

    observation = {
        "scenario": scenario["name"],
        "responses": [
            {
                "status": response.status,
                "content_type": normalize.classify_content_type(response.content_type),
                "body": normalize.describe_body(response.content_type, response.body),
            }
            for response in responses
        ],
        "upstream": upstream.observations(),
        "models": server.list_models(),
        "terminal_state": server.terminal_state(),
    }
    return normalize.observation(observation)


def record(build: str, server_binary: str) -> int:
    scenario_list = load_scenarios()
    if not scenario_list:
        print("no scenarios found", file=sys.stderr)
        return 2
    target = os.path.join(RECORDED_DIR, build)
    os.makedirs(target, exist_ok=True)
    upstream = Upstream()
    upstream.start()
    try:
        # One fresh data root per scenario: a scenario must not observe state a
        # previous one left behind, and v1 rejects a duplicate model id.
        for scenario in scenario_list:
            server = Server(server_binary, upstream.base)
            try:
                server.start()
                observation = run_scenario(server, upstream, scenario)
            finally:
                server.stop()
            path = os.path.join(target, f"{scenario['name']}.json")
            with open(path, "w", encoding="utf-8") as handle:
                json.dump(observation, handle, indent=2, sort_keys=True)
                handle.write("\n")
            print(f"  recorded {scenario['name']}")
    finally:
        upstream.stop()
    print(f"\n{len(scenario_list)} scenario(s) recorded in {target}")
    return 0


def load_allowed() -> list[dict]:
    path = os.path.join(HERE, "allowed_differences.json")
    if not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as handle:
        return json.load(handle).get("allowed_differences", [])


def allowed(difference: dict, rules: list[dict]) -> dict | None:
    """Returns the rule that excuses a difference, or None.

    A rule excuses a difference only when the difference's JSON path ends with
    one of the rule's configured suffixes. That keeps the allowlist narrow: a
    rule about `.api_key` can never hide a changed streaming event.
    """
    path = difference["path"]
    for rule in rules:
        for suffix in rule["matches"]["path_suffix"]:
            if path.endswith(suffix):
                return rule
    return None


def compare(left_build: str, right_build: str) -> int:
    left_dir = os.path.join(RECORDED_DIR, left_build)
    right_dir = os.path.join(RECORDED_DIR, right_build)
    for directory in (left_dir, right_dir):
        if not os.path.isdir(directory):
            print(f"missing recorded build: {directory}", file=sys.stderr)
            return 2
    rules = load_allowed()
    left_names = {name for name in os.listdir(left_dir) if name.endswith(".json")}
    right_names = {name for name in os.listdir(right_dir) if name.endswith(".json")}
    failures = []
    excused: dict[str, int] = {}
    for name in sorted(left_names - right_names):
        failures.append(f"{name}: only recorded for {left_build}")
    for name in sorted(right_names - left_names):
        failures.append(f"{name}: only recorded for {right_build}")
    for name in sorted(left_names & right_names):
        with open(os.path.join(left_dir, name), encoding="utf-8") as handle:
            left = json.load(handle)
        with open(os.path.join(right_dir, name), encoding="utf-8") as handle:
            right = json.load(handle)
        for difference in diff_values(left, right, name):
            rule = allowed(difference, rules)
            if rule is not None:
                excused[rule["id"]] = excused.get(rule["id"], 0) + 1
                continue
            failures.append(difference["text"])
    for rule_id, count in sorted(excused.items()):
        print(f"  allowed ({count}): {rule_id}")
    if failures:
        print(f"differential replay: {len(failures)} unexplained difference(s)\n", file=sys.stderr)
        for failure in failures:
            print(f"  {failure}", file=sys.stderr)
        return 1
    print(f"differential replay: {len(left_names)} scenario(s) consistent between "
          f"{left_build} and {right_build}")
    return 0


def diff_values(left, right, path: str, limit: int = 40) -> list[dict]:
    """Structural diff that names the first differences rather than dumping both.

    Each difference carries the dotted JSON path so the allowlist can be narrow.
    """
    differences: list[dict] = []
    if len(differences) >= limit:
        return differences

    def note(text: str) -> None:
        differences.append({"path": path, "text": text})

    if type(left) is not type(right):
        note(f"{path}: type {type(left).__name__} vs {type(right).__name__}")
        return differences
    if isinstance(left, dict):
        for key in sorted(set(left) | set(right)):
            if key not in left:
                differences.append({"path": f"{path}.{key}", "text": f"{path}.{key}: absent from the older recording"})
            elif key not in right:
                differences.append({"path": f"{path}.{key}", "text": f"{path}.{key}: absent from the newer recording"})
            else:
                differences.extend(diff_values(left[key], right[key], f"{path}.{key}", limit - len(differences)))
            if len(differences) >= limit:
                return differences
        return differences
    if isinstance(left, list):
        if len(left) != len(right):
            note(f"{path}: length {len(left)} vs {len(right)}")
        for index, (left_item, right_item) in enumerate(zip(left, right)):
            differences.extend(
                diff_values(left_item, right_item, f"{path}[{index}]", limit - len(differences))
            )
            if len(differences) >= limit:
                return differences
        return differences
    if left != right:
        note(f"{path}: {left!r} vs {right!r}")
    return differences


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--record", nargs=2, metavar=("BUILD", "SERVER_BINARY"),
                      help="replay every scenario against SERVER_BINARY and record as BUILD")
    mode.add_argument("--compare", nargs=2, metavar=("LEFT_BUILD", "RIGHT_BUILD"),
                      help="diff two recorded builds")
    args = parser.parse_args()
    if args.record:
        build, binary = args.record
        if not os.path.exists(binary):
            print(f"server binary not found: {binary}", file=sys.stderr)
            return 2
        return record(build, binary)
    left, right = args.compare
    return compare(left, right)


if __name__ == "__main__":
    sys.exit(main())
