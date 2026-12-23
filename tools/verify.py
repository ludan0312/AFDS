"""Run from Windows with the approved toolchain. No device or remote required."""
import hashlib
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGET = "aarch64-linux-android"
NDK = "27.2.12479018"


def run(*args, capture=False, env=None):
    return subprocess.run(args, cwd=ROOT, env=env, check=True, text=True,
                          stdout=subprocess.PIPE if capture else None).stdout


def require(condition, message):
    if not condition:
        sys.exit(message)


def main():
    require(run("rustc", "-V", capture=True).startswith("rustc 1.97.1 "), "Rust 1.97.1 required")
    run("cargo", "fmt", "--all", "--check")
    run("cargo", "clippy", "--workspace", "--all-targets", "--frozen", "--", "-Dwarnings")
    run("cargo", "test", "--workspace", "--frozen")
    run(sys.executable, "-m", "unittest", "discover", "-s", "tests", "-v")
    run(sys.executable, "tools/validate.py", "tests/fixtures/example.toml")
    run("cargo", "run", "--frozen", "-p", "afds-probe")
    ndk = Path(os.environ["ANDROID_HOME"]) / "ndk" / NDK
    tools = ndk / "toolchains/llvm/prebuilt/windows-x86_64/bin"
    linker = tools / "aarch64-linux-android28-clang.cmd"
    require(linker.is_file(), "NDK r27c linker missing")
    env = dict(os.environ, CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=str(linker))
    run("cargo", "build", "--release", "--target", TARGET, "--target-dir", "target",
        "--frozen", "-p", "afds-probe", env=env)
    elf = ROOT / "target" / TARGET / "release/afds-probe"
    info = run(tools / "llvm-readelf.exe", "-hld", elf, capture=True)
    for token in ("ELF64", "AArch64", "DYN", "/system/bin/linker64", "[libc.so]"):
        require(token in info, "missing ELF marker " + token)
    require("RPATH" not in info and "RUNPATH" not in info, "unexpected library path")
    for line in info.splitlines():
        if any(key in line for key in ("NEEDED", "interpreter", "Machine:", "Type:", "Class:")):
            print(line.strip())
    print(elf.stat().st_size, hashlib.sha256(elf.read_bytes()).hexdigest())


if __name__ == "__main__":
    main()
