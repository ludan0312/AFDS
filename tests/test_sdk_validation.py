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

    def test_unimplemented_real_scopes_never_leave_the_sdk(self):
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


if __name__ == "__main__":
    unittest.main()
