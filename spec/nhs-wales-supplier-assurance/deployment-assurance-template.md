# NHS Wales Deployment Assurance Template

Fillable per-deployment pack template satisfying **NWS-G4** (maintained sub-processor register), **NWS-H1** (UK-only residency and data-flow verification), and **NWS-H4** (single-tenant isolation) for **NW-11**.

Copy this template into the customer deployment dossier before go-live and update it on any change to hosting region, sub-processor, or integration endpoint.

| | |
|---|---|
| Governing spec | [spec/nhs-wales-supplier-assurance/index.md](index.md) (§2.1, §3, §5, §6, §7) |
| Architectural context | [spec/architecture/index.md](../architecture/index.md), [spec/dataflow/index.md](../dataflow/index.md) |
| Configuration gate | [`scripts/check-nhs-wales-conformance.py`](../../scripts/check-nhs-wales-conformance.py) |

---

## 1. Deployment Identity & Sign-Off

| Field | Value *(fill per deployment)* |
|---|---|
| **NHS Wales Controller** | `<Health Board / Trust / DHCW organisation name>` |
| **Supplier (UK GDPR Art. 28 Processor)** | `<Supplier legal entity & company number>` |
| **Deployment Environment** | `production` (`APP_ENV=production`) |
| **Customer Tenant Slug** | `<single-tenant customer slug>` *(strictly single-tenant — NWS-H4)* |
| **Primary UK Hosting Provider & Region** | `<e.g. AWS eu-west-2 (London) / Azure UK South>` |
| **UK DR / Backup Region** | `<e.g. UK-only replica / snapshot region, e.g. Azure UK West or multi-AZ eu-west-2>` |
| **WIGTK / DHCW Reference** | `<submission reference and date>` |
| **UK GDPR Art. 28 DPA Reference** | `<contract / DPA version and effective date>` |
| **Released Git SHA / Container Digest** | `<commit SHA and image digest>` |
| **Supplier DPO / SIRO Review** | `<name, role, date>` |
| **NHS Wales Controller SIRO / DPO Sign-Off** | `<name, role, date>` |

---

## 2. Sub-Processor Register (`NWS-G4`, `NWS-H1`)

