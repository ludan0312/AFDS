#![cfg(unix)]

mod support;

use afds_protocol::{ClientMessage, ServerMessage, StopReason};
use futures_util::{SinkExt, StreamExt};
use support::{Harness, approve_session, expect_closed, pair, recv, send};
use tokio::time::{Duration, timeout};
use tokio_tungstenite::tungstenite::Message;

fn replace_pins(harness: &Harness, identity: &str, pins: &[&str]) -> serde_json::Value {
    let mut policy = harness.pki.default_policy();
    let entry = policy["identities"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["id"] == identity)
        .unwrap();
    entry["certificates_sha256"] = serde_json::json!(pins);
    policy
}

async fn assert_status_ok(client: &mut support::Ws, request_id: &str) {
    send(
        client,
        &ClientMessage::DeviceStatus {
            v: 1,
            request_id: request_id.into(),
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        recv(client).await.unwrap(),
        ServerMessage::DeviceStatus { .. }
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rotation_overlap_preserves_session_then_removing_old_pin_and_revoking_client_are_enforced()
{
    let mut harness = Harness::start().await.unwrap();
    let (mut device, mut client) = pair(&harness).await.unwrap();
    let _session = approve_session(&mut device, &mut client, "rotate-1")
        .await
        .unwrap();

    // Add the rotated certificate pin for the same device identity. Both
    // pin fingerprints are valid for the overlap window. The existing session
    // authenticated with the old pin remains authorized.
    let old_fp = harness.pki.device_primary.fingerprint.clone();
    let new_fp = harness.pki.device_rotated.fingerprint.clone();
    let policy = replace_pins(
        &harness,
        "device-sim-01",
        &[old_fp.as_str(), new_fp.as_str()],
    );
    harness.write_policy(&policy).unwrap();
    harness.send_hup();
    harness.wait_log_count("config_reloaded", 1).await.unwrap();
    assert_status_ok(&mut client, "after-overlap").await;

    // Closing the old connection frees the one-control-per-identity slot.
    device.send(Message::Close(None)).await.unwrap();
    drop(device);
    harness
        .wait_log_count("control_disconnected", 1)
        .await
        .unwrap();
    assert!(matches!(
        recv(&mut client).await.unwrap(),
        ServerMessage::SessionStopped {
            reason: StopReason::DeviceDisconnected,
            ..
        }
    ));

    let mut rotated = support::connect_hello(
        &harness,
        &harness.pki.device_rotated,
        "device-sim-01",
        afds_protocol::Role::Device,
    )
    .await
    .unwrap();
    send(
        &mut rotated,
        &ClientMessage::DeviceReady {
            v: 1,
            capabilities: vec![afds_protocol::Capability::SyntheticRelay],
        },
    )
    .await
    .unwrap();
    support::wait_device_ready(&mut client, "device-sim-01")
        .await
        .unwrap();
    let _session_with_new_pin = approve_session(&mut rotated, &mut client, "rotate-2")
        .await
        .unwrap();

    // Remove the old pin. The rotated pin stays valid and the active session
    // that uses it is not torn down.
    let policy = replace_pins(&harness, "device-sim-01", &[new_fp.as_str()]);
    harness.write_policy(&policy).unwrap();
    harness.send_hup();
    harness.wait_log_count("config_reloaded", 2).await.unwrap();
    assert_status_ok(&mut client, "after-remove-old").await;
    assert!(
        harness
            .connect("/v1/control", Some(&harness.pki.device_primary))
            .await
            .is_err()
    );

    // Removing the client identity revokes its active session and closes its
    // control connection. The device receives an explicit revoked reason.
    let mut policy = replace_pins(&harness, "device-sim-01", &[new_fp.as_str()]);
    policy["identities"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry["id"] != "client-sim-01");
    harness.write_policy(&policy).unwrap();
    harness.send_hup();
    harness.wait_log_count("config_reloaded", 3).await.unwrap();
    assert!(matches!(
        recv(&mut rotated).await.unwrap(),
        ServerMessage::SessionStopped {
            reason: StopReason::Revoked,
            ..
        }
    ));
    expect_closed(&mut client).await.unwrap();
    assert!(
        harness
            .connect("/v1/control", Some(&harness.pki.client_primary))
            .await
            .is_err()
    );

    // Revocation is a policy-file fact, so restarting does not resurrect the
    // removed client. The rotated device pin still authenticates after boot.
    harness.restart().await.unwrap();
    assert!(
        harness
            .connect("/v1/control", Some(&harness.pki.client_primary))
            .await
            .is_err()
    );
    let mut after = support::connect_hello(
        &harness,
        &harness.pki.device_rotated,
        "device-sim-01",
        afds_protocol::Role::Device,
    )
    .await
    .unwrap();
    after.send(Message::Close(None)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_reload_is_rejected_and_does_not_unseat_the_live_peer() {
    let harness = Harness::start().await.unwrap();
    let (mut _device, mut client) = pair(&harness).await.unwrap();
    std::fs::write(harness.policy_path(), b"{not-json").unwrap();
    harness.send_hup();
    harness
        .wait_log_count("config_reload_rejected", 1)
        .await
        .unwrap();
    assert_status_ok(&mut client, "after-invalid-reload").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removing_pin_used_only_by_an_active_media_connection_revokes_the_session() {
    let harness = Harness::start().await.unwrap();
    let primary = harness.pki.client_primary.fingerprint.clone();
    let rotated = harness.pki.client_rotated.fingerprint.clone();
    let policy = replace_pins(
        &harness,
        "client-sim-01",
        &[primary.as_str(), rotated.as_str()],
    );
    harness.write_policy(&policy).unwrap();
    harness.send_hup();
    harness.wait_log_count("config_reloaded", 1).await.unwrap();

    let (mut device, mut client) = pair(&harness).await.unwrap();
    let session = approve_session(&mut device, &mut client, "dual-pin-session")
        .await
        .unwrap();
    let media_path = format!("/v1/media?session={session}");
    let mut device_media = harness
        .connect(&media_path, Some(&harness.pki.device_primary))
        .await
        .unwrap();
    let mut rotated_media = harness
        .connect(&media_path, Some(&harness.pki.client_rotated))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    support::send_binary(&mut rotated_media, b"rotated-pin")
        .await
        .unwrap();
    assert_eq!(
        support::recv_binary(&mut device_media).await.unwrap(),
        b"rotated-pin"
    );

    // Only the rotated pin is removed. Both control connections still use
    // the primary pin and remain authorized, but the active media connection
    // that used the rotated pin must revoke the session.
    let policy = replace_pins(&harness, "client-sim-01", &[primary.as_str()]);
    harness.write_policy(&policy).unwrap();
    harness.send_hup();
    harness.wait_log_count("config_reloaded", 2).await.unwrap();
    for control in [&mut device, &mut client] {
        assert!(matches!(
            recv(control).await.unwrap(),
            ServerMessage::SessionStopped {
                session_id,
                reason: StopReason::Revoked,
                ..
            } if session_id == session
        ));
    }
    expect_closed(&mut device_media).await.unwrap();
    expect_closed(&mut rotated_media).await.unwrap();
    assert_status_ok(&mut client, "after-media-pin-revoked").await;
    assert!(
        harness
            .connect(&media_path, Some(&harness.pki.client_rotated))
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_closes_connections_and_never_resumes_an_old_session() {
    let mut harness = Harness::start().await.unwrap();
    let (mut device, mut client) = pair(&harness).await.unwrap();
    let old_session = approve_session(&mut device, &mut client, "before-restart")
        .await
        .unwrap();
    harness.restart().await.unwrap();

    for ws in [&mut device, &mut client] {
        loop {
            match timeout(Duration::from_secs(2), ws.next()).await {
                Err(_) => panic!("old control connection remained open after restart"),
                Ok(None) | Ok(Some(Ok(Message::Close(_)))) | Ok(Some(Err(_))) => break,
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
                Ok(Some(Ok(other))) => {
                    panic!("unexpected traffic on old connection: {other:?}")
                }
            }
        }
    }

    let mut stale = harness
        .connect(
            &format!("/v1/media?session={old_session}"),
            Some(&harness.pki.client_primary),
        )
        .await
        .unwrap();
    expect_closed(&mut stale).await.unwrap();

    // A brand-new local approval is required for a new session.
    let (mut new_device, mut new_client) = pair(&harness).await.unwrap();
    let fresh = approve_session(&mut new_device, &mut new_client, "after-restart")
        .await
        .unwrap();
    assert_ne!(fresh, old_session);
    new_client.send(Message::Close(None)).await.unwrap();
}
