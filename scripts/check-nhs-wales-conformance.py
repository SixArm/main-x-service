#!/usr/bin/env python3
"""NHS Wales deployment conformance checker (spec/nhs-wales-supplier-assurance/index.md §6, NW-15).

Evaluates a service's effective environment (os.environ optionally overlaid
with a dotenv-style --env-file) against every required NHS Wales §6 setting.
Reports setting names, status, and failure reasons without ever printing raw
environment variable values or secrets.

Exit codes:
  0  All applicable checks passed.
  1  One or more settings are missing or at a permissive default.
  2  CLI usage or env-file read error.
"""

from __future__ import annotations

import argparse
import dataclasses
import json
import os
import sys
from pathlib import Path
from typing import Mapping
from urllib.parse import parse_qs, urlparse

TRUTHY = frozenset({"1", "true", "yes", "on"})
FALSY = frozenset({"0", "false", "no", "off"})

# Recognized UK cloud regions for S3-compatible bulk export storage (NWS-H1).
UK_S3_REGIONS = frozenset(
    {
        "eu-west-2",
        "uksouth",
        "ukwest",
        "uk-south",
        "uk-west",
        "eu-london-1",
        "uk-london-1",
    }
)

# The action names a policy rule may list (`ActionPattern`).
POLICY_ACTIONS = frozenset({"read", "write", "delete", "destructive", "*"})

SERVICE_PREFIXES: dict[str, str] = {
    "worker": "WORKER",
    "person": "PERSON",
    "organization": "ORGANIZATION",
    "link-graph": "LINK_GRAPH",
    "authentication": "AUTH",
    "patient-flow": "PATIENT_FLOW",
}


@dataclasses.dataclass(frozen=True)
class CheckResult:
    """Outcome for a single §6 setting check (never stores raw secret values)."""

    setting: str
    passed: bool
    reason: str


def parse_env_file(path: Path) -> dict[str, str]:
    """Parse KEY=VALUE lines from an env file without evaluating shell syntax."""
    parsed: dict[str, str] = {}
    for lineno, raw_line in enumerate(
        path.read_text(encoding="utf-8").splitlines(), start=1
    ):
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("export "):
            line = line[len("export ") :].lstrip()
        if "=" not in line:
            raise ValueError(f"{path}:{lineno}: expected KEY=VALUE")
        key, val = line.split("=", 1)
        key = key.strip()
        if not key:
            raise ValueError(f"{path}:{lineno}: empty variable name")
        val = val.strip()
        if len(val) >= 2 and (
            (val[0] == '"' and val[-1] == '"') or (val[0] == "'" and val[-1] == "'")
        ):
            val = val[1:-1]
        parsed[key] = val
    return parsed


def _get(env: Mapping[str, str], name: str) -> str | None:
    val = env.get(name)
    if val is None:
        return None
    stripped = val.strip()
    return stripped if stripped else None


def _is_truthy(val: str | None) -> bool:
    return val is not None and val.lower() in TRUTHY


def _is_falsy(val: str | None) -> bool:
    return val is not None and val.lower() in FALSY


def _parse_int(val: str | None) -> int | None:
    if val is None:
        return None
    try:
        return int(val, 10)
    except ValueError:
        return None


def _is_https_url(val: str | None) -> bool:
    if val is None:
        return False
    parsed = urlparse(val)
    return parsed.scheme.lower() == "https" and bool(parsed.netloc)


def _check_required_nonempty(env: Mapping[str, str], name: str, why: str) -> CheckResult:
    if _get(env, name) is not None:
        return CheckResult(name, True, "configured")
    return CheckResult(name, False, f"unset or empty ({why})")


def _check_required_truthy(env: Mapping[str, str], name: str, why: str) -> CheckResult:
    val = _get(env, name)
    if _is_truthy(val):
        return CheckResult(name, True, "enabled")
    if val is None:
        return CheckResult(name, False, f"unset (permissive default; {why})")
    return CheckResult(name, False, f"not enabled (expected truthy; {why})")


