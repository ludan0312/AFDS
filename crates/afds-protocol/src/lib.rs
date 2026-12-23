#![forbid(unsafe_code)]
//! P1-D versioned control contract.
//!
//! Only the synthetic relay scope is executable in P1-D. Real capture and UI
//! actions are intentionally absent until their own implementation and
//! acceptance gates.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_CONTROL_BYTES: usize = 16 * 1024;
pub const MAX_MEDIA_BYTES: usize = 256 * 1024;
pub const PENDING_SECONDS: u64 = 45;
pub const SESSION_SECONDS: u64 = 120;
pub const MAX_REQUEST_ID_BYTES: usize = 64;
pub const MAX_IDENTITY_BYTES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Device,
    Client,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    #[serde(rename = "synthetic.relay")]
    SyntheticRelay,
    #[serde(rename = "capture.snapshot")]
    CaptureSnapshot,
    #[serde(rename = "capture.stream")]
    CaptureStream,
    #[serde(rename = "ui.action")]
    UiAction,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[serde(rename = "synthetic.relay")]
    SyntheticRelay,
    #[serde(rename = "capture.snapshot")]
    CaptureSnapshot,
    #[serde(rename = "capture.stream")]
    CaptureStream,
    #[serde(rename = "ui.action")]
    UiAction,
}

