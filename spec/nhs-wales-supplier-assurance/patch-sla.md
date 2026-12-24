# Patch SLA & Advisory Time-to-Patch Register

Vulnerability remediation policy and time-to-patch record for the NHS Wales supplier assurance obligation **NWS-A2** (deliverable **NW-9**, 2026-12-02).

| | |
|---|---|
| Authority | [spec/nhs-wales-supplier-assurance/index.md](index.md) §4 (`NWS-A2`), §8 |
| Machine-readable policy & register | [`ci/advisory-register.json`](../../ci/advisory-register.json) |
| Automated verifier | [`scripts/check-patch-sla.py`](../../scripts/check-patch-sla.py) |

## 1. Scope

This policy covers all deployable software and build surfaces in this repository:

- **Rust crates** (`cargo-deny` advisory checks in `scripts/ci-check.sh deny`, with every optional feature on since 2026-12-24, Dependabot alerts and weekly dependency PRs).
- **Front-end SvelteKit applications** (Dependabot npm security updates and license checks via `scripts/check-front-end-licenses.py`).
- **Container images** (Trivy OS + language-package scans in `.github/workflows/container-scan.yml` and `.woodpecker.yml` via `scripts/scan-container-images.py` and `ci/container-scan-ignore.json`).

## 2. Patch SLA Targets (Severity -> Days)

Remediation windows run from the **detection date** (or upstream advisory publication date if earlier once detected by CI/Dependabot) to the commit merging a patched version, removing the dependency, or recording an approved risk waiver when no fix exists upstream:

| Severity / Classification | Triage Target | Remediation / Resolution SLA | Notes |
|---|---|---|---|
| **Critical** (CVSS >= 9.0 or vendor/Trivy `CRITICAL`) | <= 1 business day | **<= 14 calendar days** | Contractual brief maximum (NWS-A2). Releases outside scheduled maintenance windows. |
| **High** (CVSS 7.0-8.9 or vendor/Trivy `HIGH`) | <= 2 business days | **<= 30 calendar days** | Bundled into the next priority maintenance release or expedited hotfix. |
| **Medium** (CVSS 4.0-6.9 or vendor/Trivy `MEDIUM`) | <= 5 business days | **<= 90 calendar days** | Scheduled in routine dependency refresh cycles. |
| **Low** (CVSS < 4.0 or vendor/Trivy `LOW`) | <= 10 business days | **<= 180 calendar days** | Addressed during regular dependency hygiene passes. |
| **Unmaintained / Informational** (RustSec informational notice, no CVE) | <= 10 business days | **<= 180 calendar days** | Evaluate reachability and schedule migration away from unmaintained crates (e.g. `chrono` -> `jiff`/`time`); never silently suppressed. |

### Waiver rules

When an advisory has no upstream fix (or affects only an uncompiled/disabled feature or dev-only harness):

1. Every active `deny.toml` ignore MUST be registered in [`ci/advisory-register.json`](../../ci/advisory-register.json) with package name, severity, rationale, detection date, and an explicit ISO `review_by` date.
2. Every active container-image ignore in [`ci/container-scan-ignore.json`](../../ci/container-scan-ignore.json) MUST carry `id`, `reason`, `owner`, and ISO `expires`, and MUST also appear in `ci/advisory-register.json`.
3. Temporary security waivers for `CRITICAL` container CVEs or expired `review_by` dates fail closed in CI (`scan-container-images.py` and `check-patch-sla.py`).

## 3. Measurement & Escalation

- **`published_date`:** Upstream RustSec / CVE / GHSA advisory publication date.
- **`detected_date`:** Date surfaced in this repository's `deny` / Dependabot / container scan gate.
- **`resolved_date`:** Date the fix, dependency removal, or documented triage waiver landed on `main`.
- **`time_to_patch_days`:** `resolved_date - detected_date` (or `today - detected_date` for `open` items).
- Any `open` advisory exceeding its SLA window or any `waived` advisory past `review_by` fails `python3 scripts/check-patch-sla.py`.

## 4. Recorded Advisory & Time-to-Patch Register

Starting with the two advisories flagged open on 2026-11-20 (`RUSTSEC-2026-0543` and `RUSTSEC-2026-0555`), plus every active `deny.toml` ignore and resolved `RUSTSEC-*` advisory recorded in git history (`ci/advisory-register.json`):

