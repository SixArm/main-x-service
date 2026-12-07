#!/usr/bin/env python3
"""Tests for check-crypto-inventory.py."""

from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

_SPEC = importlib.util.spec_from_file_location(
    "check_crypto_inventory", Path(__file__).with_name("check-crypto-inventory.py")
)
assert _SPEC and _SPEC.loader
checker = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = checker
_SPEC.loader.exec_module(checker)


class CryptoInventoryTest(unittest.TestCase):
    def run_check(self, files: dict[str, str], inventory: dict) -> list[str]:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths = []
            for name, text in files.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text)
                paths.append(path)
            return checker.check(root, paths, inventory)

    def test_an_inventoried_dependency_passes(self) -> None:
        files = {"a/Cargo.toml": '[dependencies]\nsha2 = "0.11"\nserde = "1"\n'}
        self.assertEqual(self.run_check(files, {"cargo": {"sha2": "hash"}}), [])

    def test_an_unnamed_dependency_fails_even_when_renamed(self) -> None:
        files = {
            "a/Cargo.toml": '[dev-dependencies]\nx = { package = "ml-kem", version = "1" }\n',
            "b/package.json": '{"dependencies": {"node-forge": "1"}}',
        }
        problems = self.run_check(files, {})
        self.assertEqual(len(problems), 2)
        self.assertIn("'ml-kem'", problems[0])
        self.assertIn("'node-forge'", problems[1])

    def test_an_axa_binary_must_install_the_provider_itself(self) -> None:
        manifest = '[dependencies]\naxa = "0.25"\n'
        install = "rustls::crypto::aws_lc_rs::default_provider().install_default();"
        inventory = {"cargo": {"axa": "framework"}}
        good = {"a/Cargo.toml": manifest, "a/src/bin/main.rs": f"let _ = {install}\n"}
        self.assertEqual(self.run_check(good, inventory), [])
        for main in ("fn main() {}\n", f"// {install}\n"):
            bad = {"a/Cargo.toml": manifest, "a/src/bin/main.rs": main}
            problems = self.run_check(bad, inventory)
            self.assertEqual(len(problems), 1, main)
            self.assertIn("does not install aws-lc-rs", problems[0])

    def test_ring_selected_for_tls_fails(self) -> None:
        files = {
            "a/Cargo.toml": '[dependencies]\nrustls = { version = "0.23", features = ["ring"] }\n',
            "a/src/lib.rs": "let p = rustls::crypto::ring::default_provider();\n",
        }
        problems = self.run_check(files, {"cargo": {"rustls": "tls"}})
        self.assertEqual(len(problems), 2)

    def test_ring_through_a_feature_or_a_direct_dependency_fails(self) -> None:
        files = {
            "a/Cargo.toml": '[dependencies]\n'
            'sqlx = { version = "0.9", features = ["tls-rustls-ring-webpki"] }\n'
            'k = { version = "1", features = ["rustls-tls"] }\n'
            'ring = "0.17"\n',
            "a/src/lib.rs": "use ring::aead::AES_256_GCM;\n",
        }
        known = {"cargo": {"sqlx": "database", "ring": "x"}}
        self.assertEqual(len(self.run_check(files, known)), 4)

    def test_comments_and_aws_lc_rs_pass(self) -> None:
        files = {
            "a/Cargo.toml": '# "rustls-ring"\n[dependencies]\n'
            'sqlx = { version = "0.9", features = ["tls-rustls-aws-lc-rs"] }\n',
            "a/src/lib.rs": "// rustls::crypto::ring::default_provider\n",
        }
        self.assertEqual(self.run_check(files, {"cargo": {"sqlx": "database"}}), [])


if __name__ == "__main__":
    unittest.main()
