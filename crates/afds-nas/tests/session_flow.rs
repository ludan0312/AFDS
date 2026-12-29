#![cfg(unix)]

mod support;

use afds_protocol::{
    ClientMessage, Decision, DeviceStatusEntry, ErrorCode, Scope, ServerMessage, StopReason,
};
use futures_util::{SinkExt, StreamExt};
use support::{Harness, approve_session, expect_closed, pair, recv, send};
use tokio::time::{Duration, timeout};
use tokio_tungstenite::tungstenite::Message;

async fn assert_busy(harness: &Harness) {
    let mut other = support::connect_hello(
        harness,
        &harness.pki.client_second,
        "client-sim-02",
        afds_protocol::Role::Client,
    )
    .await
    .unwrap();
    send(
        &mut other,
        &ClientMessage::SessionRequest {
            v: 1,
            request_id: "competing".into(),
            device_id: "device-sim-01".into(),
            scopes: vec![Scope::SyntheticRelay],
        },
    )
    .await
    .unwrap();
    assert!(
        matches!(recv(&mut other).await.unwrap(), ServerMessage::Error {
        code: ErrorCode::DeviceBusy, request_id: Some(id), ..
    } if id == "competing")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grants_isolate_two_pairs_and_revoke_only_one_live_session() {
    use afds_protocol::{Capability, Role};
    use support::{approve_for, connect_hello, recv_error, wait_device_ready};
    let h = Harness::start().await.unwrap();
    let mut policy = h.pki.default_policy();
    policy["schema_version"] = 2.into();
    policy["grants"] = serde_json::json!([
        {"client":"client-sim-01","device":"device-sim-01"},
        {"client":"client-sim-02","device":"device-sim-02"}
    ]);
    h.write_policy(&policy).unwrap();
    h.send_hup();
    h.wait_log_count("config_reloaded", 1).await.unwrap();
    let (mut a, mut x) = pair(&h).await.unwrap();
    let mut b = connect_hello(&h, &h.pki.device_second, "device-sim-02", Role::Device)
        .await
        .unwrap();
    send(
        &mut b,
        &ClientMessage::DeviceReady {
            v: 1,
            capabilities: vec![Capability::SyntheticRelay],
        },
    )
    .await
    .unwrap();
    let mut y = connect_hello(&h, &h.pki.client_second, "client-sim-02", Role::Client)
        .await
        .unwrap();
    wait_device_ready(&mut y, "device-sim-02").await.unwrap();
    for (ws, own, other) in [
        (&mut x, "device-sim-01", "device-sim-02"),
        (&mut y, "device-sim-02", "device-sim-01"),
    ] {
        send(
            ws,
            &ClientMessage::DeviceStatus {
                v: 1,
                request_id: "list".into(),
            },
        )
        .await
        .unwrap();
        assert!(
            matches!(recv(ws).await.unwrap(),ServerMessage::DeviceStatus{devices,..} if devices.len()==1 && devices[0].device_id==own)
        );
        send(
            ws,
            &ClientMessage::SessionRequest {
                v: 1,
                request_id: "cross".into(),
                device_id: other.into(),
                scopes: vec![Scope::SyntheticRelay],
            },
        )
        .await
        .unwrap();
        assert_eq!(recv_error(ws).await.unwrap(), ErrorCode::UnknownDevice);
    }
    let first = approve_session(&mut a, &mut x, "same-id").await.unwrap();
    let second = approve_for(&mut b, &mut y, "same-id", "device-sim-02", "client-sim-02")
        .await
        .unwrap();
    assert_ne!(first, second);
    policy["grants"].as_array_mut().unwrap().remove(0);
    h.write_policy(&policy).unwrap();
    h.send_hup();
    h.wait_log_count("config_reloaded", 2).await.unwrap();
    for ws in [&mut x, &mut a] {
        assert!(
            matches!(recv(ws).await.unwrap(),ServerMessage::SessionStopped{session_id,reason:StopReason::Revoked,..} if session_id==first)
        );
    }
    send(
        &mut y,
        &ClientMessage::SessionStop {
            v: 1,
            session_id: second.clone(),
        },
    )
    .await
    .unwrap();
    assert!(
        matches!(recv(&mut y).await.unwrap(),ServerMessage::SessionStopped{session_id,reason,..} if session_id==second && reason!=StopReason::Revoked)
    );
    assert!(matches!(
        recv(&mut b).await.unwrap(),
        ServerMessage::SessionStopped { .. }
    ));
    send(
        &mut y,
        &ClientMessage::SessionRequest {
            v: 1,
            request_id: "pending".into(),
            device_id: "device-sim-02".into(),
            scopes: vec![Scope::SyntheticRelay],
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        recv(&mut y).await.unwrap(),
        ServerMessage::SessionPending { .. }
    ));
    assert!(matches!(
        recv(&mut b).await.unwrap(),
        ServerMessage::SessionRequested { .. }
    ));
    policy["grants"] = serde_json::json!([]);
    h.write_policy(&policy).unwrap();
    h.send_hup();
    h.wait_log_count("config_reloaded", 3).await.unwrap();
    assert_eq!(recv_error(&mut y).await.unwrap(), ErrorCode::Forbidden);
    assert!(matches!(
        recv(&mut b).await.unwrap(),
        ServerMessage::SessionExpired { .. }
    ));
}

async fn recv_binary(ws: &mut support::Ws) -> Vec<u8> {
    loop {
        let message = timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("binary message timeout")
            .expect("websocket ended")
            .expect("websocket error");
        if let Message::Binary(data) = message {
            return data.to_vec();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_request_approval_and_bound_media_relay() {
    let harness = Harness::start().await.unwrap();
    let (device, mut client) = pair(&harness).await.unwrap();

    // device.status reports only policy-known devices, presence and capability.
    send(
        &mut client,
        &ClientMessage::DeviceStatus {
            v: 1,
            request_id: "status-1".into(),
        },
    )
    .await
    .unwrap();
    match recv(&mut client).await.unwrap() {
        ServerMessage::DeviceStatus {
            request_id,
            devices,
            ..
        } => {
            assert_eq!(request_id, "status-1");
            assert_eq!(
                devices,
                vec![
                    DeviceStatusEntry {
                        device_id: "device-sim-01".into(),
                        online: true,
                        capabilities: vec![afds_protocol::Capability::SyntheticRelay],
                    },
                    DeviceStatusEntry {
                        device_id: "device-sim-02".into(),
                        online: false,
                        capabilities: vec![],
                    },
                ]
            );
        }
        other => panic!("unexpected status: {other:?}"),
    }

    // Only the synthetic relay is implemented; a request for a real scope does
    // not deserialize, so no capture or input authority can be requested.
    support::send_raw(
        &mut client,
        r#"{"v":1,"type":"session.request","request_id":"scope-real","device_id":"device-sim-01","scopes":["capture.audio"]}"#,
    )
    .await
    .unwrap();
    assert_eq!(
        support::recv_error(&mut client).await.unwrap(),
        ErrorCode::InvalidRequest
    );
    // That protocol error closed the connection; open a fresh pair for the
    // remaining behavioral checks.
    drop(device);
    drop(client);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (mut device, mut client) = pair(&harness).await.unwrap();

    let canary = "RequestCanaryNeverLogMe9f2c";
    let session_id = approve_session(&mut device, &mut client, canary)
        .await
        .unwrap();

    assert_busy(&harness).await;
    let mut client_media = harness
        .connect(
            &format!("/v1/media?session={session_id}"),
            Some(&harness.pki.client_primary),
        )
        .await
        .unwrap();
    let mut device_media = harness
        .connect(
            &format!("/v1/media?session={session_id}"),
            Some(&harness.pki.device_primary),
        )
        .await
        .unwrap();
    // Let both attach calls complete before relaying; early frames are
    // deliberately not buffered by the server.
    tokio::time::sleep(Duration::from_millis(100)).await;
    client_media
        .send(Message::Binary(b"from-client".as_slice().into()))
        .await
        .unwrap();
    assert_eq!(recv_binary(&mut device_media).await, b"from-client");
    device_media
        .send(Message::Binary(vec![0, 1, 2, 3, 255].into()))
        .await
        .unwrap();
    assert_eq!(recv_binary(&mut client_media).await, vec![0, 1, 2, 3, 255]);

    // Another validly authenticated device cannot splice into this session.
    let mut other = harness
        .connect(
            &format!("/v1/media?session={session_id}"),
            Some(&harness.pki.device_second),
        )
        .await
        .unwrap();
    expect_closed(&mut other).await.unwrap();
    client_media
        .send(Message::Binary(b"still-bound".as_slice().into()))
        .await
        .unwrap();
    assert_eq!(recv_binary(&mut device_media).await, b"still-bound");

    // A second media connection for the same side is rejected without
    // disturbing the bound one.
    let mut duplicate = harness
        .connect(
            &format!("/v1/media?session={session_id}"),
            Some(&harness.pki.device_primary),
        )
        .await
        .unwrap();
    expect_closed(&mut duplicate).await.unwrap();

    // Explicit stop reaches both control peers and tears down both media
    // channels. No authorization is restored.
    send(
        &mut client,
        &ClientMessage::SessionStop {
            v: 1,
            session_id: session_id.clone(),
        },
    )
    .await
    .unwrap();
    for control in [&mut client, &mut device] {
        match recv(control).await.unwrap() {
            ServerMessage::SessionStopped {
                session_id: got,
                reason,
                ..
            } => {
                assert_eq!(got, session_id);
                assert_eq!(reason, StopReason::StopRequested);
            }
            other => panic!("unexpected stopped message: {other:?}"),
        }
    }
    expect_closed(&mut client_media).await.unwrap();
    expect_closed(&mut device_media).await.unwrap();

    // Stale session id cannot be used for a new media channel.
    let mut stale = harness
        .connect(
            &format!("/v1/media?session={session_id}"),
            Some(&harness.pki.client_primary),
        )
        .await
        .unwrap();
    expect_closed(&mut stale).await.unwrap();

    // Logs contain fixed status events only, not request ids, identity names,
    // scope names, certificate material or application bytes.
    harness.wait_log_count("session_stopped", 1).await.unwrap();
    let logs = harness.log_text();
    for forbidden in [
        canary,
        "device-sim-01",
        "client-sim-01",
        "synthetic.relay",
        "from-client",
        "still-bound",
        "BEGIN CERTIFICATE",
        "PRIVATE KEY",
    ] {
        assert!(!logs.contains(forbidden), "log leaked {forbidden}");
    }
    assert!(logs.contains("session_approved"));
    assert!(logs.contains("session_stopped"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for entry in std::fs::read_dir(&harness.log_dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name().to_string_lossy().starts_with("status-") {
                assert_eq!(
                    entry.metadata().unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn denial_reaches_only_the_requesting_client_and_frees_pending_state() {
    let harness = Harness::start().await.unwrap();
    let (mut device, mut client) = pair(&harness).await.unwrap();
    send(
        &mut client,
        &ClientMessage::SessionRequest {
            v: 1,
            request_id: "deny-1".into(),
            device_id: "device-sim-01".into(),
            scopes: vec![Scope::SyntheticRelay],
        },
    )
    .await
    .unwrap();
    let authorization_id = match recv(&mut client).await.unwrap() {
        ServerMessage::SessionPending {
            authorization_id, ..
        } => authorization_id,
        other => panic!("unexpected pending: {other:?}"),
    };
    assert_busy(&harness).await;
    assert!(matches!(
        recv(&mut device).await.unwrap(),
        ServerMessage::SessionRequested { .. }
    ));
    send(
        &mut device,
        &ClientMessage::SessionDecide {
            v: 1,
            authorization_id: authorization_id.clone(),
            decision: Decision::Deny,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        recv(&mut client).await.unwrap(),
        ServerMessage::SessionDenied {
            request_id,
            authorization_id: got,
            ..
        } if request_id == "deny-1" && got == authorization_id
    ));
    // A second decision for the consumed authorization is rejected.
    send(
        &mut device,
        &ClientMessage::SessionDecide {
            v: 1,
            authorization_id,
            decision: Decision::Approve,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        support::recv_error(&mut device).await.unwrap(),
        ErrorCode::UnknownAuthorization
    );

    // Unlisted device id and absent device simulator are classified without
    // closing the client's control connection.
    for (device_id, expected) in [
        ("not-a-device", ErrorCode::UnknownDevice),
        ("device-sim-02", ErrorCode::DeviceUnavailable),
    ] {
        send(
            &mut client,
            &ClientMessage::SessionRequest {
                v: 1,
                request_id: format!("missing-{device_id}"),
                device_id: device_id.into(),
                scopes: vec![Scope::SyntheticRelay],
            },
        )
        .await
        .unwrap();
        assert_eq!(support::recv_error(&mut client).await.unwrap(), expected);
    }
}
