"""Small synchronous RFC 6455 client over a TLS 1.3-only socket.

The SDK intentionally has no third-party runtime dependencies. This module
implements only what the AFDS control and media channels use: mandatory
server certificate/hostname verification, mTLS, masked client frames, text,
binary, ping/pong and close. It offers no compression extensions.
"""

from __future__ import annotations

import base64
import hashlib
import os
import socket
import ssl
import struct
import time
from dataclasses import dataclass

from .errors import AfdsError, ConnectionClosed, ProtocolError, TransportError

MAX_MESSAGE_BYTES = 262_144
MAX_HTTP_HEADER_BYTES = 8_192


@dataclass(frozen=True)
class ServerFrame:
    opcode: int
    payload: bytes


class TLSWebSocket:
    """One active client connection. Methods are not thread-safe."""

    def __init__(
        self,
        sock: ssl.SSLSocket,
        *,
        default_timeout: float,
        max_message_size: int,
    ):
        self._sock: ssl.SSLSocket | None = sock
        self._default_timeout = default_timeout
        self._max_message_size = max_message_size
        self._closed = False
        self._rx = bytearray()

    @classmethod
    def connect(
        cls,
        *,
        host: str,
        port: int,
        path: str,
        cafile: str,
        certfile: str,
        keyfile: str,
        server_hostname: str | None = None,
        timeout: float = 5.0,
        max_message_size: int = MAX_MESSAGE_BYTES,
    ) -> "TLSWebSocket":
        if not 0 < timeout <= 300:
            raise ValueError("timeout must be in (0, 300]")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.minimum_version = ssl.TLSVersion.TLSv1_3
        context.maximum_version = ssl.TLSVersion.TLSv1_3
        context.verify_mode = ssl.CERT_REQUIRED
        context.check_hostname = True
        context.load_verify_locations(cafile=cafile)
        context.load_cert_chain(certfile=certfile, keyfile=keyfile)
        raw = socket.create_connection((host, port), timeout=timeout)
        try:
            sock = context.wrap_socket(raw, server_hostname=server_hostname or host)
        except Exception:
            raw.close()
            raise
        if sock.version() != "TLSv1.3":
            sock.close()
            raise TransportError("TLS 1.3 was not negotiated")
        sock.settimeout(timeout)
        connection = cls(
            sock,
            default_timeout=timeout,
            max_message_size=max_message_size,
        )
        try:
            connection._http_upgrade(host, port, path, timeout)
        except Exception:
            connection._drop_socket()
            raise
        return connection

    @property
    def default_timeout(self) -> float:
        return self._default_timeout

    @property
    def is_open(self) -> bool:
        return not self._closed and self._sock is not None

    def _sock_or_raise(self) -> ssl.SSLSocket:
        if self._closed or self._sock is None:
            raise ConnectionClosed("connection is closed")
        return self._sock

    def _recv_exact(self, size: int, timeout: float | None = None) -> bytes:
        sock = self._sock_or_raise()
        if size < 0:
            raise ValueError("negative read size")
        previous = sock.gettimeout()
        if timeout is not None:
            if timeout <= 0:
                raise TimeoutError("receive timeout")
            sock.settimeout(timeout)
        try:
            while len(self._rx) < size:
                try:
                    part = sock.recv(size - len(self._rx))
                except TimeoutError:
                    raise
                except (
                    ssl.SSLEOFError,
                    ConnectionResetError,
                    ConnectionAbortedError,
                    BrokenPipeError,
                ) as error:
                    self._closed = True
                    raise ConnectionClosed("connection closed") from error
                except ssl.SSLError as error:
                    self._closed = True
                    raise TransportError("TLS transport failed") from error
                except OSError as error:
                    self._closed = True
                    raise TransportError("transport failed") from error
                if not part:
                    self._closed = True
                    raise ConnectionClosed("connection closed")
                self._rx.extend(part)
        finally:
            if timeout is not None and self._sock is not None:
                self._sock.settimeout(previous)
        data = bytes(self._rx[:size])
        del self._rx[:size]
        return data

    def _send_all(self, data: bytes) -> None:
        sock = self._sock_or_raise()
        try:
            sock.sendall(data)
        except TimeoutError as error:
            # A timed-out sendall may have written only part of a frame; this
            # connection can no longer be safely reused.
            self._drop_socket()
            raise TimeoutError("send timed out; connection closed") from error
        except (
            ssl.SSLError,
            ConnectionResetError,
            ConnectionAbortedError,
            BrokenPipeError,
        ) as error:
            self._closed = True
            raise ConnectionClosed("connection closed while sending") from error
        except OSError as error:
            self._closed = True
            raise TransportError("transport failed while sending") from error

    def _http_upgrade(self, host: str, port: int, path: str, timeout: float) -> None:
        if not path.startswith("/") or "\r" in path or "\n" in path:
            raise ValueError("invalid WebSocket path")
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        host_header = f"[{host}]:{port}" if ":" in host and not host.startswith("[") else f"{host}:{port}"
        request = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host_header}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n"
            "\r\n"
        )
        self._send_all(request.encode("ascii"))
        header = bytearray()
        deadline = time.monotonic() + timeout
        while not header.endswith(b"\r\n\r\n"):
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("WebSocket upgrade timeout")
            header.extend(self._recv_exact(1, timeout=remaining))
            if len(header) > MAX_HTTP_HEADER_BYTES:
                raise ProtocolError("HTTP upgrade response too large")
        try:
            lines = header.decode("latin-1").split("\r\n")
            version, status, *_ = lines[0].split(" ", 2)
        except (UnicodeDecodeError, ValueError) as error:
            raise ProtocolError("invalid HTTP upgrade response") from error
        if not version.startswith("HTTP/1.") or status != "101":
            raise ProtocolError("WebSocket upgrade was rejected")
        headers: dict[str, str] = {}
        for line in lines[1:]:
            if not line:
                continue
            if ":" not in line:
                raise ProtocolError("invalid HTTP header")
            name, value = line.split(":", 1)
            name = name.strip().lower()
            value = value.strip()
            if name in headers:
                headers[name] = headers[name] + ", " + value
            else:
                headers[name] = value
        if headers.get("upgrade", "").lower() != "websocket":
            raise ProtocolError("missing WebSocket upgrade response")
        connection_tokens = {
            token.strip().lower() for token in headers.get("connection", "").split(",")
        }
        if "upgrade" not in connection_tokens:
            raise ProtocolError("missing Connection: Upgrade")
        expected = base64.b64encode(
            hashlib.sha1(
                (key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode("ascii")
            ).digest()
        ).decode("ascii")
        if headers.get("sec-websocket-accept") != expected:
            raise ProtocolError("WebSocket accept mismatch")
        if headers.get("sec-websocket-extensions") or headers.get("sec-websocket-protocol"):
            raise ProtocolError("unrequested WebSocket extension or subprotocol")

    def _send_frame(self, opcode: int, payload: bytes) -> None:
        if opcode not in (0, 1, 2, 8, 9, 10):
            raise ValueError("unsupported frame opcode")
        if opcode >= 8 and len(payload) > 125:
            raise ValueError("control frame too large")
        if len(payload) > self._max_message_size:
            raise ValueError("message too large")
        mask = os.urandom(4)
        size = len(payload)
        if size < 126:
            header = bytes((0x80 | opcode, 0x80 | size))
        elif size < 65_536:
            header = bytes((0x80 | opcode, 0x80 | 126)) + struct.pack(">H", size)
        else:
            header = bytes((0x80 | opcode, 0x80 | 127)) + struct.pack(">Q", size)
        masked = bytes(value ^ mask[index & 3] for index, value in enumerate(payload))
        self._send_all(header + mask + masked)

    def send_text(self, text: str) -> None:
        encoded = text.encode("utf-8")
        if len(encoded) > self._max_message_size:
            raise ValueError("text message too large")
        self._send_frame(1, encoded)

    def send_binary(self, data: bytes | bytearray | memoryview) -> None:
        payload = bytes(data)
        if len(payload) > self._max_message_size:
            raise ValueError("binary message too large")
        self._send_frame(2, payload)

    def _recv_frame(self, timeout: float | None) -> tuple[bool, int, bytes]:
        header = self._recv_exact(2, timeout)
        first, second = header
        if first & 0x70:
            self._protocol_abort("unexpected WebSocket RSV bits")
        if second & 0x80:
            self._protocol_abort("server frames must not be masked")
        fin = bool(first & 0x80)
        opcode = first & 0x0F
        size = second & 0x7F
        try:
            if size == 126:
                size = struct.unpack(">H", self._recv_exact(2, timeout))[0]
            elif size == 127:
                size = struct.unpack(">Q", self._recv_exact(8, timeout))[0]
            if size > self._max_message_size:
                self._protocol_abort("server frame exceeds limit")
            if opcode >= 8 and (not fin or size > 125):
                self._protocol_abort("invalid WebSocket control frame")
            if opcode not in (0, 1, 2, 8, 9, 10):
                self._protocol_abort("unsupported WebSocket opcode")
            payload = self._recv_exact(size, timeout)
        except TimeoutError as error:
            # The frame header was consumed and the stream is mid-frame. A
            # later caller cannot safely resume, so fail the connection rather
            # than desynchronizing. An idle timeout at the first header read
            # above is safe and keeps the connection usable.
            self._drop_socket()
            raise ConnectionClosed("timed out in the middle of a frame") from error
        return fin, opcode, payload

    def recv_frame(self, timeout: float | None = None) -> ServerFrame:
        fragments: bytearray | None = None
        message_opcode = 0
        started = time.monotonic()
        select_timeout = self._default_timeout if timeout is None else timeout
        while True:
            remaining = max(0.001, select_timeout - (time.monotonic() - started))
            fin, opcode, payload = self._recv_frame(remaining)
            if opcode == 8:
                self._closed = True
                self._drop_socket()
                raise ConnectionClosed("peer sent WebSocket close")
            if opcode == 9:
                self._send_frame(10, payload)
                continue
            if opcode == 10:
                continue
            if opcode in (1, 2):
                if fragments is not None:
                    self._protocol_abort("new data frame during fragmented message")
                if fin:
                    return ServerFrame(opcode, payload)
                fragments = bytearray(payload)
                message_opcode = opcode
                continue
            if opcode == 0:
                if fragments is None:
                    self._protocol_abort("unexpected continuation frame")
                fragments.extend(payload)
                if len(fragments) > self._max_message_size:
                    self._protocol_abort("fragmented message exceeds limit")
                if fin:
                    return ServerFrame(message_opcode, bytes(fragments))
                continue
            self._protocol_abort("unexpected WebSocket opcode")

    def _protocol_abort(self, message: str) -> None:
        self._drop_socket()
        raise ProtocolError(message)

    def recv_text(self, timeout: float | None = None) -> str:
        frame = self.recv_frame(timeout)
        if frame.opcode != 1:
            raise ProtocolError("expected a text WebSocket message")
        try:
            return frame.payload.decode("utf-8")
        except UnicodeDecodeError as error:
            raise ProtocolError("invalid UTF-8 control message") from error

    def recv_binary(self, timeout: float | None = None) -> bytes:
        frame = self.recv_frame(timeout)
        if frame.opcode != 2:
            raise ProtocolError("expected a binary WebSocket message")
        return frame.payload

    def close(self) -> None:
        if self._closed or self._sock is None:
            self._drop_socket()
            return
        try:
            self._send_frame(8, struct.pack(">H", 1000))
        except (AfdsError, OSError):
            pass
        deadline = time.monotonic() + min(1.0, self._default_timeout)
        try:
            while time.monotonic() < deadline:
                self._recv_frame(max(0.001, deadline - time.monotonic()))
        except (TimeoutError, TransportError, ConnectionClosed, ProtocolError, OSError):
            pass
        self._closed = True
        self._drop_socket()

    def abort(self) -> None:
        """Drop the transport immediately without a WebSocket close frame."""
        self._closed = True
        self._drop_socket()

    def _drop_socket(self) -> None:
        sock, self._sock = self._sock, None
        self._closed = True
        self._rx.clear()
        if sock is not None:
            try:
                sock.close()
            except OSError:
                pass
