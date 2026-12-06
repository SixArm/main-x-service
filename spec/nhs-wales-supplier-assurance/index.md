# NHS Wales supplier assurance

Requirements for supplying, UK-hosting and supporting this family as a
managed workforce / HR service for an NHS Wales Health Board, Trust or
Digital Health and Care Wales (DHCW). It turns the procurement brief we
were given (2026-11-20) into numbered requirements, records honestly
what the repository already provides against each, and names the gaps
as tasks in the root [`tasks.md`](../../tasks.md) Phase 15.

The supplier is the **UK GDPR data processor** and a **third-party
supplier**. NHS Wales assesses the supplier's organisation and its
hosted build, not the upstream open-source project. Most of what follows
is therefore about how the family is **deployed and operated**, and this
spec keeps the three kinds of obligation apart:

| Status | Meaning |
|---|---|
| **Met** | The code provides the control today, with the location named. |
| **Partial** | Some of it exists; the missing part is a task. |
| **Gap** | Nothing in the code does this yet; it is a task. |
| **Deployment** | The control comes from how the service is configured and hosted (§6 lists the settings). |
| **Organisational** | A contract, certificate, policy or person; the repository can supply evidence, not the control. |

Figures in this spec that come from the brief, such as the 24–48 hour
breach-notification window, the 14-day critical-patch window, and
Cyber Essentials Plus as the NHS Wales baseline under WHC (2017) 025,
are **as stated in the brief**. Confirm each against the actual tender
and contract before quoting it back to NHS Wales.

## Contents

