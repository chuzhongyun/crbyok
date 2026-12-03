#!/usr/bin/env python3
"""Run the official OpenAI and Anthropic SDKs against a live crbyok.

Stage 0 requires external-API SDK smoke tests: the gateway must behave like
the provider it imitates when a real client library talks to it, not only when
a Rust test replays bytes. This script drives both SDKs over real HTTP against
a real `crbyok-server` process, with a fixture model whose upstream is a local
SSE server, and asserts on what the SDKs observe.

Usage (from the repository root):
    python3 support/sdk-smoke/run_sdk_smoke.py --server target/debug/crbyok-server

The SDKs must be importable by the interpreter that runs this script:
    python3 -m venv .venv-sdk-smoke && .venv-sdk-smoke/bin/pip install openai anthropic
    .venv-sdk-smoke/bin/python support/sdk-smoke/run_sdk_smoke.py

Exit status is 0 only when every check passes.
"""

from __future__ import annotations

import argparse
import contextlib
import http.server
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

CONTROL_TOKEN = "sdk-smoke-control-token"
GATEWAY_KEY = "sdk-smoke-gateway-key"
UPSTREAM_KEY = "sdk-smoke-upstream-key"


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class Upstream:
    """Minimal provider that streams the three wire formats stage 0 needs."""

    def __init__(self) -> None:
        self.port = free_port()
        self.requests: list[dict] = []
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_args) -> None:  # silence the default logging
                pass

            def do_POST(self) -> None:  # noqa: N802 - BaseHTTPRequestHandler API
                length = int(self.headers.get("content-length", "0"))
                raw = self.rfile.read(length) if length else b"{}"
                try:
                    body = json.loads(raw)
                except json.JSONDecodeError:
                    body = {"_unparsed": raw.decode("utf-8", "replace")}
                outer.requests.append(
                    {"path": self.path, "headers": dict(self.headers), "body": body}
                )
                stream = bool(body.get("stream"))
                if self.path.endswith("/messages"):
                    self._messages(stream)
                elif self.path.endswith("/responses"):
                    self._responses(stream)
                else:
                    self._chat(stream)

            def _send_json(self, payload: dict) -> None:
                data = json.dumps(payload).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def _start_sse(self) -> None:
                self.send_response(200)
                self.send_header("content-type", "text/event-stream")
                self.send_header("cache-control", "no-cache")
                self.send_header("connection", "close")
                self.end_headers()

            def _event(self, payload, event: str | None = None) -> None:
                chunk = ""
                if event:
                    chunk += f"event: {event}\n"
                chunk += f"data: {json.dumps(payload)}\n\n"
                self.wfile.write(chunk.encode())
                self.wfile.flush()

            def _chat(self, stream: bool) -> None:
                if not stream:
                    self._send_json(
                        {
                            "id": "chatcmpl-1",
                            "object": "chat.completion",
                            "created": 1,
                            "model": "fixture",
                            "choices": [
                                {
                                    "index": 0,
                                    "message": {
                                        "role": "assistant",
                                        "content": "hi there",
                                    },
                                    "finish_reason": "stop",
                                }
                            ],
                            "usage": {
                                "prompt_tokens": 3,
                                "completion_tokens": 2,
                                "total_tokens": 5,
                            },
                        }
                    )
                    return
                self._start_sse()
                base = {
                    "id": "chatcmpl-1",
                    "object": "chat.completion.chunk",
                    "created": 1,
                    "model": "fixture",
                }
                self._event({**base, "choices": [{"index": 0, "delta": {"role": "assistant", "content": "hi "}, "finish_reason": None}]})
                self._event({**base, "choices": [{"index": 0, "delta": {"content": "there"}, "finish_reason": None}]})
                self._event({**base, "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}})
                self.wfile.write(b"data: [DONE]\n\n")
                self.wfile.flush()

            def _responses(self, stream: bool) -> None:
                item = {
                    "id": "msg_1",
                    "type": "message",
                    "role": "assistant",
                    "status": "completed",
                    "content": [
                        {"type": "output_text", "text": "hi there", "annotations": []}
                    ],
                }
                if not stream:
                    self._send_json(
                        {
                            "id": "resp_1",
                            "object": "response",
                            "status": "completed",
                            "output": [item],
                            "usage": {
                                "input_tokens": 3,
                                "output_tokens": 2,
                                "total_tokens": 5,
                            },
                        }
                    )
                    return
                self._start_sse()
                self._event({"type": "response.created", "response": {"id": "resp_1", "object": "response", "status": "in_progress"}})
                self._event({"type": "response.output_item.added", "output_index": 0, "item": {"id": "msg_1", "type": "message", "role": "assistant", "content": []}})
                self._event({"type": "response.output_text.delta", "item_id": "msg_1", "output_index": 0, "content_index": 0, "delta": "hi "})
                self._event({"type": "response.output_text.delta", "item_id": "msg_1", "output_index": 0, "content_index": 0, "delta": "there"})
                self._event({"type": "response.output_text.done", "item_id": "msg_1", "output_index": 0, "content_index": 0, "text": "hi there"})
                self._event({"type": "response.output_item.done", "output_index": 0, "item": item})
                self._event({"type": "response.completed", "response": {"id": "resp_1", "object": "response", "status": "completed", "output": [item], "usage": {"input_tokens": 3, "output_tokens": 2, "total_tokens": 5}}})

            def _messages(self, stream: bool) -> None:
                if not stream:
                    self._send_json(
                        {
                            "id": "msg_1",
                            "type": "message",
                            "role": "assistant",
                            "model": "fixture",
                            "content": [{"type": "text", "text": "hi there"}],
                            "stop_reason": "end_turn",
                            "stop_sequence": None,
                            "usage": {"input_tokens": 3, "output_tokens": 2},
                        }
                    )
                    return
                self._start_sse()
                self._event({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "model": "fixture", "content": [], "stop_reason": None, "stop_sequence": None, "usage": {"input_tokens": 3, "output_tokens": 1}}}, "message_start")
                self._event({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}, "content_block_start")
                self._event({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "hi there"}}, "content_block_delta")
                self._event({"type": "content_block_stop", "index": 0}, "content_block_stop")
                self._event({"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": None}, "usage": {"output_tokens": 2}}, "message_delta")
                self._event({"type": "message_stop"}, "message_stop")

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", self.port), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def start(self) -> str:
        self.thread.start()
        return f"http://127.0.0.1:{self.port}"

    def stop(self) -> None:
        self.server.shutdown()
        self.server.server_close()


