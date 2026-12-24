## 12. Compliance

| Standard | Mechanism |
|---|---|
| HIPAA | Audit log, access tracking, encryption-at-rest, soft delete |
| SIEM audit export | OTLP/HTTP JSON Logs push of `audit_log` governance metadata and chain hashes/MACs (`WORKER_SIEM_*`, `src/compliance/siem_export.rs`, `NW-7` / NWS-A6), persistent `siem_export_cursor`, at-least-once delivery; `old_values`/`new_values` excluded; redirects not followed; a 2xx whose body is not an OTLP response retains the cursor; an OTLP partial success advances it and records the batch's `seq` range and rejected count in `siem_export_rejections`, counted by `worker_siem_rejected_records_total`, never replayed (AUD-C8) |
| Column-level AEAD encryption | AES-256-GCM + HKDF-SHA256 subkeys over `worker_assessments.results` and `notes` (`WORKER_DATA_ENCRYPTION_KEY_FILE`, `NW-5`); audit snapshots omit plaintext when active; reported on `GET /api/compliance` |
| GDPR Art. 15 | `GET /api/workers/{id}/export` |
| GDPR Art. 17 | `POST /api/workers/{id}/erase`: erasure by redaction, the audit chain still verifying. Copies in the outbox, links and review queue are cleared; merged records are named in `also_held_by` for the caller to erase (§6.6) |
| Scheduled retention & purge | `WORKER_RETENTION_INACTIVE_DAYS`, `WORKER_RETENTION_DELETED_DAYS`, `WORKER_RETENTION_DECEASED_DAYS`, `WORKER_AUDIT_RETENTION_DAYS`, `WORKER_RETENTION_SWEEP_SECS`, `WORKER_RETENTION_BATCH_SIZE` (`src/compliance/retention.rs`, `retention_sweep` task, `NW-13` / NWS-A8 / NWS-A6); purges aged records via `erasure::erase_with_basis(..., "retention_schedule", ...)` and redacts expired `audit_log` PII/snapshots while keeping chain hashes/MACs verifiable; posture reported at `GET /api/compliance`. The sweep locks each candidate and re-checks its rule before erasing it, erasure locks the record before deleting anything, a soft-deleted or erased record takes no update or merge, and each purged record leaves this node's search index (other replicas drop it through search catch-up, spec §8.5); run `retention_sweep op:apply` with the server's `SEARCH_INDEX_PATH` (`tests/retention_concurrency_db.rs`, repo `tasks.md` AUD-C2) |
| GDPR Art. 6 / Art. 9 / Ch. V | `WORKER_LAWFUL_BASIS`, `WORKER_ART9_CONDITION`, `WORKER_DATA_RESIDENCY`, `WORKER_TRANSFER_SAFEGUARD`, each `undeclared` until set; reported at `GET /api/compliance` and stamped on every audited access, which also records `cross_border` when `X-Destination-Region` lies outside the declared residency. Declares and records; does not block. |
| HL7 FHIR R5 | `Practitioner` resource bidirectional conversion |
| ISO/IEC 27001 | Operational controls (deployment-side) |

Domain-specific compliance:
[`agents/share/compliance-for-healthcare.md`](../../../agents/share/compliance-for-healthcare.md).

