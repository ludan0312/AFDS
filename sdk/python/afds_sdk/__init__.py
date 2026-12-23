"""AFDS P1-E local synthetic SDK.

Only ``synthetic.relay`` is available. This is not a real screen capture,
remote-input or MCP client.
"""

from .client import (
    DeviceInfo,
    MediaChannel,
    NasClient,
    PendingSession,
    Session,
)
from .errors import (
    AfdsError,
    ConnectionClosed,
    ProtocolError,
    ServerError,
    SessionDenied,
    SessionExpired,
    TransportError,
)

__all__ = [
    "AfdsError",
    "ConnectionClosed",
    "DeviceInfo",
    "MediaChannel",
    "NasClient",
    "PendingSession",
    "ProtocolError",
    "ServerError",
    "Session",
    "SessionDenied",
    "SessionExpired",
    "TransportError",
]

__version__ = "0.1.0-dev"