class Gateway:
    """The real crbyok-server process under test."""

    def __init__(self, binary: str, upstream_base: str) -> None:
        self.data_dir = tempfile.mkdtemp(prefix="byok-sdk-smoke-")
        self.port = free_port()
        self.base = f"http://127.0.0.1:{self.port}"
        env = {
            **os.environ,
            "CRBYOK_DATA_DIR": self.data_dir,
            "CRBYOK_LISTEN_ADDR": f"127.0.0.1:{self.port}",
            "CRBYOK_CONTROL_TOKEN": CONTROL_TOKEN,
            "CRBYOK_RUN_MODE": "lite",
            "CRBYOK_SECRET_VAULT": "memory",
            "RUST_LOG": "crbyok_server=warn",
        }
        self.process = subprocess.Popen(
            [binary],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )
        self.upstream_base = upstream_base

    def wait_ready(self, timeout: float = 45.0) -> None:
        deadline = time.time() + timeout
        while time.time() < deadline:
            if self.process.poll() is not None:
                stderr = self.process.stderr.read().decode("utf-8", "replace")
                raise SystemExit(f"crbyok-server exited early:\n{stderr}")
            with contextlib.suppress(urllib.error.URLError, ConnectionError):
                with urllib.request.urlopen(
                    f"{self.base}/__byok-api__/healthz", timeout=2
                ) as response:
                    if response.status == 204:
                        return
            time.sleep(0.25)
        raise SystemExit("crbyok-server did not become healthy in time")

    def control(self, method: str, path: str, body: dict | None = None):
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(
            f"{self.base}{path}",
            data=data,
            method=method,
            headers={
                "x-byok-token": CONTROL_TOKEN,
                "content-type": "application/json",
            },
        )
        with urllib.request.urlopen(request, timeout=20) as response:
            raw = response.read()
            return response.status, (json.loads(raw) if raw else None)

    def configure(self) -> None:
        """Create one model per protocol plus a passthrough-capable model."""
        models = []
        for order, (name, model_type, endpoint, model_id) in enumerate(
            [
                ("chat", "openai", "/v1/chat/completions", "chat-model"),
                ("responses", "openai", "/v1/responses", "responses-model"),
                ("messages", "anthropic", "", "messages-model"),
            ]
        ):
            models.append(
                {
                    "sort_order": order,
                    "display_name": name,
                    "group_name": name,
                    "hidden": False,
                    "type": model_type,
                    "base_url": self.upstream_base,
                    "use_full_url": False,
                    "credential": {"action": "replace", "value": UPSTREAM_KEY},
                    "tooltip_data": "sdk smoke",
                    "model_id": model_id,
                    "openai_endpoint": endpoint,
                }
            )
        self.control("POST", "/__byok-api__/api/v2/models", {"models": models})
        self.control(
            "PUT",
            "/__byok-api__/api/v2/settings/external-api",
            {"enabled": True, "credential": {"action": "replace", "value": GATEWAY_KEY}},
        )

    def stop(self) -> None:
        self.process.terminate()
        with contextlib.suppress(subprocess.TimeoutExpired):
            self.process.wait(timeout=15)
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait(timeout=10)


CHECKS: list[str] = []


def check(name: str, condition: bool, detail: str = "") -> None:
    if condition:
        CHECKS.append(name)
        print(f"  ok   {name}")
        return
    print(f"  FAIL {name}{': ' + detail if detail else ''}")
    raise SystemExit(1)


