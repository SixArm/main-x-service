#!/usr/bin/env python3
"""Each local Fluvio broker is pinned, sets itself up and can fail."""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
COMPOSES = sorted(ROOT.glob("*/*/compose.fluvio.yaml"))
DOCKERFILE = ROOT / "ci" / "fluvio" / "Dockerfile"
SETUP = ROOT / "ci" / "fluvio" / "setup.sh"
VALID = re.compile(r"[a-z0-9]([a-z0-9-]*[a-z0-9])?")


class FluvioComposeTests(unittest.TestCase):
    def test_the_cli_is_pinned_checked_and_matches_the_broker(self) -> None:
        text = DOCKERFILE.read_text(encoding="utf-8")
        version = re.search(r"releases/download/v([0-9.]+)/", text).group(1)
        self.assertIn("sha256sum -c", text)
        self.assertNotIn("| bash", text)
        for compose in COMPOSES:
            with self.subTest(compose=compose.parts[-2]):
                images = re.findall(
                    r"image: docker\.io/infinyon/fluvio:(\S+)",
                    compose.read_text(encoding="utf-8"),
                )
                self.assertEqual(images, [version, version])

    def test_setup_cannot_report_success_for_a_failure(self) -> None:
        text = SETUP.read_text(encoding="utf-8")
        self.assertIn("set -eu", text)
        self.assertNotIn("exit 0", text)
        for compose in COMPOSES:
            with self.subTest(compose=compose.parts[-2]):
                body = compose.read_text(encoding="utf-8")
                self.assertNotIn("exit 0", body)
                self.assertIn("context: ../../ci/fluvio", body)
                self.assertIn("../../ci/fluvio/setup.sh:/setup.sh:ro", body)

    def test_each_broker_makes_its_crates_topics_on_its_own_port(self) -> None:
        self.assertGreater(len(COMPOSES), 0)
        for compose in COMPOSES:
            crate = compose.parts[-2]
            body = compose.read_text(encoding="utf-8")
            with self.subTest(compose=crate):
                topics = re.search(r'TOPICS: "([^"]+)"', body).group(1).split()
                for topic in topics:
                    self.assertTrue(VALID.fullmatch(topic), topic)
                if not crate.startswith("link-graph"):
                    entity = compose.parts[-3]
                    self.assertEqual(
                        topics,
                        [f"mxi-{entity}-events", f"mxi-{entity}-events-test"],
                    )
                port = re.search(r'SPU_PUBLIC: "[0-9.]+:(\d+)"', body).group(1)
                self.assertIn(f'- "{port}:9010"', body)

    def test_link_graph_gets_every_topic_it_consumes(self) -> None:
        compose = ROOT / "link/link-graph-service-with-axum/compose.fluvio.yaml"
        body = compose.read_text(encoding="utf-8")
        topics = re.search(r'TOPICS: "([^"]+)"', body).group(1).split()
        source = (ROOT / "link/entity-ref-rust-crate/src").rglob("*.rs")
        tokens: set[str] = set()
        for path in source:
            tokens.update(
                re.findall(
                    r'EntityType::\w+ => "([a-z_]+)"',
                    path.read_text(encoding="utf-8"),
                )
            )
        self.assertGreater(len(tokens), 9)
        self.assertEqual(
            set(topics), {f"mxi-{t.replace('_', '-')}-events" for t in tokens}
        )


if __name__ == "__main__":
    unittest.main()
