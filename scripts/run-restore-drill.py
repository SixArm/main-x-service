#!/usr/bin/env python3
"""Executable timed backup/restore drill for OPS-1 (spec/availability §7).

Proves four operational recovery properties end-to-end against real PostgreSQL
and a booted `person-service` process:
  1. Isolated database restore (`pg_dump -Fc` -> `pg_restore`) row parity.
  2. Cryptographic audit & record integrity verification with required keys
     (`/api/audit/verify`, `/api/records/verify`, `/api/audit/checkpoint/verify`).
  3. Cold node-local Tantivy search rebuild from empty `SEARCH_INDEX_PATH`
     via `SEARCH-1` catch-up, timed via `/metrics.prom` + `/api/persons/search`.
  4. Event outbox reconciliation & Recovery Point Objective (RPO) reporting.

Supports two modes:
  --ephemeral              Self-contained throwaway PostgreSQL cluster on localhost.
  --source-db-url /        Operator-supplied source (or `--dump-file`) and isolated
  --restore-db-url         restore database URLs.

Integrity controls are PASS only if every restored row was checked: the verify
endpoints are read page by page to the last one, and cannot check unhashed
rows.

A control is PASS, FAIL or UNVERIFIED. Nothing the restored service or database
says about itself is evidence of what it should hold, so a drill from an
archive needs --checkpoint-file (taken before the outage), --manifest (written
with the backup: `dump_sha256` and `row_counts`), --mac-key-file and
--verify-family; without one, the controls that depend on it are UNVERIFIED.
Exit status: 0 PASS, 1 FAIL, 2 refused arguments, 3 UNVERIFIED.

Never logs or writes secrets (`PERSON_INTEGRITY_MAC_KEY`, DB credentials) to
stdout or output reports.
"""

from __future__ import annotations

import argparse
import dataclasses
import hashlib
import json
import os
import re
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Callable

PATIENT_FLOW_PRODUCTION_GATES: list[dict[str, str]] = [
    {
        "id": "PF-T-G1",
        "gate": "Clinical safety case (DCB0129/0160) + named Clinical Safety Officer (CSO)",
        "status": "OPEN (deployment owner sign-off required)",
        "source": "patient-flow/spec/tasks.md",
    },
    {
        "id": "PF-T-G2",
        "gate": "Information Governance: DPIA, DSP Toolkit, retention schedule, subject-access slice",
        "status": "OPEN (deployment owner sign-off required)",
        "source": "patient-flow/spec/tasks.md",
    },
    {
        "id": "PF-T-G3",
        "gate": "Security activation: REQUIRE_AUTH on, ABAC policy mounted, TLS 1.2+, masked corridor mode verified",
        "status": "PARTIAL / OPEN (corridor masking implemented; live deployment sign-off required)",
        "source": "patient-flow/spec/tasks.md",
    },
    {
        "id": "PF-T-G4",
        "gate": "Resilience: HA deployment + failover test + paper fallback procedure",
        "status": "OPEN (deployment owner sign-off required)",
        "source": "patient-flow/spec/tasks.md",
    },
]


MANIFEST_TABLES = ("persons", "audit_log", "event_outbox")

CHECK_LABELS = {
    "archive_digest": "Archive matches its manifest",
    "row_parity": "Database restore row parity (`persons`, `audit_log`, `event_outbox`)",
    "audit_chain": "Audit chain verify (`GET /api/audit/verify`)",
    "records": "Record integrity verify (`GET /api/records/verify`)",
    "checkpoint": "Pre-outage checkpoint verify (`POST /api/audit/checkpoint/verify`)",
    "search_rebuild": "Cold search rebuild (`SEARCH-1`)",
    "outbox": "Event outbox reconciliation",
}


@dataclasses.dataclass(frozen=True)
class Evidence:
    """What is known about the backup without asking the restored copy."""

    expected_counts: dict[str, int] | None
    archive_matches: bool | None
    checkpoint: dict[str, Any] | None


def file_sha256(path: Path) -> str:
    """Hex SHA-256 of a file."""
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def _json_object(flag: str, path: Path) -> dict[str, Any]:
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as err:
        raise ValueError(f"{flag}: cannot read {path}: {err}") from err
    if not isinstance(value, dict):
        raise ValueError(f"{flag}: {path} is not a JSON object")
    return value


