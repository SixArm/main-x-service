#!/usr/bin/env python3
"""Unit tests for scripts/check-front-end-licenses.py (NW-10)."""

from __future__ import annotations

import importlib.util
import json
import sys
import tempfile
import unittest
from pathlib import Path

_SCRIPT_PATH = Path(__file__).resolve().parent / "check-front-end-licenses.py"
_SPEC = importlib.util.spec_from_file_location("check_front_end_licenses", _SCRIPT_PATH)
assert _SPEC and _SPEC.loader
mod = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = mod
_SPEC.loader.exec_module(mod)


class FrontEndLicenseCheckTests(unittest.TestCase):
    def setUp(self) -> None:
        self.repo_root = Path(__file__).resolve().parent.parent
        self.policy = mod.load_policy(
            self.repo_root / "ci" / "front-end-license-policy.json",
            self.repo_root,
            None,
        )

    def test_loads_base_allow_list_from_deny_toml(self) -> None:
        for spdx in ("MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-3-Clause", "ISC"):
            self.assertIn(spdx, self.policy["base_allow"])
        self.assertIn("MIT-0", self.policy["allowed"])
        self.assertIn("BlueOak-1.0.0", self.policy["allowed"])
        self.assertIn("Python-2.0", self.policy["allowed"])

    def test_spdx_expressions_and_boolean_logic(self) -> None:
        allowed = self.policy["allowed"]
        self.assertEqual(mod.evaluate_spdx("MIT", allowed), (True, []))
        self.assertEqual(
            mod.evaluate_spdx("Apache-2.0 WITH LLVM-exception", allowed), (True, [])
        )
        # Lily package dual/multi-licensing passes via MIT/Apache-2.0/BSD-3-Clause.
        self.assertEqual(
            mod.evaluate_spdx(
                "MIT OR Apache-2.0 OR GPL-2.0-only OR GPL-3.0-only OR BSD-3-Clause OR OGL-UK-3.0 OR CC-BY-NC-SA-4.0",
                allowed,
            ),
            (True, []),
        )
        self.assertEqual(mod.evaluate_spdx("(MIT OR CC0-1.0)", allowed), (True, []))

        ok, rej = mod.evaluate_spdx("(MIT AND GPL-3.0-only)", allowed)
        self.assertFalse(ok)
        self.assertEqual(rej, ["GPL-3.0-only"])

        ok2, rej2 = mod.evaluate_spdx("AGPL-3.0-only", allowed)
        self.assertFalse(ok2)
        self.assertEqual(rej2, ["AGPL-3.0-only"])

    def test_fontawesome_clarification_scoped_only_to_that_package(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            pkg_dir = Path(tmp)
            v_ok = mod.check_package_license(
                front_end="fe",
                name="@fortawesome/free-solid-svg-icons",
                version="7.3.1",
                license_expr="(CC-BY-4.0 AND MIT)",
                pkg_dir=pkg_dir,
                policy=self.policy,
            )
            self.assertIsNone(v_ok)

            v_bad = mod.check_package_license(
                front_end="fe",
                name="other-package",
                version="1.0.0",
                license_expr="(CC-BY-4.0 AND MIT)",
                pkg_dir=pkg_dir,
                policy=self.policy,
            )
            self.assertIsNotNone(v_bad)
            assert v_bad is not None
            self.assertIn("CC-BY-4.0", v_bad.reason)

    def test_see_license_file_verified_and_tampering_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fe_dir = Path(tmp)
            svar_dir = fe_dir / "node_modules" / ".pnpm" / "svar@2.7.0" / "node_modules" / "@svar-ui" / "svelte-editor"
            svar_dir.mkdir(parents=True)
            (svar_dir / "package.json").write_text(
                json.dumps(
                    {
                        "name": "@svar-ui/svelte-editor",
                        "version": "2.7.0",
                        "license": "SEE LICENSE IN license.txt",
                    }
                ),
                encoding="utf-8",
            )
            (svar_dir / "license.txt").write_text(
                "MIT License\nPermission is hereby granted, free of charge, to any person...\n",
                encoding="utf-8",
            )
            lily_dir = fe_dir / "node_modules" / ".pnpm" / "lily@0.13.1" / "node_modules" / "@lilydesignsystem" / "svelte-headless"
            lily_dir.mkdir(parents=True)
            (lily_dir / "package.json").write_text(
                json.dumps(
                    {
                        "name": "@lilydesignsystem/svelte-headless",
                        "version": "0.13.1",
                        "license": "MIT OR Apache-2.0 OR GPL-2.0-only OR GPL-3.0-only OR BSD-3-Clause OR OGL-UK-3.0 OR CC-BY-NC-SA-4.0",
                    }
                ),
                encoding="utf-8",
            )

            report = mod.check_front_end(fe_dir, "synthetic-fe", self.policy)
            self.assertTrue(report.ok, report.violations)
            self.assertEqual(report.packages_checked, 2)
            self.assertEqual(report.lily_packages_checked, 1)

            # Tamper license.txt to contain GPL instead of MIT -> must fail closed.
            (svar_dir / "license.txt").write_text("GNU GENERAL PUBLIC LICENSE\n", encoding="utf-8")
            bad_report = mod.check_front_end(fe_dir, "synthetic-fe", self.policy)
            self.assertFalse(bad_report.ok)
            self.assertEqual(len(bad_report.violations), 1)
            self.assertIn("does not match expected", bad_report.violations[0].reason)

    def test_missing_node_modules_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            report = mod.check_front_end(Path(tmp), "empty-fe", self.policy)
            self.assertFalse(report.ok)
            self.assertIn("node_modules directory missing", report.violations[0].reason)


if __name__ == "__main__":
    unittest.main()
