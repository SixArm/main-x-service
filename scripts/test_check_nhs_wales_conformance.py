"""Unit tests for scripts/check-nhs-wales-conformance.py (NW-15 / DEPLOY-1)."""

from __future__ import annotations

import importlib.util
import io
import json
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

MODULE_PATH = Path(__file__).resolve().parent / "check-nhs-wales-conformance.py"
SPEC = importlib.util.spec_from_file_location("check_nhs_wales_conformance", MODULE_PATH)
assert SPEC is not None and SPEC.loader is not None
conformance = importlib.util.module_from_spec(SPEC)
import sys

sys.modules[SPEC.name] = conformance
SPEC.loader.exec_module(conformance)


_POLICY_DIR = tempfile.TemporaryDirectory()
POLICY_FILE = str(Path(_POLICY_DIR.name) / "nhs-wales-abac.json")
Path(POLICY_FILE).write_text(
    '{"rules": [{"effect": "allow", "actions": ["write"], '
    '"when": {"access": ["write"]}}]}',
    encoding="utf-8",
)

def base_common_env() -> dict[str, str]:
    return {
        "APP_ENV": "production",
        "DB_URL": "postgres://svc:TOP_SECRET_DB_PASSWORD@db.uk.nhs.example:5432/app?sslmode=verify-full",
        "DB_ALLOW_INSECURE": "false",
        "TRUSTED_PROXIES": "10.0.0.0/8",
        "RATE_LIMIT_PER_MINUTE": "120",
        "LOCKOUT_AFTER_FAILURES": "10",
        "OTLP_ENDPOINT": "https://otel.uk.nhs.example:4317",
        "OTLP_ALLOW_INSECURE": "false",
    }


def conformant_env_for(service: str) -> dict[str, str]:
    env = base_common_env()
    if service == "authentication":
        env.update(
            {
                "TOKEN_PRIVATE_KEY_FILE": "/run/secrets/paseto-ed25519.key",
                "AUTH_INTEGRITY_MAC_KEY_FILE": "/run/secrets/auth-mac.key",
                "AUTH_AUDIT_ADDRESS_RETENTION_DAYS": "30",
                "AUTH_MAGIC_LINK_ENABLED": "false",
                "AUTH_OIDC_ISSUER_URL": "https://login.microsoftonline.com/tenant/v2.0",
                "AUTH_OIDC_CLIENT_ID": "nhs-wales-client-id",
                "AUTH_OIDC_CLIENT_SECRET_FILE": "/run/secrets/oidc-client-secret",
                "AUTH_OIDC_REDIRECT_URL": "https://auth.uk.nhs.example/api/auth/oidc/callback",
                "AUTH_OIDC_CLAIM_MAP_FILE": "/etc/mxi/claim-map.json",
                "AUTH_OIDC_JIT_PROVISIONING": "false",
                "AUTH_OIDC_REQUIRED_AMR": "mfa",
                "AUTH_ADMIN_REQUIRE_EXPIRY": "true",
                "AUTH_ATTRIBUTE_VOCABULARY_FILE": "/etc/mxi/vocabulary.json",
                "AUTH_SIEM_ENDPOINT": "https://siem.uk.nhs.example/v1/logs",
                "AUTH_SIEM_ALLOW_INSECURE": "false",
            }
        )
        return env

    prefix = conformance.SERVICE_PREFIXES[service]
    env.update(
        {
            f"{prefix}_REQUIRE_AUTH": "true",
            f"{prefix}_ABAC_POLICY_FILE": POLICY_FILE,
            f"{prefix}_PASETO_KEYS_URL": "https://auth.uk.nhs.example/.well-known/paseto-keys",
        }
    )
    if service != "patient-flow":
        env[f"{prefix}_INTEGRITY_MAC_KEY_FILE"] = f"/run/secrets/{service}-mac.key"
    if service != "link-graph":
        env[f"{prefix}_EVENT_TRANSPORT"] = "outbox"
    if service in {"person", "worker"}:
        env.update(
            {
                f"{prefix}_AUDIT_READS": "true",
                f"{prefix}_AUDIT_FAIL_CLOSED": "true",
                f"{prefix}_DATA_RESIDENCY": "uk",
                f"{prefix}_LAWFUL_BASIS": "public_task",
                f"{prefix}_ART9_CONDITION": "health_or_social_care",
                f"{prefix}_AUDIT_ADDRESS_RETENTION_DAYS": "30",
                f"{prefix}_AUDIT_RETENTION_DAYS": "2920",
                f"{prefix}_RETENTION_INACTIVE_DAYS": "2555",
                f"{prefix}_RETENTION_DELETED_DAYS": "365",
                f"{prefix}_RETENTION_DECEASED_DAYS": "2920",
                f"{prefix}_SIEM_ENDPOINT": "https://siem.uk.nhs.example/v1/logs",
                f"{prefix}_SIEM_ALLOW_INSECURE": "false",
            }
        )
    if service == "worker":
        env["WORKER_DATA_ENCRYPTION_KEY_FILE"] = "/run/secrets/worker-data-encryption.key"
    if service == "person":
        env.update(
            {
                "PERSON_BULK_S3_BUCKET": "nhs-wales-person-exports",
                "PERSON_BULK_S3_REGION": "eu-west-2",
            }
        )
    return env


