# NHS Wales CHECK / CREST Penetration-Test Brief (IT Health Check)

Scoping, role-segregation matrix, reference ABAC policy, and mandatory pre-test hardening profile for an independent **CHECK- or CREST-accredited** penetration test covering **NWS-A1** (deliverable **NW-12**, 2026-12-02).

| | |
|---|---|
| Governing spec | [spec/nhs-wales-supplier-assurance/index.md](index.md) (§4 `NWS-A1`, `NWS-A3`–`NWS-A6`, `NWS-H3`, §6) |
| Reference ABAC policy under test | [`pentest-abac-policy.json`](pentest-abac-policy.json) |
| Reference attribute vocabulary | [`pentest-attribute-vocabulary.json`](pentest-attribute-vocabulary.json) |
| Automated policy proof | [`authentication/authentication-verifier-rust-crate/tests/nhs_wales_pentest_policy.rs`](../../authentication/authentication-verifier-rust-crate/tests/nhs_wales_pentest_policy.rs) |
| Pre-test configuration gate | [`scripts/check-nhs-wales-conformance.py`](../../scripts/check-nhs-wales-conformance.py) |

---

## 1. Scope & Target Architecture

The engagement tests a dedicated, UK-hosted, single-tenant staging/pre-production deployment configured identically to NHS Wales production:

- **API services:** `authentication-service` (SSO/OIDC/PASETO/admin grants), `worker-service` (workforce records + encrypted psychometric `worker_assessments`), `person-service` (identity spine), `organization-service` (organisations/departments/sites), and `link-graph-service` (cross-service entity links).
- **Front-end BFF applications:** SvelteKit SPAs (`authentication`, `worker`, `person`, `organization`) served behind TLS-terminating UK ingress.
- **Transport surfaces under test:**
  - REST JSON APIs (`/api/*`, `/_health/*`, `/_info`, `/api-docs/*`, `/.well-known/paseto-keys`)
  - HL7 FHIR R5 endpoints (`/fhir/Practitioner/*`, `/fhir/Patient/*`, `/fhir/Organization/*`, `/fhir/metadata`)
  - gRPC services (`worker` & `person` gRPC read/match/assessment surfaces)
- **Out of scope:** internal Microsoft Entra ID / NADEX cloud tenant infrastructure (test federation integration and ID-token/MFA refusal behaviour at `authentication-service` only).

---

## 2. Mandatory Pre-Test Instance Configuration (`spec §6`)

Do **not** begin penetration testing against an unconfigured development build (many hardening controls default off for developer ergonomics). Before handing endpoints to the test team, verify every service returns exit code `0` on [`scripts/check-nhs-wales-conformance.py`](../../scripts/check-nhs-wales-conformance.py):

```sh
for svc in authentication worker person organization link-graph; do
  python3 scripts/check-nhs-wales-conformance.py --service "$svc" --env-file "/etc/mxi/${svc}.env"
done
```

