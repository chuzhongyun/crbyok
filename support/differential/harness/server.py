"""Starts one server build against an isolated data root and drives it."""

from __future__ import annotations

import contextlib
import json
import os
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from dataclasses import dataclass

CONTROL_TOKEN = "differential-control-token"


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


@dataclass
class Response:
    status: int
    content_type: str
    body: bytes


class Server:
    def __init__(self, binary: str, upstream_base: str) -> None:
        self.binary = binary
        self.upstream_base = upstream_base
        self.data_dir = tempfile.mkdtemp(prefix="byok-differential-")
        self.port = free_port()
        self.base = f"http://127.0.0.1:{self.port}"
        self.process: subprocess.Popen | None = None
        self.is_v2: bool = False

    def start(self) -> None:
        env = {
            **os.environ,
            "CRBYOK_DATA_DIR": self.data_dir,
            "CRBYOK_LISTEN_ADDR": f"127.0.0.1:{self.port}",
            "CRBYOK_CONTROL_TOKEN": CONTROL_TOKEN,
            "CRBYOK_RUN_MODE": "lite",
            "CRBYOK_SECRET_VAULT": "memory",
            # A failing v1 build and a failing v2 build must produce the same
            # quiet stderr so a log comparison is meaningful.
            "RUST_LOG": "crbyok_server=warn",
        }
        self.process = subprocess.Popen(
            [self.binary],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )
        self._wait_ready()
        try:
            status, _ = self.control("GET", "/__byok-api__/api/v2/meta")
            self.is_v2 = status == 200
        except urllib.error.HTTPError:
            self.is_v2 = False

    def _wait_ready(self, timeout: float = 60.0) -> None:
        deadline = time.time() + timeout
        while time.time() < deadline:
            if self.process is not None and self.process.poll() is not None:
                stderr = self.process.stderr.read().decode("utf-8", "replace")
                raise SystemExit(f"server exited before becoming ready:\n{stderr}")
            with contextlib.suppress(urllib.error.URLError, ConnectionError):
                with urllib.request.urlopen(
                    f"{self.base}/__byok-api__/healthz", timeout=2
                ) as response:
                    if response.status == 204:
                        return
            time.sleep(0.2)
        raise SystemExit("server did not become healthy in time")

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
        with urllib.request.urlopen(request, timeout=30) as response:
            raw = response.read()
            return response.status, (json.loads(raw) if raw else None)

    def create_model(self, model: dict) -> None:
        payload = {
            "sort_order": model.get("sort_order", 0),
            "display_name": model["display_name"],
            "group_name": model.get("group_name"),
            "hidden": model.get("hidden", False),
            "type": model.get("type", "openai"),
            "base_url": self.upstream_base,
            "use_full_url": False,
            "tooltip_data": "differential fixture",
            "model_id": model["model_id"],
            "openai_endpoint": model.get("openai_endpoint", "/v1/chat/completions"),
        }
        if self.is_v2:
            payload["credential"] = {
                "action": "replace",
                "value": model.get("api_key", "upstream-key"),
            }
            self.control("POST", "/__byok-api__/api/v2/models", {"models": [payload]})
        else:
            payload["api_key"] = model.get("api_key", "upstream-key")
            self.control("POST", "/__byok-api__/api/models", {"models": [payload]})

    def enable_external_api(self, key: str) -> None:
        if self.is_v2:
            self.control(
                "PUT",
                "/__byok-api__/api/v2/settings/external-api",
                {"enabled": True, "credential": {"action": "replace", "value": key}},
            )
        else:
            self.control(
                "PUT",
                "/__byok-api__/api/settings/external-api",
                {"enabled": True, "api_key": key},
            )

    def list_models(self):
        if self.is_v2:
            _, data = self.control("GET", "/__byok-api__/api/v2/models")
            models = (data or {}).get("items", [])
        else:
            _, models = self.control("GET", "/__byok-api__/api/models")
        # Only the fields that describe behavior, sorted so ordering is stable.
        return sorted(
            (
                {
                    "display_name": model.get("display_name"),
                    "group_name": model.get("group_name"),
                    "model_id": model.get("model_id"),
                    "type": model.get("type"),
                    "hidden": model.get("hidden"),
                    "has_secret": model.get("has_secret"),
                }
                for model in (models or [])
            ),
            key=lambda entry: json.dumps(entry, sort_keys=True),
        )

    def terminal_state(self) -> dict:
        """The logical end state a scenario cares about, independent of paths."""
        status: dict = {}
        prefix = "/__byok-api__/api/v2" if self.is_v2 else "/__byok-api__/api"
        for endpoint, key in (
            (f"{prefix}/settings/run-mode", "run_mode"),
            (f"{prefix}/settings/external-api", "external_api"),
        ):
            with contextlib.suppress(urllib.error.URLError, urllib.error.HTTPError):
                _, value = self.control("GET", endpoint)
                if isinstance(value, dict) and "api_key" in value:
                    # Never carry a credential into a recorded expectation.
                    value = {
                        name: ("<SET>" if name == "api_key" and entry else entry)
                        for name, entry in value.items()
                    }
                status[key] = value
        return status

    def send(self, request: dict) -> Response:
        path = request["path"]
        unwrap_v2_models = self.is_v2 and path == "/__byok-api__/api/models"
        if unwrap_v2_models:
            path = "/__byok-api__/api/v2/models"
        url = f"{self.base}{path}"
        headers = dict(request.get("headers") or {})
        body = request.get("body")
        data = None
        if body is not None:
            data = body.encode() if isinstance(body, str) else json.dumps(body).encode()
            headers.setdefault("content-type", "application/json")
        prepared = urllib.request.Request(url, data=data, method=request.get("method", "POST"), headers=headers)
        try:
            with urllib.request.urlopen(prepared, timeout=60) as response:
                raw = response.read()
                if unwrap_v2_models and response.status == 200:
                    raw = json.dumps(json.loads(raw).get("items", [])).encode()
                return Response(
                    status=response.status,
                    content_type=response.headers.get("content-type", ""),
                    body=raw,
                )
        except urllib.error.HTTPError as error:
            return Response(
                status=error.code,
                content_type=error.headers.get("content-type", ""),
                body=error.read(),
            )

    def stop(self) -> None:
        if self.process is None:
            return
        self.process.terminate()
        with contextlib.suppress(subprocess.TimeoutExpired):
            self.process.wait(timeout=20)
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait(timeout=10)
        self.process = None