impl Scope {
    pub fn capability(&self) -> Capability {
        match self {
            Self::SyntheticRelay => Capability::SyntheticRelay,
            Self::CaptureSnapshot => Capability::CaptureSnapshot,
            Self::CaptureStream => Capability::CaptureStream,
            Self::UiAction => Capability::UiAction,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approve,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    UnsupportedVersion,
    AlreadyInitialized,
    NotInitialized,
    Forbidden,
    InvalidRequest,
    UnknownDevice,
    DeviceUnavailable,
    UnknownAuthorization,
    UnknownSession,
    Expired,
    IdentityAlreadyConnected,
    ConnectionLimit,
    TooManyPending,
    Overflow,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    StopRequested,
    Expired,
    Revoked,
    ClientDisconnected,
    DeviceDisconnected,
    Overflow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionInfo {
    pub session_id: String,
    pub device_id: String,
    pub client_id: String,
    pub scopes: Vec<Scope>,
    pub expires_in_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceStatusEntry {
    pub device_id: String,
    pub online: bool,
    pub capabilities: Vec<Capability>,
}

/// Messages accepted from an authenticated control WebSocket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type")]
pub enum ClientMessage {
    #[serde(rename = "hello")]
    Hello { v: u16 },
    #[serde(rename = "device.ready")]
    DeviceReady {
        v: u16,
        capabilities: Vec<Capability>,
    },
    #[serde(rename = "device.status")]
    DeviceStatus { v: u16, request_id: String },
    #[serde(rename = "session.request")]
    SessionRequest {
        v: u16,
        request_id: String,
        device_id: String,
        scopes: Vec<Scope>,
    },
    #[serde(rename = "session.decide")]
    SessionDecide {
        v: u16,
        authorization_id: String,
        decision: Decision,
    },
    #[serde(rename = "session.stop")]
    SessionStop { v: u16, session_id: String },
}

/// Messages emitted by the NAS control service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type")]
pub enum ServerMessage {
    #[serde(rename = "welcome")]
    Welcome {
        v: u16,
        protocol_version: u16,
        connection_id: String,
        identity: String,
        role: Role,
    },
    #[serde(rename = "error")]
    Error {
        v: u16,
        code: ErrorCode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
    },
    #[serde(rename = "device.status")]
    DeviceStatus {
        v: u16,
        request_id: String,
        devices: Vec<DeviceStatusEntry>,
    },
    #[serde(rename = "session.pending")]
    SessionPending {
        v: u16,
        request_id: String,
        authorization_id: String,
        expires_in_ms: u64,
    },
    #[serde(rename = "session.requested")]
    SessionRequested {
        v: u16,
        authorization_id: String,
        client_id: String,
        scopes: Vec<Scope>,
        expires_in_ms: u64,
    },
    #[serde(rename = "session.approved")]
    SessionApproved {
        v: u16,
        authorization_id: String,
        session: SessionInfo,
    },
    #[serde(rename = "session.denied")]
    SessionDenied {
        v: u16,
        request_id: String,
        authorization_id: String,
    },
    #[serde(rename = "session.expired")]
    SessionExpired {
        v: u16,
        request_id: String,
        authorization_id: String,
    },
    #[serde(rename = "session.stopped")]
    SessionStopped {
        v: u16,
        session_id: String,
        reason: StopReason,
    },
}

// Deserializing an internally tagged enum together with deny_unknown_fields
// has an order-sensitive serde limitation: an object whose "type" key is not
// first can be rejected as having an unknown tag field. Wire input must be
// order-independent, so deserialize through untagged, strict structs and check
// the tag explicitly after choosing the unique field shape.
#[derive(Deserialize)]
#[serde(untagged)]
enum ClientWire {
    Hello(HelloWire),
    DeviceReady(DeviceReadyWire),
    DeviceStatus(DeviceStatusWire),
    SessionRequest(SessionRequestWire),
    SessionDecide(SessionDecideWire),
    SessionStop(SessionStopWire),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HelloWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceReadyWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    capabilities: Vec<Capability>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceStatusWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    request_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionRequestWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    request_id: String,
    device_id: String,
    scopes: Vec<Scope>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionDecideWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    authorization_id: String,
    decision: Decision,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionStopWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    session_id: String,
}

impl<'de> Deserialize<'de> for ClientMessage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Ok(match ClientWire::deserialize(deserializer)? {
            ClientWire::Hello(wire) => {
                expect_kind::<D>(&wire.kind, "hello")?;
                Self::Hello { v: wire.v }
            }
            ClientWire::DeviceReady(wire) => {
                expect_kind::<D>(&wire.kind, "device.ready")?;
                Self::DeviceReady {
                    v: wire.v,
                    capabilities: wire.capabilities,
                }
            }
            ClientWire::DeviceStatus(wire) => {
                expect_kind::<D>(&wire.kind, "device.status")?;
                Self::DeviceStatus {
                    v: wire.v,
                    request_id: wire.request_id,
                }
            }
            ClientWire::SessionRequest(wire) => {
                expect_kind::<D>(&wire.kind, "session.request")?;
                Self::SessionRequest {
                    v: wire.v,
                    request_id: wire.request_id,
                    device_id: wire.device_id,
                    scopes: wire.scopes,
                }
            }
            ClientWire::SessionDecide(wire) => {
                expect_kind::<D>(&wire.kind, "session.decide")?;
                Self::SessionDecide {
                    v: wire.v,
                    authorization_id: wire.authorization_id,
                    decision: wire.decision,
                }
            }
            ClientWire::SessionStop(wire) => {
                expect_kind::<D>(&wire.kind, "session.stop")?;
                Self::SessionStop {
                    v: wire.v,
                    session_id: wire.session_id,
                }
            }
        })
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ServerWire {
    Welcome(WelcomeWire),
    Error(ErrorWire),
    DeviceStatus(ServerDeviceStatusWire),
    SessionPending(SessionPendingWire),
    SessionRequested(SessionRequestedWire),
    SessionApproved(SessionApprovedWire),
    // Denied and expired have identical wire fields; their kind is the only
    // discriminator. Keeping them in separate untagged variants makes the
    // first variant greedily consume the second one's messages.
    SessionOutcome(SessionOutcomeWire),
    SessionStopped(SessionStoppedWire),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WelcomeWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    protocol_version: u16,
    connection_id: String,
    identity: String,
    role: Role,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ErrorWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    code: ErrorCode,
    #[serde(default)]
    request_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerDeviceStatusWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    request_id: String,
    devices: Vec<DeviceStatusEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionPendingWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    request_id: String,
    authorization_id: String,
    expires_in_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionRequestedWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    authorization_id: String,
    client_id: String,
    scopes: Vec<Scope>,
    expires_in_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionApprovedWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    authorization_id: String,
    session: SessionInfo,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionOutcomeWire {
    v: u16,
    #[serde(rename = "type")]
    kind: SessionOutcomeKind,
    request_id: String,
    authorization_id: String,
}

#[derive(Deserialize)]
enum SessionOutcomeKind {
    #[serde(rename = "session.denied")]
    Denied,
    #[serde(rename = "session.expired")]
    Expired,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionStoppedWire {
    v: u16,
    #[serde(rename = "type")]
    kind: String,
    session_id: String,
    reason: StopReason,
}

impl<'de> Deserialize<'de> for ServerMessage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Ok(match ServerWire::deserialize(deserializer)? {
            ServerWire::Welcome(wire) => {
                expect_kind::<D>(&wire.kind, "welcome")?;
                Self::Welcome {
                    v: wire.v,
                    protocol_version: wire.protocol_version,
                    connection_id: wire.connection_id,
                    identity: wire.identity,
                    role: wire.role,
                }
            }
            ServerWire::Error(wire) => {
                expect_kind::<D>(&wire.kind, "error")?;
                Self::Error {
                    v: wire.v,
                    code: wire.code,
                    request_id: wire.request_id,
                }
            }
            ServerWire::DeviceStatus(wire) => {
                expect_kind::<D>(&wire.kind, "device.status")?;
                Self::DeviceStatus {
                    v: wire.v,
                    request_id: wire.request_id,
                    devices: wire.devices,
                }
            }
            ServerWire::SessionPending(wire) => {
                expect_kind::<D>(&wire.kind, "session.pending")?;
                Self::SessionPending {
                    v: wire.v,
                    request_id: wire.request_id,
                    authorization_id: wire.authorization_id,
                    expires_in_ms: wire.expires_in_ms,
                }
            }
            ServerWire::SessionRequested(wire) => {
                expect_kind::<D>(&wire.kind, "session.requested")?;
                Self::SessionRequested {
                    v: wire.v,
                    authorization_id: wire.authorization_id,
                    client_id: wire.client_id,
                    scopes: wire.scopes,
                    expires_in_ms: wire.expires_in_ms,
                }
            }
            ServerWire::SessionApproved(wire) => {
                expect_kind::<D>(&wire.kind, "session.approved")?;
                Self::SessionApproved {
                    v: wire.v,
                    authorization_id: wire.authorization_id,
                    session: wire.session,
                }
            }
            ServerWire::SessionOutcome(wire) => match wire.kind {
                SessionOutcomeKind::Denied => Self::SessionDenied {
                    v: wire.v,
                    request_id: wire.request_id,
                    authorization_id: wire.authorization_id,
                },
                SessionOutcomeKind::Expired => Self::SessionExpired {
                    v: wire.v,
                    request_id: wire.request_id,
                    authorization_id: wire.authorization_id,
                },
            },
            ServerWire::SessionStopped(wire) => {
                expect_kind::<D>(&wire.kind, "session.stopped")?;
                Self::SessionStopped {
                    v: wire.v,
                    session_id: wire.session_id,
                    reason: wire.reason,
                }
            }
        })
    }
}

fn expect_kind<'de, D>(kind: &str, expected: &str) -> Result<(), D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    if kind == expected {
        Ok(())
    } else {
        Err(D::Error::custom("message type does not match fields"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    Malformed,
    InvalidField,
    UnsupportedVersion,
}

impl ClientMessage {
    pub fn version(&self) -> u16 {
        match self {
            Self::Hello { v }
            | Self::DeviceReady { v, .. }
            | Self::DeviceStatus { v, .. }
            | Self::SessionRequest { v, .. }
            | Self::SessionDecide { v, .. }
            | Self::SessionStop { v, .. } => *v,
        }
    }

    /// Strict decode for a bounded control text frame.
    pub fn from_json(text: &str) -> Result<Self, ProtocolError> {
        if text.len() > MAX_CONTROL_BYTES {
            return Err(ProtocolError::InvalidField);
        }
        let message: Self = serde_json::from_str(text).map_err(|_| ProtocolError::Malformed)?;
        message.validate()?;
        Ok(message)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("control messages are serializable")
    }

    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.version() != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion);
        }
        match self {
            Self::Hello { .. } => Ok(()),
            Self::DeviceReady { capabilities, .. } => validate_nonempty_unique(capabilities),
            Self::DeviceStatus { request_id, .. } => validate_request_id(request_id),
            Self::SessionRequest {
                request_id,
                device_id,
                scopes,
                ..
            } => {
                validate_request_id(request_id)?;
                validate_identity(device_id)?;
                validate_nonempty_unique(scopes)
            }
            Self::SessionDecide {
                authorization_id, ..
            } => validate_hex_id(authorization_id, 32),
            Self::SessionStop { session_id, .. } => validate_hex_id(session_id, 64),
        }
    }
}

impl ServerMessage {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("control messages are serializable")
    }

    pub fn from_json(text: &str) -> Result<Self, ProtocolError> {
        if text.len() > MAX_CONTROL_BYTES {
            return Err(ProtocolError::InvalidField);
        }
        serde_json::from_str(text).map_err(|_| ProtocolError::Malformed)
    }
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Malformed => "malformed message",
            Self::InvalidField => "invalid field",
            Self::UnsupportedVersion => "unsupported protocol version",
        })
    }
}

