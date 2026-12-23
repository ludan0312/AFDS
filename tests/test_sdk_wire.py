"""Socket-level checks for the SDK's stdlib WebSocket framing subset."""

import socket
import struct
import unittest

from afds_sdk._ws import TLSWebSocket
from afds_sdk.errors import ConnectionClosed, ProtocolError


def server_frame(opcode: int, payload: bytes, *, fin: bool = True) -> bytes:
    first = (0x80 if fin else 0) | opcode
    if len(payload) < 126:
        return bytes((first, len(payload))) + payload
    return bytes((first, 126)) + struct.pack(">H", len(payload)) + payload


class WireFrames(unittest.TestCase):
    def setUp(self):
        self.server, client = socket.socketpair()
        self.addCleanup(self.server.close)
        self.ws = TLSWebSocket(client, default_timeout=0.1, max_message_size=1024)
        self.addCleanup(self.ws.abort)

    def test_idle_timeout_keeps_connection_and_then_reads_text(self):
        with self.assertRaises(TimeoutError):
            self.ws.recv_text(timeout=0.02)
        self.assertTrue(self.ws.is_open)
        self.server.sendall(server_frame(1, b"hello"))
        self.assertEqual(self.ws.recv_text(timeout=1), "hello")

    def test_partial_fragment_is_reassembled(self):
        self.server.sendall(server_frame(1, b"hel", fin=False))
        self.server.sendall(server_frame(0, b"lo"))
        self.assertEqual(self.ws.recv_text(timeout=1), "hello")

    def test_ping_is_answered_and_binary_round_trip(self):
        self.server.sendall(server_frame(9, b"p"))
        self.server.sendall(server_frame(2, b"\x00\xff"))
        self.assertEqual(self.ws.recv_binary(timeout=1), b"\x00\xff")
        reply = self.server.recv(128)
        self.assertEqual(reply[0], 0x8A)
        self.assertTrue(reply[1] & 0x80)

    def test_masked_server_and_bad_rsv_are_protocol_errors(self):
        self.server.sendall(bytes((0x81, 0x80 | 1)) + b"\x00" * 5)
        with self.assertRaises(ProtocolError):
            self.ws.recv_text(timeout=1)
        # A framing violation poisons the stream; the SDK must not leave a
        # connection marked usable with unread payload still buffered.
        self.assertFalse(self.ws.is_open)

    def test_bad_rsv_in_a_length_header_also_closes(self):
        self.server.sendall(bytes((0xF1, 0x05)) + b"hello")
        with self.assertRaises(ProtocolError):
            self.ws.recv_text(timeout=1)
        self.assertFalse(self.ws.is_open)

    def test_timeout_in_the_middle_of_a_frame_closes_instead_of_desyncing(self):
        self.server.sendall(server_frame(1, b"hello")[:3])  # header + 1 of 5 bytes
        with self.assertRaises(ConnectionClosed):
            self.ws.recv_text(timeout=0.05)
        self.assertFalse(self.ws.is_open)

    def test_client_frames_are_masked_and_control_text_round_trips(self):
        self.ws.send_text("abc")
        header = self.server.recv(2)
        mask = self.server.recv(4)
        payload = self.server.recv(3)
        self.assertEqual(header[0], 0x81)
        self.assertTrue(header[1] & 0x80)
        self.assertEqual(bytes(v ^ mask[i & 3] for i, v in enumerate(payload)), b"abc")

    def test_close_frame_from_server_is_reported_as_closed(self):
        self.server.sendall(server_frame(8, struct.pack(">H", 1000)))
        with self.assertRaises(ConnectionClosed):
            self.ws.recv_text(timeout=1)
        self.assertFalse(self.ws.is_open)


if __name__ == "__main__":
    unittest.main()