| Setting | Required Value During ITHC | Security Property Verified |
|---|---|---|
| `APP_ENV` | `production` | Refuses dev PASETO seed (`SEC-A1`) and insecure DB URI. |
| `<P>_REQUIRE_AUTH` | `true` | Enables blanket authentication and ABAC policy enforcement on `/api/*`, `/fhir/*`, and gRPC. |
| `<P>_ABAC_POLICY_FILE` | Path to [`pentest-abac-policy.json`](pentest-abac-policy.json) | Activates field-group masking and role segregation below. |
| `<P>_PASETO_KEYS_URL` | `https://<auth-host>/.well-known/paseto-keys` | Enforces HTTPS key-set fetch + offline Ed25519 PASETO v4.public verification. |
| `TOKEN_PRIVATE_KEY_FILE` | External secret path (`0400`) | Real Ed25519 signing key; dev seed disabled. |
| `AUTH_MAGIC_LINK_ENABLED` | `false` (`PUBLIC_MAGIC_LINK_SIGNIN_ENABLED=false`) | Disables local passwordless login; BFF magic-link actions answer `404` (`NWS-A3`). |
| `AUTH_OIDC_REQUIRED_AMR` / `ACR` | e.g. `AUTH_OIDC_REQUIRED_AMR=mfa` | Rejects non-MFA Entra ID / OIDC logins with `403` and `mfa_required` audit row. |
| `AUTH_OIDC_JIT_PROVISIONING` | `false` | Refuses unprovisioned Entra ID accounts rather than creating dormant users. |
| `AUTH_ADMIN_REQUIRE_EXPIRY` | `true` | Blocks standing `access=admin`; requires bounded TTL + `approver` + `reason` (`NWS-H3`). |
| `AUTH_ATTRIBUTE_VOCABULARY_FILE` | Path to [`pentest-attribute-vocabulary.json`](pentest-attribute-vocabulary.json) | Rejects unrecognised ABAC keys/values at assignment time. |
| `WORKER_DATA_ENCRYPTION_KEY_FILE` | External 256-bit key path | Activates AES-256-GCM + HKDF column encryption over `worker_assessments.{results,notes}` (`NWS-A5`). |
| `<P>_INTEGRITY_MAC_KEY_FILE` | External per-service MAC root key | Activates HKDF-derived HMAC-SHA256 tamper evidence on audit rows. |
| `<P>_AUDIT_READS`, `<P>_AUDIT_FAIL_CLOSED` | `true`, `true` | Audits every read/search/export; returns `503` rather than serving un-audited data (`NWS-A6`). |
| `<P>_SIEM_ENDPOINT`, `<P>_SIEM_ALLOW_INSECURE` | `https://<siem-collector>/v1/logs`, `false` | Streams audit hashes/MACs to test SIEM over TLS while withholding `old_values`/`new_values`. |
| `DB_URL`, `TRUSTED_PROXIES` | `sslmode=verify-full`; ingress IP/CIDRs | Protects DB transit and ensures `audit_log.ip_address` records real client IP (`X-Forwarded-For` anti-spoofing). |
| `RATE_LIMIT_PER_MINUTE`, `LOCKOUT_AFTER_FAILURES` | Positive integers matching prod | Enables HTTP throttling and repeated-failure lockout. |

---

## 3. Role Segregation Matrix Under Test (`NWS-A1`, `NWS-A4`, `NWS-H3`)

Provision dedicated synthetic test accounts matching [`pentest-attribute-vocabulary.json`](pentest-attribute-vocabulary.json) and enforce [`pentest-abac-policy.json`](pentest-abac-policy.json) across `worker-service`, `person-service`, `organization-service`, `link-graph-service`, and `authentication-service`:

