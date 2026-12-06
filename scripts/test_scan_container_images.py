#!/usr/bin/env python3
"""Unit tests for scripts/scan-container-images.py and container-scan CI wiring."""

from __future__ import annotations

from contextlib import redirect_stderr, redirect_stdout
from datetime import date
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parent.parent
SCRIPT_PATH = REPO_ROOT / "scripts" / "scan-container-images.py"
SPEC = importlib.util.spec_from_file_location("scan_container_images", SCRIPT_PATH)
assert SPEC is not None and SPEC.loader is not None
scanner = importlib.util.module_from_spec(SPEC)
sys.modules["scan_container_images"] = scanner
SPEC.loader.exec_module(scanner)

EXPECTED_SERVICE_CRATES = [
    "authentication/authentication-service-with-axum",
    "care-pathway/care-pathway-service-with-axum",
    "case-folder/case-folder-service-with-rust",
    "case/case-service-with-axum",
    "course/course-service-with-axum",
    "event/event-service-with-axum",
    "link/link-graph-service-with-axum",
    "organization/organization-service-with-axum",
    "patient-flow/patient-flow-service-with-rust",
    "person/person-service-with-axum",
    "place/place-service-with-axum",
    "thing/thing-service-with-axum",
    "worker/worker-service-with-axum",
]


