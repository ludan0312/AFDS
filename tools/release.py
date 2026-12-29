"""P1-G reproducible signed release bundle for AFDS.

Usage:
  python tools/release.py --init-key   # once; private key stays under LOCALAPPDATA
  python tools/release.py --version 1.0.0 --nas-image afds-nas:1.0.0[\
                           --nas-tar PATH]
  python tools/release.py --verify dist/release/AFDS-1.0.0
"""
from __future__ import annotations
import argparse, gzip, hashlib, io, json, os, re, shutil, subprocess, sys, tarfile, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def run(*args: str) -> str:
    return subprocess.run(args, cwd=ROOT, check=True, text=True, capture_output=True).stdout


def metadata() -> list[dict]:
    data = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked"))
    members = set(data["workspace_members"])
    return [p for p in data["packages"] if p["id"] not in members]


def build_notices(packages: list[dict], out: Path) -> None:
    licenses = out / "licenses"
    licenses.mkdir(parents=True, exist_ok=True)
    lines = ["# Third-Party Notices", "", "Generated from Cargo.lock. Upstream license texts are in `licenses/`.", "", "| Package | Version | License |", "|---|---|---|"]
    copied = 0
    for p in sorted(packages, key=lambda x: (x["name"], x["version"])):
        lines.append(f"| {p['name']} | {p['version']} | {p.get('license') or 'see license files'} |")
        base = Path(p["manifest_path"]).parent
        for file in sorted(base.iterdir()):
            if file.is_file() and ("LICENSE" in file.name or file.name.startswith("COPYING")):
                target = licenses / f"{p['name']}-{p['version']}-{file.name}"
                shutil.copyfile(file, target)
                copied += 1
    (out / "THIRD_PARTY_NOTICES.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print("third_party_packages", len(packages), "license_files", copied)


def sbom(packages: list[dict], version: str) -> dict:
    return {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
            "metadata": {"component": {"type": "application", "name": "AFDS", "version": version,
                                        "licenses": [{"license": {"name": "LicenseRef-MITNC-1.0"}}]}},
            "components": [{"type": "library", "name": p["name"], "version": p["version"],
                            "licenses": [{"license": {"name": p.get("license") or "NOASSERTION"}}]} for p in sorted(packages, key=lambda x: x["name"])]}


def add_bytes(tar: tarfile.TarFile, name: str, data: bytes) -> None:
    info = tarfile.TarInfo(name); info.size = len(data); info.mtime = 0; info.mode = 0o644
    tar.addfile(info, io.BytesIO(data))


def add_tree(tar: tarfile.TarFile, source: Path, dest: str) -> None:
    for path in sorted(source.rglob("*")):
        if path.is_file() and "__pycache__" not in path.parts:
            add_bytes(tar, f"{dest}/{path.relative_to(source).as_posix()}", path.read_bytes())


def key_default() -> Path:
    return Path(os.environ["LOCALAPPDATA"]) / "AFDS" / "release" / "afds-release-ed25519.pem"


def init_key(public_copy: Path) -> None:
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    private = key_default(); private.parent.mkdir(parents=True, exist_ok=True)
    if not private.exists():
        private.write_bytes(Ed25519PrivateKey.generate().private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
        try: os.chmod(private, 0o600)
        except OSError: pass
    key = serialization.load_pem_private_key(private.read_bytes(), password=None)
    pub = key.public_key().public_bytes(serialization.Encoding.PEM, serialization.PublicFormat.SubjectPublicKeyInfo)
    public_copy.parent.mkdir(parents=True, exist_ok=True); public_copy.write_bytes(pub)
    print("release_public_key", public_copy, "private_key_outside_repo", private.exists())


def sign_file(target: Path, private: Path, output: Path) -> None:
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.serialization import load_pem_private_key
    key = load_pem_private_key(private.read_bytes(), password=None)
    output.write_bytes(key.sign(target.read_bytes()))


def make(args: argparse.Namespace) -> int:
    version = args.version
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise SystemExit("release version must be x.y.z")
    module = ROOT / "dist" / (args.module or f"AFDS-{version}-arm64.zip")
    if not module.exists():
        raise SystemExit(f"missing {module}")
    public = ROOT / "keys" / "afds-release-ed25519.pem"
    if not public.exists() or args.init_key:
        init_key(public)
    release = ROOT / "dist" / "release" / f"AFDS-{version}"
    if release.exists(): shutil.rmtree(release)
    (release / "payload").mkdir(parents=True)
    packages = metadata()
    build_notices(packages, release / "payload")
    (release / "payload" / "sbom.cdx.json").write_text(json.dumps(sbom(packages, version), ensure_ascii=False, indent=2), encoding="utf-8")
    for name in ("LICENSE", "README.md", "SECURITY.md", "THIRD_PARTY_NOTICES.md", "CHANGELOG.md"):
        p = ROOT / name
        if p.exists(): shutil.copyfile(p, release / "payload" / name)
    for name in ("docs/enrollment.md", "docs/acceptance/P0-1C.md", "docs/mcp.md", "docs/phone-network.md", "docs/protocol-v1.md", "docs/development.md", "docs/acceptance/P1-F.md", "docs/acceptance/P1-G.md", "docs/images/overview.svg"):
        p = ROOT / name
        if p.exists():
            (release / "payload" / name).parent.mkdir(parents=True, exist_ok=True); shutil.copyfile(p, release / "payload" / name)
    add_tree_doc = release / "payload" / "sdk-python"; add_tree_doc.mkdir()
    for p in (ROOT / "sdk" / "python").rglob("*"):
        if p.is_file() and "__pycache__" not in p.parts:
            rel = p.relative_to(ROOT / "sdk" / "python"); q = add_tree_doc / rel; q.parent.mkdir(parents=True, exist_ok=True); shutil.copyfile(p, q)
    for p in (ROOT / "deploy").glob("*.example.json"):
        shutil.copyfile(p, release / "payload" / p.name)
    if (ROOT / "skills").exists():
        shutil.copytree(ROOT / "skills", release / "payload" / "skills")
    shutil.copyfile(module, release / "payload" / module.name)
    if args.nas_tar:
        src = Path(args.nas_tar)
        if not src.exists(): raise SystemExit(f"missing nas tar {src}")
        shutil.copyfile(src, release / f"AFDS-{version}-nas-image.tar.gz")
    if args.nas_image:
        out = release / f"AFDS-{version}-nas-image.tar.gz"
        if not out.exists():
            saved = subprocess.Popen(["docker", "save", args.nas_image], stdout=subprocess.PIPE)
            assert saved.stdout is not None
            with open(out, "wb") as raw, gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0, compresslevel=6) as gz:
                while True:
                    block = saved.stdout.read(1024 * 1024)
                    if not block:
                        break
                    gz.write(block)
            if saved.wait() != 0:
                raise SystemExit("docker save failed")
    archive = release / f"AFDS-{version}-release.tar.gz"
    with open(archive, "wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w") as tar:
                add_bytes(tar, "manifest.json", json.dumps({"name": "AFDS", "version": version,
                    "license": "LicenseRef-MITNC-1.0", "license_name": "MIT + NO CLAUDE License (MITNC-1.0)",
                    "license_upstream": "https://github.com/the-shop/mitnc",
                    "license_upstream_commit": "5230ebdd3ca877695d18482a0c079fd1074df595",
                    "built_utc": "2026-12-24T00:00:00Z"}, indent=2).encode())
                add_tree(tar, release / "payload", "AFDS")
    sums = []
    for p in sorted(release.iterdir()):
        if p.is_file() and p.name != "SHA256SUMS" and not p.name.endswith(".sig"):
            sums.append(f"{sha256(p)}  {p.name}")
    (release / "SHA256SUMS").write_text("\n".join(sums) + "\n", encoding="utf-8")
    sign_file(release / "SHA256SUMS", key_default(), release / "SHA256SUMS.sig")
    shutil.copyfile(public, release / "afds-release-public.pem")
    print("release_dir", release)
    for line in sums: print(line)
    return 0


def verify(directory: Path) -> int:
    from cryptography.hazmat.primitives import serialization
    public = serialization.load_pem_public_key((directory / "afds-release-public.pem").read_bytes())
    public.verify((directory / "SHA256SUMS.sig").read_bytes(), (directory / "SHA256SUMS").read_bytes())
    for line in (directory / "SHA256SUMS").read_text(encoding="utf-8").splitlines():
        expected, name = line.split("  ", 1)
        if sha256(directory / name) != expected: raise SystemExit(f"checksum mismatch: {name}")
    print("verify PASS", directory)
    return 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--version"); parser.add_argument("--module"); parser.add_argument("--nas-image"); parser.add_argument("--nas-tar"); parser.add_argument("--init-key", action="store_true"); parser.add_argument("--verify", type=Path)
    args = parser.parse_args()
    if args.verify:
        raise SystemExit(verify(args.verify))
    if args.init_key and not args.version:
        init_key(ROOT / "keys" / "afds-release-ed25519.pem")
        raise SystemExit(0)
    raise SystemExit(make(args))