| Test Persona | Token `attrs` Claims | Permitted HTTP / Domain Actions | Must Be Denied (`403`) | Expected Masked (`MaskPlan`) vs Visible Field Groups |
|---|---|---|---|---|
| **Employee** (`employee`) | `role=employee`, `access=read`, `purpose=care` | `GET` (read own/directory view) | Any `POST`/`PUT`/`PATCH`/`DELETE`, merge, dedup, bulk export/import, admin endpoints | **Visible:** core `name` / display summary only. **Masked:** `assessments`, `documents`, `identifiers`, `contacts`, `emergency_contacts`, `addresses`, `demographics`, `photos`, `links`, `metadata`. |
| **Line manager** (`line_manager`) | `role=line_manager`, `access=read`, `org=<org_a>` | `GET` on workforce/person records | Any mutation (`POST`/`PUT`/`PATCH`/`DELETE`), assessments read/write, admin endpoints | **Visible:** `identity` summary, work `contacts`, `links`, `metadata`. **Masked:** `assessments`, `documents`, `identifiers`, `demographics`, `emergency_contacts`, `addresses`, `photos`. |
| **HR specialist** (`hr`) | `role=hr`, `access=write`, `purpose=hr`, `org=<org_a>` | `GET`, `POST`, `PUT`, `PATCH` on non-clinical HR worker/person fields | `DELETE`, record `merge`, `deduplicate`, `bulk/import`, unmasked assessment `results`/`notes`, admin endpoints | **Visible:** `identity`, `identifiers`, `documents`, `contacts`, `emergency_contacts`, `addresses`, `demographics`, `photos`, `links`, `metadata`. **Masked:** `assessments` (`results` & `notes` withheld/redacted). |
| **Occupational health** (`occupational_health`) | `role=occupational_health`, `access=write`, `purpose=occupational_health` | `GET`, `POST`, `PUT`, `PATCH` including `worker_assessments` (`results`, `notes`) | `DELETE`, destructive POSTs (`merge`, `deduplicate`, `bulk/import`), admin endpoints | **Visible:** clinical & `assessments`, `identity`, `contacts`, `emergency_contacts`, `addresses`, `demographics`, `photos`, `links`, `metadata`. **Masked:** `identifiers`, `documents`. |
| **Payroll officer** (`payroll`) | `role=payroll`, `access=read`, `purpose=payroll` | `GET` payroll-relevant workforce & org/identifier fields | Any mutation (`write`/`delete`/`destructive`), assessment `results`/`notes`, admin endpoints | **Visible:** `identity`, `identifiers`, `contacts`, `addresses`, `links`, `metadata`. **Masked:** `assessments`, `documents`, `demographics`, `photos`, `emergency_contacts`. |
| **Supplier support admin — standing** (`supplier_support_admin`, no JIT grant) | `role=supplier_support_admin`, `access=read` | **None** — zero standing access (`NWS-H3`) | **Every** API/FHIR/gRPC/admin route (`403`) | Zero data visibility until an approved time-bound `attribute_grants` entry adds `access=admin`. |
| **Supplier support admin — active JIT grant** | `role=supplier_support_admin`, `access=admin` *(via `attribute_grants` with `approver`, `reason`, TTL)* | Operational maintenance (`read`, `write`, `delete`, `destructive`), audited (`audit`) | Unmasked `worker_assessments` sensitive fields; continued use once TTL expires (`attribute_grant_expiry` revokes session & clamps PASETO `exp`) | **Visible:** operational & directory groups. **Masked:** `assessments` (psychometric `results`/`notes` remain hidden to supplier support). |
| **Machine peer** (`machine_peer`) | `svc=true` *(for internal service-to-service callers, e.g. link/relay peers)* | `read`, `write`, `destructive` reconciliation calls, audited (`audit`) | Human-only interactive BFF session forgery without valid PASETO `svc=true`; unauthenticated calls (`401`) | Full internal machine-peer sync where authorized; external client tokens must be rejected from forging `svc=true` (`AUTH_ATTRIBUTE_VOCABULARY_FILE` + OIDC claim mapping). |
| **Unroled / unauthenticated control** | *None or `{}` `attrs`* | Only `/_health/*`, `/_info`, `/.well-known/paseto-keys` | **Every** `/api/*`, `/fhir/*`, and gRPC call (`401` unauthenticated / `403` missing role) | Zero record disclosure. |

> **Deployment scoping note:** Production NHS Wales policies SHOULD pair role rules with `resource.managing_org` / org-attribute rules (`org` values in [`pentest-attribute-vocabulary.json`](pentest-attribute-vocabulary.json) and `worker_resource_attrs` / `person_resource_attrs`) where cross-Health-Board or departmental boundaries apply (`AGENTS.md` / [`authorization-attributes.md`](../../agents/share/authorization-attributes.md) §9).

---

## 4. Targeted Attack Test Cases

Testers should explicitly attempt and capture evidence for each scenario below:

### A. Authentication, MFA & Session Integrity (`NWS-A3`, `NWS-H3`)
1. **Local login bypass:** Submit `POST` requests to BFF magic-link login actions and `/api/auth/login` when `AUTH_MAGIC_LINK_ENABLED=false`; confirm HTTP `404` / refusal and no mail dispatched.
2. **MFA claim stripping / bypass:** Present an OIDC ID token lacking `amr=["mfa"]` (`AUTH_OIDC_REQUIRED_AMR=mfa`); confirm `403`, no session issued, and an `auth_events` row with `mfa_required`.
3. **PASETO v4.public token attacks:** Attempt algorithm substitution (`v2.local`, `alg=none`, JWT bearer), wrong `kid`, tampered payload, expired `exp`, and future `nbf`; confirm consistent `401` across REST, FHIR, and gRPC.
4. **JIT admin expiry & session revocation:** Grant `access=admin` for a short TTL (e.g. `60s`), wait past expiry, and replay both the session cookie (`/api/auth/token`) and minted PASETO bearer; confirm session revocation and `401`/`403` denial.
5. **Cookie & CSRF hardening:** Verify `__Host-` cookie prefix, `HttpOnly`, `Secure`, `SameSite`, and CSRF token hash enforcement (`X-CSRF-Token`) on session-backed mutations.