class ContainerScanTests(unittest.TestCase):
    def test_ci_crates_docker_discovers_every_service(self) -> None:
        env = dict(os.environ)
        env["CI_CHANGED_SINCE"] = ""
        res = subprocess.run(
            ["sh", "scripts/ci-crates.sh", "--docker"],
            cwd=REPO_ROOT,
            env=env,
            capture_output=True,
            text=True,
            check=True,
        )
        listed = [line for line in res.stdout.splitlines() if line.strip()]
        self.assertEqual(listed, EXPECTED_SERVICE_CRATES)

        res_json = subprocess.run(
            ["sh", "scripts/ci-crates.sh", "--json", "--docker"],
            cwd=REPO_ROOT,
            env=env,
            capture_output=True,
            text=True,
            check=True,
        )
        self.assertEqual(json.loads(res_json.stdout), EXPECTED_SERVICE_CRATES)

    def test_all_real_service_dockerfiles_parse_to_debian_13_slim(self) -> None:
        for crate in EXPECTED_SERVICE_CRATES:
            with self.subTest(crate=crate):
                base = scanner.parse_final_stage_base_image(
                    REPO_ROOT / crate / "Dockerfile"
                )
                self.assertEqual(base, "debian:13-slim")

    def test_parse_final_stage_base_image_handles_flags_and_continuations(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            df = Path(tmp) / "Dockerfile"
            df.write_text(
                "# comment\n"
                "FROM --platform=$BUILDPLATFORM rust:1.100-slim AS builder\n"
                "RUN echo hi\n"
                "from --platform=linux/amd64 \\\n"
                "  debian:13-slim AS runtime\n",
                encoding="utf-8",
            )
            self.assertEqual(
                scanner.parse_final_stage_base_image(df), "debian:13-slim"
            )

            empty_df = Path(tmp) / "EmptyDockerfile"
            empty_df.write_text("# nothing here\nRUN echo nope\n", encoding="utf-8")
            with self.assertRaises(ValueError):
                scanner.parse_final_stage_base_image(empty_df)

    def test_repo_policy_file_loads_cleanly_and_enforces_critical(self) -> None:
        policy = scanner.load_policy(
            REPO_ROOT / "ci" / "container-scan-ignore.json",
            today=date(2026, 12, 2),
        )
        self.assertEqual(policy.fail_on_severities, frozenset({"CRITICAL"}))
        self.assertEqual(policy.report_severities, ("CRITICAL", "HIGH"))
        self.assertEqual(policy.active_waivers, {})
        self.assertEqual(policy.expired_waivers, ())

    def test_report_evaluation_and_waiver_expiry(self) -> None:
        sample_report = {
            "Results": [
                {
                    "Target": "mxi-scan (debian 13.0)",
                    "Class": "os-pkgs",
                    "Type": "debian",
                    "Vulnerabilities": [
                        {
                            "VulnerabilityID": "CVE-2026-0001",
                            "PkgName": "libssl3",
                            "InstalledVersion": "3.5.0-1",
                            "FixedVersion": "3.5.0-2",
                            "Severity": "CRITICAL",
                            "Title": "OpenSSL critical bug",
                        },
                        {
                            "VulnerabilityID": "CVE-2026-0002",
                            "PkgName": "curl",
                            "InstalledVersion": "8.0.0-1",
                            "FixedVersion": "",
                            "Severity": "HIGH",
                            "Title": "curl high bug",
                        },
                    ],
                },
                {
                    "Target": "app/service",
                    "Class": "lang-pkgs",
                    "Type": "rustbinary",
                    "Vulnerabilities": [
                        {
                            "VulnerabilityID": "RUSTSEC-2026-9999",
                            "PkgName": "example",
                            "InstalledVersion": "0.1.0",
                            "Severity": "MEDIUM",
                        }
                    ],
                },
            ]
        }

        with tempfile.TemporaryDirectory() as tmp:
            policy_path = Path(tmp) / "policy.json"

            # 1. Default policy: Critical fails (exit 1), High is advisory, Medium omitted.
            policy_path.write_text(
                json.dumps(
                    {
                        "fail_on_severities": ["CRITICAL"],
                        "report_severities": ["CRITICAL", "HIGH"],
                        "ignored_vulnerabilities": [],
                    }
                ),
                encoding="utf-8",
            )
            policy = scanner.load_policy(policy_path, today=date(2026, 12, 2))
            res = scanner.evaluate_trivy_report(sample_report, policy)
            self.assertEqual(res.exit_code, 1)
            self.assertEqual(len(res.failing), 1)
            self.assertEqual(res.failing[0].vuln_id, "CVE-2026-0001")
            self.assertEqual(len(res.advisory), 1)
            self.assertEqual(res.advisory[0].vuln_id, "CVE-2026-0002")

            # 2. High-only report passes (exit 0) and is shown as advisory.
            high_only = {
                "Results": [
                    {
                        "Target": "debian",
                        "Class": "os-pkgs",
                        "Type": "debian",
                        "Vulnerabilities": [
                            {
                                "VulnerabilityID": "CVE-2026-0002",
                                "PkgName": "curl",
                                "InstalledVersion": "8.0.0-1",
                                "Severity": "HIGH",
                            }
                        ],
                    }
                ]
            }
            res_high = scanner.evaluate_trivy_report(high_only, policy)
            self.assertEqual(res_high.exit_code, 0)
            self.assertEqual(len(res_high.advisory), 1)

            # 3. Non-expired waiver waives Critical (exit 0).
            policy_path.write_text(
                json.dumps(
                    {
                        "fail_on_severities": ["CRITICAL"],
                        "report_severities": ["CRITICAL", "HIGH"],
                        "ignored_vulnerabilities": [
                            {
                                "id": "CVE-2026-0001",
                                "reason": "Waiting on upstream Debian point release",
                                "owner": "secops@nhs.wales",
                                "expires": "2026-12-15",
                            }
                        ],
                    }
                ),
                encoding="utf-8",
            )
            policy_waived = scanner.load_policy(policy_path, today=date(2026, 12, 2))
            res_waived = scanner.evaluate_trivy_report(sample_report, policy_waived)
            self.assertEqual(res_waived.exit_code, 0)
            self.assertEqual(len(res_waived.waived), 1)

            # 4. Expired waiver fails closed (exit 1) even if report is clean.
            policy_expired = scanner.load_policy(policy_path, today=date(2026, 12, 20))
            res_expired = scanner.evaluate_trivy_report({"Results": []}, policy_expired)
            self.assertEqual(res_expired.exit_code, 1)
            self.assertEqual(len(res_expired.expired_waivers), 1)

            # 5. Malformed policy missing required metadata fails with exit 2 via CLI.
            bad_policy = Path(tmp) / "bad.json"
            bad_policy.write_text(
                json.dumps(
                    {
                        "fail_on_severities": ["CRITICAL"],
                        "ignored_vulnerabilities": [{"id": "CVE-2026-0001"}],
                    }
                ),
                encoding="utf-8",
            )
            report_file = Path(tmp) / "report.json"
            report_file.write_text(json.dumps(sample_report), encoding="utf-8")
            with redirect_stderr(io.StringIO()):
                rc = scanner.main(
                    [
                        "--mode",
                        "evaluate",
                        "--trivy-json",
                        str(report_file),
                        "--policy",
                        str(bad_policy),
                    ]
                )
            self.assertEqual(rc, 2)

            # 6. CLI --mode evaluate propagates pass/fail accurately.
            with redirect_stdout(io.StringIO()) as buf:
                rc = scanner.main(
                    [
                        "--mode",
                        "evaluate",
                        "--trivy-json",
                        str(report_file),
                        "--policy",
                        str(policy_path),
                        "--today",
                        "2026-12-02",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertIn("Verdict: PASS", buf.getvalue())

    def test_build_and_scan_image_cleans_up_throwaway_tag_on_failure(self) -> None:
        calls: list[list[str]] = []

        def fake_run(cmd: list[str], cwd: Path, check: bool = False, **kwargs: object) -> subprocess.CompletedProcess[str]:
            calls.append(cmd)
            if cmd[0] == "trivy":
                out_idx = cmd.index("--output") + 1
                Path(cmd[out_idx]).write_text(
                    json.dumps(
                        {
                            "Results": [
                                {
                                    "Target": "rustbinary",
                                    "Class": "lang-pkgs",
                                    "Type": "rustbinary",
                                    "Vulnerabilities": [
                                        {
                                            "VulnerabilityID": "CVE-2026-7777",
                                            "PkgName": "openssl-sys",
                                            "InstalledVersion": "0.9.0",
                                            "Severity": "CRITICAL",
                                        }
                                    ],
                                }
                            ]
                        }
                    ),
                    encoding="utf-8",
                )
            return subprocess.CompletedProcess(cmd, 0)

        policy = scanner.load_policy(
            REPO_ROOT / "ci" / "container-scan-ignore.json",
            today=date(2026, 12, 2),
        )
        with mock.patch.object(shutil, "which", return_value="/usr/bin/fake"), mock.patch.object(
            subprocess, "run", side_effect=fake_run
        ), redirect_stdout(io.StringIO()):
            res = scanner.build_and_scan_image(
                repo_root=REPO_ROOT,
                crate="authentication/authentication-service-with-axum",
                engine="podman",
                policy=policy,
            )

        self.assertEqual(res.exit_code, 1)
        self.assertEqual(calls[0][:4], ["podman", "build", "-f", "authentication/authentication-service-with-axum/Dockerfile"])
        self.assertEqual(calls[1][:4], ["podman", "save", "--format", "oci-archive"])
        self.assertEqual(calls[2][:3], ["trivy", "image", "--input"])
        self.assertEqual(calls[-1][:3], ["podman", "rmi", "-f"])

    def test_ci_check_container_scan_is_noop_when_no_dockerfile(self) -> None:
        res = subprocess.run(
            ["sh", "scripts/ci-check.sh", "container-scan", "integrity/integrity-mac-rust-crate"],
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
            check=True,
        )
        self.assertIn("(no Dockerfile)", res.stdout)

    def test_trivy_smoke_against_local_binary_and_cache_if_present(self) -> None:
        if shutil.which("trivy") is None:
            self.skipTest("trivy not installed")
        trivy_cache = Path.home() / "Library" / "Caches" / "trivy" / "db" / "trivy.db"
        trivy_xdg = Path.home() / ".cache" / "trivy" / "db" / "trivy.db"
        if not trivy_cache.is_file() and not trivy_xdg.is_file():
            self.skipTest("local offline trivy DB cache absent")

        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            tar_path = tmp_dir / "empty-docker-save.tar"
            out_json = tmp_dir / "trivy-out.json"

            # Minimal Docker-save image archive with a single empty layer + config.
            layer_tar = tmp_dir / "layer.tar"
            with tarfile.open(layer_tar, "w"):
                pass
            cfg_bytes = json.dumps(
                {
                    "architecture": "amd64",
                    "os": "linux",
                    "rootfs": {"type": "layers", "diff_ids": []},
                }
            ).encode("utf-8")
            manifest_bytes = json.dumps(
                [
                    {
                        "Config": "config.json",
                        "RepoTags": ["mxi-smoke:latest"],
                        "Layers": ["layer.tar"],
                    }
                ]
            ).encode("utf-8")
            with tarfile.open(tar_path, "w") as outer:
                cfg_info = tarfile.TarInfo("config.json")
                cfg_info.size = len(cfg_bytes)
                outer.addfile(cfg_info, io.BytesIO(cfg_bytes))
                man_info = tarfile.TarInfo("manifest.json")
                man_info.size = len(manifest_bytes)
                outer.addfile(man_info, io.BytesIO(manifest_bytes))
                outer.add(layer_tar, arcname="layer.tar")

            cmd = scanner.trivy_scan_command(
                severity_csv="CRITICAL,HIGH",
                output_json=out_json,
                tar_path=tar_path,
                skip_db_update=True,
                offline_scan=True,
            )
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            if proc.returncode != 0:
                self.skipTest(f"local offline trivy archive scan unsupported/unavailable: {proc.stderr.strip()}")
            report = json.loads(out_json.read_text(encoding="utf-8"))
            policy = scanner.load_policy(REPO_ROOT / "ci" / "container-scan-ignore.json")
            res = scanner.evaluate_trivy_report(report, policy)
            self.assertEqual(res.exit_code, 0)

    def test_ci_workflow_yaml_files_parse_cleanly(self) -> None:
        try:
            import yaml
        except ImportError:
            self.skipTest("PyYAML is not installed in this Python environment")

        for rel_path in (
            ".github/workflows/container-scan.yml",
            ".github/workflows/ci.yml",
            ".github/workflows/fuzz.yml",
            ".woodpecker.yml",
        ):
            doc = yaml.safe_load((REPO_ROOT / rel_path).read_text(encoding="utf-8"))
            self.assertIsInstance(doc, dict, rel_path)
            self.assertTrue(doc, rel_path)

        scan_wf = yaml.safe_load(
            (REPO_ROOT / ".github/workflows/container-scan.yml").read_text(
                encoding="utf-8"
            )
        )
        self.assertIn("discover", scan_wf["jobs"])
        self.assertIn("scan", scan_wf["jobs"])

        woodpecker = yaml.safe_load(
            (REPO_ROOT / ".woodpecker.yml").read_text(encoding="utf-8")
        )
        step_names = [step.get("name") for step in woodpecker["steps"]]
        self.assertIn("container-scan", step_names)


if __name__ == "__main__":
    unittest.main()
