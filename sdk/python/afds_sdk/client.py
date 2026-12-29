"""Synchronous AFDS v1 client for the local synthetic P1-D/NAS boundary."""

from __future__ import annotations

from collections import deque
from dataclasses import dataclass
import base64
import json
import os
import secrets
import time
from typing import Any, Callable, Iterable

from ._ws import MAX_MESSAGE_BYTES, TLSWebSocket
from .errors import (
    ConnectionClosed,
    ProtocolError,
    ServerError,
    SessionDenied,
    SessionExpired,
    TransportError,
)

PROTOCOL_VERSION = 1
MAX_CONTROL_BYTES = 16 * 1024
MAX_MEDIA_BYTES = MAX_MESSAGE_BYTES
SUPPORTED_SCOPES = ("synthetic.relay",)
REAL_SCOPES = ("capture.snapshot", "capture.stream", "ui.action")
DEFAULT_SESSION_WAIT = 50.0


@dataclass(frozen=True)
class DeviceInfo:
    device_id: str
    online: bool
    capabilities: tuple[str, ...]


@dataclass(frozen=True)
class Session:
    session_id: str
    device_id: str
    client_id: str
    scopes: tuple[str, ...]
    expires_in_ms: int


class PendingSession:
    """A single session.request waiting for the device's local decision."""

    def __init__(
        self,
        client: "NasClient",
        *,
        request_id: str,
        authorization_id: str,
        expires_in_ms: int,
    ):
        self._client = client
        self.request_id = request_id
        self.authorization_id = authorization_id
        self.expires_in_ms = expires_in_ms

    def wait(self, timeout: float = DEFAULT_SESSION_WAIT) -> Session:
        """Wait for this authorization only; never reuses it after resolution."""
        if timeout <= 0:
            raise TimeoutError("session wait timeout")
        deadline = time.monotonic() + timeout
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("timed out waiting for local approval")
            message = self._client._wait_message(
                lambda item: (
                    item.get("type") == "session.approved"
                    and item.get("authorization_id") == self.authorization_id
                )
                or (
                    item.get("type") in ("session.denied", "session.expired")
                    and item.get("authorization_id") == self.authorization_id
                )
                or (
                    item.get("type") == "error"
                    and item.get("request_id") == self.request_id
                ),
                remaining,
            )
            kind = message.get("type")
            if kind == "session.approved":
                return _parse_session(message.get("session"))
            if kind == "session.denied":
                raise SessionDenied(self.authorization_id)
            if kind == "session.expired":
                raise SessionExpired(self.authorization_id)
            raise ServerError(
                str(message.get("code", "invalid_response")),
                message.get("request_id"),
            )


class MediaChannel:
    """One side of an already-approved synthetic binary relay session."""

    def __init__(self, websocket: TLSWebSocket):
        self._ws = websocket
        self._closed = False

    def send(self, data: bytes | bytearray | memoryview) -> None:
        if self._closed:
            raise ConnectionClosed("media channel is closed")
        self._ws.send_binary(data)

    def recv(self, timeout: float | None = None) -> bytes:
        if self._closed:
            raise ConnectionClosed("media channel is closed")
        try:
            return self._ws.recv_binary(timeout)
        except ConnectionClosed:
            self._closed = True
            raise

    def close(self) -> None:
        if not self._closed:
            self._closed = True
            self._ws.close()

    def abort(self) -> None:
        if not self._closed:
            self._closed = True
            self._ws.abort()

    def __enter__(self) -> "MediaChannel":
        return self

    def __exit__(self, *_error: object) -> None:
        self.close()


