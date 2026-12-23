"""P1-D Docker smoke probe using only the Python standard library.

This is a local acceptance helper, not the P1-E SDK. It uses synthetic
certificates, performs one approved synthetic relay session and negative
identity checks, and prints no credentials or payload bodies.
"""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import socket
import ssl
import struct
import time


class SocketProbe:
    def __init__(self, port, pki, cert_name=None, tls12_only=False):
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.check_hostname = True
        context.verify_mode = ssl.CERT_REQUIRED
        context.load_verify_locations(cafile=str(pki / "server-ca.pem"))
        if tls12_only:
            context.minimum_version = ssl.TLSVersion.TLSv1_2
            context.maximum_version = ssl.TLSVersion.TLSv1_2
        else:
            context.minimum_version = ssl.TLSVersion.TLSv1_3
            context.maximum_version = ssl.TLSVersion.TLSv1_3
        if cert_name is not None:
            context.load_cert_chain(
                certfile=str(pki / f"{cert_name}.crt"),
                keyfile=str(pki / f"{cert_name}.key"),
            )
        self.port = port
        raw = socket.create_connection(("127.0.0.1", port), timeout=3)
        self.sock = context.wrap_socket(raw, server_hostname="localhost")
        self.sock.settimeout(3)
        self.buffer = bytearray()

    def _exact(self, size):
        while len(self.buffer) < size:
            part = self.sock.recv(max(4096, size - len(self.buffer)))
            if not part:
                raise EOFError("connection closed")
            self.buffer.extend(part)
        result = bytes(self.buffer[:size])
        del self.buffer[:size]
        return result

    def _header(self):
        result = bytearray()
        while not result.endswith(b"\r\n\r\n"):
            part = self.sock.recv(1)
            if not part:
                raise EOFError("connection closed before HTTP response")
            result.extend(part)
            if len(result) > 8192:
                raise RuntimeError("oversized HTTP response header")
        return bytes(result)