impl std::error::Error for ProtocolError {}

pub fn validate_request_id(value: &str) -> Result<(), ProtocolError> {
    if value.is_empty()
        || value.len() > MAX_REQUEST_ID_BYTES
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(ProtocolError::InvalidField);
    }
    Ok(())
}

pub fn validate_identity(value: &str) -> Result<(), ProtocolError> {
    let bytes = value.as_bytes();
    if bytes.is_empty()
        || bytes.len() > MAX_IDENTITY_BYTES
        || (!bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit())
        || !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return Err(ProtocolError::InvalidField);
    }
    Ok(())
}

fn validate_hex_id(value: &str, length: usize) -> Result<(), ProtocolError> {
    if value.len() != length
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(ProtocolError::InvalidField);
    }
    Ok(())
}

fn validate_nonempty_unique<T: Ord>(values: &[T]) -> Result<(), ProtocolError> {
    if values.is_empty() || values.len() > 8 {
        return Err(ProtocolError::InvalidField);
    }
    let unique: BTreeSet<&T> = values.iter().collect();
    if unique.len() != values.len() {
        return Err(ProtocolError::InvalidField);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_round_trip() {
        let input = r#"{"v":1,"type":"hello"}"#;
        assert_eq!(
            ClientMessage::from_json(input).unwrap(),
            ClientMessage::Hello { v: 1 }
        );
    }

    #[test]
    fn rejects_unknown_fields_types_and_versions() {
        assert_eq!(
            ClientMessage::from_json(r#"{"v":2,"type":"hello"}"#),
            Err(ProtocolError::UnsupportedVersion)
        );
        for input in [
            r#"{"v":1,"type":"hello","extra":1}"#,
            r#"{"v":2,"type":"hello"}"#,
            r#"{"v":1,"type":"capture.snapshot"}"#,
            r#"{"v":1,"type":"hello","v":1}"#,
            r#"{"v":true,"type":"hello"}"#,
            r#"{"v":1,"type":"session.request","request_id":"a","device_id":"device-1","scopes":["capture.audio"]}"#,
            r#"{"v":1,"type":"session.request","request_id":"bad id","device_id":"device-1","scopes":["synthetic.relay"]}"#,
            r#"{"v":1,"type":"session.request","request_id":"a","device_id":"Device-1","scopes":["synthetic.relay"]}"#,
            r#"{"v":1,"type":"session.request","request_id":"a","device_id":"device-1","scopes":["synthetic.relay","synthetic.relay"]}"#,
            r#"{"v":1,"type":"session.stop","session_id":"abcd"}"#,
        ] {
            assert!(ClientMessage::from_json(input).is_err(), "{input}");
        }
    }

    #[test]
    fn validated_session_request_carries_only_synthetic_scope() {
        let input = r#"{"v":1,"type":"session.request","request_id":"r-1","device_id":"device-1","scopes":["synthetic.relay"]}"#;
        let parsed = ClientMessage::from_json(input).unwrap();
        assert!(matches!(parsed, ClientMessage::SessionRequest { .. }));
        assert!(parsed.to_json().contains("synthetic.relay"));
    }

    #[test]
    fn server_message_has_no_unknown_capture_fields() {
        let message = ServerMessage::Error {
            v: PROTOCOL_VERSION,
            code: ErrorCode::InvalidRequest,
            request_id: Some("r-1".into()),
        };
        let text = message.to_json();
        assert_eq!(
            ServerMessage::from_json(&text)
                .unwrap_or_else(|_| panic!("round trip rejected: {text}")),
            message
        );
        assert!(
            ServerMessage::from_json(
                r#"{"v":1,"type":"error","code":"invalid_request","payload":"secret"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn denied_and_expired_are_distinct_for_phone_clients() {
        let authorization_id = "a".repeat(32);
        let denied = ServerMessage::SessionDenied {
            v: PROTOCOL_VERSION,
            request_id: "request-1".into(),
            authorization_id: authorization_id.clone(),
        };
        let expired = ServerMessage::SessionExpired {
            v: PROTOCOL_VERSION,
            request_id: "request-1".into(),
            authorization_id: authorization_id.clone(),
        };
        assert_eq!(ServerMessage::from_json(&denied.to_json()).unwrap(), denied);
        assert_eq!(
            ServerMessage::from_json(&expired.to_json()).unwrap(),
            expired
        );
        let wrong_kind = format!(
            r#"{{"v":1,"type":"session.cancelled","request_id":"request-1","authorization_id":"{authorization_id}"}}"#
        );
        assert!(ServerMessage::from_json(&wrong_kind).is_err());
    }
}