1. [Scope](#1-scope)
2. [Governance and legal (NWS-G)](#2-governance-and-legal-nws-g)
3. [Hosting, support and off-shoring (NWS-H)](#3-hosting-support-and-off-shoring-nws-h)
4. [Application security (NWS-A)](#4-application-security-nws-a)
5. [Shared responsibility](#5-shared-responsibility)
6. [Deployment settings for an NHS Wales instance](#6-deployment-settings-for-an-nhs-wales-instance)
7. [Supplier assurance pack](#7-supplier-assurance-pack)
8. [Open questions](#8-open-questions)
9. [Cross-references](#9-cross-references)

---

## 1. Scope

**In scope:** the services an HR deployment runs, and the front ends
that call them:

- [worker-service](../../worker/worker-service-with-axum/): the
  workforce registry, including **psychometric and selection
  assessments**, the most sensitive data the family holds about staff.
- [person-service](../../person/person-service-with-axum/): the person
  identity behind each worker (`same_identity`).
- [organization-service](../../organization/organization-service-with-axum/):
  employers, departments, sites.
- [authentication-service](../../authentication/authentication-service-with-axum/):
  sign-in, sessions, PASETO tokens, ABAC attributes.
- [link-graph-service](../../link/link-graph-service-with-axum/): the
  cross-service read model (`employed_by`, `works_at`).

**What the family does not hold today: sickness, absence reasons,
occupational-health notes, disciplinary cases or pay.** The brief's
field-level requirements for those records (NWS-A4, NWS-A5) apply as
**design requirements**: any service in this repository that adds such a
field MUST meet them before the field ships. They apply equally to an
HR application deployed alongside this family that reads worker
identities through `EntityRef`.

## 2. Governance and legal (NWS-G)

| ID | Requirement | Status | What exists / what is missing |
|---|---|---|---|
| **NWS-G1** | The supplier MUST sign a UK GDPR **Article 28 data processing agreement** with the NHS Wales controller, covering processing scope, Article 9 special-category data, breach notification within the contractual window (24–48 h per the brief), and sub-processor management. | Organisational | The technical annex is §4 and §6 of this spec; the sub-processor candidates are §2.1. |
| **NWS-G2** | The supplier MUST complete the **Welsh Information Governance Toolkit (WIGTK)** / DHCW third-party supplier onboarding before go-live. | Organisational | Evidence for its technical sections: §7. |
| **NWS-G3** | The supplier MUST hold **Cyber Essentials Plus**, and SHOULD hold **ISO/IEC 27001** covering hosting and support operations. | Organisational | Neither is a property of the code. The repository supplies ISMS evidence for configuration and supply-chain controls: SBOM, `cargo-deny`, signed reproducible-build inputs (§7). |
| **NWS-G4** | The supplier MUST keep a **sub-processor register**: every external service that receives NHS data, its UK location, and its security attestation (ISO 27001 / SOC 2). | Partial (template ready) | The code determines which external services *can* receive data, so the candidate list is derivable (§2.1 below). **Template delivered (NW-11, 2026-12-02):** [deployment-assurance-template.md](deployment-assurance-template.md) provides the fillable sub-processor register, UK data-flow Mermaid architecture diagram, and single-tenant isolation checklist (`NWS-H4`). Completion and ongoing maintenance of live attestation dates and legal entities per customer deployment remains an operational/supplier responsibility. |
| **NWS-G5** | The supplier MUST confirm that the licences of the shipped software permit commercial hosted delivery, and that hosting creates no obligation to disclose NHS configuration or data. | Met | Every published crate declares `MIT OR Apache-2.0 OR BSD-3-Clause OR GPL-2.0-only OR GPL-3.0-only OR OGL-UK-3.0 OR CC-BY-NC-SA-4.0`; every front end `MIT OR Apache-2.0`. None is AGPL, so running the service over a network creates no source-disclosure duty, and the supplier may choose a permissive licence for distribution. Rust dependencies are gated by the `cargo-deny` licence allow-list in each `deny.toml`; front-end npm dependencies (including the `@lilydesignsystem/*` packages) are gated in CI by [`scripts/check-front-end-licenses.py`](../../scripts/check-front-end-licenses.py) against `deny.toml` and [`ci/front-end-license-policy.json`](../../ci/front-end-license-policy.json) (NW-10, done 2026-12-02). |

### 2.1 Candidate sub-processors (NWS-G4)

Each of these is an external service the code sends data to when its
setting is configured. Each that a deployment uses is a sub-processor
and MUST be UK-hosted (NWS-H1).

| Service | Setting | Data it receives |
|---|---|---|
| PostgreSQL host | `DB_URL` | everything |
| Object store (bulk artifacts) | `<P>_BULK_ARTIFACT_BACKEND=s3`, `<P>_BULK_S3_*` | full exports and imports of records |
| SMTP relay | `SMTP_*` (authentication-service) | staff email addresses, magic-link URLs |
| Identity provider | `AUTH_OIDC_ISSUER_URL` | sign-in identity and claims |
| Event broker | `<P>_FLUVIO_ENDPOINT` | every change event, including record content |
| OpenTelemetry collector | `OTLP_ENDPOINT` | request spans, which can carry identifiers |
| SIEM log collector | `<P>_SIEM_ENDPOINT` (`AUTH`, `WORKER`, `PERSON`) | OTLP/HTTP JSON Logs (`audit_log` / `auth_events` governance metadata and chain hashes/MACs; record snapshots excluded) |
| Off-box checkpoint store | per the [integrity runbook](../../agents/share/runbooks/integrity-activation.md) | audit-chain checkpoints (digests, no record content) |

## 3. Hosting, support and off-shoring (NWS-H)

| ID | Requirement | Status | What exists / what is missing |
|---|---|---|---|
| **NWS-H1** | Production, file attachments, backups and disaster-recovery replicas MUST be in **UK-only** regions, and every sub-processor in §2.1 MUST be UK-located. | Deployment + Partial | Hosting region is a deployment choice. care-pathway declares a residency region (`CARE_PATHWAY_DATA_RESIDENCY`, surfaced at `GET /api/compliance`) and audits an export leaving it as a transfer. worker and person declare it too since 2026-11-20 (`WORKER_DATA_RESIDENCY`, `PERSON_DATA_RESIDENCY`, NW-6), with the Art. 6 / Art. 9 declarations alongside. **Missing:** organization, authentication-service and link-graph declare no region. |
| **NWS-H2** | Staff with administrative or support access to production MUST be **UK-based** and vetted to **BPSS** or **DBS**. | Organisational | — |
| **NWS-H3** | Support access MUST be **just-in-time**, MFA-protected, recorded and customer-approved (or done by screen-share with an NHS Wales administrator). No standing vendor access to live sensitive records. | Partial (code met; host SSH deployment control) | **Delivered (NW-4, 2026-12-02):** `authentication-service` supports time-bound ABAC attribute grants (`attribute_grants` table, `POST`/`DELETE /api/auth/admin/users/{pid}/attribute-grants`, and `user_attributes op:set expires_in:<dur> approver:<who> reason:<why>` + `op:sweep`) requiring explicit expiry, `approver`, and `reason` recorded in `attributes_assigned` audit rows. Session and PASETO lifetimes clamp to the earliest active grant expiry, a background sweeper (`compliance::attribute_grant_expiry`) expires overdue grants and revokes affected sessions, and `AUTH_ADMIN_REQUIRE_EXPIRY=true` refuses standing `access=admin` assignments (checked by [`scripts/check-nhs-wales-conformance.py`](../../scripts/check-nhs-wales-conformance.py)). Shell access to hosts running the CLI task remains a deployment control. |
| **NWS-H4** | The NHS Wales instance MUST be **single-tenant**: its databases and storage are never shared with another customer. | Met by construction + Deployment | No service has a tenant column or multi-tenant mode: each deployment is one customer, with one database per service. The requirement on the deployment is not to put two customers' databases on one Postgres server or one bucket. |

## 4. Application security (NWS-A)

| ID | Requirement | Status | What exists / what is missing |
|---|---|---|---|
| **NWS-A1** | An annual **CHECK- or CREST-accredited** penetration test (IT Health Check) of the hosted build MUST cover the application, its APIs and the cloud infrastructure, including **role segregation** between employees, line managers, HR, payroll and supplier support admins. Critical and High findings MUST be remediated, with evidence. | Organisational (brief ready) | None has been commissioned yet. **Penetration-test brief delivered (NW-12, 2026-12-02):** [`penetration-test-brief.md`](penetration-test-brief.md) specifies scope, mandatory §6 pre-test configuration, targeted attack scenarios, the 7-persona role matrix (`employee`, `line_manager`, `hr`, `occupational_health`, `payroll`, `supplier_support_admin` standing vs active JIT grant, `machine_peer`), and reference [`pentest-abac-policy.json`](pentest-abac-policy.json) / [`pentest-attribute-vocabulary.json`](pentest-attribute-vocabulary.json) verified by [`nhs_wales_pentest_policy.rs`](../../authentication/authentication-verifier-rust-crate/tests/nhs_wales_pentest_policy.rs). Commissioning and executing the accredited annual test remains an organisational obligation. |
| **NWS-A2** | A documented **patch SLA** MUST cover upstream CVEs (critical within 14 days per the brief), backed by automated dependency and **container image** scanning. | Met in code + Policy | `cargo-deny` advisory checks run in CI on every crate; Dependabot is configured ([spec](../dependabot/index.md)); the SBOM renders per release. **Container image scanning delivered (NW-8, 2026-12-02):** [`scripts/scan-container-images.py`](../../scripts/scan-container-images.py) (invoked via [`scripts/ci-check.sh`](../../scripts/ci-check.sh) `container-scan` and [`ci/container-scan-ignore.json`](../../ci/container-scan-ignore.json)) builds each service's `Dockerfile` and runs Trivy across Debian OS packages (`debian:13-slim`) and application binaries, failing on `CRITICAL` vulnerabilities (and expired waivers) while reporting `HIGH` findings. GitHub Actions runs full built-image scans in [`.github/workflows/container-scan.yml`](../../.github/workflows/container-scan.yml) (push/PR/daily schedule), and Codeberg [`.woodpecker.yml`](../../.woodpecker.yml) scans each affected runtime base image remotely (`CONTAINER_SCAN_MODE=base-image`). **Patch SLA & time-to-patch register delivered (NW-9, 2026-12-02):** [patch-sla.md](patch-sla.md) and [`ci/advisory-register.json`](../../ci/advisory-register.json) define severity windows (Critical <= 14 d, High <= 30 d, Medium <= 90 d, Low/Unmaintained <= 180 d) and record remediation/triage history — including the 2026-11-29 triage of `RUSTSEC-2026-0543` (`chrono`, unmaintained) and `RUSTSEC-2026-0555` (`chrono-tz`, dev-only unmaintained), the patched `url` (9 d), `cookie` (6 d), `rustls-webpki` (1 d), `rustls` (3 d), and `h2` (4 d) advisories, and the opt-in AVX-512 `curve25519-dalek` waiver — enforced automatically by [`scripts/check-patch-sla.py`](../../scripts/check-patch-sla.py). |
| **NWS-A3** | Sign-in MUST be federated to **NHS Wales Microsoft Entra ID / NADEX** (OIDC or SAML 2.0) **with MFA**; local login MUST be disabled; there MUST be no shared or built-in vendor accounts. | Partial | **OIDC:** delivered (authentication-service `oidc` feature, `AUTH_OIDC_*`; Entra ID is an OIDC provider), with just-in-time provisioning off by default, and optional ID-token MFA claim enforcement via `AUTH_OIDC_REQUIRED_AMR` / `AUTH_OIDC_REQUIRED_ACR` (NW-2: refuses with `403` and audits `mfa_required` when absent). **SAML 2.0:** deliberately deferred, reasons in [authentication-sessions.md §7a](../../agents/share/authentication-sessions.md); OIDC covers Entra ID. **No built-in accounts:** none exist, and the development signing seed is refused in production (SEC-A1). **Local login:** can be turned off (`AUTH_MAGIC_LINK_ENABLED=false`, NW-1, done 2026-11-20); all front ends now honour `PUBLIC_MAGIC_LINK_SIGNIN_ENABLED=false` (NW-1b, done 2026-12-01), hiding the email form and answering `404` on BFF magic-link actions. **Remaining for NW-2:** verify `AUTH_OIDC_REQUIRED_AMR` / `AUTH_OIDC_REQUIRED_ACR` against a real Entra ID tenant, not only the stub IdP. |
| **NWS-A4** | Access MUST be separated **by field group**, not only by record: line managers see absence dates but not reasons or occupational-health notes; HR and occupational health see reasons and disciplinary files only for their assigned cases or department; payroll sees pay and grade but not disciplinary material. | Partial | The ABAC engine evaluates subject, record and environment attributes and carries obligations (`authentication-verifier`, [authorization-attributes.md](../../agents/share/authorization-attributes.md)); department or case scoping is expressible today as `resource.*` policy. **Targeted field-group masking delivered (NW-3, 2026-12-02):** `authentication-verifier` provides `MaskPlan` (`"mask:<group>"`, fail-closed `mask_all` on `"mask:"`, plus `mask_json_object_fields` hiding unassigned fields), and both `worker-service` and `person-service` enforce `MaskPlan` across REST, FHIR, gRPC, match candidates, and worker assessment routes with exhaustive struct destructuring and serialized-field group coverage tests (`identity`, `identifiers`, `documents`, `contacts`, `emergency_contacts`, `addresses`, `demographics`, `photos`, `links`, `metadata`, plus `assessments` in `worker-service`). Legacy `"mask"` remains all-or-nothing compatible. **Organisational / future schema gap:** absence/sickness/disciplinary/pay sub-resources do not yet exist in schema; any added later MUST be assigned to a field group before shipping, and NHS Wales role policies (line manager / HR / payroll) remain deployment configuration. |
| **NWS-A5** | **TLS 1.2+** in transit; **AES-256 at rest**; **application- or column-level encryption** for special-category fields (sickness, disciplinary, and here also psychometric assessments). | Partial | **Database TLS:** production refuses a `DB_URL` without `sslmode` of `require` or stricter. **HTTP TLS:** terminated at the ingress (Deployment), which MUST refuse below TLS 1.2. **At rest:** volume encryption by the host (Deployment). **Column-level (NW-5, 2026-12-02):** implemented in `worker-service` (`src/compliance/data_encryption.rs`) using AES-256-GCM + HKDF-SHA256 domain subkeys with row/column AAD binding over `worker_assessments.results` and `worker_assessments.notes` under an external key (`WORKER_DATA_ENCRYPTION_KEY_FILE`, key rotation via `assessment_reencrypt`, audit-log snapshot redaction, and exclusion from Tantivy/`worker-matcher` per the search/matching contract). **Remaining:** future sickness/disciplinary/pay tables must adopt the same module before shipping, and production instances must supply `WORKER_DATA_ENCRYPTION_KEY_FILE`. |
| **NWS-A6** | **Tamper-evident audit logs** MUST record every read, create, update and export of sensitive records (user, time, IP, action), be retained per NHS standards, and be exportable to the customer's **SIEM**. | Partial | **Met in code for worker and person (plus `auth_events` in authentication-service):** SHA-256 hash chain over `audit_log` with `/api/audit/verify`, off-box signed checkpoints, read and disclosure auditing with purpose of use, the §164.528 disclosure accounting, keyed MACs. **SIEM export delivered (NW-7, 2026-12-02):** `authentication-service`, `worker-service`, and `person-service` ship committed audit rows as OTLP/HTTP JSON Logs (`POST <endpoint>/v1/logs`, optional `<P>_SIEM_BEARER_TOKEN_FILE`, persistent monotonic Postgres `siem_export_cursor` for at-least-once delivery, chain hashes and MACs carried, record `old_values`/`new_values` excluded, plain non-loopback `http://` refused unless `<P>_SIEM_ALLOW_INSECURE=true`). **Audit retention & scheduled purge delivered (NW-13, 2026-12-02):** `<P>_AUDIT_RETENTION_DAYS` configures redaction of aged `audit_log` PII/snapshots (`user_id`, `ip_address`, `user_agent`, `old_values`, `new_values`, `redacted_at`) in `worker-service` and `person-service` while preserving `prev_hash`, `prev_hash_sha3`, `hash`, `hash_sha3`, `mac`, `ip_commitment`, and `seq` so `/api/audit/verify` keeps verifying chain linkage; `auth_events` retention in `authentication-service` remains an operational backlog item. **Deployment:** read auditing is **off by default** and MUST be enabled, fail-closed, with `<P>_SIEM_ENDPOINT` (`https://`) and `<P>_AUDIT_RETENTION_DAYS` configured (§6, checked by [`scripts/check-nhs-wales-conformance.py`](../../scripts/check-nhs-wales-conformance.py)). **Conflict to resolve:** the caller's address is removed from audit rows after `WORKER_AUDIT_ADDRESS_RETENTION_DAYS` (default 7) under GDPR minimisation; the brief wants IP on the log, so the controller must choose the retention (§8). |
| **NWS-A7** | A tested **24/7 incident response** plan, with notification to NHS Wales inside the contractual window. | Organisational | The [runbooks](../../agents/share/runbooks/) cover technical response for specific failures (key rotation, bus outage, reconciliation divergence, bulk-job recovery); they are inputs to, not a substitute for, the plan. |
| **NWS-A8** | **Retention rules** MUST purge records automatically per the **NHS Wales Records Management Code of Practice**, configurable by the controller. | Met in code (configuration per deployment) | **Scheduled retention & purge delivered (NW-13, 2026-12-02):** `worker-service` and `person-service` read controller-configured `<P>_RETENTION_INACTIVE_DAYS`, `<P>_RETENTION_DELETED_DAYS`, and `<P>_RETENTION_DECEASED_DAYS` (plus `<P>_RETENTION_SWEEP_SECS` / `<P>_RETENTION_BATCH_SIZE`), erase qualifying aged records on the `retention` background loop (and via `retention_sweep` CLI task, dry-run default with `op:apply`) using `erasure::erase_with_basis(..., "retention_schedule", Some(rule))` so child PII rows, search indexes, links, and `audit_log` content snapshots are destroyed while `audit_chain::verify` continues to verify linkage, and expose active rules on `GET /api/compliance`. [`scripts/check-nhs-wales-conformance.py`](../../scripts/check-nhs-wales-conformance.py) enforces `<P>_RETENTION_*_DAYS` on NHS Wales instances; choosing the exact statutory durations remains a controller deployment configuration. |
| **NWS-A9** | At contract end, **all records** MUST be exportable in a structured format (CSV / JSON / SQL), followed by **certified cryptographic erasure**. | Partial | **person:** bulk export in JSONL, CSV and Parquet. **organization:** JSONL, CSV and TSV. **worker (NW-14, 2026-12-02):** whole-workforce streaming bulk export (`POST /api/workers/export`, `GET /api/workers/export/{id}`, `GET /api/workers/bulk-jobs`, JSONL / CSV / TSV, default masked, `masking_profile=full` and `include_soft_deleted=true` gated to elevated `Action::Destructive`, per-record ABAC enforcement, and mandatory delivery-gating `WorkerBulkExport` audit rows) joins single-record GDPR export (`GET /api/workers/{id}/export`). A `pg_dump` meets "SQL" but is not a supported interchange format. **Cryptographic erasure:** encrypted assessment columns (`worker_assessments.results` and `notes`, NW-5) and redacted `audit_log` snapshots under an external key (`WORKER_DATA_ENCRYPTION_KEY_FILE`) are rendered unrecoverable when the external data key is destroyed; remaining unencrypted columns and backups still rely on cloud volume/snapshot destruction attested by the supplier and cloud provider. |

## 5. Shared responsibility

| Control area | Supplier | NHS Wales controller |
|---|---|---|
| Controller duties and DPIA | Supplies the architecture, this spec, and the evidence pack (§7) as processor input to the DPIA. | Is the UK GDPR controller; completes and signs off the DPIA (DPO and SIRO). |
| UK cloud and backups | Provisions, hardens, monitors and backs up the UK environment; manages cloud sub-processors (NWS-G4, NWS-H1). | Approves the hosting location; reviews supplier and cloud assurance through WIGTK. |
| Code and patching | Tracks upstream advisories, builds and patches releases within the SLA (NWS-A2), commissions the annual pen test (NWS-A1). | Reviews pen-test summaries; approves maintenance windows. |
| Identity and provisioning | Maintains the OIDC integration, claim mapping (`AUTH_OIDC_CLAIM_MAP`), attribute vocabulary and ABAC policy templates (NWS-A3, NWS-A4). | Manages accounts, MFA and leaver revocation in Entra ID / NADEX; assigns HR, manager and payroll roles through the groups the claim map reads. |
| Sensitive-field governance | Enforces ABAC, field groups, field encryption and export restrictions in the application. | Decides who may see sickness, disciplinary, pay and assessment fields; reviews access through the audit and disclosure reports. |
| Incident response | Monitors 24/7, contains, and notifies NHS Wales within the contractual window (NWS-A7). | Notifies the ICO and Welsh Government; communicates with staff. |
| Retention and exit | Provides the retention and purge mechanism (NWS-A8) and runs the exit export and certified destruction (NWS-A9). | Sets retention schedules; verifies the exported data at exit. |

## 6. Deployment settings for an NHS Wales instance

These are the settings an NHS Wales deployment MUST have. Every one of
them defaults to the permissive value, so an instance missing one is
silently out of conformance; [`scripts/check-nhs-wales-conformance.py`](../../scripts/check-nhs-wales-conformance.py) (NW-15) checks a service's effective environment (or `--env-file`) against this table, reporting setting names and failures without printing secret values. `<P>` is the
service prefix (`WORKER`, `PERSON`, `ORGANIZATION`, `LINK_GRAPH`, `PATIENT_FLOW`); see
[configuration.md](../../agents/share/configuration.md) for each. A `<P>_` setting applies where that service reads it: audit reads and address retention are person and worker only (plus `AUTH_AUDIT_ADDRESS_RETENTION_DAYS`), bulk S3 is person only (organization stores bulk artifacts locally), integrity MAC keys are omitted on `patient-flow`, and the event transport is not a link-graph setting.

| Setting | Value | Why |
|---|---|---|
| `APP_ENV` | `production` | Enables the production refusals (dev seed, insecure DB). |
| `<P>_REQUIRE_AUTH` | `true` | Authentication and ABAC are **off** without it ([security.md §4](../../agents/share/security.md)). |
| `<P>_ABAC_POLICY_FILE` | the NHS Wales policy | The default policy grants every authenticated reader everything readable. The checker reads the file and requires a well-formed, non-empty policy, and no inline `<P>_ABAC_POLICY` overriding it: a service that cannot parse its policy starts on the default one. |
| `<P>_PASETO_KEYS_URL` | the authentication-service key set, over HTTPS | Offline token verification. |
| `<P>_AUDIT_READS`, `<P>_AUDIT_FAIL_CLOSED` | `true`, `true` | Reads are audited, and a read whose audit row cannot be written is refused (NWS-A6). |
| `<P>_DATA_RESIDENCY`, `<P>_LAWFUL_BASIS`, `<P>_ART9_CONDITION` | `uk`; the controller's basis and Art. 9(2) condition | Recorded on every audited access; an export to a non-UK region is marked a transfer (NWS-H1). Person and worker. |
| `<P>_AUDIT_ADDRESS_RETENTION_DAYS` | the controller's decision | See §8. |
| `<P>_AUDIT_RETENTION_DAYS` | positive integer (days per NHS schedule; `WORKER`, `PERSON`) | Chain-safe redaction of aged `audit_log` PII/snapshots while preserving hash/MAC linkage (NWS-A6, NW-13). |
| `<P>_RETENTION_INACTIVE_DAYS`, `<P>_RETENTION_DELETED_DAYS`, `<P>_RETENTION_DECEASED_DAYS` | positive integer(s) configured by controller (`WORKER`, `PERSON`; optional `<P>_RETENTION_SWEEP_SECS`, `<P>_RETENTION_BATCH_SIZE`) | Automated scheduled purge of aged records per NHS Wales Records Management Code of Practice via Art. 17 erasure pipeline (NWS-A8, NW-13). |
| `<P>_INTEGRITY_MAC_KEY_FILE` | a key from the secrets manager | Without it, row MACs are off and a database-level edit is undetectable. |
| `WORKER_DATA_ENCRYPTION_KEY_FILE` | an AES-256 data key from the secrets manager | Column-level AES-256-GCM encryption for `worker_assessments.results` and `notes` (NWS-A5, NWS-A9, NW-5). |
| `<P>_EVENT_TRANSPORT` | `outbox` | No committed change without its event. |
| `DB_URL` | `sslmode=verify-full`, UK host | NWS-A5, NWS-H1. |
| `TRUSTED_PROXIES` | the ingress addresses | Otherwise every audit row records the proxy's address. |
| `RATE_LIMIT_PER_MINUTE`, `LOCKOUT_AFTER_FAILURES` | set | Both are off by default. |
| `OTLP_ENDPOINT` | a UK collector, or unset | Spans leave the instance (§2.1). |
| `<P>_SIEM_ENDPOINT` | `https://...` UK OTLP collector URL (`AUTH`, `WORKER`, `PERSON`) | At-least-once OTLP/HTTP JSON Logs export of `auth_events` / `audit_log` carrying chain hashes/MACs (NWS-A6, NW-7); plain `http://` refused unless `<P>_SIEM_ALLOW_INSECURE=true`. |
| `<P>_SIEM_BEARER_TOKEN_FILE` | path from the secrets manager (optional) | Bearer token file for collector authentication; omitted cleanly when mTLS is used instead. |
| `<P>_BULK_S3_REGION` | a UK region | Exports leave the database (§2.1). |
| `TOKEN_PRIVATE_KEY_FILE` | from the secrets manager | SEC-A1. |
| `AUTH_OIDC_ISSUER_URL`, `AUTH_OIDC_CLIENT_ID`, `AUTH_OIDC_CLIENT_SECRET_FILE`, `AUTH_OIDC_REDIRECT_URL`, `AUTH_OIDC_CLAIM_MAP` | the NHS Wales Entra ID tenant | NWS-A3. |
| `AUTH_OIDC_REQUIRED_AMR`, `AUTH_OIDC_REQUIRED_ACR` | configured MFA claim value(s), e.g. `AUTH_OIDC_REQUIRED_AMR=mfa` | Enforces `amr` / `acr` MFA evidence on verified ID tokens (NWS-A3, NW-2). |
| `AUTH_MAGIC_LINK_ENABLED` | `false` | No local login (NWS-A3); boot refuses it without a complete OIDC configuration. Front ends: `PUBLIC_MAGIC_LINK_SIGNIN_ENABLED=false`, `PUBLIC_OIDC_SIGNIN_ENABLED=true`. |
| `AUTH_OIDC_JIT_PROVISIONING` | `false` unless the controller decides otherwise | Default off; an unknown staff member is refused and audited. |
| `AUTH_ATTRIBUTE_VOCABULARY_FILE` | the NHS Wales role vocabulary | A mistyped role is rejected rather than silently granting nothing. |
| `AUTH_ADMIN_REQUIRE_EXPIRY` | `true` | Refuses standing `access=admin` assignments; requires time-bound grants with `approver` and `reason` (NWS-H3, NW-4). |
| `AUTH_ADMIN_MAX_GRANT_TTL_SECS` | e.g. `14400` (optional upper bound) | Caps maximum duration for time-bound attribute grants (NWS-H3). |

## 7. Supplier assurance pack

What the repository contributes to the pack. Certificates, the DPA,
staff vetting records and the incident plan come from the supplier's
organisation.

| Pack item | Source in this repository |
|---|---|
| Architecture and data-flow description | [spec/architecture](../architecture/index.md), [spec/dataflow](../dataflow/index.md), [deployment-assurance-template.md](deployment-assurance-template.md) (fillable UK data-flow & single-tenant isolation diagram, NW-11) |
| Security controls and threat model | [agents/share/security.md](../../agents/share/security.md) |
| Regulatory control map | [spec/compliance](../compliance/index.md) |
| This requirement-by-requirement status | this spec, §2–§4 |
| Software bill of materials | the `evidence` CI stage's rendered SBOM artefact, per release |
| Dependency advisory and licence policy | each crate's `deny.toml` + `deny` CI stage; front-end npm licences via [`scripts/check-front-end-licenses.py`](../../scripts/check-front-end-licenses.py) + [`ci/front-end-license-policy.json`](../../ci/front-end-license-policy.json) |
| Patch SLA and time-to-patch register | [patch-sla.md](patch-sla.md), [`ci/advisory-register.json`](../../ci/advisory-register.json), [`scripts/check-patch-sla.py`](../../scripts/check-patch-sla.py) |
| Penetration-test brief & reference ABAC policy | [`penetration-test-brief.md`](penetration-test-brief.md), [`pentest-abac-policy.json`](pentest-abac-policy.json), [`pentest-attribute-vocabulary.json`](pentest-attribute-vocabulary.json) |
| Configuration reference | [agents/share/configuration.md](../../agents/share/configuration.md) |
| Operational runbooks | [agents/share/runbooks/](../../agents/share/runbooks/) |
| Sub-processor candidates | §2.1 and [deployment-assurance-template.md](deployment-assurance-template.md) |

## 8. Open questions

- **Caller address on audit rows.** GDPR minimisation removes it after
  `<P>_AUDIT_ADDRESS_RETENTION_DAYS` (default 7); the brief asks for IP
  on the log, retained per NHS standards. This is the controller's
  decision to record in the DPIA. The supplier's task is only that both
  answers are configurable, which they are.
- **SAML 2.0.** Deferred for want of a vetted pure-Rust implementation
  ([authentication-sessions.md §7a](../../agents/share/authentication-sessions.md)).
  If a tender insists on SAML rather than accepting Entra ID over OIDC,
  that decision reopens as its own security review.
- **Where sickness, disciplinary and pay records live.** Either a new
  service in this family (which then carries NWS-A4/A5 from its first
  field) or a separate HR application reading worker identities. Not
  decided here.
- **Which figures are contractual.** The 24–48 h breach window and the
  14-day critical-patch window are the brief's; the contract sets them.

## 9. Cross-references

- [spec/compliance](../compliance/index.md) — the family-wide obligation → control map; this spec is its NHS Wales supplier view.
- [agents/share/compliance-for-healthcare.md](../../agents/share/compliance-for-healthcare.md), [compliance-for-technology.md](../../agents/share/compliance-for-technology.md)
- [agents/share/security.md](../../agents/share/security.md) — invariants and the activation gate
- [agents/share/authorization-attributes.md](../../agents/share/authorization-attributes.md) — ABAC, obligations
- [agents/share/authentication-sessions.md](../../agents/share/authentication-sessions.md) — sessions, PASETO, OIDC federation
- [agents/share/bulk-import-export.md](../../agents/share/bulk-import-export.md) — the exit-export mechanism
- [agents/share/privacy.md](../../agents/share/privacy.md) — masking and erasure
- root [`tasks.md`](../../tasks.md) Phase 15 — the NW-* tasks