Every candidate external service in [spec/nhs-wales-supplier-assurance/index.md §2.1](index.md#21-candidate-sub-processors-nws-g4) is pre-listed below, plus the hosting IaaS/KMS layer. Every sub-processor marked `Yes` under **In Use?** MUST operate exclusively in UK regions and carry current security attestation.

| Service / Role | Config Setting Triggering Data Flow | In Use? *(Yes / No)* | Sub-Processor Legal Entity | UK Hosting / Processing Region(s) | Data It Receives | Security Attestation & Expiry *(ISO 27001 / CE+ / SOC 2)* | Art. 28 DPA / Safeguard |
|---|---|---|---|---|---|---|---|
| **Cloud IaaS / Compute & Block Storage** | Host infrastructure (`APP_ENV=production`) | Yes *(fill)* | `<cloud provider>` | `<UK-only region>` | Encrypted OS/application volumes, in-memory PII during request handling | `<e.g. ISO 27001, SOC 2 Type II, expiry YYYY-MM-DD>` | UK-hosted under supplier DPA |
| **Secrets Manager / KMS** | `*_FILE` secrets, KMS volume & backup keys | Yes *(fill)* | `<KMS / Vault operator>` | `<UK-only region>` | PASETO signing seed, HMAC MAC root keys, `WORKER_DATA_ENCRYPTION_KEY_FILE`, DB credentials, OIDC client secret | `<attestation & expiry>` | Hardware/HSM-backed UK key custody |
| **PostgreSQL host** | `DB_URL` (`sslmode=verify-full`) | Yes *(required)* | `<managed DB provider or supplier-operated>` | `<UK-only primary + UK backup region>` | All domain entities (`worker`, `person`, `organization`), encrypted `worker_assessments.{results,notes}` (AES-256-GCM), `sessions`, `auth_events`, `audit_log` | `<attestation & expiry>` | Dedicated single-tenant Postgres instance + per-service DBs (`NWS-H4`) |
| **Object store (bulk artifacts)** | `<P>_BULK_ARTIFACT_BACKEND=s3`, `<P>_BULK_S3_*` | `<Yes / No>` | `<UK S3-compatible provider>` | `<UK-only region, e.g. eu-west-2>` | Full bulk exports and imports of person/organization/worker records | `<attestation & expiry>` | Set `<P>_BULK_S3_REGION` to UK region; delete/expire artifacts per bulk TTL |
| **SMTP relay** | `SMTP_*` (`authentication-service`) | `No` *(required by `AUTH_MAGIC_LINK_ENABLED=false`)* | `<N/A when magic links disabled; fill if controller grants exception>` | `<UK-only if enabled>` | Staff email addresses, magic-link URLs | `<N/A or attestation>` | Refused in NHS Wales conformance (`NWS-A3`); keep disabled |
| **Identity provider** | `AUTH_OIDC_ISSUER_URL` | Yes *(required)* | NHS Wales Microsoft Entra ID / NADEX *(Controller IdP)* | UK / EEA Microsoft tenant (`AUTH_OIDC_REQUIRED_AMR` / `ACR`) | Sign-in identity, `amr`/`acr` MFA claims, mapped ABAC group claims | NHS Wales Entra ID | Controller-operated federated IdP (`NWS-A3`) |
| **Event broker** | `<P>_FLUVIO_ENDPOINT` (`<P>_EVENT_TRANSPORT=outbox`) | `<Yes / No>` | `<managed or supplier-operated Fluvio cluster>` | `<UK-only region>` | Every domain change event envelope, including entity snapshots (where enabled) | `<attestation & expiry>` | Single-tenant broker topics over TLS (`rustls` + `ring`) |
| **OpenTelemetry collector** | `OTLP_ENDPOINT` | `<Yes / No>` | `<telemetry backend operator>` | `<UK-only region>` | Request trace spans and metrics, which can carry record/request identifiers (`OTLP_ALLOW_INSECURE=false`) | `<attestation & expiry>` | Enforce HTTPS/TLS; unset if telemetry export not used |
| **SIEM log collector** | `<P>_SIEM_ENDPOINT` (`AUTH`, `WORKER`, `PERSON`) + `<P>_SIEM_BEARER_TOKEN_FILE` | Yes *(required)* | `<NHS Wales / SOC SIEM operator>` | `<UK-only region>` | OTLP/HTTP JSON Logs (`audit_log` / `auth_events` governance metadata, user/actor, caller IP per retention policy, disclosure flags, chain hashes & MACs; record `old_values`/`new_values` excluded) | `<attestation & expiry>` | HTTPS required (`<P>_SIEM_ALLOW_INSECURE=false`) (`NWS-A6`, `NW-7`) |
| **Off-box checkpoint store** | Per [`agents/share/runbooks/integrity-activation.md`](../../agents/share/runbooks/integrity-activation.md) | `<Yes / No>` | `<append-only object-lock store / external witness>` | `<UK-only region>` | Signed audit-chain checkpoints (digests and sequence numbers; no record content) | `<attestation & expiry>` | Immutable WORM retention in UK region |

---

## 3. UK Data-Flow & Single-Tenant Isolation Diagram (`NWS-H1`, `NWS-H4`)

Every NHS Wales instance is **single-tenant by construction** (no tenant discriminator column or shared database schema) and confined to **UK-only regions**. Replace `<customer>` and `<uk-region>` placeholders with deployment values.

```mermaid
flowchart TB
    subgraph External["External Trust Boundary (TLS 1.2+ / HTTPS)"]
        Browser["NHS Wales Staff Browser"]
        EntraID["NHS Wales Microsoft Entra ID / NADEX (OIDC + MFA)"]
    end

    subgraph TenantVPC["Dedicated Single-Tenant Customer VPC / Account (UK Region Only - e.g. eu-west-2 / UK South)"]
        Ingress["UK Ingress & WAF (TLS 1.2+ termination, TRUSTED_PROXIES)"]
        KMS["UK Secrets Manager & KMS (TOKEN_PRIVATE_KEY_FILE, *_INTEGRITY_MAC_KEY_FILE, WORKER_DATA_ENCRYPTION_KEY_FILE)"]

        subgraph FrontEnds["SvelteKit BFF Front Ends (Magic Link Off, OIDC Only)"]
            FE["worker / person / organization / auth Front Ends"]
        end

        subgraph Services["Rust Service Tier (PASETO v4.public Offline ABAC + MaskPlan)"]
            AuthSvc["authentication-service"]
            WorkerSvc["worker-service (AES-256-GCM assessment columns)"]
            PersonSvc["person-service"]
            OrgSvc["organization-service"]
            LinkSvc["link-graph-service"]
        end

        subgraph DataTier["Dedicated Single-Tenant Persistence (UK Region Only)"]
            PgSQL["Dedicated PostgreSQL 18 (sslmode=verify-full, volume AES-256, per-service DBs + UK DR replicas)"]
            Tantivy["Local Encrypted Search Index Volumes (no encrypted assessment fields indexed)"]
        end
    end

    subgraph UKSubProcessors["Approved UK Sub-Processors (Same UK Residency, Never Shared Across Customers)"]
        S3["UK S3 Bulk Object Store (PERSON_BULK_S3_REGION=uk-only)"]
        SIEM["UK SIEM OTLP/HTTP Collector (<P>_SIEM_ENDPOINT, HTTPS, hashes/MACs only)"]
        OTLP["UK OpenTelemetry Collector (OTLP_ENDPOINT, HTTPS)"]
        Fluvio["Dedicated Event Broker (<P>_FLUVIO_ENDPOINT, TLS)"]
        Witness["Off-Box Audit Checkpoint Store (WORM digests only)"]
    end

    Browser -->|"HTTPS TLS 1.2+"| Ingress
    Ingress -->|"Proxy headers validated via TRUSTED_PROXIES"| FE
    FE -->|"Session cookie + OIDC auth code"| AuthSvc
    AuthSvc <-->|"HTTPS OIDC + amr/acr MFA check"| EntraID
    FE -->|"PASETO v4.public bearer"| WorkerSvc
    FE -->|"PASETO v4.public bearer"| PersonSvc
    FE -->|"PASETO v4.public bearer"| OrgSvc
    FE -->|"PASETO v4.public bearer"| LinkSvc
    Services -->|"/.well-known/paseto-keys (HTTPS)"| AuthSvc
    KMS -.->|"Mounted secrets *_FILE (no env secrets)"| Services
    Services -->|"TLS sslmode=verify-full"| PgSQL
    Services --> Tantivy
    WorkerSvc -->|"HTTPS OTLP/HTTP Logs"| SIEM
    PersonSvc -->|"HTTPS OTLP/HTTP Logs"| SIEM
    AuthSvc -->|"HTTPS OTLP/HTTP Logs"| SIEM
    PersonSvc -->|"TLS (S3 bucket UK-only)"| S3
    Services -->|"HTTPS traces/metrics"| OTLP
    Services -->|"TLS outbox relay"| Fluvio
    Fluvio -->|"Consumer sync"| LinkSvc
    WorkerSvc -->|"Signed chain hashes"| Witness
    PersonSvc -->|"Signed chain hashes"| Witness
```

---

## 4. Data-Flow & Tenant-Isolation Checklist (`NWS-H1`, `NWS-H4`)

Complete before commissioning the instance and attach outputs from the conformance script:

| Control | Verification Requirement | Deployment Status *(Pass / Fail + Evidence)* |
|---|---|---|
| **Dedicated Cloud Account / VPC** | Separate cloud account/subscription and VPC for `<customer>`, no VPC peering to other customers. | `<fill>` |
| **Dedicated PostgreSQL Instance** | Single-tenant PostgreSQL host in `<uk-region>`, distinct DBs per service (`auth`, `worker`, `person`, `organization`, `link_graph`), `DB_URL` enforces `sslmode=verify-full`. | `<fill>` |
| **Dedicated Storage & Backups** | Customer-specific S3 bucket (`PERSON_BULK_S3_BUCKET`, UK region), dedicated volume/snapshot CMK, backups & DR replicas pinned to UK regions (`aws-eu-west-2` / Azure UK). | `<fill>` |
| **Dedicated Cryptographic Keys** | Separate `TOKEN_PRIVATE_KEY_FILE`, `<P>_INTEGRITY_MAC_KEY_FILE`, `<P>_SIEM_BEARER_TOKEN_FILE`, and `WORKER_DATA_ENCRYPTION_KEY_FILE` generated per tenant — zero key reuse across customers. | `<fill>` |
| **Dedicated Entra ID / OIDC App** | Separate Entra ID application registration, `AUTH_OIDC_CLIENT_SECRET_FILE`, `AUTH_OIDC_CLAIM_MAP_FILE`, and `AUTH_OIDC_REQUIRED_AMR`/`ACR`. | `<fill>` |
| **Dedicated SIEM & Observability Stream** | `<P>_SIEM_ENDPOINT` and `OTLP_ENDPOINT` point to tenant-isolated UK collector endpoints (`https://...`), verifying `<P>_SIEM_ALLOW_INSECURE=false` and `OTLP_ALLOW_INSECURE=false`. | `<fill>` |
| **UK Residency Runtime Flags** | `WORKER_DATA_RESIDENCY=uk`, `PERSON_DATA_RESIDENCY=uk`, `*_LAWFUL_BASIS`, `*_ART9_CONDITION` set and reported on `GET /api/compliance`. | `<fill>` |

---

## 5. Pre-Go-Live Evidence Collection Checklist

Run and archive outputs into the customer assurance dossier:

1. **Settings conformance check (NW-15):**
   `python3 scripts/check-nhs-wales-conformance.py --service <worker|person|organization|link-graph|authentication> --env-file <prod.env> --json`
2. **Audit integrity & read-auditing check (NWS-A6):**
   Verify `GET /api/compliance` reports `residency: "uk"`, `audit_reads: true`, `audit_fail_closed: true`, `assessment_encryption.enabled: true` (worker), and `GET /api/audit/verify` returns `verified: true`.
3. **Patch SLA & container scan evidence (NW-8, NW-9):**
   Attach latest CI `container-scan` Trivy JSON artifacts, `cargo-deny` status, and `python3 scripts/check-patch-sla.py --json`.
4. **Restore & availability drill (NWS-A7):**
   Attach output from `python3 scripts/run-restore-drill.py` confirming RPO/RTO gates.