def _check_positive_int(env: Mapping[str, str], name: str, why: str) -> CheckResult:
    val = _get(env, name)
    n = _parse_int(val)
    if n is not None and n > 0:
        return CheckResult(name, True, "positive integer configured")
    if val is None:
        return CheckResult(name, False, f"unset (off by default; {why})")
    return CheckResult(name, False, f"must be a positive integer ({why})")


def _check_non_negative_int(env: Mapping[str, str], name: str, why: str) -> CheckResult:
    val = _get(env, name)
    n = _parse_int(val)
    if n is not None and n >= 0:
        return CheckResult(name, True, "non-negative integer configured")
    if val is None:
        return CheckResult(name, False, f"unset (using permissive default; {why})")
    return CheckResult(name, False, f"must be a non-negative integer ({why})")


def _check_https_required(env: Mapping[str, str], name: str, why: str) -> CheckResult:
    val = _get(env, name)
    if val is None:
        return CheckResult(name, False, f"unset ({why})")
    if _is_https_url(val):
        return CheckResult(name, True, "https URL configured")
    return CheckResult(name, False, f"must be an https:// URL ({why})")


def _check_db_url(env: Mapping[str, str]) -> CheckResult:
    val = _get(env, "DB_URL")
    if val is None:
        return CheckResult("DB_URL", False, "unset (required in production)")
    parsed = urlparse(val)
    if parsed.scheme not in {"postgres", "postgresql"} or not parsed.hostname:
        return CheckResult("DB_URL", False, "invalid PostgreSQL connection URI")
    qs = parse_qs(parsed.query)
    sslmodes = [m.lower() for m in qs.get("sslmode", [])]
    if "verify-full" not in sslmodes:
        return CheckResult(
            "DB_URL",
            False,
            "missing sslmode=verify-full (required by NWS-A5 / NWS-H1)",
        )
    return CheckResult("DB_URL", True, "sslmode=verify-full configured")


def _check_mac_key_file(env: Mapping[str, str], prefix: str) -> CheckResult:
    file_var = f"{prefix}_INTEGRITY_MAC_KEY_FILE"
    inline_var = f"{prefix}_INTEGRITY_MAC_KEY"
    if _get(env, file_var) is not None:
        return CheckResult(file_var, True, "key file path configured")
    if _get(env, inline_var) is not None:
        return CheckResult(
            file_var,
            False,
            f"unset; inline {inline_var} is set instead of secrets-manager file",
        )
    return CheckResult(file_var, False, "unset (row MACs disabled without a key)")


def _check_encryption_key_file(env: Mapping[str, str], prefix: str) -> CheckResult:
    file_var = f"{prefix}_DATA_ENCRYPTION_KEY_FILE"
    inline_var = f"{prefix}_DATA_ENCRYPTION_KEY"
    if _get(env, file_var) is not None:
        return CheckResult(file_var, True, "data encryption key file path configured")
    if _get(env, inline_var) is not None:
        return CheckResult(
            file_var,
            False,
            f"unset; inline {inline_var} is set instead of secrets-manager file (NWS-A5)",
        )
    return CheckResult(
        file_var,
        False,
        "unset (column-level encryption disabled for special-category fields; NWS-A5 / NWS-A9)",
    )


def _unique_keys(pairs: list) -> dict:
    keys = [key for key, _ in pairs]
    if len(keys) != len(set(keys)):
        raise ValueError("a key is repeated")
    return dict(pairs)


def _is_string_list(value: object) -> bool:
    return isinstance(value, list) and all(isinstance(item, str) for item in value)