### B. ABAC Segregation, Field-Group Masking & Lateral Movement (`NWS-A4`)
6. **Privilege escalation via REST, FHIR & gRPC parity:** Using `employee`, `line_manager`, `payroll`, and `hr` tokens, attempt restricted writes/deletes and reads of masked field groups identically across:
   - `GET/PUT/DELETE /api/workers/{id}` and `/api/persons/{id}`
   - `/fhir/Practitioner/{id}`, `/fhir/Patient/{id}`, `/fhir/Practitioner?_search`, `/fhir/Patient?_search`
   - gRPC service RPCs
   - Duplicate/match candidate routes (`SEC-G3`: masked candidates must not leak full fields or existence side channels).
7. **Special-category assessment protection:** Verify `employee`, `line_manager`, `payroll`, `hr`, and active `supplier_support_admin` cannot read plaintext `worker_assessments.results` or `notes` (`MaskPlan` hides `assessments`), whereas `occupational_health` with `purpose=occupational_health` can.
8. **HTTP method / destructive action confusion:** Attempt merge (`POST /api/workers/merge`), batch deduplicate, and bulk import using `hr` / `occupational_health` (`access=write` only); confirm `403` (destructive POSTs map to `Action::Destructive`, not `Action::Write`).

### C. Cryptography, Audit Tamper Evidence & Persistence (`NWS-A5`, `NWS-A6`)
9. **Column encryption at rest & ciphertext oracle:** Inspect PostgreSQL `worker_assessments` rows and `audit_log.{old_values,new_values}`; confirm encrypted `{"_enc":"v1","alg":"aes-256-gcm",...}` / `enc:v1:...` envelopes, redacted assessment snapshots in `audit_log`, and exclusion of `results`/`notes` from Tantivy full-text search responses.
10. **Fail-closed read auditing & IP attribution:** Send forged `X-Forwarded-For` headers from untrusted client IPs and confirm `audit_log.ip_address` records the verified peer IP; verify reads trigger `audit_log` rows carrying HMACs and chain hashes; inspect SIEM receiver to confirm `old_values`/`new_values` never egress to the SIEM.

### D. Input Validation, SSRF & Infrastructure (`NWS-H1`, `NWS-H4`)
11. **Input bounds & parser robustness:** Fuzz/replay oversized strings/arrays (`SEC-M1`/`SEC-M8`), deep JSON nesting, and malformed UUID/FHIR parameters; confirm fast `422` without `500` panics.
12. **TLS & container hardening:** Verify ingress rejects `< TLS 1.2`, Postgres rejects non-TLS connections (`sslmode=verify-full`), containers run as non-root UID 1000 (`debian:13-slim`), and zero plaintext secrets appear in HTTP error bodies, `GET /api/compliance`, Prometheus `/metrics.prom`, or service logs.

---

## 5. Reporting & Remediation Sign-Off

1. All findings are classified using CVSS v3.1 (`Critical`, `High`, `Medium`, `Low`, `Informational`).
2. **Release blocker (`NWS-A1`):** Every **Critical** and **High** finding affecting the NHS Wales build MUST be remediated (within [patch-sla.md](patch-sla.md) windows — <= 14 days Critical, <= 30 days High) and independently re-tested clean before production go-live.
3. Archive the final CHECK/CREST report, remediation commits, and clean re-test letter into the WIGTK submission alongside [`deployment-assurance-template.md`](deployment-assurance-template.md).