def smoke_openai(gateway: Gateway) -> None:
    import openai

    print("OpenAI SDK")
    client = openai.OpenAI(base_url=f"{gateway.base}/byok/v1", api_key=GATEWAY_KEY)

    models = client.models.list()
    ids = {model.id for model in models.data}
    check("models.list exposes model catalog", {"chat/chat-model", "messages/messages-model"} <= ids, str(ids))

    completion = client.chat.completions.create(
        model="chat/chat-model",
        messages=[{"role": "user", "content": "hi"}],
    )
    check("chat.completions returns text", completion.choices[0].message.content == "hi there", repr(completion.choices[0].message.content))
    check("chat.completions carries usage", completion.usage.total_tokens == 5, repr(completion.usage))

    chunks = list(
        client.chat.completions.create(
            model="chat/chat-model",
            messages=[{"role": "user", "content": "hi"}],
            stream=True,
        )
    )
    text = "".join(
        chunk.choices[0].delta.content or ""
        for chunk in chunks
        if chunk.choices
    )
    check("chat stream reassembles text", text == "hi there", repr(text))

    response = client.responses.create(
        model="responses/responses-model",
        input="hi",
    )
    check("responses.create returns output_text", response.output_text == "hi there", repr(response.output_text))

    events = []
    for event in client.responses.create(
        model="responses/responses-model",
        input="hi",
        stream=True,
    ):
        events.append(event.type)
    check("responses stream ends with response.completed", events and events[-1] == "response.completed", repr(events))


def smoke_anthropic(gateway: Gateway) -> None:
    import anthropic

    print("Anthropic SDK")
    # The Anthropic SDK appends `/v1/messages` itself, unlike the OpenAI SDK
    # which appends `/chat/completions`; the base must stop at `/byok`.
    client = anthropic.Anthropic(base_url=f"{gateway.base}/byok", api_key=GATEWAY_KEY)

    message = client.messages.create(
        model="messages/messages-model",
        max_tokens=64,
        messages=[{"role": "user", "content": "hi"}],
    )
    check("messages.create returns a text block", message.content[0].text == "hi there", repr(message.content))
    check("messages.create stop_reason is end_turn", message.stop_reason == "end_turn", repr(message.stop_reason))

    streamed = ""
    with client.messages.stream(
        model="messages/messages-model",
        max_tokens=64,
        messages=[{"role": "user", "content": "hi"}],
    ) as stream:
        for text in stream.text_stream:
            streamed += text
        final = stream.get_final_message()
    check("messages stream reassembles text", streamed == "hi there", repr(streamed))
    check("messages stream finalizes", final.stop_reason == "end_turn", repr(final.stop_reason))


def smoke_auth(gateway: Gateway) -> None:
    print("Authentication")
    import openai

    client = openai.OpenAI(base_url=f"{gateway.base}/byok/v1", api_key="wrong-key")
    try:
        client.models.list()
    except openai.AuthenticationError as error:
        check("wrong key is rejected as 401", error.status_code == 401, repr(error.status_code))
    else:
        check("wrong key is rejected as 401", False, "no error raised")


def smoke_upstream_wire(gateway: Gateway, upstream: Upstream) -> None:
    print("Upstream wire")
    paths = [entry["path"] for entry in upstream.requests]
    check("upstream saw chat, responses and messages", any(p.endswith("/chat/completions") for p in paths) and any(p.endswith("/responses") for p in paths) and any(p.endswith("/messages") for p in paths), repr(paths))
    for entry in upstream.requests:
        headers = {key.lower(): value for key, value in entry["headers"].items()}
        if entry["path"].endswith("/messages"):
            check("anthropic upstream got x-api-key", headers.get("x-api-key") == UPSTREAM_KEY, repr(headers.get("x-api-key")))
            check("anthropic upstream keeps version", headers.get("anthropic-version") is not None, repr(headers))
        else:
            check("openai upstream got bearer auth", headers.get("authorization") == f"Bearer {UPSTREAM_KEY}", repr(headers.get("authorization")))
        check("gateway key never reaches upstream", GATEWAY_KEY not in json.dumps(headers), "gateway key leaked")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", default="target/debug/crbyok-server", help="path to the crbyok-server binary")
    args = parser.parse_args()
    if not os.path.exists(args.server):
        print(f"server binary not found: {args.server}", file=sys.stderr)
        return 2
    for module in ("openai", "anthropic"):
        try:
            __import__(module)
        except ImportError:
            print(f"missing Python SDK: {module}. See the module docstring.", file=sys.stderr)
            return 2

    upstream = Upstream()
    gateway = Gateway(args.server, upstream.start())
    try:
        gateway.wait_ready()
        gateway.configure()
        smoke_openai(gateway)
        smoke_anthropic(gateway)
        smoke_auth(gateway)
        smoke_upstream_wire(gateway, upstream)
    finally:
        gateway.stop()
        upstream.stop()
    print(f"\n{len(CHECKS)} checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