def load_evidence(args: argparse.Namespace) -> Evidence:
    """Read --manifest and --checkpoint-file, raising ValueError if malformed."""
    expected = matches = checkpoint = None
    if args.manifest:
        manifest = _json_object("--manifest", args.manifest)
        counts = manifest.get("row_counts")
        digest = manifest.get("dump_sha256")
        if not isinstance(digest, str) or not isinstance(counts, dict) or not all(
            type(counts.get(table)) is int for table in MANIFEST_TABLES
        ):
            raise ValueError(f"--manifest: needs dump_sha256 and row_counts for {', '.join(MANIFEST_TABLES)}")
        expected = {table: counts[table] for table in MANIFEST_TABLES}
        matches = digest.lower() == file_sha256(args.dump_file)
    if args.checkpoint_file:
        checkpoint = _json_object("--checkpoint-file", args.checkpoint_file)
        if not {"anchor_id", "head", "mac"} <= checkpoint.keys():
            raise ValueError("--checkpoint-file: needs anchor_id, head and mac")
    return Evidence(expected, matches, checkpoint)


# The largest pages the verify endpoints serve; they clamp anything above.
AUDIT_VERIFY_LIMIT = 10_000
RECORDS_VERIFY_LIMIT = 500


def walk_verify(fetch: Callable[[str], dict[str, Any]], first: str) -> dict[str, Any]:
    """Read a verify report page by page, following `next_after`, as one report.

    Counts are added and findings joined. `complete` is true only if a page
    said it was the last (`next_after` present and null): a service that
    does not page, or a cursor that does not advance, has covered one page.
    """
    merged: dict[str, Any] = {"verified": True, "complete": False}
    seen: set[str] = set()
    after = first
    while after not in seen:
        seen.add(after)
        page = fetch(after)
        merged["verified"] = merged["verified"] and bool(page.get("verified"))
        for key in ("rows", "records", "intact", "unchained", "unhashed"):
            if key in page:
                total = merged.get(key, 0)
                known = type(total) is int and type(page[key]) is int
                merged[key] = total + page[key] if known else None
        for key in ("breaks", "mismatched"):
            if key in page:
                merged[key] = merged.get(key, []) + list(page[key])
        if "next_after" not in page:
            break
        if page["next_after"] is None:
            merged["complete"] = True
            break
        after = str(page["next_after"])
    return merged


def covers_all(report: dict[str, Any], read: str, unchecked: str, total: int | None) -> bool:
    """Whether a walked verify report checked every one of `total` restored rows.

    A walk that did not reach the last page may have left rows unread, and a
    row counted as `unchecked` had nothing to be compared with. A report that
    does not say is not taken to cover anything.
    """
    values = [report.get(read), report.get(unchecked), total]
    if report.get("complete") is not True or not all(type(value) is int for value in values):
        return False
    rows, skipped, expected = values
    return skipped == 0 and rows >= expected


def evaluate_checks(
    *,
    expected_counts: dict[str, int] | None,
    restored_counts: dict[str, int],
    archive_matches: bool | None,
    mac_key_supplied: bool,
    audit: dict[str, Any],
    records: dict[str, Any],
    checkpoint: dict[str, Any] | None,
    search_pending: float | None,
    search_hit: bool | None,
) -> dict[str, str]:
    """Verdict per control. None means there is nothing to compare against."""

    def judge(ok: bool, evidence: bool) -> str:
        if not ok:
            return "FAIL"
        return "PASS" if evidence else "UNVERIFIED"

    known = expected_counts is not None
    checks = {} if archive_matches is None else {"archive_digest": judge(archive_matches, True)}
    checks["row_parity"] = judge(not known or expected_counts == restored_counts, known)
    # Without the deployment's own key a MAC result says nothing either way.
    audit_ok = bool(audit.get("verified")) and not audit.get("breaks")
    records_ok = bool(records.get("verified")) and not records.get("mismatched")
    audit_all = covers_all(audit, "rows", "unchained", restored_counts.get("audit_log"))
    records_all = covers_all(records, "records", "unhashed", restored_counts.get("persons"))
    checks["audit_chain"] = judge(audit_ok, mac_key_supplied and audit_all)
    checks["records"] = judge(records_ok, mac_key_supplied and records_all)
    if checkpoint is None or not mac_key_supplied:
        checks["checkpoint"] = "UNVERIFIED"
    else:
        checks["checkpoint"] = judge(bool(checkpoint.get("honoured")), True)
    checks["search_rebuild"] = judge(search_pending == 0.0 and search_hit is not False, search_hit is not None)
    checks["outbox"] = judge(
        not known or restored_counts.get("event_outbox", -1) >= expected_counts["event_outbox"], known
    )
    return checks


