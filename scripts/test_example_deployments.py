#!/usr/bin/env python3
"""The example stacks and crate workflows carry what the services need."""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
COMPOSE = ROOT / "examples" / "compose"
STACKS = [COMPOSE / "single-service.yml", COMPOSE / "full-family.yml"]
# Required, with no default: a key in this repository would sign for anyone.
REQUIRED_KEY = re.compile(r"^      CURSOR_KEY: \$\{CURSOR_KEY:\?[^}]+\}$", re.M)


# spec/post-quantum-cryptography/main-x-service.md: the hybrid group first.
SSL_GROUPS = (
    'command: ["postgres", "-c", "ssl_groups=X25519MLKEM768:X25519:prime256v1"]'
)


def service_blocks(text: str) -> dict[str, str]:
    """Each two-space-indented mapping under `services:`, by name."""
    body = re.split(r"\n(?=[a-z])", text.split("\nservices:\n", 1)[1])[0]
    parts = re.split(r"^  ([a-z0-9-]+):.*\n", body, flags=re.M)
    return dict(zip(parts[1::2], parts[2::2]))


class ExampleDeploymentTests(unittest.TestCase):
    def test_a_service_that_signs_cursors_is_given_a_key(self) -> None:
        signing = {
            path.parts[-3].removesuffix("-service-with-axum")
            for path in ROOT.glob("*/*-service-with-axum/src/cursor_key.rs")
        }
        self.assertTrue(signing)
        checked = 0
        for stack in STACKS:
            for name, block in service_blocks(stack.read_text("utf-8")).items():
                entity = name.removesuffix("-service")
                if name == entity or entity not in signing:
                    continue
                checked += 1
                with self.subTest(stack=stack.name, service=name):
                    self.assertRegex(block, REQUIRED_KEY)
        self.assertGreater(checked, len(signing))

    def test_every_postgres_server_offers_the_hybrid_key_exchange(self) -> None:
        # PostgreSQL 18 offers classical groups only until told otherwise.
        checked = 0
        for stack in sorted(COMPOSE.glob("*.yml")):
            block = service_blocks(stack.read_text("utf-8")).get("postgres", "")
            if "image:" not in block:
                continue
            checked += 1
            with self.subTest(stack=stack.name):
                self.assertIn(SSL_GROUPS, block)
        self.assertEqual(checked, 3)

    def test_no_signing_seed_has_a_default_or_a_literal_value(self) -> None:
        required = re.compile(r"\$\{TOKEN_PRIVATE_KEY_SEED:\?[^}]+\}")
        found = 0
        for stack in sorted(COMPOSE.glob("*.yml")):
            for line in stack.read_text("utf-8").splitlines():
                key, separator, value = line.strip().partition(":")
                if key != "TOKEN_PRIVATE_KEY_SEED" or not separator:
                    continue
                found += 1
                with self.subTest(stack=stack.name):
                    self.assertRegex(value.strip(), required)
        self.assertGreater(found, 0)

    def test_the_development_stack_is_reachable_only_from_this_host(self) -> None:
        # It signs with the built-in development seed, which is public.
        text = (COMPOSE / "authentication-dev.yml").read_text("utf-8")
        ports = re.findall(r'^      - "([^"]*:\d+)"$', text, flags=re.M)
        self.assertEqual(ports, ["127.0.0.1:5150:5150"])

    def test_an_override_names_only_services_the_base_stack_has(self) -> None:
        base = service_blocks((COMPOSE / "full-family.yml").read_text("utf-8"))
        override = service_blocks((COMPOSE / "enforced.yml").read_text("utf-8"))
        self.assertTrue(override)
        self.assertEqual(sorted(set(override) - set(base)), [])

    def test_no_crate_workflow_uses_an_untagged_postgres(self) -> None:
        workflows = [
            path
            for pattern in ("*.yml", "*.yaml")
            for path in ROOT.glob(f"*/*/.github/workflows/{pattern}")
        ]
        self.assertTrue(workflows)
        for path in workflows:
            with self.subTest(workflow=str(path.relative_to(ROOT))):
                self.assertNotRegex(
                    path.read_text("utf-8"),
                    r"""(?m)^\s*image:\s*["']?postgres(:latest)?["']?\s*$""",
                )


if __name__ == "__main__":
    unittest.main()