class NhsWalesConformanceTests(unittest.TestCase):
    def test_all_services_pass_when_fully_configured(self) -> None:
        for service in conformance.SERVICE_PREFIXES:
            with self.subTest(service=service):
                results = conformance.evaluate_conformance(
                    service, conformant_env_for(service)
                )
                failed = [r for r in results if not r.passed]
                self.assertEqual(failed, [], f"unexpected failures for {service}: {failed}")

    def test_empty_env_reports_missing_permissive_settings(self) -> None:
        for service in conformance.SERVICE_PREFIXES:
            with self.subTest(service=service):
                results = conformance.evaluate_conformance(service, {})
                failed_names = {r.setting for r in results if not r.passed}
                self.assertIn("APP_ENV", failed_names)
                self.assertIn("DB_URL", failed_names)
                self.assertIn("TRUSTED_PROXIES", failed_names)
                if service == "authentication":
                    self.assertIn("AUTH_MAGIC_LINK_ENABLED", failed_names)
                    self.assertIn("AUTH_OIDC_ISSUER_URL", failed_names)
                else:
                    prefix = conformance.SERVICE_PREFIXES[service]
                    self.assertIn(f"{prefix}_REQUIRE_AUTH", failed_names)
                    self.assertIn(f"{prefix}_ABAC_POLICY_FILE", failed_names)

    def _policy_failures(self, env: dict[str, str]) -> set[str]:
        results = conformance.evaluate_conformance("organization", env)
        return {r.setting for r in results if not r.passed}

    def test_a_policy_the_service_cannot_use_is_refused(self) -> None:
        """A service that cannot parse its policy boots on the default one."""
        rule = '"effect": "allow", "actions": ["read"]'
        unusable = {
            "not json": "rules:",
            "not an object": "[]",
            "no rules key": "{}",
            "no rules": '{"rules": []}',
            "unknown effect": '{"rules": [{"effect": "permit", "actions": []}]}',
            "unknown action": '{"rules": [{"effect": "allow", "actions": ["see"]}]}',
            "no actions": '{"rules": [{"effect": "allow"}]}',
            "scalar condition": '{"rules": [{' + rule + ', "when": {"a": "b"}}]}',
            "null condition": '{"rules": [{' + rule + ', "when": null}]}',
            "scalar obligation": '{"rules": [{' + rule + ', "obligations": "mask"}]}',
            "repeated key": '{"rules": [{' + rule + ', "effect": "deny"}]}',
        }
        with tempfile.TemporaryDirectory() as tmp:
            for what, text in unusable.items():
                with self.subTest(policy=what):
                    path = Path(tmp) / "policy.json"
                    path.write_text(text, encoding="utf-8")
                    env = conformant_env_for("organization")
                    env["ORGANIZATION_ABAC_POLICY_FILE"] = str(path)
                    self.assertEqual(
                        self._policy_failures(env), {"ORGANIZATION_ABAC_POLICY_FILE"}
                    )

    def test_a_missing_policy_file_is_refused(self) -> None:
        env = conformant_env_for("organization")
        env["ORGANIZATION_ABAC_POLICY_FILE"] = "/nonexistent/policy.json"
        self.assertEqual(self._policy_failures(env), {"ORGANIZATION_ABAC_POLICY_FILE"})

    def test_an_inline_policy_that_overrides_the_file_is_refused(self) -> None:
        env = conformant_env_for("organization")
        env["ORGANIZATION_ABAC_POLICY"] = '{"rules": []}'
        self.assertEqual(self._policy_failures(env), {"ORGANIZATION_ABAC_POLICY"})

    def test_secret_values_never_appear_in_human_or_json_output(self) -> None:
        secret_pw = "SUPER_SECRET_PASSWORD_9911"
        secret_mac = "HEX_SECRET_MAC_KEY_ABCDEF123456"
        secret_url = "https://user:INLINE_URL_SECRET@auth.uk.nhs.example/keys"
        env = conformant_env_for("worker")
        env["DB_URL"] = f"postgres://svc:{secret_pw}@db.example:5432/worker?sslmode=require"
        env.pop("WORKER_INTEGRITY_MAC_KEY_FILE")
        env["WORKER_INTEGRITY_MAC_KEY"] = secret_mac
        env["WORKER_PASETO_KEYS_URL"] = secret_url

        with tempfile.TemporaryDirectory() as tmp:
            env_path = Path(tmp) / "prod.env"
            env_path.write_text(
                "\n".join(f"{k}={v}" for k, v in env.items()) + "\n",
                encoding="utf-8",
            )
            for as_json in (False, True):
                stdout_buf = io.StringIO()
                stderr_buf = io.StringIO()
                args = ["--service", "worker", "--env-file", str(env_path)]
                if as_json:
                    args.append("--json")
                with redirect_stdout(stdout_buf), redirect_stderr(stderr_buf):
                    rc = conformance.main(args)
                self.assertEqual(rc, 1)
                combined = stdout_buf.getvalue() + stderr_buf.getvalue()
                for secret in (secret_pw, secret_mac, "INLINE_URL_SECRET", secret_url):
                    self.assertNotIn(secret, combined)
                if as_json:
                    parsed = json.loads(stdout_buf.getvalue())
                    self.assertFalse(parsed["conformant"])
                    failed = {c["setting"] for c in parsed["checks"] if not c["passed"]}
                    self.assertIn("DB_URL", failed)
                    self.assertIn("WORKER_INTEGRITY_MAC_KEY_FILE", failed)

    def test_edge_cases_and_policy_refusals(self) -> None:
        # 1. sslmode=require is rejected; verify-full is required.
        env = conformant_env_for("organization")
        env["DB_URL"] = "postgres://svc:pw@db.example/org?sslmode=require"
        failed = {r.setting for r in conformance.evaluate_conformance("organization", env) if not r.passed}
        self.assertEqual(failed, {"DB_URL"})

        # 2. DB_ALLOW_INSECURE=true is rejected.
        env = conformant_env_for("organization")
        env["DB_ALLOW_INSECURE"] = "true"
        failed = {r.setting for r in conformance.evaluate_conformance("organization", env) if not r.passed}
        self.assertEqual(failed, {"DB_ALLOW_INSECURE"})

        # 3. http:// PASETO_KEYS_URL is rejected.
        env = conformant_env_for("link-graph")
        env["LINK_GRAPH_PASETO_KEYS_URL"] = "http://auth.internal/.well-known/paseto-keys"
        failed = {r.setting for r in conformance.evaluate_conformance("link-graph", env) if not r.passed}
        self.assertEqual(failed, {"LINK_GRAPH_PASETO_KEYS_URL"})

        # 4. Non-UK S3 region on person is rejected when S3 is configured.
        env = conformant_env_for("person")
        env["PERSON_BULK_S3_REGION"] = "us-east-1"
        failed = {r.setting for r in conformance.evaluate_conformance("person", env) if not r.passed}
        self.assertEqual(failed, {"PERSON_BULK_S3_REGION"})

        # 5. AUTH_MAGIC_LINK_ENABLED=true is rejected.
        env = conformant_env_for("authentication")
        env["AUTH_MAGIC_LINK_ENABLED"] = "true"
        failed = {r.setting for r in conformance.evaluate_conformance("authentication", env) if not r.passed}
        self.assertEqual(failed, {"AUTH_MAGIC_LINK_ENABLED"})

        # 6. Omitting both AUTH_OIDC_REQUIRED_AMR and AUTH_OIDC_REQUIRED_ACR fails;
        # setting either passes.
        env = conformant_env_for("authentication")
        env.pop("AUTH_OIDC_REQUIRED_AMR")
        failed = {r.setting for r in conformance.evaluate_conformance("authentication", env) if not r.passed}
        self.assertEqual(failed, {"AUTH_OIDC_REQUIRED_AMR/ACR"})
        env["AUTH_OIDC_REQUIRED_ACR"] = "urn:oasis:names:tc:SAML:2.0:ac:classes:TimeSyncToken"
        failed = {r.setting for r in conformance.evaluate_conformance("authentication", env) if not r.passed}
        self.assertEqual(failed, set())

        # 7. AUTH_ADMIN_REQUIRE_EXPIRY must be truthy for NHS Wales authentication.
        env = conformant_env_for("authentication")
        env["AUTH_ADMIN_REQUIRE_EXPIRY"] = "false"
        failed = {r.setting for r in conformance.evaluate_conformance("authentication", env) if not r.passed}
        self.assertEqual(failed, {"AUTH_ADMIN_REQUIRE_EXPIRY"})

        # 8. Worker inline WORKER_DATA_ENCRYPTION_KEY without _KEY_FILE fails NWS-A5 check.
        env = conformant_env_for("worker")
        env.pop("WORKER_DATA_ENCRYPTION_KEY_FILE")
        env["WORKER_DATA_ENCRYPTION_KEY"] = "0123456789abcdef" * 4
        failed = {r.setting for r in conformance.evaluate_conformance("worker", env) if not r.passed}
        self.assertEqual(failed, {"WORKER_DATA_ENCRYPTION_KEY_FILE"})

        # 9. SIEM endpoint must be HTTPS and insecure override must remain disabled (NW-7 / NWS-A6).
        for svc in ("authentication", "worker", "person"):
            prefix = conformance.SERVICE_PREFIXES[svc]
            env = conformant_env_for(svc)
            env.pop(f"{prefix}_SIEM_ENDPOINT")
            failed = {r.setting for r in conformance.evaluate_conformance(svc, env) if not r.passed}
            self.assertEqual(failed, {f"{prefix}_SIEM_ENDPOINT"})

            env = conformant_env_for(svc)
            env[f"{prefix}_SIEM_ENDPOINT"] = "http://siem.internal/v1/logs"
            failed = {r.setting for r in conformance.evaluate_conformance(svc, env) if not r.passed}
            self.assertEqual(failed, {f"{prefix}_SIEM_ENDPOINT"})

            env = conformant_env_for(svc)
            env[f"{prefix}_SIEM_ALLOW_INSECURE"] = "true"
            failed = {r.setting for r in conformance.evaluate_conformance(svc, env) if not r.passed}
            self.assertEqual(failed, {f"{prefix}_SIEM_ALLOW_INSECURE"})

        # 10. Audit and record retention schedules are required on worker and person (NW-13 / NWS-A6 / NWS-A8).
        for svc in ("worker", "person"):
            prefix = conformance.SERVICE_PREFIXES[svc]
            retention_setting = f"{prefix}_RETENTION_INACTIVE_DAYS/DELETED_DAYS/DECEASED_DAYS"

            env = conformant_env_for(svc)
            env.pop(f"{prefix}_AUDIT_RETENTION_DAYS")
            failed = {r.setting for r in conformance.evaluate_conformance(svc, env) if not r.passed}
            self.assertEqual(failed, {f"{prefix}_AUDIT_RETENTION_DAYS"})

            env = conformant_env_for(svc)
            env[f"{prefix}_AUDIT_RETENTION_DAYS"] = "0"
            failed = {r.setting for r in conformance.evaluate_conformance(svc, env) if not r.passed}
            self.assertEqual(failed, {f"{prefix}_AUDIT_RETENTION_DAYS"})

            env = conformant_env_for(svc)
            env.pop(f"{prefix}_RETENTION_INACTIVE_DAYS")
            env.pop(f"{prefix}_RETENTION_DELETED_DAYS")
            env.pop(f"{prefix}_RETENTION_DECEASED_DAYS")
            failed = {r.setting for r in conformance.evaluate_conformance(svc, env) if not r.passed}
            self.assertEqual(failed, {retention_setting})

            env = conformant_env_for(svc)
            env[f"{prefix}_RETENTION_DELETED_DAYS"] = "0"
            failed = {r.setting for r in conformance.evaluate_conformance(svc, env) if not r.passed}
            self.assertEqual(failed, {retention_setting})

            env = conformant_env_for(svc)
            env.pop(f"{prefix}_RETENTION_DELETED_DAYS")
            env.pop(f"{prefix}_RETENTION_DECEASED_DAYS")
            failed = {r.setting for r in conformance.evaluate_conformance(svc, env) if not r.passed}
            self.assertEqual(failed, set())

    def test_bad_env_file_returns_exit_code_2(self) -> None:
        stderr_buf = io.StringIO()
        with redirect_stderr(stderr_buf):
            rc = conformance.main(
                ["--service", "worker", "--env-file", "/nonexistent/path/to/env"]
            )
        self.assertEqual(rc, 2)

    def test_deployment_assurance_template_covers_all_spec_subprocessors(self) -> None:
        import re

        spec_dir = Path(__file__).resolve().parent.parent / "spec" / "nhs-wales-supplier-assurance"
        template_path = spec_dir / "deployment-assurance-template.md"
        self.assertTrue(template_path.is_file(), str(template_path))
        content = template_path.read_text(encoding="utf-8")

        for required in (
            "DB_URL",
            "<P>_BULK_ARTIFACT_BACKEND=s3",
            "SMTP_*",
            "AUTH_OIDC_ISSUER_URL",
            "<P>_FLUVIO_ENDPOINT",
            "OTLP_ENDPOINT",
            "<P>_SIEM_ENDPOINT",
            "integrity-activation.md",
            "```mermaid",
            "flowchart TB",
        ):
            self.assertIn(required, content)

        for match in re.finditer(r"\[[^\]]+\]\(([^)#]+)", content):
            target = match.group(1)
            if target.startswith(("http://", "https://")):
                continue
            resolved = (spec_dir / target).resolve()
            self.assertTrue(resolved.exists(), f"broken link {target!r} -> {resolved}")

    def test_pentest_brief_covers_roles_policy_and_links(self) -> None:
        import re

        spec_dir = Path(__file__).resolve().parent.parent / "spec" / "nhs-wales-supplier-assurance"
        brief_path = spec_dir / "penetration-test-brief.md"
        policy_path = spec_dir / "pentest-abac-policy.json"
        vocab_path = spec_dir / "pentest-attribute-vocabulary.json"

        self.assertTrue(brief_path.is_file(), str(brief_path))
        self.assertTrue(policy_path.is_file(), str(policy_path))
        self.assertTrue(vocab_path.is_file(), str(vocab_path))

        policy = json.loads(policy_path.read_text(encoding="utf-8"))
        vocab = json.loads(vocab_path.read_text(encoding="utf-8"))
        self.assertIn("rules", policy)
        for role in (
            "employee",
            "line_manager",
            "hr",
            "occupational_health",
            "payroll",
            "supplier_support_admin",
        ):
            self.assertIn(role, vocab["role"])

        content = brief_path.read_text(encoding="utf-8")
        for required in (
            "employee",
            "line_manager",
            "hr",
            "occupational_health",
            "payroll",
            "supplier_support_admin",
            "machine_peer",
            "<P>_ABAC_POLICY_FILE",
            "AUTH_MAGIC_LINK_ENABLED",
            "AUTH_ADMIN_REQUIRE_EXPIRY",
            "WORKER_DATA_ENCRYPTION_KEY_FILE",
            "<P>_SIEM_ENDPOINT",
        ):
            self.assertIn(required, content)

        for match in re.finditer(r"\[[^\]]+\]\(([^)#]+)", content):
            target = match.group(1)
            if target.startswith(("http://", "https://")):
                continue
            resolved = (spec_dir / target).resolve()
            self.assertTrue(resolved.exists(), f"broken link {target!r} -> {resolved}")


if __name__ == "__main__":
    unittest.main()