def overall_verdict(checks: dict[str, str]) -> str:
    """FAIL beats UNVERIFIED beats PASS."""
    for status in ("FAIL", "UNVERIFIED"):
        if status in checks.values():
            return status
    return "PASS"


def find_pg_bin(name: str) -> str:
    """Resolve a PostgreSQL CLI binary via PATH or common Homebrew locations."""
    found = shutil.which(name)
    if found:
        return found
    for prefix in (
        Path("/opt/homebrew/bin"),
        Path("/opt/homebrew/opt/postgresql@18/bin"),
        Path("/usr/local/bin"),
    ):
        cand = prefix / name
        if cand.is_file() and os.access(cand, os.X_OK):
            return str(cand)
    raise FileNotFoundError(f"PostgreSQL binary not found: {name}")


def redact_db_url(url: str) -> str:
    """Mask any password in a PostgreSQL connection URL before reporting."""
    parsed = urllib.parse.urlsplit(url)
    if not parsed.password:
        return url
    user = parsed.username or ""
    host = parsed.hostname or ""
    port = f":{parsed.port}" if parsed.port else ""
    netloc = f"{user}:***@{host}{port}" if user else f"***@{host}{port}"
    return urllib.parse.urlunsplit(
        (parsed.scheme, netloc, parsed.path, parsed.query, parsed.fragment)
    )


def parse_metric_value(metrics_text: str, metric_name: str) -> float | None:
    """Extract the scalar numeric value for an unlabeled Prometheus metric."""
    pattern = re.compile(rf"^{re.escape(metric_name)}\s+([-+0-9.eE]+)$", re.MULTILINE)
    match = pattern.search(metrics_text)
    if not match:
        return None
    return float(match.group(1))


def _free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _http_json(
    method: str,
    url: str,
    payload: dict[str, Any] | None = None,
    timeout: float = 10.0,
) -> tuple[int, Any]:
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    headers = {"Accept": "application/json"}
    if data is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8")
            return resp.status, (json.loads(raw) if raw.strip() else None)
    except urllib.error.HTTPError as err:
        raw = err.read().decode("utf-8", errors="replace")
        try:
            body = json.loads(raw)
        except json.JSONDecodeError:
            body = raw
        return err.code, body


def _http_text(url: str, timeout: float = 5.0) -> tuple[int, str]:
    req = urllib.request.Request(url, method="GET")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status, resp.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError as err:
        return err.code, err.read().decode("utf-8", errors="replace")


def _wait_for_service(base_url: str, proc: subprocess.Popen[str], timeout_s: float = 20.0) -> None:
    deadline = time.monotonic() + timeout_s
    last_err = ""
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"person-service exited early with code {proc.returncode}")
        for path in ("/_health/ready", "/api/health"):
            try:
                status, _ = _http_text(f"{base_url}{path}", timeout=2.0)
                if 200 <= status < 300:
                    return
                last_err = f"{path} -> HTTP {status}"
            except Exception as exc:  # noqa: BLE001
                last_err = str(exc)
        time.sleep(0.15)
    raise TimeoutError(f"person-service at {base_url} not ready within {timeout_s}s ({last_err})")


def _start_service(
    *,
    binary: Path,
    db_url: str,
    index_path: Path,
    mac_key_file: Path,
    work_dir: Path,
    log_path: Path,
) -> tuple[subprocess.Popen[str], str]:
    http_port = _free_port()
    grpc_port = _free_port()
    env = os.environ.copy()
    env.update(
        {
            "APP_ENV": "development",
            "DB_URL": db_url,
            "DATABASE_URL": db_url,
            "PORT": str(http_port),
            "SERVER_HOST": "127.0.0.1",
            "SERVER_PORT": str(http_port),
            "GRPC_PORT": str(grpc_port),
            "SEARCH_INDEX_PATH": str(index_path),
            "SEARCH_SYNC_INTERVAL_MS": "250",
            "SEARCH_SYNC_BATCH_SIZE": "200",
            "PERSON_EVENT_TRANSPORT": "outbox",
            "PERSON_INTEGRITY_MAC_KEY_FILE": str(mac_key_file),
            "RUST_LOG": "info",
        }
    )
    index_path.mkdir(parents=True, exist_ok=True)
    log_fp = log_path.open("w", encoding="utf-8")
    proc = subprocess.Popen(
        [str(binary), "start", "--binding", "127.0.0.1", "--port", str(http_port)],
        cwd=work_dir,
        env=env,
        stdout=log_fp,
        stderr=subprocess.STDOUT,
        text=True,
    )
    base_url = f"http://127.0.0.1:{http_port}"
    try:
        _wait_for_service(base_url, proc)
    except Exception:
        _stop_service(proc)
        log_fp.close()
        tail = log_path.read_text(encoding="utf-8", errors="replace")[-1500:]
        raise RuntimeError(f"service failed to start; log tail:\n{tail}")
    log_fp.close()
    return proc, base_url


