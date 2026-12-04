#!/usr/bin/env python3
"""Check front-end npm dependency licenses against deny.toml (NW-10 / NWS-G5).

Reads the base `[licenses].allow` list from `person/person-service-with-axum/deny.toml`
and layers the audited npm additions and per-package clarifications from
`ci/front-end-license-policy.json`.

Every installed package in each front-end's `node_modules` (including all
`@lilydesignsystem/*` packages) must satisfy the allow-list via strict SPDX
expression evaluation (`OR` passes if either side is allowed; `AND` passes only
if both sides are allowed; missing, `UNLICENSED`, or unclarified `SEE LICENSE IN`
declarations fail closed).

Exit codes:
  0  Every checked front-end and dependency passed.
  1  One or more violations, missing node_modules, or discovery failure.
  2  Policy or CLI invocation error.
"""

from __future__ import annotations

import argparse
import dataclasses
import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from typing import Any


class ParseError(ValueError):
    """Raised when an SPDX license expression cannot be parsed cleanly."""


@dataclasses.dataclass(frozen=True)
class Violation:
    """One non-compliant or unreadable npm package license."""

    front_end: str
    package: str
    version: str
    license_expr: str
    reason: str


@dataclasses.dataclass(frozen=True)
class FrontEndReport:
    """Audit summary for one front-end project."""

    front_end: str
    packages_checked: int
    lily_packages_checked: int
    violations: list[Violation]

    @property
    def ok(self) -> bool:
        return not self.violations


_TOKEN_RE = re.compile(r"\s*(\(|\)|[A-Za-z0-9.\-+]+)\s*")
_SEE_LICENSE_RE = re.compile(r"^SEE\s+LICENSE\s+IN\s+(.+)$", re.IGNORECASE)


def _tokenize_spdx(expr: str) -> list[str]:
    tokens: list[str] = []
    pos = 0
    while pos < len(expr):
        m = _TOKEN_RE.match(expr, pos)
        if not m:
            raise ParseError(f"unexpected character near {expr[pos:pos + 20]!r}")
        tokens.append(m.group(1))
        pos = m.end()
    if not tokens:
        raise ParseError("empty license expression")
    return tokens


class _SpdxParser:
    """Recursive-descent SPDX 2.x expression evaluator (`WITH` > `AND` > `OR`)."""

    def __init__(self, tokens: list[str], allowed: frozenset[str]) -> None:
        self.tokens = tokens
        self.allowed = allowed
        self.idx = 0

    def _peek(self) -> str | None:
        return self.tokens[self.idx] if self.idx < len(self.tokens) else None

    def _consume(self) -> str:
        tok = self.tokens[self.idx]
        self.idx += 1
        return tok

    def parse(self) -> tuple[bool, list[str]]:
        ok, rejected = self._parse_or()
        if self._peek() is not None:
            raise ParseError(f"unexpected trailing token {self._peek()!r}")
        return ok, rejected

    def _parse_or(self) -> tuple[bool, list[str]]:
        left_ok, left_rej = self._parse_and()
        branches_ok = [left_ok]
        branches_rej = list(left_rej)
        while self._peek() == "OR":
            self._consume()
            right_ok, right_rej = self._parse_and()
            branches_ok.append(right_ok)
            branches_rej.extend(right_rej)
        if any(branches_ok):
            return True, []
        return False, sorted(set(branches_rej))

    def _parse_and(self) -> tuple[bool, list[str]]:
        ok, rejected = self._parse_atom()
        all_ok = ok
        all_rej = list(rejected)
        while self._peek() == "AND":
            self._consume()
            r_ok, r_rej = self._parse_atom()
            all_ok = all_ok and r_ok
            all_rej.extend(r_rej)
        if all_ok:
            return True, []
        return False, sorted(set(all_rej))

    def _parse_atom(self) -> tuple[bool, list[str]]:
        tok = self._peek()
        if tok is None:
            raise ParseError("unexpected end of expression")
        if tok == "(":
            self._consume()
            inner_ok, inner_rej = self._parse_or()
            if self._peek() != ")":
                raise ParseError("missing closing ')'")
            self._consume()
            return inner_ok, inner_rej
        if tok in (")", "AND", "OR", "WITH"):
            raise ParseError(f"unexpected operator/delimiter {tok!r}")
        ident = self._consume()
        if self._peek() == "WITH":
            self._consume()
            exc = self._peek()
            if exc is None or exc in ("(", ")", "AND", "OR", "WITH"):
                raise ParseError("expected exception identifier after WITH")
            self._consume()
            combined = f"{ident} WITH {exc}"
            if combined in self.allowed:
                return True, []
            return False, [combined]
        if ident in self.allowed:
            return True, []
        return False, [ident]


