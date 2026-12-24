#!/usr/bin/env python3
"""A discovery that fails, or finds nothing, must fail the CI job (AUD-G7)."""

from __future__ import annotations

import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPTS = ("ci-crates.sh", "ci-front-ends.sh")
PIPELINES = (
    ".woodpecker.yml",
    ".github/workflows/ci.yml",
    ".github/workflows/container-scan.yml",
    ".github/workflows/fuzz.yml",
)

# `name="$(scripts/ci-x.sh ...)"` is the one form whose failure `set -e` sees.
# Inside `echo "$(...)"`, `for x in $(...)` or a pipe, it is thrown away.
CALL = re.compile(r"scripts/ci-(?:crates|front-ends)\.sh")
KEPT = re.compile(
    r'^\s*(?:- )?[a-zA-Z_]+="?\$\(scripts/ci-(?:crates|front-ends)\.sh[^|)]*\)"?'
    r"(?:\s*\|\|.*)?$"
)


class PipelineTests(unittest.TestCase):
    def test_every_discovery_call_keeps_its_exit_status(self) -> None:
        lost = []
        calls = 0
        for name in PIPELINES:
            text = (ROOT / name).read_text(encoding="utf-8")
            for number, line in enumerate(text.splitlines(), start=1):
                if line.lstrip().startswith("#") or not CALL.search(line):
                    continue
                calls += 1
                if not KEPT.match(line):
                    lost.append(f"{name}:{number}: {line.strip()}")
        self.assertTrue(calls, "no discovery call found")
        self.assertEqual(lost, [])


    def test_every_path_runs_the_e2e_suites_through_the_shared_script(self) -> None:
        # ci-local.sh once had its own copy, without the `smoke` filter, so
        # person's suite could not pass locally without live services.
        for name in (".woodpecker.yml", ".github/workflows/ci.yml", "scripts/ci-local.sh"):
            with self.subTest(name=name):
                text = (ROOT / name).read_text(encoding="utf-8")
                self.assertIn("scripts/ci-front-end-e2e.sh", text)
                self.assertNotIn("playwright test", text)


class DiscoveryScriptTests(unittest.TestCase):
    def run_in_empty_tree(self, script: str, find: str | None = None, **env: str):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "scripts").mkdir()
            copy = root / "scripts" / script
            copy.write_bytes((ROOT / "scripts" / script).read_bytes())
            copy.chmod(0o755)
            full = {k: v for k, v in os.environ.items() if not k.startswith("CI_")}
            if find is not None:
                stub = root / "find"
                stub.write_text(f"#!/bin/sh\n{find}\n", encoding="utf-8")
                stub.chmod(0o755)
                full["PATH"] = f"{tmp}{os.pathsep}{full['PATH']}"
            full.update(env)
            return subprocess.run(
                [str(copy)], cwd=root, env=full, capture_output=True, text=True
            )

    def test_a_failing_find_fails_the_script(self) -> None:
        for script in SCRIPTS:
            with self.subTest(script=script):
                run = self.run_in_empty_tree(script, find="echo ./a\nexit 1")
                self.assertNotEqual(run.returncode, 0, run.stdout + run.stderr)

    def test_finding_nothing_at_all_is_a_failure(self) -> None:
        for script in SCRIPTS:
            with self.subTest(script=script):
                run = self.run_in_empty_tree(script)
                self.assertNotEqual(run.returncode, 0, run.stdout + run.stderr)
                self.assertIn("found no", run.stderr)

    def test_the_real_tree_is_still_discovered(self) -> None:
        for script in SCRIPTS:
            with self.subTest(script=script):
                run = subprocess.run(
                    [str(ROOT / "scripts" / script)],
                    cwd=ROOT,
                    env={k: v for k, v in os.environ.items() if not k.startswith("CI_")},
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(run.returncode, 0, run.stderr)
                self.assertTrue(run.stdout.strip())

    def discovered(self, *args: str) -> list[str]:
        run = subprocess.run(
            [str(ROOT / "scripts" / "ci-crates.sh"), *args],
            cwd=ROOT,
            env={k: v for k, v in os.environ.items() if not k.startswith("CI_")},
            capture_output=True,
            text=True,
            check=True,
        )
        return run.stdout.split()

    def test_msrv_list_drops_only_the_crates_the_stage_exempts(self) -> None:
        every, msrv = self.discovered(), self.discovered("--msrv")
        dropped = [crate for crate in every if crate not in msrv]
        self.assertTrue(dropped)
        self.assertEqual([c for c in dropped if not c.endswith("/fuzz")], [])
        self.assertEqual([c for c in msrv if c.endswith("/fuzz")], [])
        self.assertEqual(msrv, [c for c in every if c not in dropped])
        # The stage really does exempt what the list leaves out.
        run = subprocess.run(
            [str(ROOT / "scripts" / "ci-check.sh"), "msrv", dropped[0]],
            cwd=ROOT, capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("exempt from the MSRV", run.stdout)


if __name__ == "__main__":
    unittest.main()
