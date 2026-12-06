#!/usr/bin/env python3
"""Tests for ci-container.sh, with a stand-in for podman."""

from __future__ import annotations

import io
import os
import shutil
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("ci-container.sh")
PIPELINE = """variables:
  - &rust_image 'rust:9-test'
steps:
  - name: front-end
    image: 'node:9-test'
"""
FAKE_PODMAN = """#!/bin/sh
if [ "$1" = info ]; then echo testarch; exit 0; fi
printf '%s\\n' "$@" > "$CAPTURE/args"
cat > "$CAPTURE/tree.tar"
exit "${FAKE_STATUS:-0}"
"""


@unittest.skipUnless(shutil.which("bash") and shutil.which("git"), "needs bash and git")
class CiContainerTest(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.repo = self.root / "repo"
        self.capture = self.root / "capture"
        bin_dir = self.root / "bin"
        for directory in (self.repo / "scripts", self.capture, bin_dir):
            directory.mkdir(parents=True)
        shutil.copy(SCRIPT, self.repo / "scripts" / SCRIPT.name)
        (self.repo / ".woodpecker.yml").write_text(PIPELINE)
        (self.repo / ".gitignore").write_text(".env\n")
        (self.repo / ".env").write_text("SECRET=1\n")
        (self.repo / "tracked").write_text("old\n")
        (self.repo / "deleted").write_text("gone\n")
        subprocess.run(["git", "init", "-q"], cwd=self.repo, check=True)
        subprocess.run(["git", "add", "-A"], cwd=self.repo, check=True)
        (self.repo / "tracked").write_text("edited\n")
        (self.repo / "deleted").unlink()
        (self.repo / "new file").write_text("untracked\n")
        podman = bin_dir / "podman"
        podman.write_text(FAKE_PODMAN)
        podman.chmod(0o755)
        self.env = {
            **os.environ,
            "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}",
            "CAPTURE": str(self.capture),
        }

    def run_script(self, *args: str, status: int = 0) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["bash", str(self.repo / "scripts" / SCRIPT.name), *args],
            env={**self.env, "FAKE_STATUS": str(status)},
            capture_output=True,
            text=True,
            check=False,
        )

    def args(self) -> list[str]:
        return (self.capture / "args").read_text().splitlines()

    def test_sends_the_tree_as_on_disk_without_ignored_files(self) -> None:
        result = self.run_script("clippy", "a/crate")
        self.assertEqual(result.returncode, 0, result.stderr)
        data = io.BytesIO((self.capture / "tree.tar").read_bytes())
        with tarfile.open(fileobj=data) as tar:
            names = set(tar.getnames())
            edited = tar.extractfile("tracked")
            assert edited is not None
            self.assertEqual(edited.read(), b"edited\n")
        self.assertIn("new file", names)
        self.assertNotIn(".env", names)
        self.assertNotIn("deleted", names)
        args = self.args()
        self.assertIn("rust:9-test", args)
        self.assertEqual(args[-3:], ["ci", "clippy", "a/crate"])
        self.assertEqual(args[args.index("--platform") + 1], "linux/testarch")
        self.assertIn("mxi-ci-rustup-linux-testarch:/usr/local/rustup", args)
        self.assertFalse([a for a in args if a.startswith(str(self.repo))])

    def test_passes_the_platform_and_picks_the_node_image(self) -> None:
        result = self.run_script("--platform", "linux/amd64", "front-end", "x/fe")
        self.assertEqual(result.returncode, 0, result.stderr)
        args = self.args()
        self.assertEqual(args[args.index("--platform") + 1], "linux/amd64")
        self.assertIn("node:9-test", args)
        self.assertIn("mxi-ci-pnpm-linux-amd64:/root/.local/share/pnpm/store", args)

    def test_a_stage_it_cannot_run_is_refused_not_passed(self) -> None:
        for stage in ("test-db", "deny", "typo"):
            result = self.run_script(stage)
            self.assertEqual(result.returncode, 2, stage)
            self.assertFalse((self.capture / "args").exists(), stage)

    def test_a_failing_stage_fails_the_script(self) -> None:
        self.assertEqual(self.run_script("fmt", status=7).returncode, 7)


if __name__ == "__main__":
    unittest.main()
