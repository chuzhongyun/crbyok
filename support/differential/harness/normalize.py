"""Normalization shared by the differential recorder and the comparator.

Everything here mirrors `server/tests/differential/normalize.rs` so a Rust test
and the Python harness agree on what counts as a difference. Keep the two in
step: the tokens are written into recorded expectations.
"""

from __future__ import annotations

import json
import re

from . import proto

TOKEN_UUID = "<UUID>"
TOKEN_MODEL_ID = "<MODEL_ID>"
TOKEN_PORT = "<PORT>"
TOKEN_TIMESTAMP = "<TIMESTAMP>"
TOKEN_EPOCH_MS = "<EPOCH_MS>"
TOKEN_PATH = "<PATH>"
TOKEN_NUMBER = "<N>"

_UUID = re.compile(
    r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b"
)
_TIMESTAMP = re.compile(
    r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})"
)
_LOOPBACK = re.compile(r"(127\.0\.0\.1|localhost):(\d{2,5})")
_TEMP_PATH = re.compile(
    r"(?:/var/folders/[^/\s]+/[^/\s]+/T|/tmp|/private/tmp|/var/tmp|"
    r"[A-Za-z]:\\\\Users\\\\[^\\\\\s]+\\\\AppData\\\\Local\\\\Temp)/[^\s\"',}]*"
)
_EPOCH_MS = re.compile(r"\b1[6-9]\d{11}\b|\b2\d{12}\b")

# A legacy 16-hex-digit model hash, seen in v1 model ids and tooltips.
_MODEL_HASH = re.compile(r"(?<![0-9a-fA-F])[0-9a-f]{16}(?![0-9a-fA-F])")

TIMING_KEYS = frozenset(
    {
        "elapsed_ms",
        "duration_ms",
        "durationMs",
        "durationMS",
        "started_at_ms",
        "updated_at_ms",
        "created_at_ms",
        "completed_at_ms",
        "first_event_at_ms",
        "queue_ms",
        "ttft_ms",
    }
)

# Volatile header values: a header keeps its presence but never its bytes.
VOLATILE_HEADER_VALUES = frozenset(
    {"date", "server", "set-cookie", "etag", "last-modified", "content-length"}
)


def text(value: str) -> str:
    # v1 identified a model by a 16-hex content hash; v2 uses a UUID. Both are
    # an opaque model identity to Cursor, so they collapse to a single token.
    # The UUID pattern is applied first because a UUID contains hex runs; the
    # hash pattern requires non-hex neighbours so it cannot eat half a UUID.
    normalized = _UUID.sub(TOKEN_MODEL_ID, value)
    normalized = _MODEL_HASH.sub(TOKEN_MODEL_ID, normalized)
    normalized = _TIMESTAMP.sub(TOKEN_TIMESTAMP, normalized)
    normalized = _LOOPBACK.sub(lambda match: f"{match.group(1)}:{TOKEN_PORT}", normalized)
    normalized = _TEMP_PATH.sub(TOKEN_PATH, normalized)
    normalized = _EPOCH_MS.sub(TOKEN_EPOCH_MS, normalized)
    return normalized


def value(entry):
    if isinstance(entry, str):
        return text(entry)
    if isinstance(entry, list):
        return [value(item) for item in entry]
    if isinstance(entry, dict):
        return {
            key: value(item)
            for key, item in entry.items()
            if key not in TIMING_KEYS
        }
    return entry


def classify_content_type(content_type: str) -> str:
    content_type = (content_type or "").split(";", 1)[0].strip().lower()
    if not content_type:
        return "none"
    if content_type == "text/event-stream":
        return "event-stream"
    if content_type == "application/proto":
        return "proto"
    if content_type == "application/json":
        return "json"
    return content_type


def describe_body(content_type: str, body: bytes):
    """Describes a body by shape, not by byte length or embedded random ids."""
    kind = classify_content_type(content_type)
    if kind == "event-stream":
        return describe_event_stream(body)
    if kind == "json":
        try:
            return value(json.loads(body))
        except (json.JSONDecodeError, UnicodeDecodeError):
            return "<unparsed-json>"
    if kind == "proto":
        # Connect unary responses are protobuf. Compare the decoded message
        # shape, not the byte count: a field a build stopped emitting is a real
        # compatibility break, while one extra optional field is a decision.
        return proto.describe(body)
    if kind == "none":
        return None
    return text(body.decode("utf-8", "replace"))


def describe_event_stream(body: bytes):
    events = []
    decoded = body.decode("utf-8", "replace").replace("\r\n", "\n")
    for block in decoded.split("\n\n"):
        block = block.strip()
        if not block:
            continue
        event_name = None
        data_lines = []
        for line in block.split("\n"):
            if line.startswith("event:"):
                event_name = line[len("event:"):].strip()
            elif line.startswith("data:"):
                data_lines.append(line[len("data:"):].strip())
        payload = "\n".join(data_lines)
        described = {"event": event_name}
        if payload == "[DONE]":
            described["data"] = "[DONE]"
        else:
            try:
                described["data"] = value(json.loads(payload))
            except json.JSONDecodeError:
                described["data"] = text(payload)
        events.append(described)
    return events


def observation(observation: dict) -> dict:
    return value(observation)
