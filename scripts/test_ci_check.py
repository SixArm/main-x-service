#!/usr/bin/env python3
"""Tests for scripts/ci-check.sh, with a stub `cargo` on PATH."""

from __future__ import annotations

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class CiCheckStageTests(unittest.TestCase):
    def test_stages_reach_cargo_with_and_without_a_committed_lockfile(self) -> None:
        """A crate with no lockfile once exited 1 before cargo ran, silently."""
        crates = {
            "link/entity-ref-rust-crate": False,
            "person/person-service-with-axum": True,
        }
        with tempfile.TemporaryDirectory() as tmp:
            calls = Path(tmp) / "calls"
            stub = Path(tmp) / "cargo"
            stub.write_text(f'#!/bin/sh\necho "$@" >> "{calls}"\n', encoding="utf-8")
            stub.chmod(0o755)
            env = {**os.environ, "PATH": f"{tmp}{os.pathsep}{os.environ['PATH']}"}
            for crate, locked in crates.items():
                for stage in ("clippy", "test"):
                    with self.subTest(crate=crate, stage=stage):
                        calls.write_text("", encoding="utf-8")
                        run = subprocess.run(
                            [str(ROOT / "scripts" / "ci-check.sh"), stage, crate],
                            cwd=ROOT,
                            env=env,
                            capture_output=True,
                            text=True,
                        )
                        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
                        made = calls.read_text(encoding="utf-8")
                        self.assertIn(stage, made)
                        self.assertEqual("--locked" in made, locked, made)

    def test_deny_audits_optional_features(self) -> None:
        """Advisories behind `fluvio` and `oidc` once went unseen."""
        with tempfile.TemporaryDirectory() as tmp:
            calls = Path(tmp) / "calls"
            stub = Path(tmp) / "cargo"
            stub.write_text(f'#!/bin/sh\necho "$@" >> "{calls}"\n', encoding="utf-8")
            stub.chmod(0o755)
            env = {**os.environ, "PATH": f"{tmp}{os.pathsep}{os.environ['PATH']}"}
            run = subprocess.run(
                [
                    str(ROOT / "scripts" / "ci-check.sh"),
                    "deny",
                    "person/person-service-with-axum",
                ],
                cwd=ROOT,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            made = calls.read_text(encoding="utf-8").split()
            self.assertEqual(made, ["deny", "--all-features", "check"])

    def test_rustdoc_runs_unless_a_crate_is_exempt(self) -> None:
        """Warnings are errors, and every exempt entry names a real crate."""
        listed = (ROOT / "ci" / "rustdoc-exempt.txt").read_text(encoding="utf-8")
        exempt = [x for x in listed.splitlines() if x and not x.startswith("#")]
        for crate in exempt:
            self.assertTrue((ROOT / crate / "Cargo.toml").is_file(), crate)
        with tempfile.TemporaryDirectory() as tmp:
            calls = Path(tmp) / "calls"
            stub = Path(tmp) / "cargo"
            stub.write_text(
                f'#!/bin/sh\necho "$@ [$RUSTDOCFLAGS]" >> "{calls}"\n',
                encoding="utf-8",
            )
            stub.chmod(0o755)
            env = {**os.environ, "PATH": f"{tmp}{os.pathsep}{os.environ['PATH']}"}
            env.pop("RUSTDOC_FORCE", None)
            checked = "link/entity-ref-rust-crate"
            for crate in [checked, *exempt[:1]]:
                with self.subTest(crate=crate):
                    calls.write_text("", encoding="utf-8")
                    run = subprocess.run(
                        [str(ROOT / "scripts" / "ci-check.sh"), "rustdoc", crate],
                        cwd=ROOT,
                        env=env,
                        capture_output=True,
                        text=True,
                    )
                    self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
                    made = calls.read_text(encoding="utf-8")
                    self.assertEqual("doc --no-deps" in made, crate == checked, made)
                    if crate == checked:
                        self.assertIn("[-D warnings]", made)

    def test_clippy_also_builds_a_service_without_its_dev_dependencies(self) -> None:
        """A feature enabled only for tests once left a server unbuildable."""
        with tempfile.TemporaryDirectory() as tmp:
            calls = Path(tmp) / "calls"
            stub = Path(tmp) / "cargo"
            stub.write_text(f'#!/bin/sh\necho "$@" >> "{calls}"\n', encoding="utf-8")
            stub.chmod(0o755)
            env = {**os.environ, "PATH": f"{tmp}{os.pathsep}{os.environ['PATH']}"}
            run = subprocess.run(
                [
                    str(ROOT / "scripts" / "ci-check.sh"),
                    "clippy",
                    "case-folder/case-folder-service-with-rust",
                ],
                cwd=ROOT,
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            made = calls.read_text(encoding="utf-8").splitlines()
            plain = [c for c in made if c.startswith("check ")]
            self.assertTrue(plain, made)
            self.assertNotIn("--all-targets", plain[0])
            self.assertIn("--locked", plain[0])

    def test_clippy_also_lints_the_fluvio_feature_where_a_crate_has_one(self) -> None:
        """Nothing built the real-broker sink, so a broken one would ship."""
        crates = {
            "case/case-service-with-axum": True,
            "link/entity-ref-rust-crate": False,
        }
        with tempfile.TemporaryDirectory() as tmp:
            calls = Path(tmp) / "calls"
            stub = Path(tmp) / "cargo"
            stub.write_text(f'#!/bin/sh\necho "$@" >> "{calls}"\n', encoding="utf-8")
            stub.chmod(0o755)
            env = {**os.environ, "PATH": f"{tmp}{os.pathsep}{os.environ['PATH']}"}
            for crate, has_it in crates.items():
                with self.subTest(crate=crate):
                    calls.write_text("", encoding="utf-8")
                    run = subprocess.run(
                        [str(ROOT / "scripts" / "ci-check.sh"), "clippy", crate],
                        cwd=ROOT,
                        env=env,
                        capture_output=True,
                        text=True,
                    )
                    self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
                    lints = [
                        c
                        for c in calls.read_text(encoding="utf-8").splitlines()
                        if c.startswith("clippy ") and "--features fluvio" in c
                    ]
                    self.assertEqual(bool(lints), has_it, lints)
                    for call in lints:
                        self.assertIn("--all-targets", call)
                        self.assertIn("-D warnings", call)


class CiCheckAllCratesTests(unittest.TestCase):
    """The mode with no crate argument, over two stand-in crates."""

    def run_clippy(self, cargo: str) -> tuple[subprocess.CompletedProcess, str]:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "scripts").mkdir()
            script = root / "scripts" / "ci-check.sh"
            script.write_bytes((ROOT / "scripts" / "ci-check.sh").read_bytes())
            script.chmod(0o755)
            discovery = root / "scripts" / "ci-crates.sh"
            discovery.write_text("#!/bin/sh\nprintf 'one\\ntwo\\n'\n", encoding="utf-8")
            discovery.chmod(0o755)
            for crate in ("one", "two"):
                (root / crate).mkdir()
                (root / crate / "Cargo.toml").write_text("", encoding="utf-8")
                # A service is also built without its dev-dependencies.
                (root / crate / "Dockerfile").write_text("", encoding="utf-8")
            calls = root / "calls"
            stub = root / "cargo"
            stub.write_text(
                f'#!/bin/sh\necho "$(basename "$PWD") $1" >> "{calls}"\n{cargo}\n',
                encoding="utf-8",
            )
            stub.chmod(0o755)
            env = {**os.environ, "PATH": f"{tmp}{os.pathsep}{os.environ['PATH']}"}
            run = subprocess.run(
                [str(script), "clippy"],
                cwd=root,
                env=env,
                capture_output=True,
                text=True,
            )
            return run, calls.read_text(encoding="utf-8")

    def test_a_failing_step_fails_the_run_and_the_other_crates_still_run(self) -> None:
        """`if ! run_stage` turned off `set -e`: a later success hid a failure."""
        run, made = self.run_clippy('[ "$1" = clippy ] && exit 1\nexit 0')
        self.assertNotEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn("FAILED: one", run.stderr)
        self.assertIn("FAILED: two", run.stderr)
        self.assertIn("two clippy", made)

    def test_a_command_reading_stdin_does_not_swallow_the_crate_list(self) -> None:
        run, made = self.run_clippy("cat > /dev/null")
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertIn("two clippy", made)


if __name__ == "__main__":
    unittest.main()
