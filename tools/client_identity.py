"""Offline client enrollment. No CA private key, policy edits or network access."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import ssl
import subprocess
import sys

REPO = Path(__file__).resolve().parents[1]
CLIENTS = ("admin-dsh", "admin-codex", "admin-local", "admin-dsh-server")


def openssl(*args):
    binary = shutil.which("openssl")
    if not binary and os.name == "nt":
        binary = Path(os.environ["ProgramFiles"]) / "Git/usr/bin/openssl.exe"
    if not binary:
        raise ValueError("OpenSSL required")
    subprocess.run([binary, *args], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                   stderr=subprocess.DEVNULL, check=True)


def profile(root, identity):
    root = root.resolve()
    if root.is_relative_to(REPO) or identity not in CLIENTS:
        raise ValueError("private profile outside checkout required")
    folder = root / identity
    if folder.is_symlink() or folder.resolve().parent != root:
        raise ValueError("invalid profile")
    return folder


def request(root, identity):
    folder = profile(root, identity)
    folder.mkdir(mode=0o700, parents=True, exist_ok=False)
    openssl("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-subj", "/CN=" + identity, "-keyout", folder / "client.key",
            "-out", folder / "client.csr")


def finish(root, identity, trust, template):
    folder = profile(root, identity)
    cert, key = folder / "client.crt", folder / "client.key"
    if cert.is_symlink() or key.is_symlink():
        raise ValueError("unexpected link")
    openssl("verify", "-purpose", "sslclient", "-CAfile", trust, cert)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.load_cert_chain(cert, key, password=b"")
    leaf = ssl.PEM_cert_to_DER_cert(cert.read_text(encoding="ascii"))
    entry = {"id": identity, "role": "client", "certificates_sha256": [hashlib.sha256(leaf).hexdigest()]}
    source = json.loads(template.read_text(encoding="utf-8"))
    config = {k: source[k] for k in ("host", "port", "cafile", "server_hostname", "timeout") if k in source}
    if not {"host", "port", "cafile"} <= config.keys():
        raise ValueError("incomplete template")
    config.update(expected_identity=identity, certfile=str(cert), keyfile=str(key))
    for name, data in (("mcp.json", config), ("policy-entry.json", entry)):
        with (folder / name).open("x", encoding="utf-8") as stream:
            json.dump(data, stream, indent=2)


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("request", "finish"))
    parser.add_argument("identity", choices=CLIENTS)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--client-ca", type=Path)
    parser.add_argument("--template", type=Path)
    args = parser.parse_args()
    try:
        if args.operation == "request":
            request(args.root, args.identity)
        elif args.client_ca and args.template:
            finish(args.root, args.identity, args.client_ca, args.template)
        else:
            parser.error("finish requires --client-ca and --template")
    except (OSError, ValueError, subprocess.SubprocessError):
        sys.exit("Enrollment failed. Check OpenSSL, profile, key pair, issuer and template. No overwrite.")