class RealMediaChannel:
    """Ordered, request/response commands for an owner-approved real session.

    Frames are binary UTF-8 JSON plus base64 screenshot chunks, relayed opaquely
    by NAS. Nothing is retried automatically. Use only in a live owner-approved
    capture.snapshot/ui.action session.
    """

    def __init__(self, websocket: TLSWebSocket):
        self._ws = websocket
        self._closed = False
        self._sequence = 0

    def _send(self, op: str, **fields: Any) -> int:
        if self._closed:
            raise ConnectionClosed("real media channel is closed")
        self._sequence += 1
        ident = self._sequence
        command = {"id": ident, "op": op, **fields}
        self._ws.send_binary(json.dumps(command, separators=(",", ":")).encode("ascii"))
        return ident

    def _response(self, ident: int, timeout: float | None = None) -> dict[str, Any]:
        raw = self._ws.recv_binary(timeout)
        try:
            value = json.loads(raw.decode("ascii"))
        except (UnicodeDecodeError, ValueError) as error:
            raise ProtocolError("invalid real media response") from error
        if not isinstance(value, dict) or value.get("id") != ident:
            raise ProtocolError("unexpected real media response id")
        if value.get("ok") is not True:
            raise ServerError("device:" + str(value.get("error", "unknown")))
        return value

    @staticmethod
    def _coordinate(name: str, value: int) -> None:
        if type(value) is not int or not 0 <= value <= 20000:
            raise ValueError(name + " must be an integer in 0..20000")

    def snapshot(self, timeout: float = 10.0) -> bytes:
        ident = self._send("snapshot")
        chunks: dict[int, str] = {}
        expected = None
        total = None
        while True:
            value = self._response(ident, timeout)
            if value.get("type") != "snapshot":
                raise ProtocolError("expected snapshot chunk")
            count = value.get("chunks")
            size = value.get("total_bytes")
            index = value.get("chunk")
            data = value.get("data")
            if (
                type(count) is not int
                or not 1 <= count <= 10000
                or type(size) is not int
                or not 8 <= size <= 16 * 1024 * 1024
                or type(index) is not int
                or not 0 <= index < count
                or not isinstance(data, str)
            ):
                raise ProtocolError("invalid snapshot metadata")
            if expected is None:
                expected, total = count, size
            elif expected != count or total != size:
                raise ProtocolError("inconsistent snapshot chunk metadata")
            if index in chunks:
                raise ProtocolError("duplicate snapshot chunk")
            chunks[index] = data
            if len(chunks) == expected:
                break
        try:
            image = base64.b64decode("".join(chunks[i] for i in range(expected)), validate=True)
        except (ValueError, KeyError) as error:
            raise ProtocolError("invalid snapshot base64") from error
        if len(image) != total or not image.startswith(b"\x89PNG\r\n\x1a\n"):
            raise ProtocolError("invalid snapshot bytes")
        return image

    def tap(self, x: int, y: int, timeout: float = 5.0) -> None:
        self._coordinate("x", x)
        self._coordinate("y", y)
        self._response(self._send("tap", x=x, y=y), timeout)

    def stream(
        self, frames: int = 5, interval_ms: int = 500, timeout: float = 30.0
    ) -> list[bytes]:
        """Capture a bounded sequence of PNG screen frames over the approved channel."""
        if type(frames) is not int or not 1 <= frames <= 30:
            raise ValueError("frames must be an integer in 1..30")
        if type(interval_ms) is not int or not 200 <= interval_ms <= 5000:
            raise ValueError("interval_ms must be an integer in 200..5000")
        if (frames - 1) * interval_ms > 30000:
            raise ValueError("stream span exceeds 30000 ms")
        ident = self._send("stream_start", frames=frames, interval_ms=interval_ms)
        parts: dict[int, dict[str, Any]] = {}
        images: dict[int, bytes] = {}
        while True:
            value = self._response(ident, timeout)
            kind = value.get("type")
            if kind == "stream.end":
                count = value.get("frames")
                if count != frames or sorted(images) != list(range(frames)):
                    raise ProtocolError("incomplete stream")
                return [images[index] for index in range(frames)]
            if kind != "stream.frame":
                raise ProtocolError("unexpected stream frame type")
            index = value.get("frame")
            if type(index) is not int or not 0 <= index < frames:
                raise ProtocolError("invalid stream frame index")
            if index in images:
                continue
            state = parts.setdefault(index, {"parts": {}, "expected": None, "total": None})
            count = value.get("chunks")
            size = value.get("total_bytes")
            chunk = value.get("chunk")
            data = value.get("data")
            if (
                type(count) is not int
                or not 1 <= count <= 10000
                or type(size) is not int
                or not 8 <= size <= 16 * 1024 * 1024
                or type(chunk) is not int
                or not 0 <= chunk < count
                or not isinstance(data, str)
            ):
                raise ProtocolError("invalid stream frame metadata")
            if state["expected"] is None:
                state["expected"], state["total"] = count, size
            elif state["expected"] != count or state["total"] != size:
                raise ProtocolError("inconsistent stream frame metadata")
            if chunk in state["parts"]:
                raise ProtocolError("duplicate stream chunk")
            state["parts"][chunk] = data
            if len(state["parts"]) == count:
                try:
                    image = base64.b64decode(
                        "".join(state["parts"][i] for i in range(count)), validate=True
                    )
                except (ValueError, KeyError) as error:
                    raise ProtocolError("invalid stream base64") from error
                if len(image) != size or not image.startswith(b"\x89PNG\r\n\x1a\n"):
                    raise ProtocolError("invalid stream frame bytes")
                images[index] = image

    def swipe(
        self,
        x1: int,
        y1: int,
        x2: int,
        y2: int,
        duration_ms: int = 300,
        timeout: float = 8.0,
    ) -> None:
        for name, value in (("x1", x1), ("y1", y1), ("x2", x2), ("y2", y2)):
            self._coordinate(name, value)
        if type(duration_ms) is not int or not 1 <= duration_ms <= 5000:
            raise ValueError("duration_ms must be an integer in 1..5000")
        self._response(
            self._send(
                "swipe",
                x1=x1,
                y1=y1,
                x2=x2,
                y2=y2,
                duration_ms=duration_ms,
            ),
            timeout,
        )

    def key(self, name: str, timeout: float = 5.0) -> None:
        if name not in ("back", "home", "enter"):
            raise ValueError("only back/home/enter keys are allowed")
        self._response(self._send("key", key=name), timeout)

    def text(self, value: str, timeout: float = 10.0) -> None:
        """Type printable text into the focused field (no control characters)."""
        if not isinstance(value, str) or not 1 <= len(value.encode("utf-8")) <= 2048:
            raise ValueError("text must be 1..2048 UTF-8 bytes")
        if any(ord(char) < 32 or ord(char) == 127 for char in value):
            raise ValueError("text must not contain control characters")
        self._response(self._send("text", text=value), timeout)

    def launch(self, package: str, timeout: float = 10.0) -> None:
        if (
            not isinstance(package, str)
            or not 1 <= len(package) <= 240
            or not package.isascii()
            or not package.replace(".", "").replace("_", "").isalnum()
            or not package[0].isalnum()
        ):
            raise ValueError("invalid package identifier")
        self._response(self._send("launch", package=package), timeout)

    def close(self) -> None:
        if not self._closed:
            self._closed = True
            self._ws.close()

    def abort(self) -> None:
        if not self._closed:
            self._closed = True
            self._ws.abort()

    def __enter__(self) -> "RealMediaChannel":
        return self

    def __exit__(self, *_error: object) -> None:
        self.close()


