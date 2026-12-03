"""Local provider fixture the differential replay points every model at."""

from __future__ import annotations

import http.server
import json
import socket
import threading


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class Upstream:
    """Streams deterministic, protocol-shaped responses and records requests."""

    def __init__(self) -> None:
        self.port = free_port()
        self.calls: list[dict] = []
        self._lock = threading.Lock()
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *_args) -> None:
                pass

            def do_POST(self) -> None:  # noqa: N802 - BaseHTTPRequestHandler API
                length = int(self.headers.get("content-length") or 0)
                raw = self.rfile.read(length) if length else b"{}"
                try:
                    body = json.loads(raw)
                except json.JSONDecodeError:
                    body = {"_unparsed": raw.decode("utf-8", "replace")}
                with outer._lock:
                    outer.calls.append(
                        {
                            "path": self.path,
                            "headers": {
                                key.lower(): value
                                for key, value in self.headers.items()
                            },
                            "body": body,
                        }
                    )
                stream = bool(body.get("stream"))
                if self.path.endswith("/messages"):
                    self._messages(stream)
                elif self.path.endswith("/responses"):
                    self._responses(stream)
                else:
                    self._chat(stream)

            def _json(self, payload: dict) -> None:
                data = json.dumps(payload).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def _sse(self) -> None:
                self.send_response(200)
                self.send_header("content-type", "text/event-stream")
                self.send_header("cache-control", "no-cache")
                self.send_header("connection", "close")
                self.end_headers()

            def _event(self, payload, name: str | None = None) -> None:
                chunk = (f"event: {name}\n" if name else "") + f"data: {json.dumps(payload)}\n\n"
                self.wfile.write(chunk.encode())
                self.wfile.flush()

            def _chat(self, stream: bool) -> None:
                if not stream:
                    self._json(
                        {
                            "id": "chatcmpl-fixture",
                            "object": "chat.completion",
                            "created": 0,
                            "model": "fixture",
                            "choices": [
                                {
                                    "index": 0,
                                    "message": {"role": "assistant", "content": "fixture reply"},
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
                self._sse()
                base = {
                    "id": "chatcmpl-fixture",
                    "object": "chat.completion.chunk",
                    "created": 0,
                    "model": "fixture",
                }
                self._event({**base, "choices": [{"index": 0, "delta": {"role": "assistant", "content": "fixture "}, "finish_reason": None}]})
                self._event({**base, "choices": [{"index": 0, "delta": {"content": "reply"}, "finish_reason": None}]})
                self._event({**base, "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}})
                self.wfile.write(b"data: [DONE]\n\n")
                self.wfile.flush()

            def _responses(self, stream: bool) -> None:
                item = {
                    "id": "msg_fixture",
                    "type": "message",
                    "role": "assistant",
                    "status": "completed",
                    "content": [
                        {"type": "output_text", "text": "fixture reply", "annotations": []}
                    ],
                }
                if not stream:
                    self._json(
                        {
                            "id": "resp_fixture",
                            "object": "response",
                            "status": "completed",
                            "output": [item],
                            "usage": {"input_tokens": 3, "output_tokens": 2, "total_tokens": 5},
                        }
                    )
                    return
                self._sse()
                self._event({"type": "response.created", "response": {"id": "resp_fixture", "object": "response", "status": "in_progress"}})
                self._event({"type": "response.output_item.added", "output_index": 0, "item": {"id": "msg_fixture", "type": "message", "role": "assistant", "content": []}})
                self._event({"type": "response.output_text.delta", "item_id": "msg_fixture", "output_index": 0, "content_index": 0, "delta": "fixture "})
                self._event({"type": "response.output_text.delta", "item_id": "msg_fixture", "output_index": 0, "content_index": 0, "delta": "reply"})
                self._event({"type": "response.output_text.done", "item_id": "msg_fixture", "output_index": 0, "content_index": 0, "text": "fixture reply"})
                self._event({"type": "response.output_item.done", "output_index": 0, "item": item})
                self._event({"type": "response.completed", "response": {"id": "resp_fixture", "object": "response", "status": "completed", "output": [item], "usage": {"input_tokens": 3, "output_tokens": 2, "total_tokens": 5}}})

            def _messages(self, stream: bool) -> None:
                if not stream:
                    self._json(
                        {
                            "id": "msg_fixture",
                            "type": "message",
                            "role": "assistant",
                            "model": "fixture",
                            "content": [{"type": "text", "text": "fixture reply"}],
                            "stop_reason": "end_turn",
                            "stop_sequence": None,
                            "usage": {"input_tokens": 3, "output_tokens": 2},
                        }
                    )
                    return
                self._sse()
                self._event({"type": "message_start", "message": {"id": "msg_fixture", "type": "message", "role": "assistant", "model": "fixture", "content": [], "stop_reason": None, "stop_sequence": None, "usage": {"input_tokens": 3, "output_tokens": 1}}}, "message_start")
                self._event({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}, "content_block_start")
                self._event({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "fixture reply"}}, "content_block_delta")
                self._event({"type": "content_block_stop", "index": 0}, "content_block_stop")
                self._event({"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": None}, "usage": {"output_tokens": 2}}, "message_delta")
                self._event({"type": "message_stop"}, "message_stop")

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", self.port), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    @property
    def base(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def start(self) -> None:
        self.thread.start()

    def stop(self) -> None:
        self.server.shutdown()
        self.server.server_close()

    def reset(self) -> None:
        with self._lock:
            self.calls.clear()

    def observations(self) -> list[dict]:
        """What the gateway asked the provider, with credentials described
        by category instead of by value so a leaked key would still differ."""
        with self._lock:
            calls = list(self.calls)
        described = []
        for call in calls:
            headers = dict(call["headers"])
            described.append(
                {
                    "path": call["path"],
                    "authorization": _credential_kind(headers.get("authorization")),
                    "x_api_key": _credential_kind(headers.get("x-api-key")),
                    "anthropic_version": headers.get("anthropic-version"),
                    "body": call["body"],
                }
            )
        return described


def _credential_kind(value: str | None) -> str | None:
    if value is None:
        return None
    if value.startswith("Bearer "):
        return "bearer"
    return "header"
