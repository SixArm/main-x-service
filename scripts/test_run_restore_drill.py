#!/usr/bin/env python3
"""Unit tests for scripts/run-restore-drill.py (OPS-1)."""

from __future__ import annotations

import contextlib
import dataclasses
import importlib.util
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

_SCRIPT_PATH = Path(__file__).resolve().parent / "run-restore-drill.py"
_SPEC = importlib.util.spec_from_file_location("run_restore_drill", _SCRIPT_PATH)
assert _SPEC and _SPEC.loader
mod = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = mod
_SPEC.loader.exec_module(mod)

_COUNTS = {"persons": 1, "audit_log": 2, "event_outbox": 2}
_GOOD = {
    "expected_counts": _COUNTS,
    "restored_counts": _COUNTS,
    "archive_matches": True,
    "mac_key_supplied": True,
    "audit": {"verified": True, "breaks": [], "complete": True, "rows": 2, "unchained": 0},
    "records": {"verified": True, "mismatched": [], "complete": True, "records": 1, "unhashed": 0},
    "checkpoint": {"honoured": True},
    "search_pending": 0.0,
    "search_hit": True,
}


def _report(checks: dict[str, str]):
    return mod.DrillReport(
        drill_id="ops1-test",
        executed_at_utc="2026-12-04T00:00:00Z",
        environment="test",
        mode="external",
        accepted_by="PENDING",
        source_db="a.dump",
        restore_db="postgres://localhost/r",
        recovery_point_reached_utc=None,
        elapsed_recovery_seconds=1.0,
        timings_seconds={},
        dump_size_bytes=1,
        row_counts_source=_COUNTS,
        row_counts_restored=_COUNTS,
        integrity_checks={
            "audit_chain": {"verified": True, "rows": 2, "intact": 2, "breaks": []},
            "records": {"verified": True, "records": 1, "intact": 1, "mismatched": []},
            "checkpoint": {"honoured": False, "verdict": "not supplied"},
        },
        search_rebuild={"final_pending_records": 0.0, "final_lag_seconds": 0.0},
        outbox_reconciliation={"total_rows": 2, "unpublished_rows": 0},
        patient_flow_production_gates=mod.PATIENT_FLOW_PRODUCTION_GATES,
        checks=checks,
        verdict=mod.overall_verdict(checks),
        passed=mod.overall_verdict(checks) == "PASS",
    )


