#!/usr/bin/env python3
"""Scan built service container images (or runtime base images) with Trivy.

Implements NW-8 (NWS-A2): fails closed on CRITICAL vulnerabilities across OS
(e.g. Debian 13 slim runtime base layer) and language packages, while reporting
HIGH findings as advisory and enforcing time-bound waivers in
``ci/container-scan-ignore.json``.

Python 3 standard library only (no third-party packages).
"""

from __future__ import annotations

import argparse
from collections import Counter
from dataclasses import dataclass
from datetime import date, datetime, timezone
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from typing import Any


VALID_SEVERITIES = frozenset({"CRITICAL", "HIGH", "MEDIUM", "LOW", "UNKNOWN"})


@dataclass(frozen=True)
class Waiver:
    vuln_id: str
    reason: str
    owner: str
    expires: date


@dataclass(frozen=True)
class ScanPolicy:
    fail_on_severities: frozenset[str]
    report_severities: tuple[str, ...]
    active_waivers: dict[str, Waiver]
    expired_waivers: tuple[Waiver, ...]


@dataclass(frozen=True)
class Finding:
    target: str
    result_class: str
    result_type: str
    pkg_name: str
    installed_version: str
    fixed_version: str
    vuln_id: str
    severity: str
    title: str


@dataclass(frozen=True)
class EvaluationResult:
    failing: tuple[Finding, ...]
    advisory: tuple[Finding, ...]
    waived: tuple[tuple[Finding, Waiver], ...]
    expired_waivers: tuple[Waiver, ...]

    @property
    def passed(self) -> bool:
        return not self.failing and not self.expired_waivers

    @property
    def exit_code(self) -> int:
        return 0 if self.passed else 1


def _strip_dockerfile_continuations(text: str) -> list[str]:
    """Join backslash-continued Dockerfile lines into logical instructions."""
    logical: list[str] = []
    buf: list[str] = []
    for raw_line in text.splitlines():
        stripped = raw_line.strip()
        if not buf and (not stripped or stripped.startswith("#")):
            continue
        if stripped.startswith("#") and buf:
            continue
        if raw_line.rstrip().endswith("\\"):
            buf.append(raw_line.rstrip()[:-1].strip())
        else:
            buf.append(stripped)
            logical.append(" ".join(part for part in buf if part).strip())
            buf.clear()
    if buf:
        logical.append(" ".join(part for part in buf if part).strip())
    return [line for line in logical if line]


def parse_final_stage_base_image(dockerfile_path: Path) -> str:
    """Return the image reference of the final ``FROM`` stage in a Dockerfile.

    Strips optional ``--platform=...`` flags and ``AS <stage>`` alias. Raises
    ``ValueError`` if no valid ``FROM`` instruction is present.
    """
    text = dockerfile_path.read_text(encoding="utf-8")
    last_image: str | None = None
    for line in _strip_dockerfile_continuations(text):
        tokens = line.split()
        if not tokens or tokens[0].upper() != "FROM":
            continue
        idx = 1
        while idx < len(tokens) and tokens[idx].startswith("--"):
            idx += 1
        if idx >= len(tokens):
            raise ValueError(f"{dockerfile_path}: malformed FROM instruction: {line!r}")
        last_image = tokens[idx]
    if not last_image:
        raise ValueError(f"{dockerfile_path}: no FROM instruction found")
    return last_image


