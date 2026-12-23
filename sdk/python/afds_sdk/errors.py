"""Exceptions raised by the local P1-E Python SDK."""


class AfdsError(Exception):
    """Base class for SDK failures."""


class TransportError(AfdsError):
    """TLS/TCP transport failed; no automatic retry is performed."""


class ConnectionClosed(TransportError):
    """The peer closed the WebSocket or its transport."""


class ProtocolError(AfdsError):
    """The peer sent data outside the v1 wire contract."""


class ServerError(AfdsError):
    """The NAS returned a classified error frame."""

    def __init__(self, code: str, request_id: str | None = None):
        self.code = code
        self.request_id = request_id
        suffix = f" (request {request_id})" if request_id else ""
        super().__init__(f"server rejected request: {code}{suffix}")


class SessionDenied(AfdsError):
    """The device explicitly denied a session request."""

    def __init__(self, authorization_id: str):
        self.authorization_id = authorization_id
        super().__init__("session request denied")


class SessionExpired(AfdsError):
    """A pending session request expired before local approval."""

    def __init__(self, authorization_id: str):
        self.authorization_id = authorization_id
        super().__init__("session request expired")
