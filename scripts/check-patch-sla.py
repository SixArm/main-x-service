#!/usr/bin/env python3
"""Validate patch SLA policy, advisory waivers, and time-to-patch records (NW-9).

Python 3 standard library only (no third-party packages; uses stdlib ``tomllib``).
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from datetime import date, datetime, timezone
import json
import os
from pathlib import Path
import sys
import tomllib
from typing import Any


VALID_SEVERITIES = frozenset({"critical", "high", "medium", "low", "unmaintained"})
VALID_STATUSES = frozenset({"patched", "removed", "waived", "open"})
PRUNED_DIRECTORIES = frozenset({"target", "node_modules"})


@dataclass(frozen=True)
class AdvisoryMetric:
    advisory_id: str
    package: str
    severity: str
    status: str
    published_date: date
    detected_date: date
    resolved_date: date | None
    review_by: date | None
    remediation_commit: str | None
    sla_days: int
    time_to_patch_days: int | None
    days_from_publication: int | None
    age_days: int | None


@dataclass(frozen=True)
class SlaCheckResult:
    metrics: tuple[AdvisoryMetric, ...]
    sla_breaches: tuple[str, ...]
    expired_waivers: tuple[str, ...]
    unregistered_ignores: tuple[str, ...]

    @property
    def passed(self) -> bool:
        return (
            not self.sla_breaches
            and not self.expired_waivers
            and not self.unregistered_ignores
        )

    @property
    def exit_code(self) -> int:
        return 0 if self.passed else 1


def _parse_iso_date(raw: Any, label: str) -> date:
    if not isinstance(raw, str) or not raw.strip():
        raise ValueError(f"missing or non-string ISO date for {label}")
    try:
        return date.fromisoformat(raw.strip())
    except ValueError as exc:
        raise ValueError(f"invalid ISO date for {label}: {raw!r} ({exc})") from exc


def _require_str(mapping: dict[str, Any], key: str, context: str) -> str:
    val = mapping.get(key)
    if not isinstance(val, str) or not val.strip():
        raise ValueError(f"{context}: missing non-empty {key!r}")
    return val.strip()


def load_register(register_path: Path) -> tuple[dict[str, int], list[dict[str, Any]]]:
    """Load and validate ``ci/advisory-register.json``."""
    try:
        data = json.loads(register_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise ValueError(f"cannot read advisory register {register_path}: {exc}") from exc

    if not isinstance(data, dict):
        raise ValueError(f"advisory register {register_path} must be a JSON object")

    sla_raw = data.get("sla_days")
    if not isinstance(sla_raw, dict):
        raise ValueError("advisory register missing 'sla_days' object")

    sla_days: dict[str, int] = {}
    for sev in VALID_SEVERITIES:
        val = sla_raw.get(sev)
        if not isinstance(val, int) or isinstance(val, bool) or val <= 0:
            raise ValueError(f"sla_days[{sev!r}] must be a positive integer, got {val!r}")
        sla_days[sev] = val

    advisories = data.get("advisories")
    if not isinstance(advisories, list) or not advisories:
        raise ValueError("advisory register 'advisories' must be a non-empty list")

    return sla_days, advisories


def find_deny_files(repo_root: Path) -> list[Path]:
    """Every ``deny.toml`` under ``repo_root``, outside build output.

    Build directories are pruned, not filtered afterwards: a built checkout
    holds hundreds of thousands of files under ``target``.
    """
    found: list[Path] = []
    for directory, subdirectories, files in os.walk(repo_root):
        subdirectories[:] = [d for d in subdirectories if d not in PRUNED_DIRECTORIES]
        if "deny.toml" in files:
            found.append(Path(directory) / "deny.toml")
    return sorted(found)


def collect_repo_ignored_ids(repo_root: Path) -> dict[str, set[str]]:
    """Return mapping ``ignored_id -> {source_paths}`` across ``deny.toml`` and container scan policy."""
    ignored: dict[str, set[str]] = {}

    for deny_file in find_deny_files(repo_root):
        rel = deny_file.relative_to(repo_root).as_posix()
        parsed = tomllib.loads(deny_file.read_text(encoding="utf-8"))
        adv_section = parsed.get("advisories")
        if not isinstance(adv_section, dict):
            continue
        for entry in adv_section.get("ignore", ()):
            adv_id: str | None = None
            if isinstance(entry, str):
                adv_id = entry.strip()
            elif isinstance(entry, dict) and isinstance(entry.get("id"), str):
                adv_id = entry["id"].strip()
            if adv_id:
                ignored.setdefault(adv_id, set()).add(rel)

    container_policy = repo_root / "ci" / "container-scan-ignore.json"
    if container_policy.is_file():
        rel = container_policy.relative_to(repo_root).as_posix()
        policy = json.loads(container_policy.read_text(encoding="utf-8"))
        for entry in policy.get("ignored_vulnerabilities", ()):
            if isinstance(entry, dict) and isinstance(entry.get("id"), str):
                vuln_id = entry["id"].strip()
                if vuln_id:
                    ignored.setdefault(vuln_id, set()).add(rel)

    return ignored


def evaluate_register(
    register_path: Path,
    *,
    today: date | None = None,
    repo_root: Path | None = None,
) -> SlaCheckResult:
    """Validate SLA compliance, waiver expiry, and repo ignore coverage."""
    ref_today = today or datetime.now(timezone.utc).date()
    sla_days, advisories = load_register(register_path)

    seen_ids: set[str] = set()
    metrics: list[AdvisoryMetric] = []
    sla_breaches: list[str] = []
    expired_waivers: list[str] = []

    for idx, entry in enumerate(advisories):
        if not isinstance(entry, dict):
            raise ValueError(f"advisories[{idx}] must be an object")
        adv_id = _require_str(entry, "id", f"advisories[{idx}]")
        if adv_id in seen_ids:
            raise ValueError(f"duplicate advisory id {adv_id!r}")
        seen_ids.add(adv_id)

        aliases = entry.get("aliases", [])
        if not isinstance(aliases, list) or not all(isinstance(a, str) for a in aliases):
            raise ValueError(f"{adv_id}: 'aliases' must be a list of strings")
        seen_ids.update(a.strip() for a in aliases if a.strip())

        package = _require_str(entry, "package", adv_id)
        severity = _require_str(entry, "severity", adv_id).lower()
        if severity not in VALID_SEVERITIES:
            raise ValueError(f"{adv_id}: invalid severity {severity!r}")

        status = _require_str(entry, "status", adv_id).lower()
        if status not in VALID_STATUSES:
            raise ValueError(f"{adv_id}: invalid status {status!r}")

        _require_str(entry, "rationale", adv_id)
        pub_date = _parse_iso_date(entry.get("published_date"), f"{adv_id}.published_date")
        det_date = _parse_iso_date(entry.get("detected_date"), f"{adv_id}.detected_date")

        sla_window = sla_days[severity]
        res_date: date | None = None
        review_by: date | None = None
        remediation_commit: str | None = None
        ttp_days: int | None = None
        from_pub_days: int | None = None
        age_days: int | None = None

        if status in {"patched", "removed"}:
            res_date = _parse_iso_date(entry.get("resolved_date"), f"{adv_id}.resolved_date")
            remediation_commit = _require_str(entry, "remediation_commit", adv_id)
            ttp_days = (res_date - det_date).days
            from_pub_days = (res_date - pub_date).days
            if ttp_days < 0:
                raise ValueError(f"{adv_id}: resolved_date precedes detected_date")
            if ttp_days > sla_window:
                sla_breaches.append(
                    f"{adv_id} ({package}, {severity}) took {ttp_days}d > {sla_window}d SLA"
                )
        elif status == "waived":
            if entry.get("resolved_date") is not None:
                res_date = _parse_iso_date(entry.get("resolved_date"), f"{adv_id}.resolved_date")
                ttp_days = (res_date - det_date).days
                from_pub_days = (res_date - pub_date).days
            if entry.get("remediation_commit") is not None:
                remediation_commit = _require_str(entry, "remediation_commit", adv_id)
            review_by = _parse_iso_date(entry.get("review_by"), f"{adv_id}.review_by")
            if review_by < ref_today:
                expired_waivers.append(
                    f"{adv_id} ({package}, {severity}) waiver review_by={review_by.isoformat()} < {ref_today.isoformat()}"
                )
        else:
            age_days = (ref_today - det_date).days
            if age_days > sla_window:
                sla_breaches.append(
                    f"{adv_id} ({package}, {severity}) is open {age_days}d > {sla_window}d SLA"
                )

        metrics.append(
            AdvisoryMetric(
                advisory_id=adv_id,
                package=package,
                severity=severity,
                status=status,
                published_date=pub_date,
                detected_date=det_date,
                resolved_date=res_date,
                review_by=review_by,
                remediation_commit=remediation_commit,
                sla_days=sla_window,
                time_to_patch_days=ttp_days,
                days_from_publication=from_pub_days,
                age_days=age_days,
            )
        )

    unregistered: list[str] = []
    if repo_root is not None:
        ignored = collect_repo_ignored_ids(repo_root)
        for adv_id, sources in sorted(ignored.items()):
            if adv_id not in seen_ids:
                sample = ", ".join(sorted(sources)[:3])
                more = f" (+{len(sources) - 3} more)" if len(sources) > 3 else ""
                unregistered.append(f"{adv_id} in {sample}{more}")

    return SlaCheckResult(
        metrics=tuple(metrics),
        sla_breaches=tuple(sla_breaches),
        expired_waivers=tuple(expired_waivers),
        unregistered_ignores=tuple(unregistered),
    )


def render_summary(result: SlaCheckResult) -> str:
    lines = [
        f"Patch SLA register: {len(result.metrics)} advisories evaluated "
        f"(breaches={len(result.sla_breaches)}, "
        f"expired_waivers={len(result.expired_waivers)}, "
        f"unregistered_ignores={len(result.unregistered_ignores)})"
    ]
    for m in result.metrics:
        if m.time_to_patch_days is not None:
            timing = f"resolved_in={m.time_to_patch_days}d/{m.sla_days}d"
        elif m.age_days is not None:
            timing = f"open_age={m.age_days}d/{m.sla_days}d"
        else:
            timing = f"sla={m.sla_days}d"
        review = f" review_by={m.review_by.isoformat()}" if m.review_by else ""
        commit = f" commit={m.remediation_commit}" if m.remediation_commit else ""
        lines.append(
            f"  - {m.advisory_id} [{m.severity}/{m.status}] {m.package}: {timing}{review}{commit}"
        )
    if result.sla_breaches:
        lines.append("SLA breaches:")
        lines.extend(f"  - {b}" for b in result.sla_breaches)
    if result.expired_waivers:
        lines.append("Expired waivers:")
        lines.extend(f"  - {w}" for w in result.expired_waivers)
    if result.unregistered_ignores:
        lines.append("Unregistered deny.toml / container-scan ignores:")
        lines.extend(f"  - {u}" for u in result.unregistered_ignores)
    lines.append(f"Verdict: {'PASS' if result.passed else 'FAIL'}")
    return "\n".join(lines)


def render_markdown(result: SlaCheckResult) -> str:
    rows = [
        "| ID | Package | Severity | SLA | Detected | Resolved / Triaged | Time to resolve | Review by | Commit | Status |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ]
    for m in result.metrics:
        resolved = m.resolved_date.isoformat() if m.resolved_date else "—"
        ttp = f"{m.time_to_patch_days} d" if m.time_to_patch_days is not None else "—"
        review = m.review_by.isoformat() if m.review_by else "—"
        commit = f"`{m.remediation_commit}`" if m.remediation_commit else "—"
        rows.append(
            f"| `{m.advisory_id}` | `{m.package}` | {m.severity} | {m.sla_days} d | "
            f"{m.detected_date.isoformat()} | {resolved} | {ttp} | {review} | {commit} | {m.status} |"
        )
    return "\n".join(rows)


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    default_root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(
        description="Verify Patch SLA compliance and advisory register completeness (NW-9)."
    )
    parser.add_argument(
        "--register",
        type=Path,
        default=default_root / "ci" / "advisory-register.json",
        help="Path to advisory-register.json",
    )
    parser.add_argument(
        "--today",
        help="Override UTC date (YYYY-MM-DD) for deterministic checks",
    )
    parser.add_argument(
        "--no-repo-cross-check",
        action="store_true",
        help="Skip checking that every deny.toml / container-scan ignore appears in the register",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit machine-readable JSON summary",
    )
    parser.add_argument(
        "--markdown",
        action="store_true",
        help="Emit Markdown table of the advisory register",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    repo_root = None if args.no_repo_cross_check else Path(__file__).resolve().parent.parent
    try:
        today = date.fromisoformat(args.today) if args.today else None
        result = evaluate_register(args.register, today=today, repo_root=repo_root)
    except ValueError as exc:
        print(f"patch SLA configuration error: {exc}", file=sys.stderr)
        return 2

    if args.json:
        payload = {
            "passed": result.passed,
            "sla_breaches": list(result.sla_breaches),
            "expired_waivers": list(result.expired_waivers),
            "unregistered_ignores": list(result.unregistered_ignores),
            "advisories": [
                {
                    "id": m.advisory_id,
                    "package": m.package,
                    "severity": m.severity,
                    "status": m.status,
                    "sla_days": m.sla_days,
                    "time_to_patch_days": m.time_to_patch_days,
                    "days_from_publication": m.days_from_publication,
                    "age_days": m.age_days,
                    "remediation_commit": m.remediation_commit,
                }
                for m in result.metrics
            ],
        }
        print(json.dumps(payload, indent=2))
    elif args.markdown:
        print(render_markdown(result))
    else:
        print(render_summary(result))

    return result.exit_code


if __name__ == "__main__":
    raise SystemExit(main())
