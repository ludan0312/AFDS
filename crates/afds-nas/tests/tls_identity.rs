#![cfg(unix)]

mod support;

use afds_protocol::{Capability, ClientMessage, ErrorCode, Role, ServerMessage};
use futures_util::SinkExt;
use support::{Harness, expect_closed, recv, recv_error, send, send_raw};
use tokio_tungstenite::tungstenite::Message;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn validates_tls13_mtls_and_rejects_missing_wrong_and_unknown_identities() {
    let mut harness = Harness::start().await.unwrap();
    assert!(harness.healthcheck().is_ok());

    let mut ws = harness
        .connect("/v1/control", Some(&harness.pki.client_primary))
        .await
        .unwrap();
    assert_eq!(
        ws.get_ref().get_ref().1.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_3)
    );
    support::hello(&mut ws, "client-sim-01", Role::Client)
        .await
        .unwrap();

    // A peer without a certificate or with a certificate from an unrelated CA
    // fails before HTTP/WebSocket. A valid-CA certificate missing from the
    // explicit leaf pin list is rejected after TLS, before any app message.
    assert!(harness.connect("/v1/control", None).await.is_err());
    assert!(
        harness
            .connect("/v1/control", Some(&harness.pki.foreign_ca))
            .await
            .is_err()
    );
    assert!(
        harness
            .connect("/v1/control", Some(&harness.pki.untrusted_same_ca))
            .await
            .is_err()
    );
    assert!(
        harness
            .connect("/v1/control", Some(&harness.pki.client_rotated))
            .await
            .is_err()
    );

    // The server does not offer TLS 1.2. The client library is compiled with
    // TLS 1.2 only in this test to ensure the server refuses the fallback.
    harness
        .connect_tls12_attempt(&harness.pki.client_primary)
        .await
        .unwrap();

    // The first authenticated identity still has a usable connection.
    send(
        &mut ws,
        &ClientMessage::DeviceStatus {
            v: 1,
            request_id: "still-alive".into(),
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        recv(&mut ws).await.unwrap(),
        ServerMessage::DeviceStatus { .. }
    ));
    assert!(harness.exit_status().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enforces_protocol_order_version_role_duplicates_and_strict_json() {
    let harness = Harness::start().await.unwrap();

    let mut ws = harness
        .connect("/v1/control", Some(&harness.pki.client_primary))
        .await
        .unwrap();
    send(
        &mut ws,
        &ClientMessage::DeviceStatus {
            v: 1,
            request_id: "too-early".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        recv_error(&mut ws).await.unwrap(),
        ErrorCode::NotInitialized
    );
    expect_closed(&mut ws).await.unwrap();

    let mut ws = harness
        .connect("/v1/control", Some(&harness.pki.client_primary))
        .await
        .unwrap();
    send_raw(&mut ws, r#"{"v":2,"type":"hello"}"#)
        .await
        .unwrap();
    assert_eq!(
        recv_error(&mut ws).await.unwrap(),
        ErrorCode::UnsupportedVersion
    );
    expect_closed(&mut ws).await.unwrap();

    let mut ws = harness
        .connect("/v1/control", Some(&harness.pki.client_primary))
        .await
        .unwrap();
    support::hello(&mut ws, "client-sim-01", Role::Client)
        .await
        .unwrap();
    send(&mut ws, &ClientMessage::Hello { v: 1 }).await.unwrap();
    assert_eq!(
        recv_error(&mut ws).await.unwrap(),
        ErrorCode::AlreadyInitialized
    );
    expect_closed(&mut ws).await.unwrap();

    let mut ws = harness
        .connect("/v1/control", Some(&harness.pki.client_primary))
        .await
        .unwrap();
    support::hello(&mut ws, "client-sim-01", Role::Client)
        .await
        .unwrap();
    send(
        &mut ws,
        &ClientMessage::DeviceReady {
            v: 1,
            capabilities: vec![Capability::SyntheticRelay],
        },
    )
    .await
    .unwrap();
    assert_eq!(recv_error(&mut ws).await.unwrap(), ErrorCode::Forbidden);
    send_raw(
        &mut ws,
        r#"{"v":1,"type":"session.request","request_id":"x","device_id":"device-sim-01","scopes":["synthetic.relay"],"extra":1}"#,
    )
    .await
    .unwrap();
    assert_eq!(
        recv_error(&mut ws).await.unwrap(),
        ErrorCode::InvalidRequest
    );
    expect_closed(&mut ws).await.unwrap();

    // One control connection per authenticated identity. A second fresh TLS
    // connection with the same pinned certificate is denied.
    let mut first = harness
        .connect("/v1/control", Some(&harness.pki.client_primary))
        .await
        .unwrap();
    support::hello(&mut first, "client-sim-01", Role::Client)
        .await
        .unwrap();
    let mut second = harness
        .connect("/v1/control", Some(&harness.pki.client_primary))
        .await
        .unwrap();
    assert_eq!(
        recv_error(&mut second).await.unwrap(),
        ErrorCode::IdentityAlreadyConnected
    );
    // First is unaffected and a normal reply is still delivered.
    send(
        &mut first,
        &ClientMessage::DeviceStatus {
            v: 1,
            request_id: "first-stays".into(),
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        recv(&mut first).await.unwrap(),
        ServerMessage::DeviceStatus { .. }
    ));
    first.send(Message::Close(None)).await.unwrap();
}
