"""AFDS P1-E2 Python SDK.

``synthetic.relay`` remains the default. The separate real-session methods
allow owner-approved capture.snapshot/ui.action sessions. This is not an MCP
client or an authorization bypass.
"""

from .client import (
    DeviceInfo,
    MediaChannel,
    NasClient,
    PendingSession,
    RealMediaChannel,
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
    "RealMediaChannel",
    "ServerError",
    "Session",
    "SessionDenied",
    "SessionExpired",
    "TransportError",
]

__license__ = "LicenseRef-MITNC-1.0"
__version__ = "1.1.3-dev"