| ID | Package | Severity | SLA | Detected | Resolved / Triaged | Time to resolve | Review by | Commit | Status & Notes |
|---|---|---|---|---|---|---|---|---|---|
| `RUSTSEC-2026-0543` | `chrono` | unmaintained | 180 d | 2026-11-20 | 2026-11-29 | 9 d | 2027-05-28 | `c4732a569`, `d38f265ed` | **waived** — informational unmaintained notice (published 2026-09-14, no CVE/patch); dev-only in services via `axa-test`, direct in `worker-matcher` & `person-matcher` (migration to `jiff` tracked). |
| `RUSTSEC-2026-0555` | `chrono-tz` | unmaintained | 180 d | 2026-11-20 | 2026-11-29 | 9 d | 2027-05-28 | `c4732a569` | **waived** — informational unmaintained notice (published 2026-09-14, no CVE/patch); dev-dependency only in `event-service-with-axum`. |
| `RUSTSEC-2026-0592` | `url` | medium | 90 d | 2026-11-20 | 2026-11-29 | 9 d | — | `c4732a569` | **patched** — upgraded `url` to `2.5.9` across 13 service lockfiles. |
| `RUSTSEC-2026-0594` | `cookie` | medium | 90 d | 2026-11-23 | 2026-11-29 | 6 d | — | `c4732a569` | **patched** — upgraded `cookie` to `0.18.3` across 13 service lockfiles. |
| `RUSTSEC-2026-0620` | `curve25519-dalek` | high | 30 d | 2026-11-29 | 2026-11-29 | 0 d | 2026-12-29 | `c4732a569`, `d38f265ed` | **waived** — fixed only in `5.1.0`; `rusty_paseto` 0.10.2 still needs the 4.x line. The backend is opt-in and no build here enables it. |
| `RUSTSEC-2026-0382` | `rustls-webpki` | high | 30 d | 2026-10-20 | 2026-10-21 | 1 d | — | `39843368b` | **patched** — upgraded `rustls-webpki` to `0.103.16`. |
| `RUSTSEC-2026-0285` | `rustls` | medium | 90 d | 2026-09-14 | 2026-09-17 | 3 d | — | `a78db78bc`, `449d276d0` | **patched** — bumped `rustls` to `0.23.45`. |
| `RUSTSEC-2026-0258` | `h2` | high | 30 d | 2026-08-17 | 2026-08-21 | 4 d | — | `2c9205651` | **patched** — upgraded `h2` to `0.4.16`. |
| `RUSTSEC-2023-0071` | `rsa` | medium | 90 d | 2026-09-29 | 2026-12-24 | 86 d | 2027-03-24 | — | **waived** — removed on 2026-08-21 (`23aa227f4`, 39 d) with axa's JWT feature; `openidconnect` brought it back behind the optional `oidc` feature, which no published image enables. It leaks through private-key operations, and the service only verifies with the provider's public key. |
| `RUSTSEC-2026-0195` | `quick-xml` | high | 30 d | 2026-07-13 | 2026-07-13 | 0 d | — | `79a7f59b4` | **removed** — left every lockfile on 2026-11-05 with the move to axa; ignore deleted 2026-12-24. |
| `RUSTSEC-2024-0449` | `unsafe-libyaml` | unmaintained | 180 d | 2026-11-03 | 2026-11-03 | 0 d | 2027-05-02 | `3a8cf36ad` | **waived** — reached only through the optional `fluvio` feature, which no published image enables. |
| `RUSTSEC-2024-0437` | `protobuf` | high | 30 d | 2026-07-13 | 2026-07-13 | 0 d | — | `79a7f59b4` | **patched** — every lockfile that holds it has `3.7.2`; ignore deleted 2026-12-24. |
| `RUSTSEC-2024-0436` | `paste` | unmaintained | 180 d | 2026-07-13 | 2026-07-13 | 0 d | 2027-01-01 | `79a7f59b4` | **waived** — reached only through the optional `fluvio` feature, which no published image enables. |
| `RUSTSEC-2024-0384` | `instant` | unmaintained | 180 d | 2026-07-13 | 2026-07-13 | 0 d | 2027-01-01 | `79a7f59b4` | **waived** — reached only through the optional `fluvio` feature, which no published image enables. |
| `RUSTSEC-2024-0370` | `proc-macro-error` | unmaintained | 180 d | 2026-07-13 | 2026-07-13 | 0 d | — | `79a7f59b4` | **removed** — in no lockfile; ignore deleted 2026-12-24. |
| `RUSTSEC-2025-0134` | `rustls-pemfile` | unmaintained | 180 d | 2026-12-24 | 2026-12-24 | 0 d | 2027-06-22 | — | **waived** — reached only through the optional `fluvio` feature, which no published image enables. |
| `RUSTSEC-2026-0441` | `pin-utils` | unmaintained | 180 d | 2026-12-24 | 2026-12-24 | 0 d | 2027-06-22 | — | **waived** — reached only through the optional `fluvio` feature, which no published image enables. |
| `RUSTSEC-2026-0542` | `humantime` | unmaintained | 180 d | 2026-12-24 | 2026-12-24 | 0 d | 2027-06-22 | — | **waived** — reached only through the optional `fluvio` feature, which no published image enables. |

## 5. Verification

```sh
python3 scripts/check-patch-sla.py
```

The checker cross-references every `[advisories].ignore` across all 25 `deny.toml` files and `ci/container-scan-ignore.json` against `ci/advisory-register.json` and exits non-zero if any SLA is breached, any waiver review date has expired, or any ignore is undocumented.
