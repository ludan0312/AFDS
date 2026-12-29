"""Linux isolated end-to-end enrollment, temporary offline CA, no phone or production inputs."""
import base64
import contextlib
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess as sp
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sdk/python"))
from afds_sdk import enroll
from afds_sdk.mcp import client_from_config, McpServer


def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def keys(root):
    def openssl(*args):
        sp.run(["openssl", *args], cwd=root, check=True, stdout=sp.DEVNULL, stderr=sp.DEVNULL)

    for kind in ("client", "server"):
        openssl("req", "-new", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
                "-nodes", "-keyout", kind+"-ca.key", "-out", kind+"-ca.pem", "-days", "730",
                "-subj", "/CN=Test-"+kind, "-addext", "basicConstraints=critical,CA:true")
    for name, ca, ext in (("issuer", "client", "basicConstraints=critical,CA:true,pathlen:0\nkeyUsage=critical,keyCertSign,cRLSign"),
                          ("server", "server", "subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth")):
        openssl("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
                "-nodes", "-keyout", name+".key", "-out", name+".csr", "-subj", "/CN="+name)
        (root/"ext").write_text(ext+"\n")
        openssl("x509", "-req", "-in", name+".csr", "-CA", ca+"-ca.pem", "-CAkey", ca+"-ca.key",
                "-CAcreateserial", "-extfile", "ext", "-days", "365", "-out", name+".pem")
    offline = root / "offline"
    offline.mkdir()
    for key in root.glob("*-ca.key"):
        key.rename(offline/key.name)


