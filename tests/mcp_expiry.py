"""Linux loopback, synthetic PKI, actual NAS deadline, no Android or owner data."""
import base64
import json
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sdk/python"))
from afds_sdk._ws import TLSWebSocket
from afds_sdk.mcp import McpServer, NasClient


def exercise(port, root):
    def channel(path):
        return TLSWebSocket.connect(
            host="127.0.0.1", port=port, path=path, server_hostname="localhost",
            cafile=str(root / "server-ca.pem"), certfile=str(root / "device-primary.crt"),
            keyfile=str(root / "device-primary.key"), timeout=5)

    control = channel("/v1/control")
    control.send_text(json.dumps({"v": 1, "type": "hello"}))
    assert json.loads(control.recv_text(5))["role"] == "device"
    control.send_text(json.dumps({"v": 1, "type": "device.ready", "capabilities": ["capture.snapshot", "ui.action"]}))
    sessions = []

    def phone():
        for i in range(4):
            req = json.loads(control.recv_text(10))
            assert req["type"] == "session.requested"
            control.send_text(json.dumps({"v": 1, "type": "session.decide", "decision": "approve",
                                          "authorization_id": req["authorization_id"]}))
            sid = json.loads(control.recv_text(5))["session"]["session_id"]
            sessions.append(sid)
            media = channel("/v1/media?session=" + sid)
            if i == 0:
                assert json.loads(control.recv_text(130))["reason"] == "expired"
            else:
                command = json.loads(media.recv_binary(5))
                assert command["op"] == "snapshot"
                png = b"\x89PNG\r\n\x1a\nsynthetic"
                media.send_binary(json.dumps({"id": command["id"], "ok": True, "type": "snapshot",
                    "total_bytes": len(png), "data": base64.b64encode(png).decode(), "chunk": 0, "chunks": 1}).encode())
                if i < 3:
                    media.abort()
                    assert json.loads(control.recv_text(10))["reason"] == "device_disconnected"
                    continue
                assert json.loads(control.recv_text(10))["reason"] == "stop_requested"
            media.abort()  # NAS already expired/stopped the channel
        sessions.append("done")

    thread = threading.Thread(target=phone, daemon=True)
    thread.start()
    server = McpServer(lambda: NasClient("127.0.0.1", port, server_hostname="localhost",
        cafile=root / "server-ca.pem", certfile=root / "client-primary.crt",
        keyfile=root / "client-primary.key", expected_identity="client-sim-01"))
    start = server.call_tool("afds_real_session_start", {"device_id": "device-sim-01",
                                                        "scopes": ["capture.snapshot", "ui.action"]})
    assert not start["isError"], start
    time.sleep(121)
    for i in range(3):
        request = ("afds_act", {"action": "tap", "x": 1, "y": 1}) if i == 0 else ("afds_snapshot", {})
        result = server.call_tool(*request)
        assert not result["isError"], result
        meta = json.loads(result["content"][0]["text"])
        assert meta["type"] == "reassess" and meta["previous_result"] == "not_sent"
        assert result["content"][1]["type"] == "image"
        time.sleep(0.5)
    assert not server.call_tool("afds_real_session_end", {})["isError"]
    thread.join(10)
    assert len(sessions) == 5 and len(set(sessions[:-1])) == 4 and sessions[-1] == "done"
    control.close()
    print("PASS expired, fresh independent grant, snapshot only, explicit end")


def main(bin_dir):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        subprocess.run([bin_dir / "afds-synthetic-pki", root], check=True)
        for name in ("logs", "run"):
            (root / name).mkdir(mode=0o700)
        config = root / "nas.json"
        config.write_text(json.dumps({"schema_version": 1, "listen": f"127.0.0.1:{port}",
            "server_certificate": root / "server.crt", "server_private_key": root / "server.key",
            "client_trust_anchors": root / "client-ca.pem", "identity_policy": root / "policy.json",
            "log_directory": root / "logs"}, default=str))
        with subprocess.Popen([bin_dir / "afds-nas", "serve", "--config", config,
                               "--runtime-dir", root / "run"]) as proc:
            try:
                time.sleep(0.5)
                exercise(port, root)
            finally:
                proc.terminate()


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
