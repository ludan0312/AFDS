"""Only ephemeral, synthetic enrollment. Requires OpenSSL CLI."""
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import client_identity as enroll


class Enrollment(unittest.TestCase):
    def test_four_independent_clients(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            ca = root / "ca.pem"
            key = root / "ca.key"
            enroll.openssl("req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
                           "-nodes", "-subj", "/CN=test-only", "-keyout", key, "-out", ca,
                           "-addext", "basicConstraints=critical,CA:TRUE")
            pins = set()
            paths = set()
            template = enroll.REPO / "deploy/mcp-config.example.json"
            for identity in enroll.CLIENTS:
                enroll.request(root, identity)
                with self.assertRaises(FileExistsError):
                    enroll.request(root, identity)
                folder = root / identity
                enroll.openssl("x509", "-req", "-in", folder / "client.csr", "-CA", ca, "-CAkey", key,
                               "-CAcreateserial", "-out", folder / "client.crt")
                enroll.finish(root, identity, ca, template)
                config = json.loads((folder / "mcp.json").read_text())
                entry = json.loads((folder / "policy-entry.json").read_text())
                self.assertEqual(config["expected_identity"], identity)
                self.assertEqual(entry["id"], identity)
                paths.add(config["keyfile"])
                pins.update(entry["certificates_sha256"])
            self.assertEqual((len(pins), len(paths)), (4, 4))
            self.assertIn("admin-dsh-server", enroll.CLIENTS)
            with self.assertRaises(ValueError):
                enroll.profile(root, "../admin-dsh-server")
            with self.assertRaises(ValueError):
                enroll.profile(enroll.REPO, "admin-dsh")
