#!/usr/bin/env python3
"""Every service has a Dockerfile that copies the local crates it needs."""

from __future__ import annotations

import importlib.util
import os
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SERVICES = sorted(p.parent for p in ROOT.glob("*/*-service-with-*/Cargo.toml"))


def local_dependencies(crate: Path) -> set[Path]:
    """The path dependencies a release build reads, followed transitively."""
    manifest = tomllib.loads((crate / "Cargo.toml").read_text(encoding="utf-8"))
    found: set[Path] = set()
    for table in ("dependencies", "build-dependencies"):
        for spec in manifest.get(table, {}).values():
            if isinstance(spec, dict) and "path" in spec:
                dependency = Path(os.path.normpath(crate / spec["path"]))
                found |= {dependency} | local_dependencies(dependency)
    return found


class ServiceImageTests(unittest.TestCase):
    def test_every_service_has_a_dockerfile(self) -> None:
        self.assertGreater(len(SERVICES), 0)
        missing = [
            str(s.relative_to(ROOT))
            for s in SERVICES
            if not (s / "Dockerfile").is_file()
        ]
        self.assertEqual(missing, [])

    def test_each_dockerfile_copies_the_local_crates_it_builds(self) -> None:
        for service in SERVICES:
            dockerfile = service / "Dockerfile"
            if not dockerfile.is_file():
                continue
            copied = {
                word.rstrip("/")
                for line in dockerfile.read_text(encoding="utf-8").splitlines()
                if line.startswith("COPY ") and "--from=" not in line
                for word in line.split()[1:-1]
            }
            for dependency in local_dependencies(service):
                name = str(dependency.relative_to(ROOT))
                with self.subTest(service=str(service.relative_to(ROOT)), crate=name):
                    # The whole crate, or at least its manifest.
                    self.assertTrue(
                        name in copied or f"{name}/Cargo.toml" in copied, name
                    )

    def test_each_release_build_keeps_to_the_committed_lockfile(self) -> None:
        """Without `--locked` an image can ship versions no check ever saw."""
        for service in SERVICES:
            dockerfile = service / "Dockerfile"
            if not dockerfile.is_file():
                continue
            builds = [
                line
                for line in dockerfile.read_text(encoding="utf-8").splitlines()
                if line.startswith("RUN ") and "cargo build" in line
            ]
            with self.subTest(service=str(service.relative_to(ROOT))):
                self.assertTrue(builds)
                for line in builds:
                    self.assertIn("--locked", line)

    def test_every_service_image_has_a_smoke_check(self) -> None:
        path = ROOT / "scripts" / "image-smoke-test.py"
        spec = importlib.util.spec_from_file_location("image_smoke_test", path)
        smoke = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(smoke)
        images = {
            str(s.relative_to(ROOT)) for s in SERVICES if (s / "Dockerfile").is_file()
        }
        self.assertEqual(set(smoke.ROUTES), images)
        for crate in images:
            with self.subTest(service=crate):
                binary, port = smoke.dockerfile_boot(crate)
                self.assertTrue(binary.startswith("/app/"), binary)
                self.assertGreater(port, 0)


if __name__ == "__main__":
    unittest.main()