def evaluate_spdx(expr: str, allowed: frozenset[str]) -> tuple[bool, list[str]]:
    """Return `(is_allowed, unapproved_terms)` for a standard SPDX expression."""
    tokens = _tokenize_spdx(expr.strip())
    return _SpdxParser(tokens, allowed).parse()


def load_deny_allow_list(deny_toml: Path) -> set[str]:
    """Read `[licenses].allow` from a `cargo-deny` config file."""
    data = tomllib.loads(deny_toml.read_text(encoding="utf-8"))
    licenses = data.get("licenses")
    if not isinstance(licenses, dict) or not isinstance(licenses.get("allow"), list):
        raise ValueError(f"{deny_toml}: missing [licenses].allow list")
    allow: set[str] = set()
    for item in licenses["allow"]:
        if not isinstance(item, str) or not item.strip():
            raise ValueError(f"{deny_toml}: invalid license allow entry {item!r}")
        allow.add(item.strip())
    return allow


def load_policy(policy_path: Path, repo_root: Path, deny_override: Path | None) -> dict[str, Any]:
    """Load `ci/front-end-license-policy.json` and merge the `deny.toml` allow-list."""
    raw = json.loads(policy_path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ValueError(f"{policy_path}: expected top-level JSON object")
    deny_toml = deny_override if deny_override is not None else (repo_root / raw["deny_toml"])
    base_allow = load_deny_allow_list(deny_toml)

    extra_raw = raw.get("extra_allow", {})
    if not isinstance(extra_raw, dict):
        raise ValueError(f"{policy_path}: extra_allow must be a JSON object")
    extra_allow = {str(k).strip() for k in extra_raw if str(k).strip()}

    clarifications = raw.get("package_clarifications", {})
    if not isinstance(clarifications, dict):
        raise ValueError(f"{policy_path}: package_clarifications must be a JSON object")

    return {
        "deny_toml": deny_toml,
        "base_allow": frozenset(base_allow),
        "allowed": frozenset(base_allow | extra_allow),
        "package_clarifications": clarifications,
    }


def _extract_license_expr(manifest: dict[str, Any]) -> str | None:
    lic = manifest.get("license")
    if isinstance(lic, str):
        val = lic.strip()
        return val if val else None
    if isinstance(lic, dict):
        typ = lic.get("type")
        return typ.strip() if isinstance(typ, str) and typ.strip() else None
    licenses = manifest.get("licenses")
    if isinstance(licenses, list) and licenses:
        parts: list[str] = []
        for entry in licenses:
            if isinstance(entry, dict) and isinstance(entry.get("type"), str):
                parts.append(entry["type"].strip())
            elif isinstance(entry, str) and entry.strip():
                parts.append(entry.strip())
        if parts:
            return " OR ".join(parts)
    return None


def _iter_installed_packages(fe_dir: Path) -> list[tuple[str, str, str | None, Path]]:
    """Enumerate unique `(name, version, license_expr, pkg_dir)` inside `node_modules`."""
    nm_root = fe_dir / "node_modules"
    found: dict[tuple[str, str, str | None], Path] = {}

    def scan_node_modules_dir(nm_dir: Path) -> None:
        try:
            entries = sorted(nm_dir.iterdir())
        except OSError:
            return
        for entry in entries:
            if not entry.is_dir():
                continue
            if entry.name.startswith("."):
                continue
            if entry.name.startswith("@"):
                try:
                    scoped = sorted(entry.iterdir())
                except OSError:
                    continue
                for sub in scoped:
                    if sub.is_dir():
                        record_pkg(sub)
            else:
                record_pkg(entry)

    def record_pkg(pkg_dir: Path) -> None:
        manifest_path = pkg_dir / "package.json"
        if not manifest_path.is_file():
            return
        try:
            data = json.loads(manifest_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            return
        if not isinstance(data, dict):
            return
        name = data.get("name")
        version = data.get("version")
        if not isinstance(name, str) or not name.strip():
            return
        if not isinstance(version, str) or not version.strip():
            return
        expr = _extract_license_expr(data)
        found.setdefault((name.strip(), version.strip(), expr), pkg_dir)

    scan_node_modules_dir(nm_root)

    pnpm_dir = nm_root / ".pnpm"
    if pnpm_dir.is_dir():
        for root, dirnames, _ in os.walk(pnpm_dir):
            root_path = Path(root)
            if root_path.name == "node_modules":
                scan_node_modules_dir(root_path)
                dirnames[:] = []

    return [(name, ver, expr, pkg_dir) for (name, ver, expr), pkg_dir in sorted(found.items())]


def check_package_license(
    *,
    front_end: str,
    name: str,
    version: str,
    license_expr: str | None,
    pkg_dir: Path,
    policy: dict[str, Any],
) -> Violation | None:
    """Validate one installed package's license against the policy."""
    if not license_expr:
        return Violation(
            front_end=front_end,
            package=name,
            version=version,
            license_expr="<missing>",
            reason="package.json declares no license field",
        )
    if license_expr.strip().upper() == "UNLICENSED":
        return Violation(
            front_end=front_end,
            package=name,
            version=version,
            license_expr=license_expr,
            reason="package declares UNLICENSED",
        )

    clarification = policy["package_clarifications"].get(name)
    effective_allowed: frozenset[str] = policy["allowed"]
    if isinstance(clarification, dict) and isinstance(clarification.get("extra_allow"), list):
        effective_allowed = effective_allowed | frozenset(
            str(item).strip() for item in clarification["extra_allow"] if str(item).strip()
        )

    see_match = _SEE_LICENSE_RE.match(license_expr.strip())
    if see_match:
        rel_file = see_match.group(1).strip()
        if not isinstance(clarification, dict) or clarification.get("see_license_file") != rel_file:
            return Violation(
                front_end=front_end,
                package=name,
                version=version,
                license_expr=license_expr,
                reason="unclarified SEE LICENSE IN reference",
            )
        candidate = (pkg_dir / rel_file).resolve()
        try:
            candidate.relative_to(pkg_dir.resolve())
        except ValueError:
            return Violation(
                front_end=front_end,
                package=name,
                version=version,
                license_expr=license_expr,
                reason=f"license path escapes package directory: {rel_file}",
            )
        if not candidate.is_file():
            return Violation(
                front_end=front_end,
                package=name,
                version=version,
                license_expr=license_expr,
                reason=f"referenced license file not found: {rel_file}",
            )
        text = candidate.read_text(encoding="utf-8", errors="replace")
        req_substrings = clarification.get("require_substrings", [])
        if not all(sub in text for sub in req_substrings):
            return Violation(
                front_end=front_end,
                package=name,
                version=version,
                license_expr=license_expr,
                reason=f"{rel_file} does not match expected verified license text",
            )
        resolved = clarification.get("resolved_spdx", "")
        if resolved not in effective_allowed:
            return Violation(
                front_end=front_end,
                package=name,
                version=version,
                license_expr=license_expr,
                reason=f"resolved license {resolved!r} is not in allow-list",
            )
        return None

    try:
        allowed_ok, rejected = evaluate_spdx(license_expr, effective_allowed)
    except ParseError as exc:
        return Violation(
            front_end=front_end,
            package=name,
            version=version,
            license_expr=license_expr,
            reason=f"cannot parse license expression ({exc})",
        )

    if not allowed_ok:
        return Violation(
            front_end=front_end,
            package=name,
            version=version,
            license_expr=license_expr,
            reason=f"disallowed license identifier(s): {', '.join(rejected)}",
        )
    return None


def check_front_end(fe_path: Path, display_name: str, policy: dict[str, Any]) -> FrontEndReport:
    """Audit all installed packages inside one front-end project directory."""
    if not (fe_path / "node_modules").is_dir():
        return FrontEndReport(
            front_end=display_name,
            packages_checked=0,
            lily_packages_checked=0,
            violations=[
                Violation(
                    front_end=display_name,
                    package="<node_modules>",
                    version="-",
                    license_expr="-",
                    reason="node_modules directory missing; run pnpm install first",
                )
            ],
        )

    packages = _iter_installed_packages(fe_path)
    if not packages:
        return FrontEndReport(
            front_end=display_name,
            packages_checked=0,
            lily_packages_checked=0,
            violations=[
                Violation(
                    front_end=display_name,
                    package="<node_modules>",
                    version="-",
                    license_expr="-",
                    reason="no installed npm packages discovered under node_modules",
                )
            ],
        )

    violations: list[Violation] = []
    lily_count = 0
    for name, version, expr, pkg_dir in packages:
        if name.startswith("@lilydesignsystem/"):
            lily_count += 1
        v = check_package_license(
            front_end=display_name,
            name=name,
            version=version,
            license_expr=expr,
            pkg_dir=pkg_dir,
            policy=policy,
        )
        if v is not None:
            violations.append(v)

    return FrontEndReport(
        front_end=display_name,
        packages_checked=len(packages),
        lily_packages_checked=lily_count,
        violations=violations,
    )


def discover_front_ends(repo_root: Path) -> list[str]:
    """Run scripts/ci-front-ends.sh fail-closed to list every front-end directory."""
    script = repo_root / "scripts" / "ci-front-ends.sh"
    res = subprocess.run(
        [str(script)],
        cwd=repo_root,
        check=False,
        capture_output=True,
        text=True,
    )
    if res.returncode != 0:
        raise RuntimeError(
            f"{script} failed with exit {res.returncode}: {res.stderr.strip()}"
        )
    paths = [line.strip() for line in res.stdout.splitlines() if line.strip()]
    if not paths:
        raise RuntimeError(f"{script} returned zero front-end projects")
    return paths


def main(argv: list[str] | None = None) -> int:
    repo_root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(
        description="Audit front-end npm dependency licenses against deny.toml."
    )
    parser.add_argument(
        "front_ends",
        nargs="*",
        help="Front-end directories to inspect (default: all via scripts/ci-front-ends.sh).",
    )
    parser.add_argument(
        "--policy",
        type=Path,
        default=repo_root / "ci" / "front-end-license-policy.json",
        help="Path to front-end license policy JSON.",
    )
    parser.add_argument(
        "--deny-toml",
        type=Path,
        default=None,
        help="Override base deny.toml path.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit machine-readable JSON summary.",
    )
    args = parser.parse_args(argv)

    try:
        policy = load_policy(args.policy, repo_root, args.deny_toml)
    except Exception as exc:
        print(f"error loading license policy: {exc}", file=sys.stderr)
        return 2

    try:
        targets = args.front_ends if args.front_ends else discover_front_ends(repo_root)
    except Exception as exc:
        print(f"error discovering front-ends: {exc}", file=sys.stderr)
        return 1

    reports: list[FrontEndReport] = []
    for target in targets:
        target_path = Path(target)
        fe_path = target_path if target_path.is_absolute() else (repo_root / target_path)
        if not fe_path.is_dir():
            # Fallback to relative to CWD when invoked inside a subdir like `.`
            fe_path = target_path.resolve()
        display_name = (
            os.path.relpath(fe_path, repo_root)
            if fe_path.is_relative_to(repo_root)
            else str(fe_path)
        )
        reports.append(check_front_end(fe_path, display_name, policy))

    all_ok = all(r.ok for r in reports)
    if args.json:
        payload = {
            "ok": all_ok,
            "deny_toml": str(policy["deny_toml"]),
            "front_ends": [
                {
                    "front_end": r.front_end,
                    "packages_checked": r.packages_checked,
                    "lily_packages_checked": r.lily_packages_checked,
                    "violations": [dataclasses.asdict(v) for v in r.violations],
                }
                for r in reports
            ],
        }
        print(json.dumps(payload, indent=2))
    else:
        for r in reports:
            status = "PASS" if r.ok else "FAIL"
            print(
                f"{status} {r.front_end}: {r.packages_checked} packages checked "
                f"({r.lily_packages_checked} Lily packages)"
            )
            for v in r.violations:
                print(
                    f"  VIOLATION {v.package}@{v.version} [{v.license_expr}]: {v.reason}",
                    file=sys.stderr,
                )

    return 0 if all_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
