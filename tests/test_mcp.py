"""Offline MCP adapter checks with a fake SDK client (no NAS or phone needed)."""
from pathlib import Path
import base64
import sys
import unittest
from types import SimpleNamespace

SDK = Path(__file__).resolve().parents[1] / "sdk" / "python"
if str(SDK) not in sys.path:
    sys.path.insert(0, str(SDK))

from afds_sdk.mcp import McpServer, TOOLS  # noqa: E402

PNG = b"\x89PNG\r\n\x1a\nfake-png-body"


class FakePending:
    def __init__(self, auth):
        self.authorization_id = auth

    def wait(self, timeout=None):
        return SimpleNamespace(session_id="b" * 64, device_id="phone-main", client_id="admin-laptop", scopes=("capture.snapshot", "capture.stream", "ui.action"), expires_in_ms=120000)


class FakeMedia:
    def __init__(self):
        self.calls = []
        self.closed = False

    def snapshot(self, timeout=10):
        return PNG

    def stream(self, frames=5, interval_ms=500, timeout=30):
        return [PNG, PNG]

    def tap(self, x, y, timeout=5): self.calls.append(("tap", x, y))
    def swipe(self, x1, y1, x2, y2, duration_ms=300, timeout=8): self.calls.append(("swipe", x1, y1, x2, y2))
    def key(self, name, timeout=5): self.calls.append(("key", name))
    def text(self, value, timeout=10): self.calls.append(("text", value))
    def launch(self, package, timeout=10): self.calls.append(("launch", package))
    def close(self): self.closed = True


class FakeClient:
    def __init__(self):
        self.media = FakeMedia()
        self.stopped = False
        self.connected = False

    def connect(self): self.connected = True
    def close(self): self.closed = True
    def device_status(self): return [SimpleNamespace(device_id="phone-main", online=True, capabilities=("capture.snapshot", "capture.stream", "ui.action"))]
    def request_real_session(self, device_id, scopes=("capture.snapshot", "ui.action"), timeout=None):
        self.scopes = tuple(scopes)
        return FakePending("a" * 32)
    def open_real_media(self, session): return self.media
    def stop_session(self, session): self.stopped = True


class McpTests(unittest.TestCase):
    def test_initialize_and_tool_list(self):
        server = McpServer(FakeClient)
        self.assertEqual(server.handle({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}})["result"]["serverInfo"]["name"], "afds-mcp")
        names = {tool["name"] for tool in server.handle({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})["result"]["tools"]}
        self.assertEqual(names, {tool["name"] for tool in TOOLS})
        self.assertIn("afds_stream", names)
        self.assertIsNone(server.handle({"jsonrpc": "2.0", "method": "notifications/initialized"}))

    def test_session_must_be_started_and_returns_png(self):
        client = FakeClient()
        server = McpServer(lambda: client)
        failed = server.call_tool("afds_snapshot", {})
        self.assertTrue(failed["isError"])
        start = server.call_tool("afds_real_session_start", {"device_id": "phone-main"})
        self.assertFalse(start["isError"], start)
        self.assertEqual(client.scopes, ("capture.snapshot", "capture.stream", "ui.action"))
        shot = server.call_tool("afds_snapshot", {})
        self.assertFalse(shot["isError"], shot)
        self.assertEqual(base64.b64decode(shot["content"][1]["data"]), PNG)
        stream = server.call_tool("afds_stream", {"frames": 2, "interval_ms": 200})
        self.assertEqual(len(stream["content"]), 3)
        for action in ({"action": "tap", "x": 1, "y": 2}, {"action": "key", "key": "enter"}, {"action": "text", "text": "hello"}, {"action": "launch", "package": "com.example.app"}):
            self.assertFalse(server.call_tool("afds_act", action)["isError"])
        self.assertEqual(client.media.calls, [("tap", 1, 2), ("key", "enter"), ("text", "hello"), ("launch", "com.example.app")])
        ended = server.call_tool("afds_real_session_end", {})
        self.assertFalse(ended["isError"], ended)
        self.assertTrue(client.media.closed and client.stopped)

    def test_unknown_method_is_jsonrpc_error(self):
        server = McpServer(FakeClient)
        self.assertEqual(server.handle({"jsonrpc": "2.0", "id": 7, "method": "nope"})["error"]["code"], -32601)


if __name__ == "__main__":
    unittest.main()