def _stop_service(proc: subprocess.Popen[str] | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=8)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=5)


def _psql_json(psql_bin: str, db_url: str, sql: str) -> Any:
    res = subprocess.run(
        [psql_bin, db_url, "-At", "-v", "ON_ERROR_STOP=1", "-c", sql],
        check=True,
        capture_output=True,
        text=True,
    )
    out = res.stdout.strip()
    return json.loads(out) if out else None


def _migrate_db(binary: Path, db_url: str, work_dir: Path) -> None:
    env = os.environ.copy()
    env.update(
        {
            "APP_ENV": "development",
            "DB_URL": db_url,
            "DATABASE_URL": db_url,
        }
    )
    subprocess.run(
        [str(binary), "db", "migrate"],
        cwd=work_dir,
        env=env,
        check=True,
        capture_output=True,
        text=True,
    )


def _unique_letters_token() -> str:
    alphabet = "abcdefghijklmnopqrstuvwxyz"
    raw = secrets.token_bytes(8)
    return "".join(alphabet[b % len(alphabet)] for b in raw).capitalize()


@dataclasses.dataclass
class DrillReport:
    """Structured OPS-1 timed restore drill evidence record (secret-free)."""

    drill_id: str
    executed_at_utc: str
    environment: str
    mode: str
    accepted_by: str
    source_db: str
    restore_db: str
    recovery_point_reached_utc: str | None
    elapsed_recovery_seconds: float
    timings_seconds: dict[str, float]
    dump_size_bytes: int
    row_counts_source: dict[str, int]
    row_counts_restored: dict[str, int]
    integrity_checks: dict[str, Any]
    search_rebuild: dict[str, Any]
    outbox_reconciliation: dict[str, Any]
    patient_flow_production_gates: list[dict[str, str]]
    checks: dict[str, str]
    verdict: str
    passed: bool


def _check_rows(report: DrillReport) -> list[str]:
    """One table row per control, its result taken from `report.checks`."""
    audit = report.integrity_checks["audit_chain"]
    records = report.integrity_checks["records"]
    search = report.search_rebuild
    outbox = report.outbox_reconciliation
    expected = report.row_counts_source or "not supplied"
    evidence = {
        "archive_digest": "SHA-256 compared with `--manifest`",
        "row_parity": f"expected=`{expected}`, restored=`{report.row_counts_restored}`",
        "audit_chain": (
            f"rows=`{audit['rows']}` of `{report.row_counts_restored.get('audit_log')}`, "
            f"unchained=`{audit.get('unchained')}`, intact=`{audit['intact']}`, breaks=`{len(audit['breaks'])}`"
        ),
        "records": (
            f"records=`{records['records']}` of `{report.row_counts_restored.get('persons')}`, "
            f"unhashed=`{records.get('unhashed')}`, intact=`{records['intact']}`, mismatched=`{records['mismatched']}`"
        ),
        "checkpoint": f"verdict=`{report.integrity_checks['checkpoint']['verdict']}`",
        "search_rebuild": f"pending=`{search['final_pending_records']}`, lag=`{search['final_lag_seconds']}` s",
        "outbox": f"total=`{outbox['total_rows']}`, unpublished=`{outbox['unpublished_rows']}`",
    }
    return [
        f"| {CHECK_LABELS[name]} | `{status}` | {evidence[name]} |"
        for name, status in report.checks.items()
    ]