class RestoreDrillUnitTests(unittest.TestCase):
    def test_parse_metric_value_extracts_scalar_gauges(self) -> None:
        sample = (
            "# HELP person_search_index_pending_records Count\n"
            "# TYPE person_search_index_pending_records gauge\n"
            "person_search_index_pending_records 0\n"
            "person_search_index_lag_seconds 0.0\n"
        )
        self.assertEqual(mod.parse_metric_value(sample, "person_search_index_pending_records"), 0.0)
        self.assertEqual(mod.parse_metric_value(sample, "person_search_index_lag_seconds"), 0.0)
        self.assertIsNone(mod.parse_metric_value(sample, "missing_metric"))

    def test_redact_db_url_masks_password_and_preserves_non_secret_urls(self) -> None:
        secret = "sUpErSeCrEtPaSs"
        redacted = mod.redact_db_url(f"postgres://svc:{secret}@db.example.nhs.uk:5432/person?sslmode=verify-full")
        self.assertNotIn(secret, redacted)
        self.assertIn("svc:***@", redacted)
        self.assertIn("sslmode=verify-full", redacted)
        self.assertEqual(
            mod.redact_db_url("postgres://postgres@127.0.0.1:55432/person_restore"),
            "postgres://postgres@127.0.0.1:55432/person_restore",
        )

    def test_markdown_and_json_reports_include_rpo_rto_gates_and_no_secrets(self) -> None:
        secret_sentinel = "deadbeefcafebabe0123456789abcdef"
        report = mod.DrillReport(
            drill_id="ops1-test",
            executed_at_utc="2026-12-02T04:00:00Z",
            environment="local-ephemeral-baseline",
            mode="ephemeral",
            accepted_by="PENDING — deployment owner sign-off required",
            source_db=mod.redact_db_url(f"postgres://postgres:{secret_sentinel}@127.0.0.1:55432/person_source"),
            restore_db="postgres://postgres@127.0.0.1:55432/person_restore",
            recovery_point_reached_utc="2026-12-02T03:59:58.123Z",
            elapsed_recovery_seconds=1.425,
            timings_seconds={
                "backup_pg_dump": 0.12,
                "restore_pg_restore": 0.28,
                "service_boot": 0.31,
                "integrity_verification": 0.05,
                "search_cold_rebuild": 0.35,
                "outbox_reconciliation": 0.02,
            },
            dump_size_bytes=24576,
            row_counts_source={"persons": 1, "audit_log": 2, "event_outbox": 2},
            row_counts_restored={"persons": 1, "audit_log": 2, "event_outbox": 2},
            integrity_checks={
                "audit_chain": {"verified": True, "rows": 2, "intact": 2, "breaks": []},
                "records": {"verified": True, "records": 1, "intact": 1, "mismatched": []},
                "checkpoint": {"honoured": True, "verdict": "honoured"},
            },
            search_rebuild={
                "final_pending_records": 0.0,
                "final_lag_seconds": 0.0,
                "query": "RestoredAbc",
                "matched_ids_count": 1,
                "search_matched_updated": True,
            },
            outbox_reconciliation={
                "total_rows": 2,
                "unpublished_rows": 2,
                "max_occurred_at_utc": "2026-12-02T03:59:58.123Z",
                "events_present": True,
            },
            patient_flow_production_gates=mod.PATIENT_FLOW_PRODUCTION_GATES,
            checks=mod.evaluate_checks(**_GOOD),
            verdict="PASS",
            passed=True,
        )
        md = mod.render_markdown_report(report)
        as_json = json.dumps(dataclasses.asdict(report))
        self.assertNotIn(secret_sentinel, md)
        self.assertNotIn(secret_sentinel, as_json)
        self.assertIn("2026-12-02T03:59:58.123Z", md)
        self.assertIn("1.425 s", md)
        for gate in ("PF-T-G1", "PF-T-G2", "PF-T-G3", "PF-T-G4"):
            self.assertIn(gate, md)

    def test_arguments_that_would_destroy_an_input_are_refused_before_any_subprocess(self) -> None:
        """AUD-C1: exit 2, nothing started, and the supplied files survive."""
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            dump = tmp / "backup.dump"
            key = tmp / "mac.key"
            dump.write_bytes(b"dump sentinel")
            key.write_bytes(b"key sentinel")
            symlink = tmp / "report.md"
            symlink.symlink_to(dump)
            hardlink = tmp / "report.json"
            os.link(key, hardlink)
            url = "postgres://localhost/person_restore"
            external = ["--restore-db-url", url, "--dump-file", str(dump), "--mac-key-file", str(key)]
            cases = [
                ["--ephemeral", "--dump-file", str(dump)],
                ["--ephemeral", "--source-db-url", url],
                ["--ephemeral", "--restore-db-url", url],
                ["--ephemeral", "--mac-key-file", str(key), "--output-json", str(key)],
                [*external, "--output-json", str(dump)],
                [*external, "--output-md", f"{tmp}/./backup.dump"],
                [*external, "--output-md", str(symlink)],
                [*external, "--output-json", str(hardlink)],
            ]
            for argv in cases:
                with self.subTest(argv=argv):
                    with (
                        mock.patch.object(mod.subprocess, "run") as run,
                        mock.patch.object(mod.subprocess, "Popen") as popen,
                        mock.patch.object(mod, "run_drill") as drill,
                        contextlib.redirect_stderr(io.StringIO()),
                        self.assertRaises(SystemExit) as raised,
                    ):
                        mod.main(argv)
                    self.assertEqual(raised.exception.code, 2)
                    run.assert_not_called()
                    popen.assert_not_called()
                    drill.assert_not_called()
                    self.assertEqual(dump.read_bytes(), b"dump sentinel")
                    self.assertEqual(key.read_bytes(), b"key sentinel")

    def test_missing_independent_evidence_is_unverified_not_passed(self) -> None:
        """AUD-C5: nothing the restored service says about itself counts."""
        good = dict(_GOOD)
        self.assertEqual(set(mod.evaluate_checks(**good).values()), {"PASS"})
        self.assertEqual(mod.overall_verdict(mod.evaluate_checks(**good)), "PASS")
        absent = {
            "expected_counts": ("row_parity", "outbox"),
            "mac_key_supplied": ("audit_chain", "records", "checkpoint"),
            "checkpoint": ("checkpoint",),
            "search_hit": ("search_rebuild",),
        }
        for name, checks in absent.items():
            with self.subTest(missing=name):
                value = False if name == "mac_key_supplied" else None
                result = mod.evaluate_checks(**{**good, name: value})
                for check in checks:
                    self.assertEqual(result[check], "UNVERIFIED", check)
                self.assertEqual(mod.overall_verdict(result), "UNVERIFIED")

    def test_integrity_over_part_of_the_data_is_unverified(self) -> None:
        """AUD-C9: rows nothing read cannot be reported as intact."""
        partial = {
            "audit": (
                {"rows": 1},  # a row was never read
                {"unchained": 1},  # read, but nothing to check it against
                {"complete": False},  # the walk did not reach the last page
                {"rows": None},
            ),
            "records": ({"records": 0}, {"unhashed": 1}, {"complete": False}, {"complete": None}),
        }
        for name, cases in partial.items():
            check = "audit_chain" if name == "audit" else name
            for change in cases:
                with self.subTest(report=name, change=change):
                    result = mod.evaluate_checks(**{**_GOOD, name: {**_GOOD[name], **change}})
                    self.assertEqual(result[check], "UNVERIFIED")
        broken = {**_GOOD["audit"], "rows": 1, "breaks": [1]}
        self.assertEqual(mod.evaluate_checks(**{**_GOOD, "audit": broken})["audit_chain"], "FAIL")

    def test_the_integrity_check_is_walked_to_its_last_page(self) -> None:
        """AUD-C13: every page is read, and a finding on any page counts."""
        pages = {
            "0": {"verified": True, "rows": 2, "intact": 2, "unchained": 0, "breaks": [], "next_after": 7},
            "7": {"verified": False, "rows": 1, "intact": 0, "unchained": 1, "breaks": [9], "next_after": None},
        }
        asked: list[str] = []

        def fetch(after: str) -> dict:
            asked.append(after)
            return pages[after]

        merged = mod.walk_verify(fetch, "0")
        self.assertEqual(asked, ["0", "7"])
        self.assertEqual((merged["rows"], merged["intact"], merged["unchained"]), (3, 2, 1))
        self.assertEqual(merged["breaks"], [9])
        self.assertFalse(merged["verified"])
        self.assertTrue(merged["complete"])

        # A service that does not page says nothing about the rest.
        one = {"verified": True, "records": 500, "intact": 500, "unhashed": 0, "mismatched": []}
        self.assertFalse(mod.walk_verify(lambda _: one, "0")["complete"])
        # Nor does a cursor that does not move end the walk.
        stuck = {**one, "next_after": "a"}
        self.assertFalse(mod.walk_verify(lambda _: stuck, "0")["complete"])

    def test_a_failed_control_outranks_an_unverified_one(self) -> None:
        wrong = {
            "restored_counts": {"persons": 0, "audit_log": 2, "event_outbox": 2},
            "audit": {"verified": True, "breaks": [1]},
            "records": {"verified": True, "mismatched": ["x"]},
            "checkpoint": {"honoured": False},
            "search_pending": 3.0,
            "archive_matches": False,
        }
        for name, value in wrong.items():
            with self.subTest(wrong=name):
                result = mod.evaluate_checks(**{**_GOOD, name: value, "search_hit": None})
                self.assertIn("FAIL", result.values())
                self.assertEqual(mod.overall_verdict(result), "FAIL")

    def test_markdown_shows_the_same_verdicts_as_the_report(self) -> None:
        checks = mod.evaluate_checks(**{**_GOOD, "checkpoint": None})
        report = _report(checks)
        md = mod.render_markdown_report(report)
        self.assertFalse(report.passed)
        self.assertIn("(UNVERIFIED)", md.splitlines()[0])
        for name, status in checks.items():
            row = next(line for line in md.splitlines() if line.startswith(f"| {mod.CHECK_LABELS[name]} |"))
            self.assertIn(f"| `{status}` |", row)

    def test_evidence_files_are_read_and_bad_ones_refused(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            dump = tmp / "a.dump"
            dump.write_bytes(b"archive")
            counts = {"persons": 1, "audit_log": 2, "event_outbox": 2}
            manifest = tmp / "manifest.json"
            manifest.write_text(json.dumps({"dump_sha256": mod.file_sha256(dump), "row_counts": counts}))
            ckpt = tmp / "checkpoint.json"
            ckpt.write_text(json.dumps({"anchor_id": 1, "head": "ab", "mac": "k1:cd"}))
            base = ["--restore-db-url", "postgres://localhost/r", "--dump-file", str(dump)]
            parse = mod.build_parser().parse_args
            evidence = mod.load_evidence(parse([*base, "--manifest", str(manifest), "--checkpoint-file", str(ckpt)]))
            self.assertEqual(evidence.expected_counts, counts)
            self.assertTrue(evidence.archive_matches)
            self.assertEqual(evidence.checkpoint["anchor_id"], 1)
            self.assertEqual(mod.load_evidence(parse(base)), mod.Evidence(None, None, None))

            dump.write_bytes(b"another archive")
            self.assertFalse(mod.load_evidence(parse([*base, "--manifest", str(manifest)])).archive_matches)

            bad = tmp / "bad.json"
            for flag, text in (
                ("--manifest", "not json"),
                ("--manifest", json.dumps({"row_counts": counts})),
                ("--manifest", json.dumps({"dump_sha256": "ab", "row_counts": {"persons": 1}})),
                ("--checkpoint-file", json.dumps({"anchor_id": 1})),
            ):
                bad.write_text(text)
                with self.subTest(flag=flag, text=text):
                    with self.assertRaises(ValueError):
                        mod.load_evidence(parse([*base, flag, str(bad)]))
            for argv in (
                ["--ephemeral", "--manifest", str(manifest)],
                ["--ephemeral", "--checkpoint-file", str(ckpt)],
                ["--restore-db-url", "postgres://localhost/r", "--manifest", str(manifest)],
                [*base, "--checkpoint-file", str(ckpt), "--output-json", str(ckpt)],
                [*base, "--manifest", str(manifest), "--output-md", str(manifest)],
            ):
                with self.subTest(argv=argv):
                    self.assertIsNotNone(mod.unsafe_arguments(parse(argv)))

    def test_safe_arguments_are_accepted(self) -> None:
        for argv in (
            ["--ephemeral"],
            ["--ephemeral", "--output-json", "drill.json", "--output-md", "drill.md"],
            ["--restore-db-url", "postgres://localhost/r", "--dump-file", "a.dump", "--output-md", "a.md"],
        ):
            with self.subTest(argv=argv):
                args = mod.build_parser().parse_args(argv)
                self.assertIsNone(mod.unsafe_arguments(args))


if __name__ == "__main__":
    unittest.main()
