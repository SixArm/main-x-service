#!/usr/bin/env python3
"""Unit tests for scripts/check-patch-sla.py and ci/advisory-register.json."""

from __future__ import annotations

from contextlib import redirect_stderr, redirect_stdout
from datetime import date
import importlib.util
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
import unittest.mock

REPO_ROOT = Path(__file__).resolve().parent.parent
SCRIPT_PATH = REPO_ROOT / "scripts" / "check-patch-sla.py"
SPEC = importlib.util.spec_from_file_location("check_patch_sla", SCRIPT_PATH)
assert SPEC is not None and SPEC.loader is not None
checker = importlib.util.module_from_spec(SPEC)
sys.modules["check_patch_sla"] = checker
SPEC.loader.exec_module(checker)


class PatchSlaTests(unittest.TestCase):
    def test_repo_register_covers_all_ignores_and_passes(self) -> None:
        result = checker.evaluate_register(
            REPO_ROOT / "ci" / "advisory-register.json",
            today=date(2026, 12, 2),
            repo_root=REPO_ROOT,
        )
        self.assertTrue(result.passed, result)
        by_id = {m.advisory_id: m for m in result.metrics}
        self.assertEqual(by_id["RUSTSEC-2026-0592"].time_to_patch_days, 9)
        self.assertEqual(by_id["RUSTSEC-2026-0594"].time_to_patch_days, 6)
        self.assertEqual(by_id["RUSTSEC-2026-0382"].time_to_patch_days, 1)
        self.assertEqual(by_id["RUSTSEC-2026-0285"].time_to_patch_days, 3)
        self.assertEqual(by_id["RUSTSEC-2026-0258"].time_to_patch_days, 4)
        self.assertIn("RUSTSEC-2026-0543", by_id)
        self.assertIn("RUSTSEC-2026-0555", by_id)

    def test_deny_files_are_found_without_entering_build_output(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            for name in ("b/deny.toml", "a/inner/deny.toml", "a/target/x/deny.toml",
                         "c/node_modules/y/deny.toml", "a/other.toml"):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("", encoding="utf-8")
            entered: list[str] = []
            real_walk = checker.os.walk

            def recording_walk(top):
                for step in real_walk(top):
                    entered.append(Path(step[0]).name)
                    yield step

            with unittest.mock.patch.object(checker.os, "walk", recording_walk):
                found = checker.find_deny_files(root)
        self.assertEqual(
            [p.relative_to(root).as_posix() for p in found],
            ["a/inner/deny.toml", "b/deny.toml"],
        )
        self.assertNotIn("target", entered)
        self.assertNotIn("node_modules", entered)

    def test_open_critical_advisory_fails_after_fourteen_days(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            reg = Path(tmp) / "register.json"
            reg.write_text(
                json.dumps(
                    {
                        "sla_days": {
                            "critical": 14,
                            "high": 30,
                            "medium": 90,
                            "low": 180,
                            "unmaintained": 180,
                        },
                        "advisories": [
                            {
                                "id": "CVE-2026-9001",
                                "package": "openssl",
                                "severity": "critical",
                                "status": "open",
                                "published_date": "2026-11-18",
                                "detected_date": "2026-11-18",
                                "rationale": "Open test advisory",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            at_day_14 = checker.evaluate_register(reg, today=date(2026, 12, 2))
            self.assertEqual(at_day_14.exit_code, 0)

            at_day_15 = checker.evaluate_register(reg, today=date(2026, 12, 3))
            self.assertEqual(at_day_15.exit_code, 1)
            self.assertEqual(len(at_day_15.sla_breaches), 1)

    def test_expired_waiver_and_unregistered_deny_ignore_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            crate = root / "svc" / "deny.toml"
            crate.parent.mkdir(parents=True)
            crate.write_text(
                '[advisories]\nignore = ["RUSTSEC-2026-1111", "RUSTSEC-2026-2222"]\n',
                encoding="utf-8",
            )
            reg = root / "register.json"
            reg.write_text(
                json.dumps(
                    {
                        "sla_days": {
                            "critical": 14,
                            "high": 30,
                            "medium": 90,
                            "low": 180,
                            "unmaintained": 180,
                        },
                        "advisories": [
                            {
                                "id": "RUSTSEC-2026-1111",
                                "package": "demo",
                                "severity": "high",
                                "status": "waived",
                                "published_date": "2026-10-01",
                                "detected_date": "2026-10-01",
                                "review_by": "2026-11-01",
                                "rationale": "Expired waiver",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            res = checker.evaluate_register(
                reg, today=date(2026, 12, 2), repo_root=root
            )
            self.assertEqual(res.exit_code, 1)
            self.assertEqual(len(res.expired_waivers), 1)
            self.assertEqual(len(res.unregistered_ignores), 1)
            self.assertIn("RUSTSEC-2026-2222", res.unregistered_ignores[0])

    def test_malformed_register_exits_two_and_json_cli_works(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bad = Path(tmp) / "bad.json"
            bad.write_text(
                json.dumps(
                    {
                        "sla_days": {
                            "critical": 14,
                            "high": 30,
                            "medium": 90,
                            "low": 180,
                            "unmaintained": 180,
                        },
                        "advisories": [
                            {
                                "id": "RUSTSEC-2026-9999",
                                "package": "pkg",
                                "severity": "high",
                                "status": "patched",
                                "published_date": "2026-11-01",
                                "detected_date": "2026-11-01",
                                "resolved_date": "2026-11-02",
                                "rationale": "Missing remediation_commit",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            with redirect_stderr(io.StringIO()):
                rc = checker.main(["--register", str(bad), "--no-repo-cross-check"])
            self.assertEqual(rc, 2)

        with redirect_stdout(io.StringIO()) as out:
            rc = checker.main(["--today", "2026-12-02", "--json"])
        self.assertEqual(rc, 0)
        parsed = json.loads(out.getvalue())
        self.assertTrue(parsed["passed"])
        self.assertEqual(len(parsed["advisories"]), 15)


if __name__ == "__main__":
    unittest.main()