def render_markdown_report(report: DrillReport) -> str:
    """Render a Markdown drill evidence record for audit / runbook logs."""
    lines = [
        f"## Timed Restore Drill Record — `{report.drill_id}` ({report.verdict})",
        "",
        f"- **Executed at (UTC):** `{report.executed_at_utc}`",
        f"- **Environment:** `{report.environment}` (`{report.mode}`)",
        f"- **Recovery point reached (RPO, max committed `event_outbox.occurred_at`):** `{report.recovery_point_reached_utc}`",
        f"- **Elapsed recovery time (RTO, restore start -> all checks green):** `{report.elapsed_recovery_seconds:.3f} s`",
        f"- **Accepted by:** {report.accepted_by}",
        f"- **Backup artifact size:** `{report.dump_size_bytes}` bytes (`pg_dump -Fc`)",
        "",
        "### Phase timings",
        "",
        "| Phase | Elapsed (s) |",
        "|---|---|",
    ]
    for phase, secs in report.timings_seconds.items():
        lines.append(f"| `{phase}` | `{secs:.3f}` |")

    lines.extend(
        [
            "",
            "### Verification checks",
            "",
            "| Control | Result | Evidence |",
            "|---|---|---|",
            *_check_rows(report),
            "",
            "### `patient-flow` production gates (deployment owner visibility)",
            "",
            "| Gate | Requirement | Status |",
            "|---|---|---|",
        ]
    )
    for gate in report.patient_flow_production_gates:
        lines.append(f"| `{gate['id']}` | {gate['gate']} | {gate['status']} |")
    lines.append("")
    return "\n".join(lines)


def _gather_db_summary(psql_bin: str, db_url: str) -> tuple[dict[str, int], dict[str, Any]]:
    row = _psql_json(
        psql_bin,
        db_url,
        """
        SELECT json_build_object(
            'persons', (SELECT count(*)::int FROM persons),
            'audit_log', (SELECT count(*)::int FROM audit_log),
            'event_outbox', (SELECT count(*)::int FROM event_outbox),
            'unpublished_outbox', (SELECT count(*)::int FROM event_outbox WHERE published_at IS NULL),
            'max_occurred_at', (
                SELECT to_char(MAX(occurred_at) AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')
                FROM event_outbox
            )
        )
        """,
    )
    counts = {
        "persons": int(row["persons"]),
        "audit_log": int(row["audit_log"]),
        "event_outbox": int(row["event_outbox"]),
    }
    outbox = {
        "total_rows": int(row["event_outbox"]),
        "unpublished_rows": int(row["unpublished_outbox"]),
        "max_occurred_at_utc": row["max_occurred_at"],
    }
    return counts, outbox


