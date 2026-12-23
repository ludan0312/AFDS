"""AFDS stdio MCP adapter. Only exposes owner-approved real-session tools.

Run with ``python -m afds_sdk.mcp`` and ``AFDS_MCP_CONFIG`` pointing to a JSON
connection config (see deploy/mcp-config.example.json). No auto-approval: the
owner must approve each real session on the phone. Screenshots and stream
frames stay in MCP responses and are never written to disk by this module.
"""

from __future__ import annotations

import base64
import json
import os
import sys
import time
from typing import Any, Callable

from .client import NasClient, REAL_SCOPES, Session

SERVER_VERSION = "1.1.1"
PROTOCOL_VERSION = "2024-11-05"


def _schema(properties: dict[str, Any], required: list[str] | None = None) -> dict[str, Any]:
    return {"type": "object", "properties": properties, "required": required or [], "additionalProperties": False}


NUMBER = {"type": "integer", "minimum": 0}
TOOLS: list[dict[str, Any]] = [
    {"name": "afds_device_status", "description": "List AFDS devices and their online/capabilities.",
     "inputSchema": _schema({})},
    {"name": "afds_real_session_start", "description": "Request a real-scope session. Requires the owner to approve on the phone; never auto-approved.",
     "inputSchema": _schema({"device_id": {"type": "string"}, "scopes": {"type": "array", "items": {"type": "string"}}, "timeout": {"type": "number"}}, ["device_id"])},
    {"name": "afds_real_session_end", "description": "Stop the current real session and drop its media channel.",
     "inputSchema": _schema({})},
    {"name": "afds_snapshot", "description": "Capture one PNG frame from the owner-approved session.",
     "inputSchema": _schema({})},
    {"name": "afds_stream", "description": "Capture a bounded sequence of PNG frames (1..30 frames, interval 200..5000 ms).",
     "inputSchema": _schema({"frames": {"type": "integer", "minimum": 1, "maximum": 30}, "interval_ms": {"type": "integer", "minimum": 200, "maximum": 5000}} )},
    {"name": "afds_act", "description": "Perform one approved UI action: tap/swipe/key/text/launch.",
     "inputSchema": _schema({"action": {"type": "string", "enum": ["tap", "swipe", "key", "text", "launch"]}, "x": NUMBER, "y": NUMBER, "x1": NUMBER, "y1": NUMBER, "x2": NUMBER, "y2": NUMBER, "duration_ms": {"type": "integer", "minimum": 1, "maximum": 5000}, "key": {"type": "string", "enum": ["back", "home", "enter"]}, "text": {"type": "string"}, "package": {"type": "string"}}, ["action"])},
]


def _text(value: str) -> dict[str, Any]:
    return {"content": [{"type": "text", "text": value}], "isError": False}


def _image(png: bytes, meta: str) -> dict[str, Any]:
    return {"content": [{"type": "text", "text": meta}, {"type": "image", "data": base64.b64encode(png).decode("ascii"), "mimeType": "image/png"}], "isError": False}


def client_from_config(path: str) -> NasClient:
    with open(path, encoding="utf-8") as stream:
        config = json.load(stream)
    return NasClient(
        config["host"], config["port"], cafile=config["cafile"], certfile=config["certfile"],
        keyfile=config["keyfile"], server_hostname=config.get("server_hostname"),
        timeout=float(config.get("timeout", 5.0)),
    )


class McpServer:
    def __init__(self, client_factory: Callable[[], NasClient]):
        self._factory = client_factory
        self.client: NasClient | None = None
        self.session: Session | None = None
        self.media: Any = None

    def _client(self) -> NasClient:
        if self.client is None:
            self.client = self._factory()
            self.client.connect()
        return self.client

    def _ensure_session(self) -> Any:
        if self.session is None or self.media is None:
            raise RuntimeError("no active real session; call afds_real_session_start and approve on phone")
        return self.media

    def call_tool(self, name: str, args: dict[str, Any]) -> dict[str, Any]:
        try:
            if name == "afds_device_status":
                devices = [{"device_id": d.device_id, "online": d.online, "capabilities": list(d.capabilities)} for d in self._client().device_status()]
                return _text(json.dumps(devices, ensure_ascii=False))
            if name == "afds_real_session_start":
                if self.session is not None:
                    raise RuntimeError("a real session is already active; end it first")
                scopes = tuple(args.get("scopes") or REAL_SCOPES)
                pending = self._client().request_real_session(args["device_id"], scopes=scopes)
                session = pending.wait(timeout=float(args.get("timeout", 50.0)))
                media = self._client().open_real_media(session)
                # The server drops media frames until the phone attaches its
                # media socket; give that handoff a moment before returning
                # the tool result so an immediate snapshot does not time out.
                time.sleep(1.0)
                self.session, self.media = session, media
                return _text(json.dumps({"session_id": session.session_id, "device_id": session.device_id, "scopes": list(session.scopes), "expires_in_ms": session.expires_in_ms}))
            if name == "afds_real_session_end":
                if self.session is None:
                    raise RuntimeError("no active real session")
                client = self._client()
                try:
                    # Confirm the control-plane stop BEFORE closing media.
                    # Closing media first makes the server stop the session
                    # and can generate a late untagged unknown_session error
                    # that used to poison the next start request.
                    client.stop_session(self.session)
                finally:
                    if self.media is not None:
                        self.media.close()
                    self.session, self.media = None, None
                # The NAS permits one control connection per certificate.
                # Do not keep admin-laptop locked while MCP is idle.
                client.close()
                self.client = None
                return _text("real session ended")
            if name == "afds_snapshot":
                image = self._ensure_session().snapshot()
                return _image(image, json.dumps({"type": "snapshot", "bytes": len(image), "mime": "image/png"}))
            if name == "afds_stream":
                frames = self._ensure_session().stream(frames=args.get("frames", 5), interval_ms=args.get("interval_ms", 500))
                content: list[dict[str, Any]] = [{"type": "text", "text": json.dumps({"type": "stream", "frames": len(frames)})}]
                content.extend({"type": "image", "data": base64.b64encode(frame).decode("ascii"), "mimeType": "image/png"} for frame in frames)
                return {"content": content, "isError": False}
            if name == "afds_act":
                media = self._ensure_session()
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
                return _text(json.dumps({"ok": True, "action": action}))
            raise ValueError("unknown tool: " + name)
        except Exception as error:  # Do not echo sensitive arguments/credentials.
            return {"content": [{"type": "text", "text": "AFDS tool failed: " + type(error).__name__ + ": " + str(error)[:300]}], "isError": True}

    def handle(self, message: dict[str, Any]) -> dict[str, Any] | None:
        if "id" not in message:
            return None
        ident = message.get("id")
        method = message.get("method")
        params = message.get("params") or {}
        if method == "initialize":
            result: Any = {"protocolVersion": params.get("protocolVersion", PROTOCOL_VERSION), "capabilities": {"tools": {}}, "serverInfo": {"name": "afds-mcp", "version": SERVER_VERSION}}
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
        if self.session is not None:
            self.call_tool("afds_real_session_end", {})
        if self.client is not None:
            self.client.close()
            self.client = None


def serve() -> int:
    config = os.environ.get("AFDS_MCP_CONFIG")
    if not config:
        print("AFDS_MCP_CONFIG is required", file=sys.stderr)
        return 2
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
        server.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(serve())