class NasClient:
    """One single-threaded, policy-explicit authenticated client connection.

    Certificates are always verified against the private CA and server name;
    the client certificate/key supply the mTLS identity. No bearer token or
    reconnect state is stored. ``connect`` and ``reconnect`` never restore a
    previous session.
    """

    def __init__(
        self,
        host: str,
        port: int,
        *,
        cafile: str | os.PathLike[str],
        certfile: str | os.PathLike[str],
        keyfile: str | os.PathLike[str],
        server_hostname: str | None = None,
        expected_identity: str | None = None,
        timeout: float = 5.0,
    ):
        self.host = host
        self.port = int(port)
        self.cafile = os.fspath(cafile)
        self.certfile = os.fspath(certfile)
        self.keyfile = os.fspath(keyfile)
        self.expected_identity = expected_identity
        self.server_hostname = server_hostname
        self.timeout = float(timeout)
        self._ws: TLSWebSocket | None = None
        self._events: deque[dict[str, Any]] = deque()
        self._identity: str | None = None
        self._closed_by_user = False

    @property
    def connected(self) -> bool:
        return (
            self._ws is not None
            and not self._closed_by_user
            and self._ws.is_open
        )

    @property
    def identity(self) -> str | None:
        return self._identity

    def __enter__(self) -> "NasClient":
        self.connect()
        return self

    def __exit__(self, *_error: object) -> None:
        self.close()

    def _websocket(self, path: str) -> TLSWebSocket:
        try:
            return TLSWebSocket.connect(
                host=self.host,
                port=self.port,
                path=path,
                cafile=self.cafile,
                certfile=self.certfile,
                keyfile=self.keyfile,
                server_hostname=self.server_hostname,
                timeout=self.timeout,
                max_message_size=MAX_MEDIA_BYTES,
            )
        except (OSError, TransportError) as error:
            if isinstance(error, ConnectionClosed):
                raise
            if isinstance(error, TimeoutError):
                raise
            if isinstance(error, TransportError):
                raise
            raise TransportError("could not establish TLS transport") from error

    def connect(self) -> "NasClient":
        """Open a fresh mTLS WSS connection and complete ``hello``.

        This never reestablishes authorization or reuses session identifiers.
        """
        if self._ws is not None and not self._closed_by_user:
            raise RuntimeError("already connected; call close or reconnect")
        self._events.clear()
        ws = self._websocket("/v1/control")
        try:
            ws.send_text(_json({"v": PROTOCOL_VERSION, "type": "hello"}))
            message = self._decode_control(ws.recv_text(self.timeout))
            if message.get("type") == "error":
                raise ServerError(str(message.get("code", "invalid_response")))
            if message.get("type") != "welcome":
                raise ProtocolError("expected welcome")
            if (
                type(message.get("protocol_version")) is not int
                or message.get("protocol_version") != PROTOCOL_VERSION
            ):
                raise ProtocolError("server protocol version mismatch")
            if message.get("role") != "client":
                raise ProtocolError("server did not identify this connection as client")
            identity = message.get("identity")
            if not isinstance(identity, str) or not identity:
                raise ProtocolError("invalid identity in welcome")
            if self.expected_identity is not None and identity != self.expected_identity:
                raise ProtocolError("unexpected client identity")
        except Exception:
            ws.close()
            raise
        self._ws = ws
        self._closed_by_user = False
        self._identity = identity
        return self

    def reconnect(self) -> "NasClient":
        """Drop the old transport and connect anew; no old session is resumed."""
        self.close()
        return self.connect()

    def abort(self) -> None:
        """Simulate an abrupt transport loss without a session.stop message."""
        ws, self._ws = self._ws, None
        self._events.clear()
        self._closed_by_user = True
        self._identity = None
        if ws is not None:
            ws.abort()

    def close(self) -> None:
        ws, self._ws = self._ws, None
        self._events.clear()
        self._closed_by_user = True
        self._identity = None
        if ws is not None:
            ws.close()

    @staticmethod
    def _decode_control(text: str) -> dict[str, Any]:
        if len(text.encode("utf-8")) > MAX_CONTROL_BYTES:
            raise ProtocolError("control message exceeds v1 limit")
        try:
            message = json.loads(text)
        except json.JSONDecodeError as error:
            raise ProtocolError("invalid JSON control message") from error
        if (
            not isinstance(message, dict)
            or type(message.get("v")) is not int
            or message.get("v") != PROTOCOL_VERSION
            or not isinstance(message.get("type"), str)
        ):
            raise ProtocolError("invalid control message envelope")
        return message

    def _read_control(self, timeout: float | None) -> dict[str, Any]:
        if self._ws is None:
            raise ConnectionClosed("not connected")
        return self._decode_control(self._ws.recv_text(timeout))

    def _next_message(self, timeout: float | None) -> dict[str, Any]:
        if self._events:
            return self._events.popleft()
        return self._read_control(timeout)

    def _wait_message(
        self,
        matches: Callable[[dict[str, Any]], bool],
        timeout: float | None,
    ) -> dict[str, Any]:
        deadline = None if timeout is None else time.monotonic() + timeout
        # Preserve queued order, but do not let an unrelated earlier event
        # prevent finding an already buffered reply.
        for _ in range(len(self._events)):
            message = self._events.popleft()
            if matches(message):
                return message
            self._events.append(message)
        while True:
            remaining = None if deadline is None else deadline - time.monotonic()
            if remaining is not None and remaining <= 0:
                raise TimeoutError("timed out waiting for NAS response")
            message = self._read_control(remaining)
            if matches(message):
                return message
            self._events.append(message)

    def _wait_response(
        self,
        request_id: str,
        expected_type: str,
        timeout: float | None,
    ) -> dict[str, Any]:
        message = self._wait_message(
            lambda item: (
                item.get("type") == expected_type
                and item.get("request_id") == request_id
            )
            # Untagged errors (e.g. a late unknown_session for an earlier
            # media-disconnect/stop) cannot be attributed to this request.
            # Never let one poison the next request's response.
            or (
                item.get("type") == "error"
                and item.get("request_id") == request_id
            ),
            timeout,
        )
        if message.get("type") == "error":
            raise ServerError(
                str(message.get("code", "invalid_response")),
                message.get("request_id"),
            )
        return message

    @staticmethod
    def _request_id() -> str:
        return "sdk-" + secrets.token_hex(12)

    def device_status(self, timeout: float | None = None) -> tuple[DeviceInfo, ...]:
        request_id = self._request_id()
        self._send_client(
            {
                "v": PROTOCOL_VERSION,
                "type": "device.status",
                "request_id": request_id,
            }
        )
        message = self._wait_response(
            request_id,
            "device.status",
            self.timeout if timeout is None else timeout,
        )
        devices = message.get("devices")
        if not isinstance(devices, list):
            raise ProtocolError("invalid device.status response")
        result = []
        for item in devices:
            if not isinstance(item, dict):
                raise ProtocolError("invalid device status entry")
            device_id = item.get("device_id")
            online = item.get("online")
            capabilities = item.get("capabilities")
            if (
                not isinstance(device_id, str)
                or type(online) is not bool
                or not isinstance(capabilities, list)
                or not all(isinstance(value, str) for value in capabilities)
            ):
                raise ProtocolError("invalid device status fields")
            result.append(
                DeviceInfo(device_id, online, tuple(capabilities))
            )
        return tuple(result)

    def request_session(
        self,
        device_id: str,
        scopes: Iterable[str] = SUPPORTED_SCOPES,
        timeout: float | None = None,
    ) -> PendingSession:
        if isinstance(scopes, str):
            raise ValueError("scopes must be an iterable of scope strings")
        requested = tuple(scopes)
        if not requested or len(set(requested)) != len(requested):
            raise ValueError("scopes must be non-empty and unique")
        if any(scope not in SUPPORTED_SCOPES for scope in requested):
            raise ValueError("only synthetic.relay is available in P1-E1")
        return self._request_session(device_id, requested, timeout)

    def request_real_session(
        self,
        device_id: str,
        scopes: Iterable[str] = REAL_SCOPES,
        timeout: float | None = None,
    ) -> PendingSession:
        """Request only real capture/ui scopes; never auto-substitutes synthetic."""
        if isinstance(scopes, str):
            raise ValueError("scopes must be an iterable of scope strings")
        requested = tuple(scopes)
        if not requested or len(set(requested)) != len(requested):
            raise ValueError("scopes must be non-empty and unique")
        if any(scope not in REAL_SCOPES for scope in requested):
            raise ValueError("real session allows only capture.snapshot/ui.action")
        return self._request_session(device_id, requested, timeout)

    def _request_session(
        self, device_id: str, requested: tuple[str, ...], timeout: float | None
    ) -> PendingSession:
        request_id = self._request_id()
        self._send_client(
            {
                "v": PROTOCOL_VERSION,
                "type": "session.request",
                "request_id": request_id,
                "device_id": device_id,
                "scopes": list(requested),
            }
        )
        message = self._wait_response(
            request_id,
            "session.pending",
            self.timeout if timeout is None else timeout,
        )
        authorization_id = message.get("authorization_id")
        expires_in_ms = message.get("expires_in_ms")
        if (
            not isinstance(authorization_id, str)
            or len(authorization_id) != 32
            or type(expires_in_ms) is not int
            or expires_in_ms <= 0
        ):
            raise ProtocolError("invalid session.pending response")
        return PendingSession(
            self,
            request_id=request_id,
            authorization_id=authorization_id,
            expires_in_ms=expires_in_ms,
        )

    def stop_session(
        self,
        session: Session | str,
        timeout: float | None = None,
    ) -> None:
        session_id = session.session_id if isinstance(session, Session) else session
        # Drop late untagged errors (for example unknown_session caused by an
        # earlier media close) so they cannot be mistaken for this stop's reply.
        self._events = deque(
            item
            for item in self._events
            if not (item.get("type") == "error" and item.get("request_id") is None)
        )
        self._send_client(
            {
                "v": PROTOCOL_VERSION,
                "type": "session.stop",
                "session_id": session_id,
            }
        )
        message = self._wait_message(
            lambda item: (
                item.get("type") == "session.stopped"
                and item.get("session_id") == session_id
            )
            # stop has no request_id in v1; consume only a server error that
            # cannot belong to an earlier request-id-bearing request.
            or (
                item.get("type") == "error"
                and item.get("request_id") is None
            ),
            self.timeout if timeout is None else timeout,
        )
        if message.get("type") == "error":
            raise ServerError(str(message.get("code", "invalid_response")))

    def session_stop_reason(self, session: Session) -> str | None:
        """Flush preceding events through a status round trip, preserving unrelated events."""
        self.device_status()
        for event in self._events:
            if event.get("type") == "session.stopped" and event.get("session_id") == session.session_id:
                return str(event.get("reason"))
        return None

    def next_event(self, timeout: float | None = None) -> dict[str, Any]:
        """Return the next unsolicited or not-yet-consumed control event."""
        return self._next_message(self.timeout if timeout is None else timeout)

    def open_media(self, session: Session | str) -> MediaChannel:
        session_id = session.session_id if isinstance(session, Session) else session
        ws = self._websocket(f"/v1/media?session={session_id}")
        return MediaChannel(ws)

    def open_real_media(self, session: Session | str) -> RealMediaChannel:
        session_id = session.session_id if isinstance(session, Session) else session
        ws = self._websocket(f"/v1/media?session={session_id}")
        return RealMediaChannel(ws)

    def _send_client(self, message: dict[str, Any]) -> None:
        if self._ws is None or self._closed_by_user:
            raise ConnectionClosed("not connected")
        encoded = _json(message)
        if len(encoded.encode("utf-8")) > MAX_CONTROL_BYTES:
            raise ValueError("control message too large")
        self._ws.send_text(encoded)


def _json(value: dict[str, Any]) -> str:
    return json.dumps(value, separators=(",", ":"), ensure_ascii=True)


def _parse_session(value: object) -> Session:
    if not isinstance(value, dict):
        raise ProtocolError("invalid session object")
    session_id = value.get("session_id")
    device_id = value.get("device_id")
    client_id = value.get("client_id")
    scopes = value.get("scopes")
    expires_in_ms = value.get("expires_in_ms")
    if (
        not isinstance(session_id, str)
        or len(session_id) != 64
        or not isinstance(device_id, str)
        or not isinstance(client_id, str)
        or not isinstance(scopes, list)
        or not all(isinstance(scope, str) for scope in scopes)
        or type(expires_in_ms) is not int
        or expires_in_ms <= 0
    ):
        raise ProtocolError("invalid approved session fields")
    return Session(
        session_id=session_id,
        device_id=device_id,
        client_id=client_id,
        scopes=tuple(scopes),
        expires_in_ms=expires_in_ms,
    )