def _policy_problem(text: str) -> str | None:
    """Why the services could not use this policy, mirroring the shape
    `authentication-verifier`'s `Policy::from_json` accepts."""
    try:
        document = json.loads(text, object_pairs_hook=_unique_keys)
    except ValueError:
        return "not valid JSON, or a key is repeated"
    rules = document.get("rules") if isinstance(document, dict) else None
    if not isinstance(rules, list) or not rules:
        return 'needs a non-empty "rules" list'
    for index, rule in enumerate(rules):
        if not isinstance(rule, dict):
            return f"rule {index} is not an object"
        if rule.get("effect") not in ("allow", "deny"):
            return f'rule {index} needs an "effect" of allow or deny'
        actions = rule.get("actions")
        if not _is_string_list(actions) or not set(actions) <= POLICY_ACTIONS:
            return f'rule {index} needs "actions" from the known list'
        when = rule.get("when", {})
        if not isinstance(when, dict) or not all(
            _is_string_list(values) for values in when.values()
        ):
            return f'rule {index}: "when" must map each key to a list of strings'
        if not _is_string_list(rule.get("obligations", [])):
            return f'rule {index}: "obligations" must be a list of strings'
    return None


def _check_abac_policy(env: Mapping[str, str], prefix: str) -> list[CheckResult]:
    file_var = f"{prefix}_ABAC_POLICY_FILE"
    inline_var = f"{prefix}_ABAC_POLICY"
    results: list[CheckResult] = []
    if _get(env, inline_var) is not None:
        results.append(
            CheckResult(
                inline_var,
                False,
                f"set; it overrides {file_var}, so the checked file is not in use",
            )
        )
    path = _get(env, file_var)
    if path is None:
        problem = "unset (default policy grants every authenticated reader everything readable)"
    else:
        try:
            problem = _policy_problem(Path(path).read_text(encoding="utf-8"))
        except (OSError, UnicodeError):
            problem = "the file cannot be read (run this on the host that serves it)"
    if problem is None:
        results.append(CheckResult(file_var, True, "readable, well-formed policy"))
    else:
        results.append(
            CheckResult(file_var, False, f"{problem}; the service would use its default policy")
        )
    return results


