"""Pure SDK contract checks that do not need a running NAS."""

from pathlib import Path
import sys
import unittest

SDK = Path(__file__).resolve().parents[1] / "sdk" / "python"
if str(SDK) not in sys.path:
    sys.path.insert(0, str(SDK))

from afds_sdk import NasClient, ProtocolError  # noqa: E402


class SdkValidation(unittest.TestCase):
    def client(self):
        return NasClient(
            "127.0.0.1",
            1,
            cafile="synthetic-ca.pem",
            certfile="synthetic-client.crt",
            keyfile="synthetic-client.key",
            timeout=0.1,
        )

    def test_request_session_remains_synthetic_only(self):
        for scope in ("capture.stream", "ui.action", "anything-else"):
            with self.subTest(scope=scope), self.assertRaises(ValueError):
                self.client().request_session("device-sim-01", scopes=[scope])
        with self.assertRaises(ValueError):
            self.client().request_session("device-sim-01", scopes="synthetic.relay")
        with self.assertRaises(ValueError):
            self.client().request_session("device-sim-01", scopes=[])
        with self.assertRaises(ValueError):
            self.client().request_session(
                "device-sim-01", scopes=["synthetic.relay", "synthetic.relay"]
            )

    def test_real_session_validation_is_separate(self):
        client = self.client()
        for scopes in (
            "capture.snapshot",
            [],
            ["synthetic.relay"],
            ["capture.snapshot", "capture.snapshot"],
            ["capture.audio"],
            ["capture.snapshot", "ui.action", "anything-else"],
        ):
            with self.subTest(scopes=scopes), self.assertRaises(ValueError):
                client.request_real_session("device-sim-01", scopes=scopes)

    def test_decoder_rejects_bad_envelope_types_and_oversize(self):
        decode = NasClient._decode_control
        for text in (
            "not-json",
            "[]",
            '{"v":1}',
            '{"v":2,"type":"welcome"}',
            '{"v":true,"type":"error"}',
            '{"v":1,"type":4}',
        ):
            with self.subTest(text=text), self.assertRaises(ProtocolError):
                decode(text)
        with self.assertRaises(ProtocolError):
            decode('{"v":1,"type":"welcome","padding":"' + "x" * 17000 + '"}')

    def test_synchronous_client_without_connection_fails_without_retry(self):
        from afds_sdk import ConnectionClosed

        client = self.client()
        self.assertFalse(client.connected)
        with self.assertRaises(ConnectionClosed):
            client.device_status()

    def test_untagged_stale_error_does_not_poison_next_request(self):
        from collections import deque

        client = self.client()
        client._events = deque([
            {"v": 1, "type": "error", "code": "unknown_session"},
            {"v": 1, "type": "session.pending", "request_id": "new-request",
             "authorization_id": "a" * 32, "expires_in_ms": 45000},
        ])
        message = client._wait_response("new-request", "session.pending", 0.1)
        self.assertEqual(message["type"], "session.pending")

    def test_untagged_stale_error_does_not_poison_pending_wait(self):
        from collections import deque
        from afds_sdk import PendingSession

        client = self.client()
        auth = "a" * 32
        client._events = deque([
            {"v": 1, "type": "error", "code": "unknown_session"},
            {"v": 1, "type": "session.approved", "authorization_id": auth,
             "session": {"session_id": "b" * 64, "device_id": "phone-main",
                         "client_id": "admin-laptop", "scopes": ["capture.snapshot"],
                         "expires_in_ms": 120000}},
        ])
        session = PendingSession(client, request_id="new-request", authorization_id=auth, expires_in_ms=45000).wait(0.1)
        self.assertEqual(session.session_id, "b" * 64)


if __name__ == "__main__":
    unittest.main()
