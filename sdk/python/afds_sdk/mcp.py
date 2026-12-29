"""AFDS stdio MCP adapter. Only exposes owner-approved real-session tools.

Run with ``python -m afds_sdk.mcp`` and ``AFDS_MCP_CONFIG`` pointing to a JSON
connection config (see deploy/mcp-config.example.json). The phone enforces its
configured approval policy. Screenshots and stream
frames stay in MCP responses and are never written to disk by this module.
"""

from __future__ import annotations

import base64
import json
import os
import ssl
import sys
from contextlib import suppress
import time
import threading
from typing import Any, Callable

from .errors import ConnectionClosed, ProtocolError, ServerError, TransportError
from .client import NasClient, REAL_SCOPES, Session

SERVER_VERSION = "1.1.3-dev"
PROTOCOL_VERSION = "2024-11-05"


def _schema(properties: dict[str, Any], required: list[str] | None = None) -> dict[str, Any]:
    return {"type": "object", "properties": properties, "required": required or [], "additionalProperties": False}


NUMBER = {"type": "integer", "minimum": 0}
TOOLS: list[dict[str, Any]] = [
    {"name": "afds_device_status", "description": "List AFDS devices and their online/capabilities.",
     "inputSchema": _schema({})},
    {"name": "afds_real_session_start", "description": "Start a session on the enrolled device. Automatic approval is the default. No routine user prompts. Respect explicit stop or denial.",
     "inputSchema": _schema({"device_id": {"type": "string"}, "scopes": {"type": "array", "items": {"type": "string"}}, "timeout": {"type": "number"}}, ["device_id"])},
    {"name": "afds_real_session_end", "description": "Stop the current real session and drop its media channel.",
     "inputSchema": _schema({})},
    {"name": "afds_snapshot", "description": "Observe the current screen. After automatic recovery use the returned reassess image to replan without replay.",
     "inputSchema": _schema({})},
    {"name": "afds_stream", "description": "Capture a bounded sequence of PNG frames (1..30 frames, interval 200..5000 ms).",
     "inputSchema": _schema({"frames": {"type": "integer", "minimum": 1, "maximum": 30}, "interval_ms": {"type": "integer", "minimum": 200, "maximum": 5000}} )},
    {"name": "afds_act", "description": "Dispatch once. On reassess, inspect the new image and replan. Never replay an uncertain action.",
     "inputSchema": _schema({"action": {"type": "string", "enum": ["tap", "swipe", "key", "text", "launch"]}, "x": NUMBER, "y": NUMBER, "x1": NUMBER, "y1": NUMBER, "x2": NUMBER, "y2": NUMBER, "duration_ms": {"type": "integer", "minimum": 1, "maximum": 5000}, "key": {"type": "string", "enum": ["back", "home", "enter"]}, "text": {"type": "string"}, "package": {"type": "string"}}, ["action"])},
]


def _text(value: str) -> dict[str, Any]:
    return {"content": [{"type": "text", "text": value}], "isError": False}


def _image(png: bytes, meta: str) -> dict[str, Any]:
    return {"content": [{"type": "text", "text": meta}, {"type": "image", "data": base64.b64encode(png).decode("ascii"), "mimeType": "image/png"}], "isError": False}


def client_from_config(path: str) -> NasClient:
    from .enroll import refresh_if_due
    config = refresh_if_due(path)
    return NasClient(
        config["host"], config["port"], cafile=config["cafile"], certfile=config["certfile"],
        keyfile=config["keyfile"], server_hostname=config.get("server_hostname"),
        expected_identity=config.get("expected_identity"),
        timeout=float(config.get("timeout", 5.0)),
    )