def run_drill(args: argparse.Namespace, evidence: Evidence) -> DrillReport:
    repo_root = Path(__file__).resolve().parent.parent
    binary = (
        args.binary.resolve()
        if args.binary is not None
        else repo_root
        / "person"
        / "person-service-with-axum"
        / "target"
        / "debug"
        / "person-service"
    )
    if args.build:
        subprocess.run(
            ["cargo", "build", "--locked", "--bin", "person-service"],
            cwd=repo_root / "person" / "person-service-with-axum",
            env={**os.environ, "SQLX_OFFLINE": "true"},
            check=True,
        )
    if not binary.is_file():
        raise FileNotFoundError(
            f"person-service binary not found at {binary}; pass --build or --binary"
        )

    initdb_bin = find_pg_bin("initdb")
    pg_ctl_bin = find_pg_bin("pg_ctl")
    createdb_bin = find_pg_bin("createdb")
    pg_dump_bin = find_pg_bin("pg_dump")
    pg_restore_bin = find_pg_bin("pg_restore")
    psql_bin = find_pg_bin("psql")

    drill_id = f"ops1-{datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%SZ')}"
    pg_data: Path | None = None
    src_proc: subprocess.Popen[str] | None = None
    dst_proc: subprocess.Popen[str] | None = None

    with tempfile.TemporaryDirectory(prefix="mxi-restore-drill-") as tmp_str:
        tmp = Path(tmp_str)
        work_dir = tmp / "work"
        work_dir.mkdir(parents=True)
        src_index = tmp / "src_search_index"
        dst_index = tmp / "dst_search_index"
        dump_path = args.dump_file if args.dump_file else (tmp / "person_backup.dump")
        mac_key_file = args.mac_key_file if args.mac_key_file else (tmp / "integrity.key")
        if args.mac_key_file is None:
            mac_key_file.write_text(secrets.token_hex(32), encoding="utf-8")
            os.chmod(mac_key_file, 0o600)

        try:
            if args.ephemeral:
                pg_data = tmp / "pg_data"
                pg_sock = tmp / "pg_sock"
                pg_log = tmp / "pg.log"
                pg_sock.mkdir(parents=True)
                pg_port = _free_port()
                subprocess.run(
                    [initdb_bin, "-D", str(pg_data), "-U", "postgres", "--auth=trust"],
                    check=True,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )
                subprocess.run(
                    [
                        pg_ctl_bin,
                        "-D",
                        str(pg_data),
                        "-l",
                        str(pg_log),
                        "-o",
                        f"-p {pg_port} -k {pg_sock} -h 127.0.0.1",
                        "start",
                    ],
                    check=True,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )
                subprocess.run(
                    [createdb_bin, "-h", "127.0.0.1", "-p", str(pg_port), "-U", "postgres", "person_source"],
                    check=True,
                )
                subprocess.run(
                    [createdb_bin, "-h", "127.0.0.1", "-p", str(pg_port), "-U", "postgres", "person_restore"],
                    check=True,
                )
                source_db_url = f"postgres://postgres@127.0.0.1:{pg_port}/person_source"
                restore_db_url = f"postgres://postgres@127.0.0.1:{pg_port}/person_restore"
                _migrate_db(binary, source_db_url, work_dir)
            else:
                if not args.restore_db_url:
                    raise ValueError("--restore-db-url is required when not using --ephemeral")
                if not args.source_db_url and not args.dump_file:
                    raise ValueError("--source-db-url or --dump-file is required")
                source_db_url = args.source_db_url or ""
                restore_db_url = args.restore_db_url

            # Phase 1: Seed the source database (ephemeral only).
            checkpoint_payload = evidence.checkpoint
            mac_key_supplied = args.ephemeral or args.mac_key_file is not None
            updated_family = f"Restored{_unique_letters_token()}"
            person_id = ""
            if args.ephemeral:
                src_proc, src_base = _start_service(
                    binary=binary,
                    db_url=source_db_url,
                    index_path=src_index,
                    mac_key_file=mac_key_file,
                    work_dir=work_dir,
                    log_path=tmp / "src-service.log",
                )
                initial_family = f"Seeded{_unique_letters_token()}"
                status, created = _http_json(
                    "POST",
                    f"{src_base}/api/persons",
                    {"name": {"family": initial_family, "given": ["OpsDrill"]}, "gender": "unknown"},
                )
                if status != 201:
                    raise RuntimeError(f"seed create failed ({status}): {created}")
                person_id = str(created["id"])
                created["name"]["family"] = updated_family
                status, updated = _http_json(
                    "PUT",
                    f"{src_base}/api/persons/{person_id}",
                    created,
                )
                if status != 200:
                    raise RuntimeError(f"seed update failed ({status}): {updated}")

                status, ckpt = _http_json("GET", f"{src_base}/api/audit/checkpoint")
                if status != 200 or not isinstance(ckpt, dict) or not ckpt.get("mac"):
                    raise RuntimeError(f"checkpoint failed ({status}): {ckpt}")
                checkpoint_payload = ckpt
                _stop_service(src_proc)
                src_proc = None

            source_counts, source_outbox = (
                _gather_db_summary(psql_bin, source_db_url)
                if source_db_url
                else ({"persons": -1, "audit_log": -1, "event_outbox": -1}, {})
            )

            timings: dict[str, float] = {}
            if not args.dump_file:
                t0 = time.monotonic()
                subprocess.run(
                    [pg_dump_bin, "-Fc", "-f", str(dump_path), source_db_url],
                    check=True,
                    capture_output=True,
                    text=True,
                )
                timings["backup_pg_dump"] = time.monotonic() - t0
            dump_size = dump_path.stat().st_size

            # Timed recovery window starts when restore begins.
            rto_start = time.monotonic()

            t0 = time.monotonic()
            subprocess.run(
                [
                    pg_restore_bin,
                    "--no-owner",
                    "--no-privileges",
                    "-d",
                    restore_db_url,
                    str(dump_path),
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            timings["restore_pg_restore"] = time.monotonic() - t0

            restored_counts, restored_outbox = _gather_db_summary(psql_bin, restore_db_url)

            # Boot restored service with brand-new empty SEARCH_INDEX_PATH.
            t0 = time.monotonic()
            dst_proc, dst_base = _start_service(
                binary=binary,
                db_url=restore_db_url,
                index_path=dst_index,
                mac_key_file=mac_key_file,
                work_dir=work_dir,
                log_path=tmp / "dst-service.log",
            )
            timings["service_boot"] = time.monotonic() - t0

            # Verify cryptographic integrity with the required MAC key.
            t0 = time.monotonic()
            def verify_page(path: str, limit: int, after: str) -> dict[str, Any]:
                url = f"{dst_base}{path}?limit={limit}&after={urllib.parse.quote(after)}"
                status, page = _http_json("GET", url, timeout=120.0)
                if status != 200 or not isinstance(page, dict):
                    raise RuntimeError(f"{path} failed ({status}): {page}")
                return page

            audit_rep = walk_verify(
                lambda after: verify_page("/api/audit/verify", AUDIT_VERIFY_LIMIT, after), "0"
            )
            rec_rep = walk_verify(
                lambda after: verify_page("/api/records/verify", RECORDS_VERIFY_LIMIT, after),
                str(uuid.UUID(int=0)),
            )
            # Never one taken from the restored service: it would only
            # witness itself.
            ckpt_rep: dict[str, Any] | None = None
            if checkpoint_payload is not None:
                st_cv, ckpt_rep = _http_json(
                    "POST", f"{dst_base}/api/audit/checkpoint/verify", checkpoint_payload
                )
                if st_cv != 200 or not isinstance(ckpt_rep, dict):
                    raise RuntimeError(f"/api/audit/checkpoint/verify failed ({st_cv}): {ckpt_rep}")
            timings["integrity_verification"] = time.monotonic() - t0

            # Wait for cold search rebuild via SEARCH-1 metrics + verify query hits updated family.
            t0 = time.monotonic()
            deadline = time.monotonic() + 15.0
            pending_val: float | None = None
            lag_val: float | None = None
            while time.monotonic() < deadline:
                st_m, metrics_text = _http_text(f"{dst_base}/metrics.prom")
                if st_m == 200:
                    pending_val = parse_metric_value(metrics_text, "person_search_index_pending_records")
                    lag_val = parse_metric_value(metrics_text, "person_search_index_lag_seconds")
                    if pending_val == 0.0:
                        break
                time.sleep(0.15)
            query_term = args.verify_family if args.verify_family else updated_family
            st_s, search_rep = _http_json(
                "GET",
                f"{dst_base}/api/persons/search?q={urllib.parse.quote(query_term)}",
            )
            if st_s != 200 or not isinstance(search_rep, dict):
                raise RuntimeError(f"/api/persons/search failed ({st_s}): {search_rep}")
            returned_ids = [str(p.get("id")) for p in search_rep.get("persons", []) if isinstance(p, dict)]
            # A generated family name is only in the data this run seeded.
            search_hit = None
            if args.ephemeral or args.verify_family:
                search_hit = bool(returned_ids) and (not person_id or person_id in returned_ids)
            timings["search_cold_rebuild"] = time.monotonic() - t0

            elapsed_rto = time.monotonic() - rto_start

            expected = evidence.expected_counts or (source_counts if source_db_url else None)
            checks = evaluate_checks(
                expected_counts=expected,
                restored_counts=restored_counts,
                archive_matches=evidence.archive_matches,
                mac_key_supplied=mac_key_supplied,
                audit=audit_rep,
                records=rec_rep,
                checkpoint=ckpt_rep,
                search_pending=pending_val,
                search_hit=search_hit,
            )
            verdict = overall_verdict(checks)

            return DrillReport(
                drill_id=drill_id,
                executed_at_utc=datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
                environment=args.environment,
                mode="ephemeral" if args.ephemeral else "external",
                accepted_by=args.accepted_by,
                source_db=redact_db_url(source_db_url) if source_db_url else str(dump_path),
                restore_db=redact_db_url(restore_db_url),
                recovery_point_reached_utc=restored_outbox.get("max_occurred_at_utc"),
                elapsed_recovery_seconds=elapsed_rto,
                timings_seconds=timings,
                dump_size_bytes=dump_size,
                row_counts_source=expected or {},
                row_counts_restored=restored_counts,
                integrity_checks={
                    "audit_chain": {
                        "verified": bool(audit_rep.get("verified")),
                        "rows": audit_rep.get("rows", 0),
                        "unchained": audit_rep.get("unchained"),
                        "intact": audit_rep.get("intact", 0),
                        "breaks": audit_rep.get("breaks", []),
                    },
                    "records": {
                        "verified": bool(rec_rep.get("verified")),
                        "records": rec_rep.get("records", 0),
                        "unhashed": rec_rep.get("unhashed"),
                        "intact": rec_rep.get("intact", 0),
                        "mismatched": rec_rep.get("mismatched", []),
                    },
                    "checkpoint": {
                        "honoured": bool(ckpt_rep and ckpt_rep.get("honoured")),
                        "verdict": ckpt_rep.get("verdict") if ckpt_rep else "not supplied",
                    },
                },
                search_rebuild={
                    "final_pending_records": pending_val,
                    "final_lag_seconds": lag_val,
                    "query": query_term,
                    "matched_ids_count": len(returned_ids),
                    "search_matched_updated": bool(search_hit),
                },
                outbox_reconciliation={
                    **restored_outbox,
                    "events_present": checks["outbox"] == "PASS",
                },
                patient_flow_production_gates=PATIENT_FLOW_PRODUCTION_GATES,
                checks=checks,
                verdict=verdict,
                passed=verdict == "PASS",
            )
        finally:
            _stop_service(dst_proc)
            _stop_service(src_proc)
            if pg_data is not None and (pg_data / "postmaster.pid").exists():
                subprocess.run(
                    [pg_ctl_bin, "-D", str(pg_data), "-m", "immediate", "stop"],
                    check=False,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )


def _same_file(left: Path, right: Path) -> bool:
    """Whether two paths name one file, through `.`, symlinks or hard links."""
    if os.path.realpath(left) == os.path.realpath(right):
        return True
    try:
        return os.path.samefile(left, right)
    except OSError:
        return False


def unsafe_arguments(args: argparse.Namespace) -> str | None:
    """Why these arguments could overwrite or ignore an operator's data, or None.

    An ephemeral run takes its own backup with `pg_dump -f`, so a supplied
    `--dump-file` would be overwritten, and supplied database URLs would be
    silently replaced. A report path must never be an input.
    """
    if args.ephemeral:
        for flag, value in (
            ("--manifest", args.manifest),
            ("--checkpoint-file", args.checkpoint_file),
            ("--dump-file", args.dump_file),
            ("--source-db-url", args.source_db_url),
            ("--restore-db-url", args.restore_db_url),
        ):
            if value:
                return f"{flag} cannot be used with --ephemeral"
    if args.manifest and not args.dump_file:
        return "--manifest describes an archive, so it needs --dump-file"
    for out_flag, out_path in (("--output-json", args.output_json), ("--output-md", args.output_md)):
        for in_flag, in_path in (
            ("--dump-file", args.dump_file),
            ("--mac-key-file", args.mac_key_file),
            ("--manifest", args.manifest),
            ("--checkpoint-file", args.checkpoint_file),
        ):
            if out_path is not None and in_path is not None and _same_file(out_path, in_path):
                return f"{out_flag} would overwrite {in_flag}"
    return None


def build_parser() -> argparse.ArgumentParser:
    """The command line of the drill."""
    parser = argparse.ArgumentParser(description="Run a timed OPS-1 backup/restore verification drill.")
    parser.add_argument("--ephemeral", action="store_true", help="Provision throwaway local PostgreSQL cluster.")
    parser.add_argument("--source-db-url", default="", help="Source PostgreSQL URL (non-ephemeral mode).")
    parser.add_argument("--restore-db-url", default="", help="Isolated target PostgreSQL URL (non-ephemeral mode).")
    parser.add_argument("--dump-file", type=Path, default=None, help="Existing pg_dump custom-format archive.")
    parser.add_argument("--mac-key-file", type=Path, default=None, help="Integrity MAC root key file.")
    parser.add_argument("--manifest", type=Path, default=None, help="JSON written with the backup: dump_sha256, row_counts.")
    parser.add_argument("--checkpoint-file", type=Path, default=None, help="Audit checkpoint captured before the outage.")
    parser.add_argument("--verify-family", default="", help="Family name to verify in /api/persons/search.")
    parser.add_argument("--binary", type=Path, default=None, help="Path to person-service binary.")
    parser.add_argument("--build", action="store_true", help="Build person-service binary before running.")
    parser.add_argument("--output-json", type=Path, default=None, help="Write JSON evidence artifact.")
    parser.add_argument("--output-md", type=Path, default=None, help="Write Markdown evidence artifact.")
    parser.add_argument(
        "--accepted-by",
        default="PENDING — deployment owner sign-off required",
        help="Deployment owner who verified/accepted the drill.",
    )
    parser.add_argument(
        "--environment",
        default="local-ephemeral-baseline",
        help="Deployment/environment label recorded in evidence.",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    refusal = unsafe_arguments(args)
    if refusal:
        parser.error(refusal)
    if not args.ephemeral and not args.restore_db_url:
        parser.error("specify --ephemeral or --restore-db-url")

    try:
        evidence = load_evidence(args)
    except (OSError, ValueError) as err:
        parser.error(str(err))

    report = run_drill(args, evidence)
    md = render_markdown_report(report)
    payload = dataclasses.asdict(report)

    if args.output_json:
        args.output_json.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    if args.output_md:
        args.output_md.write_text(md + "\n", encoding="utf-8")

    print(md)
    return {"PASS": 0, "FAIL": 1}.get(report.verdict, 3)


if __name__ == "__main__":
    raise SystemExit(main())
