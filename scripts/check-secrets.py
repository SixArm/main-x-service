#!/usr/bin/env python3
"""Fail when a file that is, or could be, committed holds a credential.

Scans the working tree's tracked files and untracked files that git does not
ignore, for credential formats that are recognisable on sight. It never prints
the matched text, only the file, line and rule: CI logs are widely readable.

It does not read git history, and it cannot see a secret with no fixed shape
(a database password, a random signing key). `ci/secret-scan-allow.txt` holds
`<rule> <path>` lines for deliberate examples.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ALLOW = "ci/secret-scan-allow.txt"

RULES = {
    # A key header followed by key material, not a header named in prose.
    "private-key": r"-----BEGIN (?:[A-Z]+ )*PRIVATE KEY(?: BLOCK)?-----"
    r"(?:\\n|\s)+(?:[A-Za-z0-9-]+: [^\n]*\n\s*)*[A-Za-z0-9+/]{32,}",
    "github-token": r"\bgh[pousr]_[A-Za-z0-9]{36,}|\bgithub_pat_[A-Za-z0-9_]{60,}",
    "npm-token": r"\bnpm_[A-Za-z0-9]{36}\b",
    "api-secret-key": r"\bsk-(?:proj-|ant-|svcacct-|admin-)?"
    r"(?=[A-Za-z_-]*[0-9])[A-Za-z0-9_-]{32,}",
    "aws-access-key": r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
    "slack-token": r"\bxox[abprs]-[A-Za-z0-9-]{20,}",
    "google-api-key": r"\bAIza[0-9A-Za-z_-]{35}",
    "stripe-live-key": r"\b[sr]k_live_[A-Za-z0-9]{20,}",
}
PATTERNS = {name: re.compile(rule) for name, rule in RULES.items()}


def findings(text: str) -> list[tuple[str, int]]:
    """`(rule, line)` for each match in `text`."""
    return sorted(
        (name, text.count("\n", 0, match.start()) + 1)
        for name, pattern in PATTERNS.items()
        for match in pattern.finditer(text)
    )


def committable_files(root: Path) -> list[str]:
    listed = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=root,
        check=True,
        capture_output=True,
    ).stdout
    return sorted({p.decode("utf-8", "surrogateescape") for p in listed.split(b"\0") if p})


def allowed(root: Path) -> set[tuple[str, str]]:
    path = root / ALLOW
    if not path.is_file():
        return set()
    entries = set()
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            rule, name = line.split(maxsplit=1)
            entries.add((rule, name.strip()))
    return entries


def scan(root: Path) -> list[str]:
    """One message per problem; an unused allow entry is a problem too."""
    allow = allowed(root)
    used = set()
    problems = []
    for name in committable_files(root):
        path = root / name
        if path.is_symlink() or not path.is_file():
            continue
        data = path.read_bytes()
        if b"\0" in data[:8192]:
            continue
        for rule, line in findings(data.decode("utf-8", "replace")):
            if (rule, name) in allow:
                used.add((rule, name))
            else:
                problems.append(f"{name}:{line}: {rule}")
    problems += [f"{ALLOW}: unused entry: {r} {n}" for r, n in sorted(allow - used)]
    return problems


def main() -> int:
    problems = scan(Path(__file__).resolve().parent.parent)
    for problem in problems:
        print(f"  {problem}", file=sys.stderr)
    if problems:
        return 1
    print("  ok: none")
    return 0


if __name__ == "__main__":
    sys.exit(main())
