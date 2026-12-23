"""P1-E1 slow local-only proof that real server deadlines expire.

This test waits for the actual 45-second pending approval deadline and the
actual 120-second session deadline in the running NAS. It therefore takes
about three minutes. It uses synthetic identities and loopback only.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "sdk" / "python"))

from afds_sdk import (  # noqa: E402
    ConnectionClosed,
    NasClient,
    PendingSession,
    ServerError,
    SessionExpired,
    TransportError,
)
from afds_sdk._ws import TLSWebSocket  # noqa: E402


def encode(message: dict) -> str:
    return json.dumps(message, separators=(",", ":"))


def receive_device(device: TLSWebSocket, timeout: float) -> dict:
    return json.loads(device.recv_text(timeout))


def connect_device(port: int, pki: Path) -> TLSWebSocket:
    device = TLSWebSocket.connect(
        host="127.0.0.1",
        port=port,
        path="/v1/control",
        cafile=str(pki / "server-ca.pem"),
        certfile=str(pki / "device-primary.crt"),
        keyfile=str(pki / "device-primary.key"),
        server_hostname="localhost",
        timeout=5.0,
    )
    device.send_text(encode({"v": 1, "type": "hello"}))
    welcome = receive_device(device, 5.0)
    assert welcome.get("type") == "welcome" and welcome.get("role") == "device", welcome
    device.send_text(
        encode(
            {
                "v": 1,
                "type": "device.ready",
                "capabilities": ["synthetic.relay"],
            }
        )
    )
    return device


def connect_client(port: int, pki: Path) -> NasClient:
    return NasClient(
        "127.0.0.1",
        port,
        cafile=pki / "server-ca.pem",
        certfile=pki / "client-primary.crt",
        keyfile=pki / "client-primary.key",
        server_hostname="localhost",
        timeout=5.0,
    ).connect()


def wait_device_ready(client: NasClient) -> None:
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        if any(
            d.device_id == "device-sim-01"
            and d.online
            and "synthetic.relay" in d.capabilities
            for d in client.device_status()
        ):
            return
        time.sleep(0.02)
    raise TimeoutError("device not ready")


def pending_request(client: NasClient, device: TLSWebSocket) -> PendingSession:
    pending = client.request_session("device-sim-01", timeout=5.0)
    requested = receive_device(device, 5.0)
    assert requested.get("type") == "session.requested", requested
    assert requested.get("authorization_id") == pending.authorization_id
    return pending


def run(port: int, pki: Path) -> dict:
    client = connect_client(port, pki)
    device = connect_device(port, pki)
    try:
        wait_device_ready(client)
        expired_operations = 0
        expired_authorization_accepted = 0
        expired_session_media_accepted = 0
        expired_session_media_timeouts = 0
        expired_session_media_other_errors = 0

        # 45 s pending deadline.
        pending = pending_request(client, device)
        started = time.monotonic()
        try:
            pending.wait(timeout=55.0)
        except SessionExpired:
            pending_elapsed = time.monotonic() - started
            expired_operations += 1
        else:
            raise AssertionError("unapproved pending request did not expire")
        if not 44.0 <= pending_elapsed <= 50.0:
            raise AssertionError(f"pending expiry timing outside expectation: {pending_elapsed:.2f}s")
        device_expiry = receive_device(device, 5.0)
        assert device_expiry.get("type") == "session.expired", device_expiry
        assert device_expiry.get("authorization_id") == pending.authorization_id

        # A decision after expiry must not approve anything.
        device.send_text(
            encode(
                {
                    "v": 1,
                    "type": "session.decide",
                    "authorization_id": pending.authorization_id,
                    "decision": "approve",
                }
            )
        )
        expired_decision = receive_device(device, 5.0)
        if expired_decision.get("type") != "error" or expired_decision.get("code") != "unknown_authorization":
            expired_authorization_accepted += 1
            raise AssertionError("expired authorization was accepted")
        expired_operations += 1
        if [d.device_id for d in client.device_status()] != [
            "device-sim-01",
            "device-sim-02",
        ]:
            raise AssertionError("client did not stay connected after pending expiry")

        # 120 s approved-session deadline.
        pending = pending_request(client, device)
        device.send_text(
            encode(
                {
                    "v": 1,
                    "type": "session.decide",
                    "authorization_id": pending.authorization_id,
                    "decision": "approve",
                }
            )
        )
        session = pending.wait(timeout=10.0)
        approved_for_device = receive_device(device, 5.0)
        assert approved_for_device.get("type") == "session.approved", approved_for_device
        started = time.monotonic()
        stopped = client.next_event(timeout=130.0)
        session_elapsed = time.monotonic() - started
        if not (
            stopped.get("type") == "session.stopped"
            and stopped.get("session_id") == session.session_id
            and stopped.get("reason") == "expired"
        ):
            raise AssertionError(f"unexpected session expiry event: {stopped}")
        if not 119.0 <= session_elapsed <= 125.0:
            raise AssertionError(f"session expiry timing outside expectation: {session_elapsed:.2f}s")
        device_stopped = receive_device(device, 5.0)
        assert device_stopped.get("type") == "session.stopped", device_stopped
        assert device_stopped.get("reason") == "expired", device_stopped
        expired_operations += 1

        # Old session id after expiry: media rejected, stop and decide rejected.
        explicitly_closed_media = 0
        # A broken media route must fail this test. Only a successful upgrade
        # followed by an explicit server close counts as rejection evidence.
        media = client.open_media(session)
        try:
            try:
                media.recv(timeout=1.0)
            except ConnectionClosed:
                explicitly_closed_media += 1
            except TimeoutError:
                expired_session_media_timeouts += 1
            except (TransportError, ProtocolError):
                expired_session_media_other_errors += 1
            else:
                expired_session_media_accepted += 1
        finally:
            media.close()
        if (
            explicitly_closed_media != 1
            or expired_session_media_timeouts
            or expired_session_media_other_errors
            or expired_session_media_accepted
        ):
            raise AssertionError("expired session media was not explicitly rejected")

        device.send_text(
            encode(
                {
                    "v": 1,
                    "type": "session.stop",
                    "session_id": session.session_id,
                }
            )
        )
        stop_after_expiry = receive_device(device, 5.0)
        if stop_after_expiry.get("type") != "error" or stop_after_expiry.get("code") != "unknown_session":
            raise AssertionError("expired session stop unexpectedly succeeded")
        device.send_text(
            encode(
                {
                    "v": 1,
                    "type": "session.decide",
                    "authorization_id": pending.authorization_id,
                    "decision": "approve",
                }
            )
        )
        decide_after_session_expiry = receive_device(device, 5.0)
        if (
            decide_after_session_expiry.get("type") != "error"
            or decide_after_session_expiry.get("code") != "unknown_authorization"
        ):
            expired_authorization_accepted += 1
            raise AssertionError("replayed approval after session expiry was accepted")
        expired_operations += 2
        if len(client.device_status()) != 2:
            raise AssertionError("client did not stay connected after session expiry")
        return {
            "pending_expiry_seconds": round(pending_elapsed, 3),
            "session_expiry_seconds": round(session_elapsed, 3),
            "expired_operations_checked": expired_operations,
            "expired_authorization_accepted": expired_authorization_accepted,
            "expired_session_media_accepted": expired_session_media_accepted,
            "expired_session_media_explicitly_closed": explicitly_closed_media,
            "expired_session_media_timeouts": expired_session_media_timeouts,
            "expired_session_media_other_errors": expired_session_media_other_errors,
            "observed_expired_authorization_effects": (
                expired_authorization_accepted + expired_session_media_accepted
            ),
        }
    finally:
        client.close()
        device.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=49157)
    parser.add_argument("--pki", type=Path, required=True)
    args = parser.parse_args()
    try:
        result = run(args.port, args.pki)
    except Exception as error:
        print(f"E1 EXPIRY FAILED: {type(error).__name__}: {error}", file=sys.stderr)
        raise SystemExit(1) from error
    print("E1 REAL DEADLINE EXPIRY PASS")
    print(json.dumps(result, indent=2, sort_keys=True))