class WebSocketProbe(SocketProbe):
    def __init__(self, port, pki, path, cert_name=None):
        super().__init__(port, pki, cert_name)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        request = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: localhost:{port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n\r\n"
        )
        self.sock.sendall(request.encode("ascii"))
        header = self._header().decode("latin1")
        if not header.startswith("HTTP/1.1 101 "):
            raise RuntimeError("websocket upgrade rejected")
        accept = base64.b64encode(hashlib.sha1(
            (key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode("ascii")
        ).digest()).decode("ascii")
        fields = {}
        for line in header.split("\r\n")[1:]:
            if ":" in line:
                name, value = line.split(":", 1)
                fields[name.strip().lower()] = value.strip()
        if fields.get("sec-websocket-accept") != accept:
            raise RuntimeError("websocket accept mismatch")
        if self.sock.version() != "TLSv1.3":
            raise RuntimeError("unexpected TLS version")

    def _send_frame(self, opcode, payload=b""):
        mask = os.urandom(4)
        size = len(payload)
        if size < 126:
            header = bytes([0x80 | opcode, 0x80 | size])
        elif size < 65536:
            header = bytes([0x80 | opcode, 0x80 | 126]) + struct.pack(">H", size)
        else:
            header = bytes([0x80 | opcode, 0x80 | 127]) + struct.pack(">Q", size)
        masked = bytes(value ^ mask[index % 4] for index, value in enumerate(payload))
        self.sock.sendall(header + mask + masked)

    def send_json(self, message):
        self._send_frame(1, json.dumps(message, separators=(",", ":")).encode("utf-8"))

    def send_binary(self, payload):
        self._send_frame(2, payload)

    def recv(self):
        while True:
            first, second = self._exact(2)
            if first & 0x70:
                raise RuntimeError("unexpected websocket RSV bits")
            opcode = first & 0x0F
            size = second & 0x7F
            if size == 126:
                size = struct.unpack(">H", self._exact(2))[0]
            elif size == 127:
                size = struct.unpack(">Q", self._exact(8))[0]
            if size > 262144:
                raise RuntimeError("oversized server frame")
            payload = self._exact(size)
            if opcode == 1:
                return json.loads(payload.decode("utf-8"))
            if opcode == 2:
                return payload
            if opcode == 8:
                raise EOFError("websocket close")
            if opcode == 9:
                self._send_frame(10, payload)

    def recv_json(self):
        message = self.recv()
        if not isinstance(message, dict):
            raise RuntimeError("expected JSON control message")
        return message

    def recv_binary(self):
        message = self.recv()
        if not isinstance(message, bytes):
            raise RuntimeError("expected binary media message")
        return message

    def close(self):
        try:
            self._send_frame(8)
        except OSError:
            pass
        try:
            self.sock.close()
        except OSError:
            pass


def require(condition, description):
    if not condition:
        raise RuntimeError(description)


# A rejection must be an actual TLS/HTTP/transport failure. In particular,
# TimeoutError/socket.timeout is an OSError subclass and must never count as
# a closed connection: a hung or still-open socket is a test failure.
REJECTION_ERRORS = (
    ssl.SSLError,
    EOFError,
    ConnectionResetError,
    BrokenPipeError,
    ConnectionAbortedError,
)


def reject_connection(port, pki, cert_name=None, tls12_only=False):
    try:
        probe = WebSocketProbe(port, pki, "/v1/control", cert_name)
    except REJECTION_ERRORS:
        return
    probe.close()
    raise RuntimeError("an invalid identity was accepted")


def hello(ws, identity, role):
    ws.send_json({"v": 1, "type": "hello"})
    welcome = ws.recv_json()
    require(welcome.get("type") == "welcome", "missing welcome")
    require(welcome.get("identity") == identity, "wrong identity")
    require(welcome.get("role") == role, "wrong role")
    require(welcome.get("protocol_version") == 1, "wrong protocol version")


def expect_closed(ws):
    try:
        message = ws.recv()
        raise RuntimeError(f"expected close, got {type(message).__name__}")
    except REJECTION_ERRORS:
        return


def probe(port, pki):
    # No certificate, TLS 1.2 only, unrelated CA, and an unpinned certificate
    # signed by the correct CA are all rejected.
    reject_connection(port, pki)
    try:
        probe12 = SocketProbe(port, pki, "client-primary", tls12_only=True)
    except REJECTION_ERRORS:
        pass
    else:
        probe12.sock.close()
        raise RuntimeError("TLS 1.2 was accepted")
    reject_connection(port, pki, "foreign-ca")
    reject_connection(port, pki, "untrusted-same-ca")

    device = WebSocketProbe(port, pki, "/v1/control", "device-primary")
    hello(device, "device-sim-01", "device")
    device.send_json({"v": 1, "type": "device.ready",
                      "capabilities": ["synthetic.relay"]})
    client = WebSocketProbe(port, pki, "/v1/control", "client-primary")
    hello(client, "client-sim-01", "client")
    client.send_json({"v": 1, "type": "device.status", "request_id": "docker-status"})
    status = client.recv_json()
    require(status.get("type") == "device.status", "status response missing")
    require(any(device_status.get("device_id") == "device-sim-01"
                and device_status.get("online") is True
                and "synthetic.relay" in device_status.get("capabilities", [])
                for device_status in status.get("devices", [])),
            "device status did not show the synthetic device")

    client.send_json({"v": 1, "type": "session.request",
                      "request_id": "docker-session", "device_id": "device-sim-01",
                      "scopes": ["synthetic.relay"]})
    pending = client.recv_json()
    require(pending.get("type") == "session.pending", "session was not pending")
    requested = device.recv_json()
    require(requested.get("type") == "session.requested", "device did not receive request")
    authorize = pending["authorization_id"]
    require(requested.get("authorization_id") == authorize, "authorization mismatch")
    require(requested.get("client_id") == "client-sim-01", "client identity mismatch")
    device.send_json({"v": 1, "type": "session.decide",
                      "authorization_id": authorize, "decision": "approve"})
    approved_client = client.recv_json()
    approved_device = device.recv_json()
    require(approved_client.get("type") == "session.approved", "client not approved")
    require(approved_device.get("type") == "session.approved", "device not approved")
    session_id = approved_client["session"]["session_id"]
    require(session_id == approved_device["session"]["session_id"], "session mismatch")
    require(len(session_id) == 64, "invalid session identifier")

    media_path = f"/v1/media?session={session_id}"
    client_media = WebSocketProbe(port, pki, media_path, "client-primary")
    device_media = WebSocketProbe(port, pki, media_path, "device-primary")
    time.sleep(0.15)
    client_media.send_binary(b"docker-live-ping")
    require(device_media.recv_binary() == b"docker-live-ping", "client relay mismatch")
    device_media.send_binary(bytes(range(8)))
    require(client_media.recv_binary() == bytes(range(8)), "device relay mismatch")

    client.send_json({"v": 1, "type": "session.stop", "session_id": session_id})
    stopped_client = client.recv_json()
    stopped_device = device.recv_json()
    for stopped in (stopped_client, stopped_device):
        require(stopped.get("type") == "session.stopped", "missing stopped notice")
        require(stopped.get("session_id") == session_id, "stopped session mismatch")
        require(stopped.get("reason") == "stop_requested", "unexpected stop reason")
    expect_closed(client_media)
    expect_closed(device_media)
    stale = WebSocketProbe(port, pki, media_path, "client-primary")
    expect_closed(stale)
    for ws in (device, client):
        ws.close()
    print("DOCKER PROBE PASS: TLS1.3 mTLS, rejected identities, bound relay, stop, no stale session reuse")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=49157)
    parser.add_argument("--pki", type=Path, required=True,
                        help="synthetic PKI directory; never use real keys")
    args = parser.parse_args()
    probe(args.port, args.pki)
