"""AFDS Windows build, static verification and reproducible ZIP."""
from pathlib import Path
import hashlib
import os
import sys
import zipfile
from verify import ROOT, TARGET, NDK, run, require

MODULE = ROOT / "android-module"
FILES = ("LICENSE", "module.prop", "customize.sh", "service.sh", "action.sh", "uninstall.sh",
         "webroot/index.html", "webroot/app.js", "webroot/pad.js", "webroot/style.css")
VERSION = next(
    line.removeprefix("version=")
    for line in (MODULE / "module.prop").read_text(encoding="utf-8").splitlines()
    if line.startswith("version=")
)
OUT = ROOT / f"dist/AFDS-{VERSION}-arm64.zip"


def archive(binary):
    OUT.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(OUT, "w") as z:
        for name in (*FILES, "bin/afds-agent"):
            item = zipfile.ZipInfo(name)
            item.create_system = 3
            item.external_attr = (0o100700 if name.endswith(".sh") or name.startswith("bin/") else 0o100644) << 16
            data = binary.read_bytes() if name.startswith("bin/") else ((ROOT / name) if name == "LICENSE" else (MODULE/name)).read_bytes()
            if not name.startswith("bin/"):
                require(b"\r" not in data and data.endswith(b"\n"), "invalid line endings")
            z.writestr(item, data, compress_type=zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(OUT) as z:
        require(z.testzip() is None and z.namelist() == [*FILES,"bin/afds-agent"], "ZIP invalid")
        require(b"name=Autopilot Flight Director System\n" in z.read("module.prop"), "name")
        require(z.read("bin/afds-agent") == binary.read_bytes(), "binary mismatch")
    return hashlib.sha256(OUT.read_bytes()).hexdigest()


def main():
    tools = Path(os.environ["ANDROID_HOME"]) / "ndk" / NDK / "toolchains/llvm/prebuilt/windows-x86_64/bin"
    env = dict(os.environ, CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=str(tools/"aarch64-linux-android28-clang.cmd"),
               CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="rust-lld",
               CC_aarch64_linux_android=str(tools/"aarch64-linux-android28-clang.cmd"),
               AR_aarch64_linux_android=str(tools/"llvm-ar.exe"))
    run("cargo", "clippy", "--frozen", "--target", TARGET, "-p", "afds-agent",
        "--features", "network", "--", "-Dwarnings", env=env)
    # Android includes the outbound-only TLS/WSS link. The x86_64-musl P1-A/B/C
    # simulator intentionally stays without network dependencies and features.
    run("cargo", "build", "--target-dir", "target", "--release", "--target", TARGET,
        "-p", "afds-agent", "--features", "network", "--frozen", env=env)
    run("cargo", "build", "--target-dir", "target", "--release", "--target", "x86_64-unknown-linux-musl",
        "-p", "afds-agent", "--frozen", env=env)
    binary = ROOT / "target" / TARGET / "release/afds-agent"
    elf = run(tools/"llvm-readelf.exe", "-hld", "--dyn-syms", binary, capture=True)
    for key in ("AArch64", "/system/bin/linker64", "flock@", "listen@", "connect@", "recv@", "send@"):
        require(key in elf, key)
    require(b"AFDS_TEST_ROOT" not in binary.read_bytes(), "test override in Android")
    for key in ("mkfifo@", "prctl@"):
        require(key in elf, key)
    run("node", "tests/webui.cjs")
    run("node", "tests/pad.cjs")
    run("node", "tests/networkui.cjs")
    run("wsl.exe", "-d", "Ubuntu", "-u", "root", "--exec", "python3", "-I", "tests/control.py")
    run("wsl.exe", "-d", "Ubuntu", "-u", "root", "--exec", "python3", "-I", "tests/lifecycle.py")
    digest = archive(binary)
    require(archive(binary) == digest, "ZIP not reproducible")
    print("ZIP", OUT.stat().st_size, digest)


if __name__ == "__main__":
    main()
