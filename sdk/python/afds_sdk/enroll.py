"""First enrollment and mTLS renewal. All private files stay in the selected profile."""
import argparse
import base64
import getpass
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import ssl
import struct
import subprocess
import sys
import tempfile
import time


def save(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        f.write(data if isinstance(data, bytes) else json.dumps(data, indent=2).encode())
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, path)


def read(path):
    return json.loads(path.read_bytes())


def context(profile, auth=False):
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    tls.minimum_version = tls.maximum_version = ssl.TLSVersion.TLSv1_3
    tls.load_verify_locations(cafile=str(profile / "server-ca.pem"))
    if auth:
        tls.load_cert_chain(profile / "client.pem", profile / "client.key", password=b"")
    return tls


def exchange(profile, meta, renew):
    body = {"op": "renew" if renew else "request", "id": meta["id"]}
    if not renew:
        body.update(token=meta["token"], csr=meta["csr"])
    data = json.dumps(body).encode()
    tls = context(profile, renew)
    with socket.create_connection((meta["host"], meta["enroll_port"]), timeout=8) as tcp:
        with tls.wrap_socket(tcp, server_hostname=meta["server_name"]) as sock:
            sock.sendall(struct.pack(">I", len(data)) + data)
            with sock.makefile("rb") as stream:
                header = stream.read(4)
                if len(header) != 4:
                    raise OSError("truncated")
                size, = struct.unpack(">I", header)
                if not 0 < size <= 16384:
                    raise ValueError("size")
                return json.loads(stream.read(size))


def prepare(profile, identity, bundle):
    meta = json.loads(base64.b64decode(bundle.strip(), validate=True))
    if meta["v"] != 1 or meta["identity"] != identity or meta["role"] != "client":
        raise ValueError("wrong invitation")
    if (Path(__file__).resolve().parents[3] / "Cargo.toml").exists() and profile.is_relative_to(
            Path(__file__).resolve().parents[3]):
        raise ValueError("use a private profile outside the repository")
    profile.mkdir(mode=0o700, parents=True, exist_ok=False)
    save(profile / "server-ca.pem", meta.pop("ca").encode("ascii"))
    binary = shutil.which("openssl")
    if not binary and os.name == "nt":
        binary = Path(os.environ["ProgramFiles"]) / "Git/usr/bin/openssl.exe"
    if not binary:
        raise OSError("OpenSSL required")
    csr = subprocess.check_output([binary, "req", "-new", "-newkey", "ec", "-pkeyopt",
        "ec_paramgen_curve:P-256", "-nodes", "-subj", "/CN=AFDS", "-keyout", profile / "client.key"],
        stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # Normalize PEM line endings before computing the operator comparison value.
    meta["csr"] = csr.decode("ascii").replace("\r\n", "\n")
    save(profile / "pending.json", meta)


def install(profile, meta, response):
    if response.get("state") != "issued" or response["identity"] != meta["identity"] or response["role"] != "client":
        raise ValueError("identity")
    chain = response["chain"]
    leaf = chain.split("-----END CERTIFICATE-----", 1)[0] + "-----END CERTIFICATE-----"
    if hashlib.sha256(ssl.PEM_cert_to_DER_cert(leaf)).hexdigest() != response["pin"]:
        raise ValueError("fingerprint")
    with tempfile.NamedTemporaryFile(dir=profile, delete=False) as f:
        f.write(chain.encode("ascii"))
    try:
        context(profile).load_cert_chain(f.name, profile / "client.key", password=b"")
        os.replace(f.name, profile / "client.pem")
    finally:
        Path(f.name).unlink(missing_ok=True)
    config = {key: meta[key] for key in ("host", "port", "id", "identity", "server_name", "enroll_port")}
    config.update(cafile=str(profile / "server-ca.pem"), certfile=str(profile / "client.pem"),
                  keyfile=str(profile / "client.key"), expected_identity=meta["identity"],
                  server_hostname=meta["server_name"], expires=response["expires"],
                  pin=response["pin"], checked=int(time.time()), managed=True)
    save(profile / "mcp.json", config)
    (profile / "pending.json").unlink(missing_ok=True)


def poll(profile, attempts=120):
    meta = read(profile / "pending.json")
    print("CSR SHA-256", hashlib.sha256(meta["csr"].encode()).hexdigest(), flush=True)
    for i in range(attempts):
        if i:
            time.sleep(5)
        try:
            response = exchange(profile, meta, False)
        except ssl.SSLError:
            raise
        except OSError:
            continue
        if response["state"] == "pending":
            continue
        if response["state"] == "issued":
            install(profile, meta, response)
        return response["state"]
    return "pending"


def renew(profile):
    meta = read(profile / "mcp.json")
    result = exchange(profile, meta, True)
    if result["state"] != "issued":
        raise ValueError("renewal denied")
    if result["pin"] != meta["pin"]:
        install(profile, meta, result)
    else:
        meta["checked"] = int(time.time())
        save(profile / "mcp.json", meta)
    return result["expires"]


def refresh_if_due(path):
    path = Path(path).resolve()
    meta = read(path)
    if meta.get("managed") and (meta["expires"] <= time.time() + 30 * 86400
                                or time.time() - meta.get("checked", 0) >= 21600):
        try:
            renew(path.parent)
        except OSError:
            # An issuer outage must not invalidate an unexpired working credential.
            if meta["expires"] <= time.time():
                raise
        return read(path)
    return meta


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["enroll", "resume", "renew", "status"])
    parser.add_argument("--profile", type=Path, required=True)
    parser.add_argument("--identity")
    args = parser.parse_args()
    profile = args.profile.resolve()
    os.umask(0o077)
    try:
        if args.command == "enroll":
            if not args.identity:
                parser.error("--identity required")
            prepare(profile, args.identity, getpass.getpass("Private pairing bundle: "))
        if args.command in ("enroll", "resume"):
            state = poll(profile)
            print(state)
            return 0 if state == "issued" else 2
        if args.command == "renew":
            renew(profile)
        meta = read(profile / "mcp.json")
        print(json.dumps({k: meta[k] for k in ("identity", "id", "pin", "expires")}))
        return 0
    except (ValueError, OSError, KeyError, TypeError, subprocess.SubprocessError):
        print("AFDS enrollment failed. Check invitation, TLS, profile and issuer.", file=sys.stderr)
        return 1
