#!/usr/bin/env python3
"""Every metric the example alert rules name is declared by a service.

A renamed metric would otherwise leave its alert silently dead. This checks
the name only, not that the service ever updates it.
"""

from __future__ import annotations

import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RULES = ROOT / "examples" / "prometheus" / "mxi-alerts.yml"


def declared_names() -> set[str]:
    """Metric names quoted in service sources."""
    listed = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "*/src/*.rs"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    ).stdout.splitlines()
    names: set[str] = set()
    for name in listed:
        path = ROOT / name
        if path.is_file():
            text = path.read_text(encoding="utf-8")
            names.update(re.findall(r'"([a-z][a-z0-9_]+)"', text))
    return names


def referenced() -> list[str]:
    """Metric selectors in the rules: bare names and `__name__` patterns."""
    text = RULES.read_text(encoding="utf-8")
    found = []
    for pattern in re.findall(r'__name__=~"([^"]+)"', text):
        found += pattern.split("|")
    found += re.findall(r"\blink_graph_[a-z_]+", text)
    return sorted(set(found))


class AlertRuleTests(unittest.TestCase):
    def test_every_referenced_metric_is_declared(self) -> None:
        names = declared_names()
        wanted = referenced()
        self.assertGreaterEqual(len(wanted), 10, wanted)
        for pattern in wanted:
            with self.subTest(metric=pattern):
                self.assertTrue(
                    any(re.fullmatch(pattern, name) for name in names), pattern
                )


if __name__ == "__main__":
    unittest.main()