def load_policy(policy_path: Path, today: date | None = None) -> ScanPolicy:
    """Load and validate ``ci/container-scan-ignore.json``."""
    ref_today = today or datetime.now(timezone.utc).date()
    try:
        raw = json.loads(policy_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise ValueError(f"cannot read scan policy {policy_path}: {exc}") from exc

    if not isinstance(raw, dict):
        raise ValueError(f"scan policy {policy_path} must be a JSON object")

    fail_raw = raw.get("fail_on_severities")
    if not isinstance(fail_raw, list) or not fail_raw:
        raise ValueError("fail_on_severities must be a non-empty list")
    fail_set: set[str] = set()
    for item in fail_raw:
        if not isinstance(item, str) or item.upper() not in VALID_SEVERITIES:
            raise ValueError(f"invalid severity in fail_on_severities: {item!r}")
        fail_set.add(item.upper())

    report_raw = raw.get("report_severities", ["CRITICAL", "HIGH"])
    if not isinstance(report_raw, list) or not report_raw:
        raise ValueError("report_severities must be a non-empty list")
    report_list: list[str] = []
    for item in report_raw:
        if not isinstance(item, str) or item.upper() not in VALID_SEVERITIES:
            raise ValueError(f"invalid severity in report_severities: {item!r}")
        sev = item.upper()
        if sev not in report_list:
            report_list.append(sev)
    for sev in sorted(fail_set):
        if sev not in report_list:
            report_list.insert(0, sev)

    waivers_raw = raw.get("ignored_vulnerabilities", [])
    if not isinstance(waivers_raw, list):
        raise ValueError("ignored_vulnerabilities must be a list")

    active: dict[str, Waiver] = {}
    expired: list[Waiver] = []
    for entry in waivers_raw:
        if not isinstance(entry, dict):
            raise ValueError(f"waiver entry must be an object: {entry!r}")
        vuln_id = _require_nonempty_str(entry, "id")
        reason = _require_nonempty_str(entry, "reason")
        owner = _require_nonempty_str(entry, "owner")
        expires_str = _require_nonempty_str(entry, "expires")
        try:
            expires = date.fromisoformat(expires_str)
        except ValueError as exc:
            raise ValueError(
                f"waiver {vuln_id!r} has invalid ISO expires date {expires_str!r}: {exc}"
            ) from exc
        waiver = Waiver(vuln_id=vuln_id, reason=reason, owner=owner, expires=expires)
        if expires < ref_today:
            expired.append(waiver)
        else:
            active[vuln_id] = waiver

    return ScanPolicy(
        fail_on_severities=frozenset(fail_set),
        report_severities=tuple(report_list),
        active_waivers=active,
        expired_waivers=tuple(expired),
    )


def _require_nonempty_str(mapping: dict[str, Any], key: str) -> str:
    val = mapping.get(key)
    if not isinstance(val, str) or not val.strip():
        raise ValueError(f"policy entry missing non-empty {key!r}")
    return val.strip()


def evaluate_trivy_report(report: dict[str, Any], policy: ScanPolicy) -> EvaluationResult:
    """Classify Trivy JSON report findings against ``ScanPolicy``."""
    results = report.get("Results") or []
    if not isinstance(results, list):
        raise ValueError("Trivy report 'Results' field must be a list")

    report_set = frozenset(policy.report_severities)
    failing: list[Finding] = []
    advisory: list[Finding] = []
    waived: list[tuple[Finding, Waiver]] = []

    for res in results:
        if not isinstance(res, dict):
            continue
        target = str(res.get("Target", "<unknown>"))
        result_class = str(res.get("Class", "unknown"))
        result_type = str(res.get("Type", "unknown"))
        vulns = res.get("Vulnerabilities") or []
        if not isinstance(vulns, list):
            continue
        for v in vulns:
            if not isinstance(v, dict):
                continue
            severity = str(v.get("Severity", "UNKNOWN")).upper()
            if severity not in report_set:
                continue
            finding = Finding(
                target=target,
                result_class=result_class,
                result_type=result_type,
                pkg_name=str(v.get("PkgName", "<unknown>")),
                installed_version=str(v.get("InstalledVersion", "")),
                fixed_version=str(v.get("FixedVersion", "")),
                vuln_id=str(v.get("VulnerabilityID", "<unknown>")),
                severity=severity,
                title=str(v.get("Title", "")),
            )
            waiver = policy.active_waivers.get(finding.vuln_id)
            if waiver is not None:
                waived.append((finding, waiver))
            elif severity in policy.fail_on_severities:
                failing.append(finding)
            else:
                advisory.append(finding)

    return EvaluationResult(
        failing=tuple(failing),
        advisory=tuple(advisory),
        waived=tuple(waived),
        expired_waivers=policy.expired_waivers,
    )


def detect_container_engine(preferred: str = "auto") -> str:
    """Resolve container CLI (``docker`` or ``podman``)."""
    choice = preferred.strip().lower()
    if choice in {"docker", "podman"}:
        if shutil.which(choice) is None:
            raise RuntimeError(f"container engine {choice!r} not found on PATH")
        return choice
    if choice != "auto":
        raise ValueError(f"unknown container engine {preferred!r} (expected auto, docker, podman)")
    for candidate in ("docker", "podman"):
        if shutil.which(candidate) is not None:
            return candidate
    raise RuntimeError("neither 'docker' nor 'podman' was found on PATH")


def make_throwaway_tag(crate: str, pid: int | None = None) -> str:
    sanitized = crate.replace("/", "-").replace("_", "-").strip("-").lower()
    proc_id = os.getpid() if pid is None else pid
    return f"mxi-scan-{sanitized}:ci-{proc_id}"


def save_command_for_engine(engine: str, tar_path: Path, tag: str) -> list[str]:
    if engine == "podman":
        return [engine, "save", "--format", "oci-archive", "-o", str(tar_path), tag]
    return [engine, "save", "-o", str(tar_path), tag]


def trivy_scan_command(
    *,
    severity_csv: str,
    output_json: Path,
    tar_path: Path | None = None,
    remote_image: str | None = None,
    skip_db_update: bool = False,
    offline_scan: bool = False,
) -> list[str]:
    cmd = ["trivy", "image"]
    if tar_path is not None:
        cmd.extend(["--input", str(tar_path)])
    elif remote_image is not None:
        cmd.extend(["--image-src", "remote", remote_image])
    else:
        raise ValueError("either tar_path or remote_image must be specified")
    cmd.extend(
        [
            "--scanners",
            "vuln",
            "--pkg-types",
            "os,library",
            "--severity",
            severity_csv,
            "--format",
            "json",
            "--output",
            str(output_json),
            "--no-progress",
            "--exit-code",
            "0",
        ]
    )
    if skip_db_update:
        cmd.append("--skip-db-update")
    if offline_scan:
        cmd.append("--offline-scan")
    return cmd


def _run_checked(cmd: list[str], cwd: Path) -> None:
    proc = subprocess.run(cmd, cwd=cwd, check=False)
    if proc.returncode != 0:
        raise RuntimeError(f"command failed (exit {proc.returncode}): {' '.join(cmd)}")


def build_and_scan_image(
    *,
    repo_root: Path,
    crate: str,
    engine: str,
    policy: ScanPolicy,
    report_json: Path | None = None,
    skip_db_update: bool = False,
    offline_scan: bool = False,
) -> EvaluationResult:
    """Build ``<crate>/Dockerfile``, export tar archive, and scan with Trivy."""
    if shutil.which("trivy") is None:
        raise RuntimeError("'trivy' executable not found on PATH")
    dockerfile = repo_root / crate / "Dockerfile"
    if not dockerfile.is_file():
        raise ValueError(f"Dockerfile not found: {dockerfile}")

    tag = make_throwaway_tag(crate)
    try:
        build_cmd = [engine, "build", "-f", f"{crate}/Dockerfile", "-t", tag, "."]
        print(f"==> building image {tag} from {crate}/Dockerfile")
        _run_checked(build_cmd, cwd=repo_root)

        with tempfile.TemporaryDirectory(prefix="mxi-trivy-") as tmp:
            tmp_dir = Path(tmp)
            tar_path = tmp_dir / "image.tar"
            json_path = tmp_dir / "trivy-report.json"

            save_cmd = save_command_for_engine(engine, tar_path, tag)
            print(f"==> exporting {tag} to temporary archive for Trivy scan")
            _run_checked(save_cmd, cwd=repo_root)

            scan_cmd = trivy_scan_command(
                severity_csv=",".join(policy.report_severities),
                output_json=json_path,
                tar_path=tar_path,
                skip_db_update=skip_db_update,
                offline_scan=offline_scan,
            )
            print(f"==> scanning image archive with Trivy ({','.join(policy.report_severities)})")
            _run_checked(scan_cmd, cwd=repo_root)

            if report_json is not None:
                report_json.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(json_path, report_json)

            report = json.loads(json_path.read_text(encoding="utf-8"))
            return evaluate_trivy_report(report, policy)
    finally:
        subprocess.run(
            [engine, "rmi", "-f", tag],
            cwd=repo_root,
            check=False,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )


def scan_base_image(
    *,
    repo_root: Path,
    crate: str,
    policy: ScanPolicy,
    report_json: Path | None = None,
    skip_db_update: bool = False,
    offline_scan: bool = False,
) -> tuple[str, EvaluationResult]:
    """Scan the runtime base image from ``<crate>/Dockerfile`` remotely without a daemon."""
    if shutil.which("trivy") is None:
        raise RuntimeError("'trivy' executable not found on PATH")
    dockerfile = repo_root / crate / "Dockerfile"
    if not dockerfile.is_file():
        raise ValueError(f"Dockerfile not found: {dockerfile}")

    base_image = parse_final_stage_base_image(dockerfile)
    print(
        f"==> scanning runtime base image {base_image!r} for {crate}/Dockerfile "
        "(base-image mode; Dockerfile apt packages are not included without a full build)"
    )
    with tempfile.TemporaryDirectory(prefix="mxi-trivy-") as tmp:
        json_path = Path(tmp) / "trivy-report.json"
        scan_cmd = trivy_scan_command(
            severity_csv=",".join(policy.report_severities),
            output_json=json_path,
            remote_image=base_image,
            skip_db_update=skip_db_update,
            offline_scan=offline_scan,
        )
        _run_checked(scan_cmd, cwd=repo_root)
        if report_json is not None:
            report_json.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(json_path, report_json)
        report = json.loads(json_path.read_text(encoding="utf-8"))
        return base_image, evaluate_trivy_report(report, policy)


def render_summary(subject: str, res: EvaluationResult) -> str:
    """Format human-readable scan summary with counts and CVE table."""
    lines: list[str] = [
        f"Container vulnerability summary for {subject}: "
        f"failing={len(res.failing)}, advisory={len(res.advisory)}, "
        f"waived={len(res.waived)}, expired_waivers={len(res.expired_waivers)}"
    ]

    all_findings = list(res.failing) + list(res.advisory)
    if all_findings:
        class_counts = Counter(f.result_class for f in all_findings)
        sev_counts = Counter(f.severity for f in all_findings)
        lines.append(
            "  by class: "
            + ", ".join(f"{k}={v}" for k, v in sorted(class_counts.items()))
            + " | by severity: "
            + ", ".join(f"{k}={v}" for k, v in sorted(sev_counts.items()))
        )

    if res.expired_waivers:
        lines.append("EXPIRED waivers (gate failed closed):")
        for w in res.expired_waivers:
            lines.append(
                f"  - {w.vuln_id} expired {w.expires.isoformat()} "
                f"(owner={w.owner}, reason={w.reason})"
            )

    if res.failing:
        lines.append("FAILING vulnerabilities:")
        for f in res.failing:
            fixed = f.fixed_version or "<unfixed>"
            lines.append(
                f"  - [{f.severity}] {f.vuln_id} pkg={f.pkg_name}@{f.installed_version} "
                f"fixed={fixed} class={f.result_class}/{f.result_type} target={f.target}"
            )

    if res.advisory:
        lines.append("Advisory findings (non-failing):")
        for f in res.advisory:
            fixed = f.fixed_version or "<unfixed>"
            lines.append(
                f"  - [{f.severity}] {f.vuln_id} pkg={f.pkg_name}@{f.installed_version} "
                f"fixed={fixed} class={f.result_class}/{f.result_type}"
            )

    if res.waived:
        lines.append("Active waivers applied:")
        for f, w in res.waived:
            lines.append(
                f"  - [{f.severity}] {f.vuln_id} pkg={f.pkg_name} "
                f"(owner={w.owner}, expires={w.expires.isoformat()}, reason={w.reason})"
            )

    verdict = "PASS" if res.passed else "FAIL"
    lines.append(f"Verdict: {verdict}")
    return "\n".join(lines)


def _env_truthy(name: str) -> bool:
    return os.environ.get(name, "").strip().lower() in {"1", "true", "yes", "on"}


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    default_root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(
        description="Build/scan container images with Trivy and fail on CRITICAL CVEs (NW-8)."
    )
    parser.add_argument(
        "crate",
        nargs="?",
        help="Crate path relative to repository root (required for image/base-image modes)",
    )
    parser.add_argument(
        "--mode",
        choices=("image", "base-image", "evaluate"),
        default=os.environ.get("CONTAINER_SCAN_MODE", "image"),
        help="Scan mode: full built image (default), Dockerfile final base-image, or existing Trivy JSON",
    )
    parser.add_argument(
        "--engine",
        choices=("auto", "docker", "podman"),
        default=os.environ.get("CONTAINER_ENGINE", "auto"),
        help="Container engine for --mode image (default: auto)",
    )
    parser.add_argument(
        "--policy",
        type=Path,
        default=default_root / "ci" / "container-scan-ignore.json",
        help="Path to container scan policy JSON",
    )
    parser.add_argument(
        "--trivy-json",
        type=Path,
        help="Existing Trivy JSON report path (required for --mode evaluate)",
    )
    parser.add_argument(
        "--report-json",
        type=Path,
        help="Optional output path to copy the raw Trivy JSON report to",
    )
    parser.add_argument(
        "--skip-db-update",
        action="store_true",
        default=_env_truthy("TRIVY_SKIP_DB_UPDATE"),
        help="Pass --skip-db-update to Trivy",
    )
    parser.add_argument(
        "--offline-scan",
        action="store_true",
        default=_env_truthy("TRIVY_OFFLINE_SCAN"),
        help="Pass --offline-scan to Trivy",
    )
    parser.add_argument(
        "--today",
        help="Override current UTC date (YYYY-MM-DD) for deterministic waiver checks",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    repo_root = Path(__file__).resolve().parent.parent

    try:
        today = date.fromisoformat(args.today) if args.today else None
        policy = load_policy(args.policy, today=today)
    except ValueError as exc:
        print(f"container scan configuration error: {exc}", file=sys.stderr)
        return 2

    try:
        if args.mode == "evaluate":
            if args.trivy_json is None:
                print("--trivy-json is required with --mode evaluate", file=sys.stderr)
                return 2
            report = json.loads(args.trivy_json.read_text(encoding="utf-8"))
            res = evaluate_trivy_report(report, policy)
            print(render_summary(str(args.trivy_json), res))
            return res.exit_code

        if not args.crate:
            print(f"crate path argument is required for --mode {args.mode}", file=sys.stderr)
            return 2

        if args.mode == "base-image":
            base_image, res = scan_base_image(
                repo_root=repo_root,
                crate=args.crate,
                policy=policy,
                report_json=args.report_json,
                skip_db_update=args.skip_db_update,
                offline_scan=args.offline_scan,
            )
            print(render_summary(f"{args.crate} ({base_image})", res))
            return res.exit_code

        engine = detect_container_engine(args.engine)
        res = build_and_scan_image(
            repo_root=repo_root,
            crate=args.crate,
            engine=engine,
            policy=policy,
            report_json=args.report_json,
            skip_db_update=args.skip_db_update,
            offline_scan=args.offline_scan,
        )
        print(render_summary(args.crate, res))
        return res.exit_code
    except (OSError, json.JSONDecodeError, ValueError) as exc:
        print(f"container scan input error: {exc}", file=sys.stderr)
        return 2
    except RuntimeError as exc:
        print(f"container scan execution error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