def evaluate_conformance(service: str, env: Mapping[str, str]) -> list[CheckResult]:
    """Evaluate all §6 NHS Wales settings applicable to `service`."""
    if service not in SERVICE_PREFIXES:
        raise ValueError(f"unknown service: {service}")

    prefix = SERVICE_PREFIXES[service]
    results: list[CheckResult] = []

    # ── Common settings (all services) ───────────────────────────────────────
    app_env = _get(env, "APP_ENV")
    if app_env == "production":
        results.append(CheckResult("APP_ENV", True, "set to production"))
    else:
        results.append(
            CheckResult(
                "APP_ENV",
                False,
                "must equal 'production' to enforce production refusals",
            )
        )

    results.append(_check_db_url(env))

    if _is_truthy(_get(env, "DB_ALLOW_INSECURE")):
        results.append(
            CheckResult(
                "DB_ALLOW_INSECURE",
                False,
                "enabled (must be unset or false for TLS enforcement)",
            )
        )
    else:
        results.append(CheckResult("DB_ALLOW_INSECURE", True, "not enabled"))

    results.append(
        _check_required_nonempty(
            env,
            "TRUSTED_PROXIES",
            "audit rows otherwise record the ingress proxy address",
        )
    )
    results.append(
        _check_positive_int(
            env, "RATE_LIMIT_PER_MINUTE", "rate limiting is off by default"
        )
    )
    results.append(
        _check_positive_int(
            env, "LOCKOUT_AFTER_FAILURES", "failure lockout is off by default"
        )
    )

    if _is_truthy(_get(env, "OTLP_ALLOW_INSECURE")):
        results.append(
            CheckResult(
                "OTLP_ALLOW_INSECURE",
                False,
                "enabled (plain HTTP OTLP export is forbidden)",
            )
        )
    else:
        results.append(CheckResult("OTLP_ALLOW_INSECURE", True, "not enabled"))

    otlp_endpoint = _get(env, "OTLP_ENDPOINT")
    if otlp_endpoint is None:
        results.append(CheckResult("OTLP_ENDPOINT", True, "unset (telemetry export off)"))
    elif _is_https_url(otlp_endpoint):
        results.append(CheckResult("OTLP_ENDPOINT", True, "https URL configured"))
    else:
        results.append(
            CheckResult(
                "OTLP_ENDPOINT",
                False,
                "must use https:// when configured (NWS-H1 / NWS-A5)",
            )
        )

    if service in {"authentication", "person", "worker"}:
        results.append(
            _check_https_required(
                env,
                f"{prefix}_SIEM_ENDPOINT",
                "OTLP/HTTP SIEM collector URL must use https:// (NWS-A6 / NW-7)",
            )
        )
        if _is_truthy(_get(env, f"{prefix}_SIEM_ALLOW_INSECURE")):
            results.append(
                CheckResult(
                    f"{prefix}_SIEM_ALLOW_INSECURE",
                    False,
                    "enabled (plain HTTP SIEM export is forbidden)",
                )
            )
        else:
            results.append(
                CheckResult(f"{prefix}_SIEM_ALLOW_INSECURE", True, "not enabled")
            )

    # ── Authentication service ───────────────────────────────────────────────
    if service == "authentication":
        results.append(
            _check_required_nonempty(
                env, "TOKEN_PRIVATE_KEY_FILE", "PASETO signing key from secrets manager"
            )
        )
        results.append(_check_mac_key_file(env, prefix))
        results.append(
            _check_non_negative_int(
                env,
                "AUTH_AUDIT_ADDRESS_RETENTION_DAYS",
                "controller retention decision must be explicit",
            )
        )

        magic_link = _get(env, "AUTH_MAGIC_LINK_ENABLED")
        if _is_falsy(magic_link):
            results.append(
                CheckResult("AUTH_MAGIC_LINK_ENABLED", True, "explicitly disabled")
            )
        else:
            results.append(
                CheckResult(
                    "AUTH_MAGIC_LINK_ENABLED",
                    False,
                    "must be explicitly false (local login disabled per NWS-A3)",
                )
            )

        results.append(
            _check_https_required(
                env, "AUTH_OIDC_ISSUER_URL", "Entra ID OIDC issuer required (NWS-A3)"
            )
        )
        results.append(
            _check_required_nonempty(
                env, "AUTH_OIDC_CLIENT_ID", "Entra ID OIDC client id required (NWS-A3)"
            )
        )
        results.append(
            _check_required_nonempty(
                env,
                "AUTH_OIDC_CLIENT_SECRET_FILE",
                "OIDC client secret file required (NWS-A3)",
            )
        )
        results.append(
            _check_https_required(
                env, "AUTH_OIDC_REDIRECT_URL", "OIDC callback URL must use https://"
            )
        )

        if (
            _get(env, "AUTH_OIDC_CLAIM_MAP_FILE") is not None
            or _get(env, "AUTH_OIDC_CLAIM_MAP") is not None
        ):
            results.append(
                CheckResult("AUTH_OIDC_CLAIM_MAP", True, "claim mapping configured")
            )
        else:
            results.append(
                CheckResult(
                    "AUTH_OIDC_CLAIM_MAP",
                    False,
                    "unset (set AUTH_OIDC_CLAIM_MAP or AUTH_OIDC_CLAIM_MAP_FILE)",
                )
            )

        if _is_truthy(_get(env, "AUTH_OIDC_JIT_PROVISIONING")):
            results.append(
                CheckResult(
                    "AUTH_OIDC_JIT_PROVISIONING",
                    False,
                    "enabled (must stay false unless controller explicitly approves)",
                )
            )
        else:
            results.append(
                CheckResult(
                    "AUTH_OIDC_JIT_PROVISIONING",
                    True,
                    "disabled (unknown staff refused and audited)",
                )
            )

        results.append(
            _check_required_nonempty(
                env,
                "AUTH_ATTRIBUTE_VOCABULARY_FILE",
                "NHS Wales role vocabulary required",
            )
        )
        if (
            _get(env, "AUTH_OIDC_REQUIRED_AMR") is not None
            or _get(env, "AUTH_OIDC_REQUIRED_ACR") is not None
        ):
            results.append(
                CheckResult(
                    "AUTH_OIDC_REQUIRED_AMR/ACR",
                    True,
                    "IdP MFA claim enforcement configured",
                )
            )
        else:
            results.append(
                CheckResult(
                    "AUTH_OIDC_REQUIRED_AMR/ACR",
                    False,
                    "unset (set AUTH_OIDC_REQUIRED_AMR and/or AUTH_OIDC_REQUIRED_ACR to enforce IdP MFA per NWS-A3)",
                )
            )
        results.append(
            _check_required_truthy(
                env,
                "AUTH_ADMIN_REQUIRE_EXPIRY",
                "standing access=admin must be disabled; require time-bound approved grants (NWS-H3, NW-4)",
            )
        )
        return results

    # ── Resource / aggregator services ───────────────────────────────────────
    results.append(
        _check_required_truthy(
            env,
            f"{prefix}_REQUIRE_AUTH",
            "auth and ABAC are off without it",
        )
    )
    results.extend(_check_abac_policy(env, prefix))
    results.append(
        _check_https_required(
            env,
            f"{prefix}_PASETO_KEYS_URL",
            "offline PASETO verification against authentication-service key set",
        )
    )

    if service != "patient-flow":
        results.append(_check_mac_key_file(env, prefix))

    if service != "link-graph":
        transport = _get(env, f"{prefix}_EVENT_TRANSPORT")
        if transport is not None and transport.lower() == "outbox":
            results.append(
                CheckResult(f"{prefix}_EVENT_TRANSPORT", True, "set to outbox")
            )
        else:
            results.append(
                CheckResult(
                    f"{prefix}_EVENT_TRANSPORT",
                    False,
                    "must equal 'outbox' (default is in-memory)",
                )
            )

    if service in {"person", "worker"}:
        results.append(
            _check_required_truthy(
                env, f"{prefix}_AUDIT_READS", "read auditing is off by default (NWS-A6)"
            )
        )
        results.append(
            _check_required_truthy(
                env,
                f"{prefix}_AUDIT_FAIL_CLOSED",
                "audit failure must refuse reads (NWS-A6)",
            )
        )
        residency = _get(env, f"{prefix}_DATA_RESIDENCY")
        if residency is not None and residency.lower() == "uk":
            results.append(CheckResult(f"{prefix}_DATA_RESIDENCY", True, "set to uk"))
        else:
            results.append(
                CheckResult(
                    f"{prefix}_DATA_RESIDENCY",
                    False,
                    "must equal 'uk' (NWS-H1)",
                )
            )
        results.append(
            _check_required_nonempty(
                env, f"{prefix}_LAWFUL_BASIS", "GDPR Art. 6 lawful basis must be declared"
            )
        )
        results.append(
            _check_required_nonempty(
                env,
                f"{prefix}_ART9_CONDITION",
                "GDPR Art. 9(2) condition must be declared",
            )
        )
        results.append(
            _check_non_negative_int(
                env,
                f"{prefix}_AUDIT_ADDRESS_RETENTION_DAYS",
                "controller IP-retention decision must be explicit",
            )
        )
        results.append(
            _check_positive_int(
                env,
                f"{prefix}_AUDIT_RETENTION_DAYS",
                "audit log retention period must be set so aged audit rows are redacted per NHS schedule (NWS-A6)",
            )
        )
        retention_vars = (
            f"{prefix}_RETENTION_INACTIVE_DAYS",
            f"{prefix}_RETENTION_DELETED_DAYS",
            f"{prefix}_RETENTION_DECEASED_DAYS",
        )
        retention_setting = f"{prefix}_RETENTION_INACTIVE_DAYS/DELETED_DAYS/DECEASED_DAYS"
        bad_retention: list[str] = []
        active_retention: list[str] = []
        for var in retention_vars:
            raw = _get(env, var)
            if raw is None:
                continue
            parsed = _parse_int(raw)
            if parsed is None or parsed <= 0:
                bad_retention.append(var)
            else:
                active_retention.append(var)
        if bad_retention:
            results.append(
                CheckResult(
                    retention_setting,
                    False,
                    f"{', '.join(bad_retention)} must be a positive integer (NWS-A8)",
                )
            )
        elif active_retention:
            results.append(
                CheckResult(
                    retention_setting,
                    True,
                    f"configured ({', '.join(active_retention)})",
                )
            )
        else:
            results.append(
                CheckResult(
                    retention_setting,
                    False,
                    "unset (at least one record retention rule INACTIVE_DAYS, DELETED_DAYS, or DECEASED_DAYS must be configured; NWS-A8)",
                )
            )

    if service == "worker":
        results.append(_check_encryption_key_file(env, prefix))

    if service == "person":
        s3_active = (
            _get(env, "PERSON_BULK_S3_BUCKET") is not None
            or _get(env, "PERSON_BULK_S3_ENDPOINT") is not None
            or _get(env, "PERSON_BULK_S3_REGION") is not None
        )
        if s3_active:
            region = _get(env, "PERSON_BULK_S3_REGION")
            if region is not None and region.lower() in UK_S3_REGIONS:
                results.append(
                    CheckResult("PERSON_BULK_S3_REGION", True, "UK S3 region configured")
                )
            else:
                results.append(
                    CheckResult(
                        "PERSON_BULK_S3_REGION",
                        False,
                        "must be a recognized UK region when S3 bulk storage is configured (NWS-H1)",
                    )
                )
        else:
            results.append(
                CheckResult(
                    "PERSON_BULK_S3_REGION",
                    True,
                    "S3 bulk storage not configured (local artifacts only)",
                )
            )

    return results


