import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from tools.validate import ROOT, validate


class Foundation(unittest.TestCase):
    def test_cli_redacts_invalid_input(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "SYNTHETIC_MARKER.toml"
            path.write_text("schema_version=1\nSYNTHETIC_MARKER=1")
            result = subprocess.run(
                [sys.executable, "tools/validate.py", path], cwd=ROOT,
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 1)
            self.assertEqual(result.stdout, "")
            self.assertEqual(result.stderr.strip(), "configuration rejected")

    def test_sample(self):
        sample = (ROOT / "tests/fixtures/example.toml").read_text()
        self.assertEqual(validate(sample), {"schema_version": 1, "port": 49157})

    def test_defaults_and_bounds(self):
        base = "schema_version=1\n"
        self.assertEqual(validate(base)["port"], 49157)
        for port in (1, 49158, 65535):
            self.assertEqual(validate(base + f"port={port}")["port"], port)

    def test_reject(self):
        bad = ["", "schema_version=2", "schema_version=true", "port=1"]
        bad.extend("schema_version=1\n" + line for line in (
            "port=-1", "port=0", "port=65536", "port=true", "port=1.0",
            'port="1"', "port=1\nport=2", "unknown=1", "[nested]", "port="))
        for case in bad:
            with self.subTest(case=case), self.assertRaises(ValueError):
                validate(case)

    def test_ignore(self):
        for path in ("private/id", "config/server.json", "secrets/token",
                     "runtime/fifo", "server.toml", "client.key", "ca.pem",
                     "logs/a", ".env", "dist/x.zip", "target/debug/test",
                     "nested/test.mp4", "frame.png", "stream.h264", "crash.dmp"):
            with self.subTest(path=path):
                self.assertEqual(subprocess.run(
                    ["git", "check-ignore", "--no-index", "-q", path], cwd=ROOT
                ).returncode, 0)

    def test_public(self):
        for path in ("Cargo.lock", "Cargo.toml", "tests/fixtures/example.toml"):
            self.assertEqual(subprocess.run(
                ["git", "check-ignore", "--no-index", "-q", path], cwd=ROOT
            ).returncode, 1)
