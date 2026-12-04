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