def run(root, binaries, stack, docker=None):
    keys(root)
    nas, ca = port(), port()
    assert nas != ca
    for name in ("logs", "run", "module", "afds"):
        (root/name).mkdir(mode=0o700)
    def write(name, data):
        (root/name).write_text(json.dumps(data, default=str))
    write("issuer.json", {"listen":f"127.0.0.1:{ca}", "host":"127.0.0.1", "port":nas,
                          "enroll_port":ca,"server_name":"localhost"})
    write("policy.json", {"schema_version":1,"identities":[{"id":"existing","role":"client",
                                                            "certificates_sha256":["0"*64]}]})
    write("nas.json", {"schema_version":1,"listen":f"127.0.0.1:{nas}",
        "server_certificate":root/"server.pem","server_private_key":root/"server.key",
        "client_trust_anchors":root/"client-ca.pem","identity_policy":root/"policy.json",
        "log_directory":root/"logs"})
    # Run the relay, issuer and its CLI as the unprivileged image UID.
    # Only simulated Android requires root ownership checks.
    service_user = dict(user=65532, group=65532, extra_groups=[])
    root.chmod(0o711)
    (root/"registry").mkdir(mode=0o700)
    (root/"bin").mkdir(mode=0o755)
    (root/"bin").chmod(0o755)
    for name in ("afds-agent","afds-enroll","afds-nas"):
        shutil.copyfile(binaries/name,root/"bin"/name)
        (root/"bin"/name).chmod(0o755)
    binaries=root/"bin"
    for name in ("logs","run","registry","server.pem","server.key","issuer.key","issuer.pem",
                 "server-ca.pem","client-ca.pem","policy.json","nas.json","issuer.json"):
        os.chown(root/name,65532,65532)
    env = dict(os.environ, AFDS_TEST_ROOT=str(root), AFDS_PKI_DIR=str(root),
               AFDS_REGISTRY=str(root/"registry/registry.json"))
    if docker:
        docker.deploy(root, nas, ca)
    def cli(*args, data=None, agent=False, success=True):
        if docker and not agent:
            return docker.admin(args, success)
        result = sp.run([binaries/("afds-agent" if agent else "afds-enroll"), *args],
                        env=env, input=data, text=True, capture_output=True, timeout=20,
                        **({} if agent else service_user))
        assert (result.returncode == 0) == success, (args[0], args[1:2], result.returncode)
        return result.stdout.strip()
    def phone(cmd, data=None, success=True):
        out = cli("cert-"+cmd, agent=True, data=data, success=success)
        return json.loads(out) if success else None
    def start(name, *args):
        if docker and name != "afds-agent":
            return
        proc = sp.Popen([binaries/name, *args], env=env, stdout=sp.DEVNULL,
                        **({} if name=="afds-agent" else service_user))
        def shutdown():
            proc.terminate()
            proc.wait(5)
        stack.callback(shutdown)
        time.sleep(0.35)
        assert proc.poll() is None, name
    def pair(role, name):
        bundle = cli("pair", "create", "--role",role,"--identity",name)
        return bundle, json.loads(base64.b64decode(bundle))["id"]

    cli("init")
    start("afds-enroll","serve")
    start("afds-nas","serve","--config",root/"nas.json","--runtime-dir",root/"run")
    cli("pair","create","--role","client","--identity","existing",success=False)
    expired, old = pair("client", "expired-test")
    ledger = docker.read() if docker else enroll.read(root/"registry/registry.json")
    ledger["entries"][0]["until"]=0
    if docker:
        docker.write(ledger)
    else:
        enroll.save(root/"registry/registry.json",ledger)
        os.chown(root/"registry/registry.json",65532,65532)
    enroll.prepare(root/"expired-test","expired-test",expired)
    assert enroll.poll(root/"expired-test",1)=="expired"
    cli("cert","approve",old,success=False)
    bundle, device_id = pair("device", "phone-test")
    phone("request",expired,False)
    phone("request", bundle)
    assert phone("cancel")["state"] == "cancelled"
    assert phone("status")["state"] == "empty"
    prepared = phone("request", bundle)
    reply=phone("poll")
    assert reply["state"] == "pending", reply["state"]
    assert json.loads(cli("cert","pending"))["csr_sha256"] == prepared["csr_sha256"]
    cli("cert","approve",device_id)
    first = phone("poll")
    assert first["state"] == "installed"
    phone("request",bundle,False)
    phone("cancel",success=False)
    assert phone("status")["pin"]==first["pin"]
    for file in (root/"afds/network").iterdir():
        assert file.stat().st_mode & 0o777 == 0o600 and file.stat().st_uid == 0
    print("device CSR, approval, protected storage PASS", flush=True)
    for identity in ("reject-test", "admin-dsh", "admin-codex"):
        path = root/identity
        invite, rid = pair("client",identity)
        enroll.prepare(path,identity,invite)
        pending = enroll.read(path/"pending.json")
        assert enroll.exchange(path,dict(pending,csr="invalid"),False)["state"]=="denied"
        assert enroll.exchange(path,dict(pending,token="bad"),False)["state"]=="denied"
        assert enroll.poll(path,1) == "pending"
        replay = root/(identity+"-copy")
        enroll.prepare(replay,identity,invite)
        assert enroll.poll(replay,1) == "denied"
        if identity=="reject-test":
            cli("cert","reject",rid)
            assert enroll.poll(path,1)=="rejected"
            cli("cert","approve",rid,success=False)
            continue
        cli("cert","approve",rid)
        assert enroll.poll(path,1)=="issued"
        assert enroll.poll(replay,1)=="denied"
        assert not (path/"pending.json").exists()
    print("AI issuance, rejection, identity conflict, invitation rebind rejection PASS", flush=True)
    # Simulate the renewal window by moving only temporary ledger/client
    # timestamps. Actual leaf chains and mTLS remain checked against wall time.
    ledger = docker.read() if docker else enroll.read(root/"registry/registry.json")
    due = int(time.time())+86400
    for row in ledger["entries"]:
        if row["identity"] in ("phone-test","admin-dsh"):
            row["expires"]=due
    if docker:
        docker.write(ledger)
    else:
        enroll.save(root/"registry/registry.json",ledger)
        os.chown(root/"registry/registry.json",65532,65532)
    dshfile=root/"admin-dsh/mcp.json"
    before=enroll.read(dshfile)
    enroll.save(dshfile,dict(before,expires=due))
    codex=enroll.read(root/"admin-codex/mcp.json")
    assert enroll.exchange(root/"admin-codex",dict(codex,id=before["id"]),True)["state"]=="denied"
    time.sleep(1.3)
    if docker:
        docker.restart()
    start("afds-agent","serve")
    def client(identity):
        return client_from_config(root/identity/"mcp.json")
    def wait_until(test):
        for _ in range(60):
            if test():
                return
            time.sleep(0.1)
        raise AssertionError("condition timed out")
    # Wait for newly published pins before the first relay connection.
    dsh=client("admin-dsh")
    assert enroll.read(dshfile)["pin"]!=before["pin"]
    wait_until(lambda:phone("status")["pin"]!=first["pin"])
    time.sleep(1.3)
    print("automatic renewal, cross-identity rejection and expired invite PASS",flush=True)
    with dsh:
        wait_until(lambda:any(d.online and d.device_id=="phone-test" for d in dsh.device_status()))
        if docker:
            session=dsh.request_session("phone-test").wait(timeout=8)
            with dsh.open_media(session) as media:
                time.sleep(1)
                frame=os.urandom(8192)
                media.send(frame)
                assert media.recv(5)==frame
                dsh.stop_session(session)
            print("bound synthetic media 8192-byte echo PASS",flush=True)
        server = McpServer(lambda:client("admin-codex"))
        result = server.call_tool("afds_real_session_start",{"device_id":"phone-test"})
        assert not result["isError"], result
        if docker:
            from afds_sdk.errors import ServerError
            try:
                dsh.request_real_session("phone-test")
            except ServerError as failure:
                assert failure.code=="device_busy"
            else:
                raise AssertionError("concurrent session admitted")
            print("single-device exclusion PASS",flush=True)
        # No screen or input command is sent to the simulator.
        assert not server.call_tool("afds_real_session_end",{})["isError"]
        print("simulated boot, concurrent mTLS identities and automatic grant PASS",flush=True)
        meta = enroll.read(root/"admin-codex/mcp.json")
        cli("cert","renew",meta["id"])
        enroll.renew(root/"admin-codex")
        assert enroll.read(root/"admin-codex/mcp.json")["pin"]!=meta["pin"]
        assert phone("renew")["pin"] != first["pin"]
        time.sleep(1.3)
        with client("admin-codex") as new:
            assert new.device_status()
            cli("cert","revoke",meta["id"])
            time.sleep(1.3)
            try:
                new.device_status()
            except Exception:
                pass
            else:
                raise AssertionError("revocation did not disconnect")
        try:
            enroll.renew(root/"admin-codex")
        except ValueError:
            pass
        else:
            raise AssertionError("revoked identity renewed")
        assert any(d.online for d in dsh.device_status())
        cli("cert","revoke",device_id)
        wait_until(lambda:not any(d.online for d in dsh.device_status()))
        assert phone("renew")["state"]=="denied"
        print("renewal, live isolated revocation and denied reissue PASS",flush=True)


if __name__ == "__main__":
    assert os.getuid()==0 and sys.flags.isolated
    os.umask(0o077)
    with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as stack:
        run(Path(tmp), Path(sys.argv[1]).resolve(), stack)
