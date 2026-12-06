#!/usr/bin/env python3
"""The ingress check passes on the hybrid and on nothing else."""

from __future__ import annotations

import importlib.util
import shutil
import socket
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("ingress", HERE / "check-ingress-pqc.py")
assert SPEC and SPEC.loader
INGRESS = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(INGRESS)


def has_hybrid(openssl: str | None) -> bool:
    if not openssl:
        return False
    listed = subprocess.run(
        [openssl, "list", "-tls-groups"], capture_output=True, text=True, check=False
    )
    return INGRESS.GROUP in listed.stdout


OPENSSL = shutil.which("openssl")


class ClassifyTests(unittest.TestCase):
    def test_only_the_hybrid_passes(self) -> None:
        self.assertEqual(INGRESS.classify("Negotiated TLS1.3 group: X25519MLKEM768\n"), 0)
        self.assertEqual(INGRESS.classify("Negotiated TLS1.3 group: X25519\n"), 2)
        self.assertEqual(INGRESS.classify("ssl/tls alert handshake failure"), 1)
        self.assertEqual(INGRESS.classify("connect: Connection refused"), 2)
        self.assertEqual(INGRESS.classify(""), 2)

    def test_a_missing_openssl_is_not_a_pass(self) -> None:
        code, _ = INGRESS.probe("127.0.0.1:1", None, "/nonexistent/openssl")
        self.assertEqual(code, 2)


@unittest.skipUnless(has_hybrid(OPENSSL), "needs openssl with X25519MLKEM768")
class LiveServerTests(unittest.TestCase):
    """Against `openssl s_server` on this host, with a throwaway certificate."""

    def check(self, groups: str) -> int:
        assert OPENSSL
        with tempfile.TemporaryDirectory() as directory:
            key, cert = f"{directory}/key.pem", f"{directory}/cert.pem"
            subprocess.run(
                [OPENSSL, "req", "-x509", "-newkey", "ed25519", "-nodes", "-days", "1",
                 "-subj", "/CN=localhost", "-keyout", key, "-out", cert],
                check=True,
                capture_output=True,
            )
            with socket.socket() as free:
                free.bind(("127.0.0.1", 0))
                port = free.getsockname()[1]
            server = subprocess.Popen(
                [OPENSSL, "s_server", "-accept", f"127.0.0.1:{port}", "-key", key,
                 "-cert", cert, "-groups", groups, "-www"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            try:
                for _ in range(50):
                    code, output = INGRESS.probe(f"127.0.0.1:{port}", None, OPENSSL)
                    if "Connection refused" not in output:
                        return code
                    time.sleep(0.1)
                self.fail("the server did not start")
            finally:
                server.kill()
                server.wait()

    def test_a_server_with_the_hybrid_passes(self) -> None:
        self.assertEqual(self.check("X25519MLKEM768:X25519"), 0)

    def test_a_classical_server_fails(self) -> None:
        self.assertEqual(self.check("X25519"), 1)


if __name__ == "__main__":
    unittest.main()
