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

Never logs or writes secrets (`PERSON_INTEGRITY_MAC_KEY`, DB credentials) to
stdout or output reports.
"""

from __future__ import annotations

import argparse
import dataclasses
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
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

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
    passed: bool


def render_markdown_report(report: DrillReport) -> str:
    """Render a Markdown drill evidence record for audit / runbook logs."""
    verdict = "PASS" if report.passed else "FAIL"
    lines = [
        f"## Timed Restore Drill Record — `{report.drill_id}` ({verdict})",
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
            f"| Database restore row parity (`persons`, `audit_log`, `event_outbox`) | `{'PASS' if report.row_counts_source == report.row_counts_restored else 'FAIL'}` | source=`{report.row_counts_source}`, restored=`{report.row_counts_restored}` |",
            f"| Audit chain verify (`GET /api/audit/verify`) | `{'PASS' if report.integrity_checks['audit_chain']['verified'] else 'FAIL'}` | rows=`{report.integrity_checks['audit_chain']['rows']}`, intact=`{report.integrity_checks['audit_chain']['intact']}`, breaks=`{len(report.integrity_checks['audit_chain']['breaks'])}` |",
            f"| Record integrity verify (`GET /api/records/verify`) | `{'PASS' if report.integrity_checks['records']['verified'] else 'FAIL'}` | records=`{report.integrity_checks['records']['records']}`, intact=`{report.integrity_checks['records']['intact']}`, mismatched=`{report.integrity_checks['records']['mismatched']}` |",
            f"| Checkpoint verify with MAC key (`POST /api/audit/checkpoint/verify`) | `{'PASS' if report.integrity_checks['checkpoint']['honoured'] else 'FAIL'}` | verdict=`{report.integrity_checks['checkpoint']['verdict']}` |",
            f"| Cold search rebuild (`SEARCH-1`) | `{'PASS' if report.search_rebuild['search_matched_updated'] else 'FAIL'}` | pending=`{report.search_rebuild['final_pending_records']}`, lag=`{report.search_rebuild['final_lag_seconds']}` s |",
            f"| Event outbox reconciliation | `{'PASS' if report.outbox_reconciliation['events_present'] else 'FAIL'}` | total=`{report.outbox_reconciliation['total_rows']}`, unpublished=`{report.outbox_reconciliation['unpublished_rows']}` |",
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


def run_drill(args: argparse.Namespace) -> DrillReport:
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

            # Phase 1: Seed source database (ephemeral) or take checkpoint on live source.
            checkpoint_payload: dict[str, Any] | None = None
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
            st_a, audit_rep = _http_json("GET", f"{dst_base}/api/audit/verify?limit=1000")
            st_r, rec_rep = _http_json("GET", f"{dst_base}/api/records/verify?limit=100")
            if st_a != 200 or not isinstance(audit_rep, dict):
                raise RuntimeError(f"/api/audit/verify failed ({st_a}): {audit_rep}")
            if st_r != 200 or not isinstance(rec_rep, dict):
                raise RuntimeError(f"/api/records/verify failed ({st_r}): {rec_rep}")
            if checkpoint_payload is None:
                st_c, ckpt_new = _http_json("GET", f"{dst_base}/api/audit/checkpoint")
                if st_c != 200 or not isinstance(ckpt_new, dict):
                    raise RuntimeError(f"/api/audit/checkpoint failed ({st_c}): {ckpt_new}")
                checkpoint_payload = ckpt_new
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
            search_ok = (
                pending_val == 0.0
                and bool(returned_ids)
                and (not person_id or person_id in returned_ids)
            )
            timings["search_cold_rebuild"] = time.monotonic() - t0

            t0 = time.monotonic()
            events_present = restored_outbox["total_rows"] >= (source_outbox.get("total_rows", 0))
            timings["outbox_reconciliation"] = time.monotonic() - t0

            elapsed_rto = time.monotonic() - rto_start

            integrity_ok = (
                bool(audit_rep.get("verified"))
                and not audit_rep.get("breaks")
                and bool(rec_rep.get("verified"))
                and not rec_rep.get("mismatched")
                and bool(ckpt_rep.get("honoured"))
            )
            row_parity_ok = (not source_db_url) or (source_counts == restored_counts)
            passed = row_parity_ok and integrity_ok and search_ok and events_present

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
                row_counts_source=source_counts,
                row_counts_restored=restored_counts,
                integrity_checks={
                    "audit_chain": {
                        "verified": bool(audit_rep.get("verified")),
                        "rows": audit_rep.get("rows", 0),
                        "intact": audit_rep.get("intact", 0),
                        "breaks": audit_rep.get("breaks", []),
                    },
                    "records": {
                        "verified": bool(rec_rep.get("verified")),
                        "records": rec_rep.get("records", 0),
                        "intact": rec_rep.get("intact", 0),
                        "mismatched": rec_rep.get("mismatched", []),
                    },
                    "checkpoint": {
                        "honoured": bool(ckpt_rep.get("honoured")),
                        "verdict": ckpt_rep.get("verdict"),
                    },
                },
                search_rebuild={
                    "final_pending_records": pending_val,
                    "final_lag_seconds": lag_val,
                    "query": query_term,
                    "matched_ids_count": len(returned_ids),
                    "search_matched_updated": search_ok,
                },
                outbox_reconciliation={
                    **restored_outbox,
                    "events_present": events_present,
                },
                patient_flow_production_gates=PATIENT_FLOW_PRODUCTION_GATES,
                passed=passed,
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
            ("--dump-file", args.dump_file),
            ("--source-db-url", args.source_db_url),
            ("--restore-db-url", args.restore_db_url),
        ):
            if value:
                return f"{flag} cannot be used with --ephemeral"
    for out_flag, out_path in (("--output-json", args.output_json), ("--output-md", args.output_md)):
        for in_flag, in_path in (("--dump-file", args.dump_file), ("--mac-key-file", args.mac_key_file)):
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

    report = run_drill(args)
    md = render_markdown_report(report)
    payload = dataclasses.asdict(report)

    if args.output_json:
        args.output_json.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    if args.output_md:
        args.output_md.write_text(md + "\n", encoding="utf-8")

    print(md)
    return 0 if report.passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