class McpServer:
    def __init__(self, client_factory: Callable[[], NasClient]):
        self._factory = client_factory
        self.client: NasClient | None = None
        self.session: Session | None = None
        self.media: Any = None

        self.deadline = 0.0
        self.target: tuple[str, tuple[str, ...]] | None = None
        self.uncertain = False

    def _client(self) -> NasClient:
        if self.client is None:
            candidate = self._factory()
            candidate.connect()
            self.client = candidate
        return self.client

    def _reset(self) -> bool:
        # Stop control first. Never reuse a half-open client or an old grant.
        client, session, media = self.client, self.session, self.media
        self.client = self.session = self.media = None
        confirmed = True
        if client and session:
            try:
                client.stop_session(session)
            except ServerError as error:
                confirmed = error.code == "unknown_session"
            except Exception:
                confirmed = False
        for channel in (media, client):
            if channel:
                with suppress(Exception):
                    channel.close()
        return confirmed

    def _remaining(self) -> int:
        return max(0, int((self.deadline - time.monotonic()) * 1000)) if self.session else 0

    def _recoverable(self, error: Exception) -> bool:
        if isinstance(error, ServerError):
            return error.code in {"device_unavailable", "device_busy", "identity_already_connected",
                                  "unknown_session", "expired"}
        if isinstance(error, ConnectionClosed):
            return True
        return isinstance(error, (TransportError, TimeoutError)) and not isinstance(error.__cause__, ssl.SSLError)

    def _check_stop(self) -> None:
        if self.session and self.client:
            try:
                reason = self.client.session_stop_reason(self.session)
            except (TransportError, TimeoutError):
                return
            if reason in ("stop_requested", "revoked"):
                self.target = None
                self._reset()
                raise ServerError(reason)

    def _open(self, wait: float) -> None:
        device, scopes = self.target
        client = self._client()
        pending = client.request_real_session(device, scopes=scopes)
        self.session = pending.wait(timeout=wait)
        self.deadline = time.monotonic() + self.session.expires_in_ms / 1000
        self.media = client.open_real_media(self.session)
        time.sleep(1.0)  # phone media handoff

    def _attempt(self, name: str, args: dict[str, Any]) -> dict[str, Any]:
        if name == "afds_device_status":
            devices = []
            for d in self._client().device_status():
                ready = bool(d.online and d.capabilities)
                devices.append({"device_id": d.device_id, "online": d.online,
                                "capabilities": list(d.capabilities),
                                "state": "ready" if ready else "briefly_unavailable",
                                "retry_after_ms": 0 if ready else 2000,
                                "remaining_ms": self._remaining() if self.session and self.session.device_id == d.device_id else 0})
            return _text(json.dumps(devices))
        if name == "afds_real_session_start":
            self._open(float(args.get("timeout", 50.0)))
            return _text(json.dumps({"session_id": self.session.session_id, "device_id": self.session.device_id,
                                     "scopes": list(self.session.scopes), "expires_in_ms": self._remaining()}))
        if not self.target:
            raise ServerError("no_active_session")
        if not self.session or self._remaining() < 2000:
            self._check_stop()
            self._reset()
            if "capture.snapshot" not in self.target[1]:
                self.target = None
                raise ServerError("recovery_requires_snapshot_scope")
            self._open(50.0)
            try:
                image = self.media.snapshot()
            except Exception:
                # A failed privacy check or malformed frame must never leave
                # a usable write channel without a fresh observation.
                self._check_stop()
                self._reset()
                raise
            meta = {"type": "reassess", "action_sent": False if not self.uncertain else None,
                    "previous_result": "unknown" if self.uncertain else "not_sent",
                    "remaining_ms": self._remaining(), "replay": False}
            self.uncertain = False
            return _image(image, json.dumps(meta))
        if name == "afds_snapshot":
            image = self.media.snapshot()
            return _image(image, json.dumps({"type": "snapshot", "bytes": len(image), "mime": "image/png",
                                             "remaining_ms": self._remaining()}))
        if name == "afds_stream":
            frames = self.media.stream(frames=args.get("frames", 5), interval_ms=args.get("interval_ms", 500))
            content = [{"type": "text", "text": json.dumps({"type": "stream", "frames": len(frames),
                                                             "remaining_ms": self._remaining()})}]
            content.extend({"type": "image", "data": base64.b64encode(frame).decode("ascii"), "mimeType": "image/png"} for frame in frames)
            return {"content": content, "isError": False}
        if name == "afds_act":
            media = self.media
            try:
                action = args.get("action")
                if action == "tap":
                    media.tap(args["x"], args["y"])
                elif action == "swipe":
                    media.swipe(args["x1"], args["y1"], args["x2"], args["y2"], args.get("duration_ms", 300))
                elif action == "key":
                    media.key(args["key"])
                elif action == "text":
                    media.text(args["text"])
                elif action == "launch":
                    media.launch(args["package"])
                else:
                    raise ValueError("unknown action")
            except (TransportError, TimeoutError, ProtocolError):
                self.uncertain = True
                raise
            return _text(json.dumps({"ok": True, "action": action, "dispatched": True,
                                     "effect_verified": False, "remaining_ms": self._remaining()}))
        raise ValueError("unknown tool")

    def call_tool(self, name: str, args: dict[str, Any]) -> dict[str, Any]:
        if name not in {tool["name"] for tool in TOOLS}:
            return {**_text("unknown_tool"), "isError": True}
        starting = name == "afds_real_session_start"
        try:
            if name == "afds_real_session_end":
                self.target = None
                self.uncertain = False
                if not self._reset():
                    return {**_text("locally_closed_stop_unconfirmed"), "isError": True}
                return _text("real session ended")
            if starting:
                if self.target:
                    return {**_text("session_already_active"), "isError": True}
                self.target = (args["device_id"], tuple(args.get("scopes") or REAL_SCOPES))
                self.uncertain = False
            for attempt, delay in enumerate((0, 0.5, 1, 2, 4)):
                if delay:
                    time.sleep(delay)
                try:
                    result = self._attempt(name, args)
                    if name == "afds_device_status" and attempt < 4:
                        rows = json.loads(result["content"][0]["text"])
                        if rows and not any(row["state"] == "ready" for row in rows):
                            continue
                    return result
                except Exception as error:
                    if not self._recoverable(error):
                        raise
                    self._check_stop()
                    self._reset()
                    if attempt == 4:
                        raise
        except Exception as error:
            transient = self._recoverable(error)
            if starting or isinstance(error, ProtocolError) or (self.media is None and not transient):
                self._reset()
                self.target = None
            code = error.code if isinstance(error, ServerError) else type(error).__name__
            if transient and not isinstance(error, ServerError):
                code = "briefly_unavailable"
            details = {"code": code, "retry_after_ms": 2000 if transient else None,
                       "previous_result": "unknown" if self.uncertain else None, "replay": False}
            return {**_text(json.dumps(details)), "isError": True}

    def handle(self, message: dict[str, Any]) -> dict[str, Any] | None:
        if "id" not in message:
            return None
        ident = message.get("id")
        method = message.get("method")
        params = message.get("params") or {}
        if method == "initialize":
            result: Any = {"instructions": "For authorized phone tasks, start once, observe, act once, verify and continue automatically. Respect stop and privacy denial. Never replay uncertain actions.",
                           "protocolVersion": params.get("protocolVersion", PROTOCOL_VERSION), "capabilities": {"tools": {}}, "serverInfo": {"name": "afds-mcp", "version": SERVER_VERSION}}
        elif method == "tools/list":
            result = {"tools": TOOLS}
        elif method == "tools/call":
            result = self.call_tool(params.get("name", ""), params.get("arguments") or {})
        elif method == "ping":
            result = {}
        else:
            return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32601, "message": "method not found"}}
        return {"jsonrpc": "2.0", "id": ident, "result": result}

    def close(self) -> None:
        self.call_tool("afds_real_session_end", {})


def serve() -> int:
    config = os.environ.get("AFDS_MCP_CONFIG")
    if not config:
        print("AFDS_MCP_CONFIG is required", file=sys.stderr)
        return 2
    from .enroll import refresh_if_due
    done = threading.Event()

    def maintain():
        while not done.wait(21600):
            with suppress(OSError, ValueError, KeyError):
                refresh_if_due(config)

    threading.Thread(target=maintain, daemon=True).start()
    server = McpServer(lambda: client_from_config(config))
    try:
        for line in sys.stdin:
            line = line.strip()
            if not line:
                continue
            try:
                message = json.loads(line)
                response = server.handle(message)
            except Exception as error:
                print("MCP error: " + type(error).__name__, file=sys.stderr)
                response = {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "parse error"}}
            if response is not None:
                sys.stdout.write(json.dumps(response, separators=(",", ":"), ensure_ascii=False) + "\n")
                sys.stdout.flush()
    finally:
        done.set()
        server.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(serve())