def format_report(service: str, results: list[CheckResult]) -> str:
    """Format a human-readable report containing zero secret values."""
    failures = [r for r in results if not r.passed]
    lines = [
        f"nhs-wales-conformance: service={service} "
        f"({len(results) - len(failures)}/{len(results)} passed, {len(failures)} failed)"
    ]
    for r in results:
        tag = "PASS" if r.passed else "FAIL"
        lines.append(f"  [{tag}] {r.setting}: {r.reason}")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Verify effective configuration against NHS Wales spec §6."
    )
    parser.add_argument(
        "--service",
        required=True,
        choices=sorted(SERVICE_PREFIXES.keys()),
        help="Target service profile to evaluate.",
    )
    parser.add_argument(
        "--env-file",
        type=Path,
        help="Optional KEY=VALUE file overlaid onto the current environment.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit machine-readable JSON report (never includes raw values).",
    )
    args = parser.parse_args(argv)

    env = dict(os.environ)
    if args.env_file is not None:
        try:
            env.update(parse_env_file(args.env_file))
        except (OSError, ValueError) as exc:
            print(f"nhs-wales-conformance: error reading env file: {exc}", file=sys.stderr)
            return 2

    results = evaluate_conformance(args.service, env)
    failures = [r for r in results if not r.passed]
    conformant = len(failures) == 0

    if args.json:
        payload = {
            "service": args.service,
            "conformant": conformant,
            "passed": len(results) - len(failures),
            "failed": len(failures),
            "checks": [dataclasses.asdict(r) for r in results],
        }
        print(json.dumps(payload, indent=2))
    else:
        print(format_report(args.service, results))

    return 0 if conformant else 1


if __name__ == "__main__":
    raise SystemExit(main())
