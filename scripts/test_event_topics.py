#!/usr/bin/env python3
"""Every default event topic is one Fluvio accepts, and link-graph reads it."""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RELAYS = sorted(ROOT.glob("*/*-service-with-axum/src/relay.rs"))
# Fluvio's rule (`validate_resource_name`): lowercase letters, digits and
# hyphens, with no hyphen at either end.
VALID = re.compile(r"[a-z0-9]([a-z0-9-]*[a-z0-9])?")
DEFAULT = re.compile(r'unwrap_or_else\(\|\| "(mxi[^"]*)"\.to_string\(\)\)')


class EventTopicTests(unittest.TestCase):
    def test_each_default_topic_is_valid_and_named_for_its_entity(self) -> None:
        self.assertGreater(len(RELAYS), 0)
        for relay in RELAYS:
            entity = relay.parts[-4]
            with self.subTest(service=entity):
                topics = DEFAULT.findall(relay.read_text(encoding="utf-8"))
                self.assertEqual(len(topics), 1)
                self.assertRegex(topics[0], VALID)
                self.assertTrue(VALID.fullmatch(topics[0]), topics[0])
                # link-graph's `topic_for` of the same entity.
                self.assertEqual(topics[0], f"mxi-{entity}-events")


if __name__ == "__main__":
    unittest.main()
