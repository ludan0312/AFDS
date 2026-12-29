"""Offline MCP adapter checks with a fake SDK client (no NAS or phone needed)."""
from pathlib import Path
import base64
import json
from unittest.mock import Mock, patch
import sys
import unittest
from types import SimpleNamespace

SDK = Path(__file__).resolve().parents[1] / "sdk" / "python"
if str(SDK) not in sys.path:
    sys.path.insert(0, str(SDK))

from afds_sdk.mcp import McpServer, TOOLS  # noqa: E402

from afds_sdk.errors import ConnectionClosed, ServerError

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
    def session_stop_reason(self, session): return None
    def stop_session(self, session): self.stopped = True


class McpTests(unittest.TestCase):
    def test_wrong_identity_rejected_before_use(self):
        from afds_sdk.client import NasClient
        from afds_sdk.errors import ProtocolError
        client = NasClient("localhost", 49157, cafile="unused", certfile="unused",
                           keyfile="unused", expected_identity="admin-codex")
        ws = Mock()
        ws.recv_text.return_value = json.dumps({"type": "welcome", "v": 1, "protocol_version": 1,
                                                "identity": "admin-dsh", "role": "client"})
        with patch.object(client, "_websocket", return_value=ws), self.assertRaises(ProtocolError):
            client.connect()
        ws.close.assert_called_once()
        self.assertFalse(client.connected)

    def test_initialize_and_tool_list(self):
        server = McpServer(FakeClient)
        self.assertEqual(server.handle({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}})["result"]["serverInfo"]["name"], "afds-mcp")
        init = server.handle({"id": 3, "method": "initialize"})["result"]
        self.assertIn("continue automatically", init["instructions"])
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


@patch("afds_sdk.mcp.time.sleep")
class RecoveryTests(unittest.TestCase):
    def setUp(self):
        self.clients = [FakeClient() for _ in range(6)]
        self.factory = Mock(side_effect=self.clients)
        self.server = McpServer(self.factory)
        self.start = lambda: self.server.call_tool("afds_real_session_start", {"device_id": "phone-main"})
        self.tap = lambda: self.server.call_tool("afds_act", {"action": "tap", "x": 1, "y": 2})

    def test_ttl_and_repeated_drops(self, sleep):
        self.assertFalse(self.start()["isError"])
        self.server.deadline = 0
        for i in range(3):
            if i:
                self.clients[i].media.tap = Mock(side_effect=ConnectionClosed("lost"))
            result = self.tap()
            meta = json.loads(result["content"][0]["text"])
            self.assertEqual(meta["type"], "reassess")
            self.assertEqual(meta["previous_result"], "unknown" if i else "not_sent")
            self.assertEqual(result["content"][1]["type"], "image")
            if i:
                self.clients[i].media.tap.assert_called_once()
            self.assertEqual(self.clients[i + 1].media.calls, [])
        self.assertEqual(self.factory.call_count, 4)

    def test_stop_never_restarts(self, sleep):
        self.start()
        self.clients[0].session_stop_reason = lambda _: "stop_requested"
        self.clients[0].media.snapshot = Mock(side_effect=ConnectionClosed("closed"))
        self.assertIn("stop_requested", self.server.call_tool("afds_snapshot", {})["content"][0]["text"])
        self.assertTrue(self.tap()["isError"])
        self.assertEqual(self.factory.call_count, 1)

    def test_failed_stop_closes_locally_and_does_not_restart(self, sleep):
        self.start()
        self.clients[0].stop_session = Mock(side_effect=ConnectionClosed("lost"))
        self.assertTrue(self.server.call_tool("afds_real_session_end", {})["isError"])
        self.assertTrue(self.tap()["isError"])
        self.assertEqual(self.factory.call_count, 1)

    def test_closed_after_end(self, sleep):
        self.start()
        self.server.call_tool("afds_real_session_end", {})
        self.assertTrue(self.tap()["isError"])
        self.assertEqual(self.factory.call_count, 1)

    def test_failed_fresh_image_blocks_actions(self, sleep):
        self.start()
        self.server.deadline = 0
        self.clients[1].media.snapshot = Mock(side_effect=ServerError("device:private"))
        self.assertTrue(self.tap()["isError"])
        self.assertTrue(self.tap()["isError"])
        self.assertEqual(self.clients[1].media.calls, [])

    def test_offline_and_busy_are_bounded(self, sleep):
        d = SimpleNamespace(device_id="phone-main", online=False, capabilities=())
        self.clients[0].device_status = Mock(return_value=[d])
        row = json.loads(self.server.call_tool("afds_device_status", {})["content"][0]["text"])[0]
        self.assertEqual(row["state"], "briefly_unavailable")
        self.assertEqual(self.clients[0].device_status.call_count, 5)
        for client in self.clients:
            client.request_real_session = Mock(side_effect=ServerError("device_busy"))
        self.assertIn("device_busy", self.start()["content"][0]["text"])
        self.assertEqual(self.factory.call_count, 5)

    def test_connect_failure_and_not_ready(self, sleep):
        self.clients[0].connect = Mock(side_effect=ConnectionClosed("closed"))
        self.clients[1].request_real_session = Mock(side_effect=ServerError("device_unavailable"))
        self.assertFalse(self.start()["isError"])
        self.assertEqual(self.factory.call_count, 3)


if __name__ == "__main__":
    unittest.main()
