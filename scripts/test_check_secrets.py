#!/usr/bin/env python3
"""Tests for scripts/check-secrets.py.

The sample credentials are assembled at run time, so this file holds none.
"""

from __future__ import annotations

import importlib.util
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "check-secrets.py"
SPEC = importlib.util.spec_from_file_location("check_secrets", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)

BODY = "a1B2c3D4" * 10
KEY_HEADER = "-----BEGIN " + "OPENSSH PRIVATE KEY-----"
SAMPLES = {
    "private-key": KEY_HEADER + "\n" + BODY,
    "github-token": "gh" + "p_" + BODY[:36],
    "npm-token": "np" + "m_" + BODY[:36],
    "api-secret-key": "s" + "k-proj-" + BODY[:48],
    "aws-access-key": "AK" + "IA" + "ABCDEFGH23456789",
    "slack-token": "xo" + "xb-" + BODY[:30],
    "google-api-key": "AI" + "za" + BODY[:35],
    "stripe-live-key": "sk" + "_live_" + BODY[:24],
}


class CheckSecretsTests(unittest.TestCase):
    def test_every_rule_finds_its_sample_and_reports_the_line(self) -> None:
        self.assertEqual(set(SAMPLES), set(MOD.RULES))
        for rule, sample in SAMPLES.items():
            with self.subTest(rule=rule):
                self.assertIn((rule, 2), MOD.findings(f"first\nkey = {sample}\n"))

    def test_a_key_written_as_one_escaped_string_is_found(self) -> None:
        escaped = KEY_HEADER + "\\n" + BODY
        self.assertEqual([("private-key", 1)], MOD.findings(escaped))

    def test_prose_and_slugs_are_not_findings(self) -> None:
        for text in (
            f"A file starting {KEY_HEADER} is refused.",
            "the sk-" + "very-long-hyphenated-slug-with-no-digits-in-it",
            "ghp_short and npm_config_registry",
        ):
            with self.subTest(text=text):
                self.assertEqual([], MOD.findings(text))

    def test_scan_reads_untracked_files_and_never_echoes_the_match(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            subprocess.run(["git", "init", "-q", tmp], check=True)
            (root / ".gitignore").write_text("ignored\n", encoding="utf-8")
            secret = SAMPLES["github-token"]
            (root / "new.env").write_text(secret, encoding="utf-8")
            (root / "ignored").write_text(secret, encoding="utf-8")
            problems = MOD.scan(root)
            self.assertEqual(["new.env:1: github-token"], problems)
            self.assertNotIn(secret, "".join(problems))

    def test_an_allow_entry_suppresses_one_file_and_must_be_used(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            subprocess.run(["git", "init", "-q", tmp], check=True)
            (root / "ci").mkdir()
            (root / "example").write_text(SAMPLES["npm-token"], encoding="utf-8")
            allow = root / MOD.ALLOW
            allow.write_text("npm-token example\n", encoding="utf-8")
            self.assertEqual([], MOD.scan(root))
            allow.write_text("npm-token example\nnpm-token gone\n", encoding="utf-8")
            self.assertEqual(
                [f"{MOD.ALLOW}: unused entry: npm-token gone"], MOD.scan(root)
            )


if __name__ == "__main__":
    unittest.main()
