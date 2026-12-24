//! Hand-written `OpenAPI` 3 description of the care-pathway REST API.
//!
//! The request/response `CarePathway` body is the
//! `care_pathway_matcher::CarePathway` shape. That crate is intentionally
//! dependency-light (no `utoipa`), so the schema is authored here by hand
//! rather than derived — which also keeps the doc accurate to the wire
//! format.

use serde_json::{Value, json};

/// The full `OpenAPI` document, served at `/api-docs/openapi.json`.
#[must_use]
pub fn spec() -> Value {
    json!({
        "openapi": "3.0.3",
        "info": {
            "title": "Care Pathway Service API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Registry of clinical care-pathway identities: CRUD + matching. The request/response body for a pathway is the care-pathway-matcher CarePathway shape. Validation failures (blank name, malformed condition_codes) return 422."
        },
        "paths": paths(),
        "components": components(),
    })
}

/// The `paths` object of the `OpenAPI` document, composed from the
/// CRUD/matching paths and the auxiliary (auth/audit/events/metrics)
/// paths.
fn paths() -> Value {
    let mut paths = crud_paths();
    merge_object(&mut paths, aux_paths());
    merge_object(&mut paths, compliance_paths());
    merge_object(&mut paths, bulk_paths());
    merge_object(&mut paths, tba_recording_paths());
    merge_object(&mut paths, tba_analysis_paths());
    merge_object(&mut paths, constraints_paths());
    merge_object(&mut paths, export_paths());
    merge_object(&mut paths, data_quality_paths());
    merge_object(&mut paths, variants_paths());
    merge_object(&mut paths, instance_paths());
    merge_object(&mut paths, insight_paths());
    paths
}

/// Shallow-merge the top-level keys of `src` into `dst`. Both are JSON
/// objects; this keeps the composed document byte-identical to the
/// single literal it was split from.
fn merge_object(dst: &mut Value, src: Value) {
    if let (Some(dst), Value::Object(src)) = (dst.as_object_mut(), src) {
        for (k, v) in src {
            dst.insert(k, v);
        }
    }
}

/// The CRUD + matching + merge paths.
fn crud_paths() -> Value {
    json!({
            "/api/care-pathways": {
                "get": {
                    "tags": ["care-pathways"],
                    "summary": "List active care pathways (capped at 100)",
                    "responses": { "200": { "description": "List of references",
                        "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/PathwayRef" } } } } } }
                },
                "post": {
                    "tags": ["care-pathways"],
                    "summary": "Create a care pathway",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/CarePathway" } } } },
                    "responses": {
                        "200": { "description": "Created", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/PathwayRef" } } } },
                        "422": { "description": "Validation failure: blank name or malformed condition_codes" }
                    }
                }
            },
            "/api/care-pathways/search": {
                "get": {
                    "tags": ["care-pathways"],
                    "summary": "Case-insensitive name search (Postgres ILIKE, cap 50)",
                    "parameters": [{ "name": "q", "in": "query", "required": true, "schema": { "type": "string" } }],
                    "responses": {
                        "200": { "description": "Matches", "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/PathwayRef" } } } } },
                        "400": { "description": "Missing or blank `q`" }
                    }
                }
            },
            "/api/care-pathways/match": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Rank a query against an explicit candidate list (no persistence)",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/MatchRequest" } } } },
                    "responses": { "200": { "description": "Ranked results (index + MatchResult). Each MatchResult carries `evidence` (an Evidence object) beside its score; scored with no value frequencies, since the population is the caller's." } }
                }
            },
            "/api/care-pathways/check-duplicates": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Match a query against stored pathways",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/CarePathway" } } } },
                    "description": "Each hit carries the matcher's match evidence (agents/share/match-evidence.md), weighed by the cached registry-wide name frequencies once the registry holds at least 1,000 active pathways.",
                    "responses": { "200": { "description": "Scored matches",
                        "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/ScoredRef" } } } } } }
                }
            },
            "/api/care-pathways/merge": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Merge a confirmed duplicate into a surviving pathway",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/MergeRequest" } } } },
                    "responses": {
                        "200": { "description": "The survivor's merged payload + the merged pids" },
                        "403": { "description": "Record-level policy denied the merge of one of the two, or masks it for the caller" },
                        "404": { "description": "main_pid or duplicate_pid not found" },
                        "422": { "description": "main_pid and duplicate_pid are equal" }
                    }
                }
            },
            "/api/care-pathways/merges/recent": {
                "get": { "tags": ["matching"], "summary": "Recent merge-history records", "responses": { "200": { "description": "Merge records" } } }
            }
    })
}

/// The auth / audit / events / single-record / metrics paths.
fn aux_paths() -> Value {
    json!({
            "/api/care-pathways/whoami": {
                "get": {
                    "tags": ["auth"],
                    "summary": "Echo the verified claims of the bearer token",
                    "security": [{ "bearer": [] }],
                    "responses": {
                        "200": { "description": "Verified token claims" },
                        "401": { "description": "Missing or invalid bearer token" }
                    }
                }
            },
            "/api/care-pathways/audit/recent": {
                "get": { "tags": ["audit"], "summary": "Recent audit-log entries across all pathways", "responses": { "200": { "description": "Audit entries" } } }
            },
            "/api/care-pathways/events/recent": {
                "get": { "tags": ["audit"], "summary": "Recent events; one about a pathway the caller may not read is left out", "responses": { "200": { "description": "Events" } } }
            },
            "/api/care-pathways/{pid}": {
                "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": { "tags": ["care-pathways"], "summary": "Fetch the stored care pathway",
                    "responses": { "200": { "description": "CarePathway", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/CarePathway" } } } }, "404": { "description": "Not found" } } },
                "put": { "tags": ["care-pathways"], "summary": "Replace a care pathway's payload",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/CarePathway" } } } },
                    "responses": { "200": { "description": "Updated", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/PathwayRef" } } } }, "403": { "description": "Record-level policy denied the write, or masks the record for the caller" }, "404": { "description": "Not found" }, "422": { "description": "Validation failure: blank name or malformed condition_codes" } } },
                "delete": { "tags": ["care-pathways"], "summary": "Soft-delete a care pathway", "responses": { "200": { "description": "Deleted" }, "403": { "description": "Record-level policy denied the delete, or masks the record for the caller" }, "404": { "description": "Not found, or already deleted" } } }
            },
            "/api/care-pathways/{pid}/audit": {
                "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": { "tags": ["audit"], "summary": "Audit trail for one care pathway", "responses": { "200": { "description": "Audit entries" }, "403": { "description": "Record-level policy denied the read" } } }
            },
            "/metrics.prom": {
                "get": {
                    "tags": ["observability"],
                    "summary": "Prometheus metrics (text-exposition format)",
                    "description": "Process-wide metric registry rendered as Prometheus text (Content-Type: text/plain; version=0.0.4). Mounted at the root (not under /api) and public under blanket JWT enforcement so a scraper needs no token. Configure your scraper with metrics_path: /metrics.prom.",
                    "responses": {
                        "200": {
                            "description": "Prometheus text exposition",
                            "content": { "text/plain": { "schema": { "type": "string" } } }
                        }
                    }
                }
            }
    })
}

/// The compliance-evidence paths (spec §12): posture, SBOM, audit-chain
/// verification, the HIPAA §164.528 accounting of disclosures, and the
/// GDPR Art. 17 erasure endpoint.
fn compliance_paths() -> Value {
    json!({
            "/api/compliance": {
                "get": {
                    "tags": ["compliance"],
                    "summary": "Compliance posture: software identification, controls, declarations",
                    "description": "Build provenance, the IEC 62304 safety classification and its rationale, which controls are actually live in this process, the declared data-protection posture (residency / lawful basis / Art. 9 condition / transfer safeguard, each 'undeclared' until configured), and per-framework lists of what is implemented and what is deliberately NOT claimed.",
                    "responses": { "200": { "description": "Posture report" } }
                }
            },
            "/api/compliance/sbom": {
                "get": {
                    "tags": ["compliance"],
                    "summary": "CycloneDX 1.5 software bill of materials + SOUP register",
                    "description": "Derived at compile time from the crate's own Cargo.lock, merged with the IEC 62304 §8.1.2 annotations in compliance/soup.tsv, so it cannot drift from the running binary. Deterministic: no timestamp, no serial number.",
                    "responses": { "200": { "description": "CycloneDX document" } }
                }
            },
            "/api/compliance/records/verify": {
                "get": {
                    "tags": ["compliance"],
                    "summary": "Verify row-level record integrity",
                    "description": "Recomputes each care-pathway row's content hash and names any row changed outside the service. Complements the audit-chain check: that one proves the trail was not rewritten, this proves the records were not. Soft-deleted and erased rows are included deliberately.",
                    "parameters": [{ "name": "limit", "in": "query", "required": false, "schema": { "type": "integer", "default": 1000, "maximum": 10000, "minimum": 1 } }],
                    "responses": { "200": { "description": "Record integrity report" } }
                }
            },
            "/api/compliance/audit/verify": {
                "get": {
                    "tags": ["compliance"],
                    "summary": "Verify the tamper-evident audit hash chain (HIPAA §164.312(c))",
                    "description": "Recomputes the trailing rows and reports every linkage or content break. Attests to the audit trail only, not to the care_pathways rows.",
                    "parameters": [{ "name": "limit", "in": "query", "required": false, "schema": { "type": "integer", "default": 1000, "maximum": 10000, "minimum": 1 } }],
                    "responses": { "200": { "description": "Chain verification report" } }
                }
            },
            "/api/care-pathways/{pid}/audit/disclosures": {
                "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": {
                    "tags": ["compliance"],
                    "summary": "Accounting of disclosures for one care pathway (HIPAA §164.528)",
                    "description": "Only audit rows classified as an outward disclosure, newest first. The response states whether the accounting is complete, or INCOMPLETE because CARE_PATHWAY_AUDIT_READS is off — an empty list must not be read as 'nothing was disclosed'.",
                    "responses": { "200": { "description": "Disclosure accounting" }, "400": { "description": "pid is not a UUID" }, "403": { "description": "Record-level policy denied the read" } }
                }
            },
            "/api/care-pathways/{pid}/erase": {
                "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "post": {
                    "tags": ["compliance"],
                    "summary": "Erase a care pathway under GDPR Art. 17 (irreversible)",
                    "description": "Replaces the payload with a tombstone, retires the record, destroys the payload snapshots of every merge that names it, its name in the event outbox and the content of every audit row about it, and appends a chained 'erased' accountability row — the audit chain still verifies. This is NOT the reversible soft delete (DELETE /{pid}); it is a DESTRUCTIVE action under ABAC and requires access=admin under the default policy. Idempotent, and complete for an already-deleted or merged-away pid, whose row still holds its payload. Records it was merged with are not erased: `also_held_by` names each that may still hold its content, and the erasure is complete only once each of those has been erased too.",
                    "security": [{ "bearer": [] }],
                    "responses": {
                        "200": { "description": "Erasure outcome (pid, rows redacted, also_held_by, irreversible: true)" },
                        "400": { "description": "pid is not a UUID" },
                        "403": { "description": "Valid credential, but the policy denies a destructive action, on this record or at all, or masks the record for the caller" }
                    }
                }
            }
    })
}

/// The native bulk import/export paths (crate spec §9.4/§13 T-10) + the
/// duplicate-review queue they feed
/// (`agents/share/bulk-import-export.md`). Distinct from the T-14a
/// synchronous `event_log`/`journey_features` export in
/// [`export_paths`] and from the FHIR Bulk Data `$export` operation
/// (`/fhir/$export`, undocumented here — see `src/controllers/fhir.rs`).
fn bulk_paths() -> Value {
    json!({
            "/api/care-pathways/import": {
                "post": {
                    "tags": ["bulk"],
                    "summary": "Submit an async bulk import job",
                    "description": "multipart/form-data: a 'file' field (JSONL/CSV/TSV, selected by the 'format' field, default jsonl), an optional 'dry_run' field. Stable-keyed upsert (deterministic identifier -> provider-scoped pathway code -> pid); a keyless row runs duplicate detection and queues a likely duplicate on the review queue rather than dropping it. Destructive under ABAC.",
                    "parameters": [{ "name": "Idempotency-Key", "in": "header", "required": false, "schema": { "type": "string" }, "description": "A retry with the same key by the same caller returns the same job; another caller's equal key does not." }],
                    "security": [{ "bearer": [] }],
                    "responses": { "202": { "description": "Job accepted" }, "413": { "description": "Upload exceeds the byte cap" } }
                }
            },
            "/api/care-pathways/import/{id}": {
                "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": {
                    "tags": ["bulk"],
                    "summary": "Import job status: counts + errors_url",
                    "responses": { "200": { "description": "Job status" }, "404": { "description": "Unknown, foreign-kind, or expired job id, or another caller's job while enforcement is on" } }
                }
            },
            "/api/care-pathways/export": {
                "post": {
                    "tags": ["bulk"],
                    "summary": "Submit an async bulk export job",
                    "description": "Body: {format, q, limit, offset, masking_profile, include_soft_deleted}. Defaults to the masked view (jsonl); the unmasked 'full' masking_profile is privileged (destructive under ABAC). include_soft_deleted is not yet supported.",
                    "parameters": [{ "name": "Idempotency-Key", "in": "header", "required": false, "schema": { "type": "string" }, "description": "A retry with the same key by the same caller returns the same job; another caller's equal key does not." }],
                    "requestBody": { "required": false, "content": { "application/json": { "schema": { "type": "object" } } } },
                    "responses": { "202": { "description": "Job accepted" }, "403": { "description": "full/soft-deleted requested without elevated authorisation" } }
                }
            },
            "/api/care-pathways/export/{id}": {
                "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": {
                    "tags": ["bulk"],
                    "summary": "Export job status: download_url once complete",
                    "responses": { "200": { "description": "Job status" }, "404": { "description": "Unknown, foreign-kind, or expired job id, or another caller's job while enforcement is on" } }
                }
            },
            "/api/care-pathways/bulk-jobs": {
                "get": {
                    "tags": ["bulk"],
                    "summary": "List recent bulk jobs (newest first)",
                    "description": "Lists both native-bulk and FHIR Bulk Data $export jobs (they share one bulk_jobs table); filter with ?kind= and/or ?status=. While enforcement is on, only the caller's own jobs, unless the policy allows them destructive actions.",
                    "parameters": [
                        { "name": "kind", "in": "query", "required": false, "schema": { "type": "string", "enum": ["import", "export"] } },
                        { "name": "status", "in": "query", "required": false, "schema": { "type": "string" } },
                        { "name": "limit", "in": "query", "required": false, "schema": { "type": "integer", "default": 50, "maximum": 500 } }
                    ],
                    "responses": { "200": { "description": "Recent jobs" } }
                }
            },
            "/api/care-pathways/deduplicate": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Batch-scan active pathways for duplicates into the review queue",
                    "description": "Takes up to `limit` active pathways as probes and scores every pair of them; when more exist, also each against its blocked candidates, and `next_after` continues. A pair is queued `automerged` only when its score is at or above `auto_merge_threshold` AND its evidence strength is `proven`; `consistent` and `contradicted` pairs are queued `pending` at any score. Nothing is merged. A re-scan refreshes score and evidence but never a stored status.",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/BatchDeduplicationRequest" } } } },
                    "responses": { "200": { "description": "Scan report", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/BatchDeduplicationResponse" } } } } }
                }
            },
            "/api/care-pathways/review-queue": {
                "get": {
                    "tags": ["bulk"],
                    "summary": "List the stored duplicate-review queue",
                    "description": "Written by the bulk-import pipeline (provenance = import) when a keyless row matches a likely duplicate. Newest first. An item naming a pathway the caller may not read is left out.",
                    "parameters": [
                        { "name": "status", "in": "query", "required": false, "schema": { "type": "string", "enum": ["pending", "confirmed", "rejected", "automerged"] } },
                        { "name": "limit", "in": "query", "required": false, "schema": { "type": "integer", "default": 100, "maximum": 500 } }
                    ],
                    "responses": { "200": { "description": "Review queue items", "content": { "application/json": { "schema": { "type": "object", "properties": {
                        "items": { "type": "array", "items": { "$ref": "#/components/schemas/ReviewQueueItem" } },
                        "total": { "type": "integer" } } } } } }, "422": { "description": "Unknown status token" } }
                }
            },
            "/api/care-pathways/review-queue/{id}/decision": {
                "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "post": {
                    "tags": ["bulk"],
                    "summary": "Decide one pending review item",
                    "description": "Body: {status: confirmed|rejected}. First-writer-wins: only a pending item can be decided.",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "type": "object", "properties": { "status": { "type": "string", "enum": ["confirmed", "rejected"] } } } } } },
                    "responses": { "200": { "description": "Decided item" }, "403": { "description": "Record-level policy denied the write on one of the two, or masks it for the caller" }, "404": { "description": "Unknown id, or an item naming a pathway the caller may not read" }, "422": { "description": "Item is not pending" } }
                }
            }
    })
}

/// The `components` object of the `OpenAPI` document.
#[allow(clippy::too_many_lines)] // one literal schema document
fn components() -> Value {
    json!({
            "securitySchemes": {
                // The credential is PASETO v4.public, not a JWT — the
                // RS256/JWKS model was decommissioned family-wide (see
                // agents/share/authentication-sessions.md). `bearerFormat`
                // is a free-text hint, so it names what is actually sent.
                "bearer": { "type": "http", "scheme": "bearer", "bearerFormat": "PASETO v4.public",
                    "description": "Short-lived PASETO v4.public (Ed25519) token minted by the authentication-service from a cookie session, verified offline against its published key set at /.well-known/paseto-keys. No shared secret and no introspection hop." }
            },
            "schemas": {
                "SegmentPayload": { "type": "object",
                    "required": ["label", "stage", "category", "started_at"],
                    "description": "A recorded interval of the patient journey (spec/time-based-analysis.md §5.1).",
                    "properties": {
                        "label": { "type": "string", "description": "Human name — \"MRI\", \"await triage outcome\"" },
                        "stage": { "type": "string", "enum": ["referral", "triage", "diagnostics", "treatment", "follow_up", "discharge", "other"] },
                        "category": { "type": "string", "enum": ["value_adding", "necessary_non_value_adding", "unnecessary_non_value_adding"],
                            "description": "The value-stream-mapping classification: VA / NNVA / UNVA." },
                        "waste": { "type": "string", "nullable": true,
                            "enum": ["waiting", "transportation", "motion", "over_processing", "defects", "inventory", "overproduction", "underutilised_people"],
                            "description": "Refused on a value_adding segment; required on an unnecessary_non_value_adding one." },
                        "started_at": { "type": "string", "format": "date-time" },
                        "ended_at": { "type": "string", "format": "date-time", "nullable": true,
                            "description": "Omit to open a running segment; only one may be open per instance." },
                        "actor_ref": { "type": "string", "nullable": true, "description": "worker: / organization: URN — who" },
                        "location_ref": { "type": "string", "nullable": true, "description": "place: / organization: URN — where" },
                        "note": { "type": "string", "nullable": true } } },
                "PathwayRef": { "type": "object", "required": ["pid", "name"], "properties": {
                    "pid": { "type": "string", "format": "uuid" }, "name": { "type": "string" } } },
                "ScoredRef": { "type": "object", "properties": {
                    "pid": { "type": "string" }, "name": { "type": "string" },
                    "score": { "type": "number", "format": "double" }, "confidence": { "type": "string" },
                    "is_match": { "type": "boolean" },
                    "evidence": { "$ref": "#/components/schemas/Evidence" } } },
                "Evidence": { "type": "object",
                    "description": "How much the compared data proves, beside the similarity score (agents/share/match-evidence.md). Component names and bits only, never field values.",
                    "required": ["weight_bits", "fields_compared", "contradictions", "strength"], "properties": {
                    "weight_bits": { "type": "number", "format": "double", "description": "Sum of the components' log-likelihood weights, in bits" },
                    "fields_compared": { "type": "integer", "description": "Components both records held (identifiers count as one)" },
                    "contradictions": { "type": "array", "items": { "type": "object", "required": ["field"], "properties": {
                        "field": { "type": "string", "description": "e.g. identifier:doi" } } } },
                    "strength": { "type": "string", "enum": ["contradicted", "proven", "consistent", "non_match"],
                        "description": "Only `proven` permits an automatic merge" },
                    "components": { "type": "array", "items": { "type": "object", "properties": {
                        "component": { "type": "string" },
                        "bits": { "type": "number", "format": "double" },
                        "correlated": { "type": "boolean" },
                        "frequency_adjusted": { "type": "boolean" } } } } } },
                "ReviewQueueItem": { "type": "object", "properties": {
                    "id": { "type": "string", "format": "uuid" },
                    "pathway_id_a": { "type": "string", "format": "uuid" },
                    "pathway_id_b": { "type": "string", "format": "uuid" },
                    "match_score": { "type": "number", "format": "double" },
                    "match_quality": { "type": "string" },
                    "detection_method": { "type": "string" },
                    "score_breakdown": { "type": "object", "nullable": true },
                    "status": { "type": "string", "enum": ["pending", "confirmed", "rejected", "automerged"] },
                    "provenance": { "type": "string", "enum": ["operator", "import", "matcher_suggested"] },
                    "evidence": { "allOf": [{ "$ref": "#/components/schemas/Evidence" }], "nullable": true,
                        "description": "Null on items queued before evidence was stored" },
                    "reviewed_by": { "type": "string", "nullable": true },
                    "created_at": { "type": "string", "format": "date-time" },
                    "reviewed_at": { "type": "string", "format": "date-time", "nullable": true } } },
                "BatchDeduplicationRequest": { "type": "object", "properties": {
                    "threshold": { "type": "number", "format": "double", "nullable": true,
                        "description": "Score cutoff overriding the matcher's is_match" },
                    "auto_merge_threshold": { "type": "number", "format": "double", "default": 0.95,
                        "description": "Score at or above which a proven pair is marked automerged" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "nullable": true, "description": "Most records scanned as probes (default 1000)." },
                    "after": { "type": "string", "format": "uuid", "nullable": true, "description": "The previous response's `next_after`." } } },
                "BatchDeduplicationResponse": { "type": "object", "properties": {
                    "pathways_scanned": { "type": "integer" },
                    "all_records_scanned": { "type": "boolean", "description": "Every active record was loaded as a scan probe." },
                    "all_pairs_compared": { "type": "boolean", "description": "Every pair of active records was scored." },
                    "next_after": { "type": "string", "format": "uuid", "description": "Pass as `after` to continue; absent when no record is left." },
                    "duplicates_found": { "type": "integer" },
                    "auto_merged": { "type": "integer" },
                    "queued_for_review": { "type": "integer" },
                    "review_items": { "type": "array", "items": { "$ref": "#/components/schemas/ReviewQueueItem" } } } },
                "MatchRequest": { "type": "object", "required": ["query", "candidates"], "properties": {
                    "query": { "$ref": "#/components/schemas/CarePathway" },
                    "candidates": { "type": "array", "items": { "$ref": "#/components/schemas/CarePathway" } } } },
                "MergeRequest": { "type": "object", "required": ["main_pid", "duplicate_pid"], "properties": {
                    "main_pid": { "type": "string", "format": "uuid" },
                    "duplicate_pid": { "type": "string", "format": "uuid" },
                    "reason": { "type": "string", "nullable": true } } },
                "ConditionCode": { "type": "object", "required": ["system", "code"], "properties": {
                    "system": { "description": "Icd10 | Icd11 | Snomed | {Custom: string}" },
                    "code": { "type": "string", "description": "Format-validated by system: ICD-10 (e.g. I63.9), ICD-11 stem (e.g. 1A00), SNOMED CT SCTID (6-18 digits, Verhoeff check digit); Custom must be non-blank." } } },
                "PathwayIdentifier": { "type": "object", "required": ["scheme", "value"], "properties": {
                    "scheme": { "description": "Doi | Wikidata | GuidelineId | Uri | Uuid | {Custom: string}" },
                    "value": { "type": "string" } } },
                "CarePathway": { "type": "object", "required": ["name"], "properties": {
                    "name": { "type": "string" },
                    "alternate_names": { "type": "array", "items": { "type": "string" } },
                    "pathway_code": { "type": "string", "nullable": true, "description": "Provider-scoped local code" },
                    "provider_id": { "type": "string", "nullable": true },
                    "provider_name": { "type": "string", "nullable": true },
                    "care_setting": { "type": "string", "nullable": true, "description": "Inpatient | Outpatient | Emergency | Community | …" },
                    "condition_codes": { "type": "array", "items": { "$ref": "#/components/schemas/ConditionCode" } },
                    "interventions": { "type": "array", "items": { "type": "string" } },
                    "keywords": { "type": "array", "items": { "type": "string" } },
                    "identifiers": { "type": "array", "items": { "$ref": "#/components/schemas/PathwayIdentifier" } },
                    "same_as": { "type": "array", "items": { "type": "string" } },
                    "in_language": { "type": "array", "items": { "type": "string" }, "description": "BCP-47 language codes" } } }
            }
    })
}

/// The instance-pid path parameter, shared by every per-instance
/// time-based-analysis path.
fn instance_pid_param() -> Value {
    json!({
        "name": "pid", "in": "path", "required": true,
        "schema": { "type": "string", "format": "uuid" }
    })
}

/// The time-based-analysis **recording** paths
/// (`spec/time-based-analysis.md` §10.1).
fn tba_recording_paths() -> Value {
    let instance_pid = instance_pid_param();
    json!({
        "/api/instances/{pid}/segments": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "List a journey's recorded segments, in time order",
                "parameters": [instance_pid],
                "responses": { "200": { "description": "Segments" }, "404": { "description": "Unknown instance" } }
            },
            "post": {
                "tags": ["time-based-analysis"],
                "summary": "Record a segment of the patient journey",
                "description": "A bounded interval classified value_adding / necessary_non_value_adding / unnecessary_non_value_adding. Omitting ended_at opens a running segment; only one may be open at a time. A waste type is refused on a value-adding segment and required on an unnecessary one.",
                "parameters": [instance_pid],
                "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/SegmentPayload" } } } },
                "responses": {
                    "200": { "description": "Recorded" },
                    "404": { "description": "Unknown instance" },
                    "422": { "description": "Blank label, unknown stage/category/waste, reversed interval, or a second open segment" }
                }
            }
        },
        "/api/instances/{pid}/segments/{seg}/close": {
            "post": {
                "tags": ["time-based-analysis"],
                "summary": "Close a running segment",
                "parameters": [
                    instance_pid,
                    { "name": "seg", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }
                ],
                "responses": {
                    "200": { "description": "Closed" },
                    "404": { "description": "Unknown instance or segment" },
                    "422": { "description": "Already closed, or the end precedes the start" }
                }
            }
        },
        "/api/instances/{pid}/clock": {
            "post": {
                "tags": ["time-based-analysis"],
                "summary": "Set the pathway clock start or stop",
                "description": "Events are `start` and `stop`. There is deliberately no `pause`: patient-caused delay is recorded as an unnecessary_non_value_adding segment so it stays visible, rather than silently shrinking the denominator every ratio is measured against.",
                "parameters": [instance_pid],
                "requestBody": { "required": true, "content": { "application/json": { "schema": {
                    "type": "object", "required": ["event"],
                    "properties": {
                        "event": { "type": "string", "enum": ["start", "stop"] },
                        "at": { "type": "string", "format": "date-time", "description": "Defaults to now" }
                    }
                } } } },
                "responses": {
                    "200": { "description": "Clock set" },
                    "404": { "description": "Unknown instance" },
                    "422": { "description": "Unknown event, or a stop at or before the start" }
                }
            }
        },
    })
}

/// The time-based-analysis **read** paths
/// (`spec/time-based-analysis.md` §10.2). Every figure is derived on
/// read; nothing here is stored.
fn tba_analysis_paths() -> Value {
    let instance_pid = instance_pid_param();
    json!({
        "/api/instances/{pid}/time-analysis": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "Per-instance time-based analysis",
                "description": "Lead time, value time, process time, touch time, the value-adding ratio, and coverage. The denominator is elapsed calendar time, never the sum of recorded activity, so unrecorded time counts as non-value-adding; coverage_ratio and confidence say how much of the journey was mapped at all. `anchors` (T-14d) is this instance's first-reached timestamp per stage (null if never reached); `delays` is the elapsed time between each adjacent pair of stages, with a `reason` when either side was never reached. `conformance` (T-14i) scores the declared steps' completion order (instance_steps.position) against this instance's own enrolled template only, never a discovered model: declared_pairs/pairs_in_order/ratio, a null ratio with a reason when fewer than two steps are declared, per-pair verdicts (in_order/inverted/skipped -- a step with no done_on yet is skipped, never counted as an inversion), skipped_positions, completed_after_closure (steps done after the instance's own closed_on), and escalation_events (disclosed alongside the ratio, never subtracted from it -- a journey may need more than its template foresaw).",
                "parameters": [instance_pid],
                "responses": { "200": { "description": "Analysis" }, "404": { "description": "Unknown instance" } }
            }
        },
        "/api/instances/{pid}/timeline": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "The mapped journey as an ordered wall of segments and gaps",
                "parameters": [instance_pid],
                "responses": { "200": { "description": "Timeline" }, "404": { "description": "Unknown instance" } }
            }
        },
        "/api/instances/flow": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "Queueing-theory flow analysis (Little's Law)",
                "description": "Arrival rate, service rate, utilisation, work in progress, and the lead time Little's Law implies for a journey entering now, compared against the observed median. Used as a consistency check, not a forecast.",
                "parameters": [
                    { "name": "window_days", "in": "query", "schema": { "type": "integer", "default": 90, "minimum": 1, "maximum": 3650 } },
                    { "name": "pathway", "in": "query", "schema": { "type": "string", "format": "uuid" } }
                ],
                "responses": { "200": { "description": "Flow" }, "422": { "description": "Window out of range" } }
            }
        },
        "/api/instances/time-standards": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "The access-standard catalogue and segment vocabularies",
                "description": "NHS access standards with thresholds, operational targets, authority and citation date, and (T-14d) an optional from_anchor/to_anchor pair naming the two stages the standard actually measures between (null/null for a whole-clock standard); plus the closed stage / category / waste vocabularies. Reference data, not an assertion that a pathway is subject to any of them.",
                "responses": { "200": { "description": "Standards" } }
            }
        },
        "/api/care-pathways/{pathway}/time-analysis": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "Cohort time-based analysis for one pathway",
                "description": "Nearest-rank lead-time percentiles, aggregate and median value-adding ratio, compliance against a named standard, and (T-14e) two censoring-aware Kaplan-Meier survival blocks. A cohort smaller than the deployment's minimum cell count (default five, configurable upward only) withholds percentile detail and the survival blocks alike, which would otherwise identify an individual journey. `from_anchor`/`to_anchor` (T-14d) score each instance's own interval between two named stages instead of the whole clock; an instance that never reaches the pair counts as `compliance.unreached` (excluded from within/breached, but disclosed) rather than a breach. Naming only one of the pair, or a name that is not a recognised stage, falls back to the whole-clock score with `compliance.anchor_note` disclosing why, rather than silently approximating. A standard may declare its own anchor in the catalogue (`cancer_fds_28_days` scores referral -> diagnostics with no anchor query at all); an explicit query pair always overrides it, and every other standard stays whole-clock exactly as before. `survival.time_to_close` is always present: a Kaplan-Meier estimate treating every open instance as right-censored at now, rather than `?status=all`'s own mixing of a closed lead time with a still-running one as if they were the same kind of number. `survival.time_to_anchor` is present only when `from_anchor`/`to_anchor` resolve to a real pair (the same one `compliance` uses); an instance that never reached `from_anchor` is excluded from it entirely, since there is no time zero to measure from. `median_ms`/`p90_ms` on either curve are `null` with reason `curve_did_not_reach` when the curve never drops that far. `contains=`/`excludes=` (T-14f) split the cohort into a matched side and (with `compare=true`) its complement, each reporting the same cohort/compliance/survival shape; a side below the floor is withheld, and its sibling is withheld too when showing it would let the withheld side's per-stage/per-waste sums be recovered by subtraction against the published unsplit total (T-14k). Absent `contains=`/`excludes=`, or an unsplit cohort itself below the floor, adds no `split` key at all. Every response also carries `attrition` (T-14g): a CONSORT-style ordered trail (enrolled_on_pathway, status_filter, window, degenerate_clock, coverage_floor, suppression, plus rule_filter/matched/complement when a split is active) of `{label, operation, instances, parent}` steps explaining the denominator inside the response itself; window/degenerate_clock/coverage_floor are disclosed-but-not-yet-enforced steps (no such filter exists in this crate today) that still appear with their count unchanged, rather than being silently omitted. `conformance` (T-14i) is the cohort's fully-conformant share: instances (matching the cohort's own count), with_ratio (instances with a defined per-instance ratio -- the share's denominator), fully_conformant (ratio exactly 1.0), and share (null when with_ratio is 0). Withheld under the same suppression decision as survival/split above, never a separate one. Not carried on constraints -- template conformance is not a recoverable-time constraint finding.",
                "parameters": [
                    { "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } },
                    { "name": "standard", "in": "query", "schema": { "type": "string", "example": "rtt_18_weeks" } },
                    { "name": "target_days", "in": "query", "schema": { "type": "number" } },
                    { "name": "status", "in": "query", "schema": { "type": "string", "enum": ["open", "closed", "all"] } },
                    { "name": "mode", "in": "query", "schema": { "type": "string", "enum": ["withhold", "remove"], "default": "withhold" }, "description": "How a suppressed cohort's detail renders: withhold (default, null + reason) or remove (drop the key)." },
                    { "name": "from_anchor", "in": "query", "schema": { "type": "string", "example": "referral" }, "description": "A stage (see time-standards) to anchor the compliance interval's start on. Requires to_anchor." },
                    { "name": "to_anchor", "in": "query", "schema": { "type": "string", "example": "diagnostics" }, "description": "The stage to anchor the compliance interval's end on. Requires from_anchor; need not be adjacent to it." },
                    { "name": "discontinued", "in": "query", "schema": { "type": "string", "enum": ["event", "censor"], "default": "event" }, "description": "Whether a discontinued instance's closure counts as the Kaplan-Meier event or as a right-censoring (T-14e). Echoed on survival.discontinued." },
                    { "name": "contains", "in": "query", "schema": { "type": "string", "example": "stage:triage,urgency:routine" }, "description": "Comma-separated type:value predicates every matched instance must satisfy (T-14f): stage, step, event, waste, outcome, setting, urgency." },
                    { "name": "excludes", "in": "query", "schema": { "type": "string", "example": "outcome:deceased" }, "description": "Comma-separated type:value predicates no matched instance may satisfy (T-14f)." },
                    { "name": "compare", "in": "query", "schema": { "type": "boolean", "default": false }, "description": "Also report the complement side's figures (T-14f). Ignored when contains/excludes are both absent." }
                ],
                "responses": {
                    "200": { "description": "Cohort analysis" },
                    "404": { "description": "Unknown pathway" },
                    "422": { "description": "Unknown standard, a non-positive target_days, an unrecognised discontinued value, or a malformed/unrecognised contains or excludes predicate" }
                }
            }
        },
        "/api/care-pathways/{pathway}/process-map": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "Directly-follows process map for a pathway cohort (T-14b)",
                "description": "Nodes (activity, instance/occurrence counts, median duration where the activity has one) and edges (from, to, instance/occurrence counts, median + p90 gap in days), derived on read from segments (level=stage) or completed steps (level=step) — never a discovered model. Explicit start/end pseudo-nodes make entry/exit variety visible; self-loops are kept. A node/edge below the minimum cell count is withheld (T-14k), never shown as zero.",
                "parameters": [
                    { "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } },
                    { "name": "level", "in": "query", "schema": { "type": "string", "enum": ["stage", "step"], "default": "stage" } },
                    { "name": "status", "in": "query", "schema": { "type": "string", "enum": ["open", "closed", "all"] } },
                    { "name": "mode", "in": "query", "schema": { "type": "string", "enum": ["withhold", "remove"], "default": "withhold" }, "description": "How a below-floor node/edge renders: withhold (default, null + reason) or remove (drop the entry)." }
                ],
                "responses": {
                    "200": { "description": "Nodes and edges" },
                    "404": { "description": "Unknown pathway" },
                    "422": { "description": "Unrecognised level" }
                }
            }
        }
    })
}

/// The `constraints` endpoint — its own function for the same
/// `too_many_lines` reason `variants_paths` below has, once T-14f's
/// `contains`/`excludes`/`compare` params were added; logically part
/// of the same TBA analysis surface as `tba_analysis_paths`.
fn constraints_paths() -> Value {
    serde_json::json!({
        "/api/care-pathways/{pathway}/constraints": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "Ranked constraints: where the cohort's time goes",
                "description": "Disclosed-rule findings ordered by recoverable time. Deliberately not a composite score, and deliberately never per-clinician. A cohort below the minimum cell count withholds findings, exactly as the cohort time-analysis view withholds percentiles — a finding computed over too few instances can describe one patient's journey precisely. `contains=`/`excludes=`/`compare=` (T-14f) split the cohort the same way the time-analysis endpoint does, reporting `findings` per side instead of cohort/compliance/survival; the same cross-side suppression protection applies. Also carries `attrition` (T-14g), the same CONSORT-style trail the time-analysis endpoint documents.",
                "parameters": [
                    { "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } },
                    { "name": "status", "in": "query", "schema": { "type": "string", "enum": ["open", "closed", "all"] } },
                    { "name": "mode", "in": "query", "schema": { "type": "string", "enum": ["withhold", "remove"], "default": "withhold" }, "description": "How a suppressed cohort's findings render: withhold (default, null + reason) or remove (drop the key)." },
                    { "name": "contains", "in": "query", "schema": { "type": "string", "example": "stage:triage" }, "description": "Comma-separated type:value predicates every matched instance must satisfy (T-14f)." },
                    { "name": "excludes", "in": "query", "schema": { "type": "string", "example": "outcome:deceased" }, "description": "Comma-separated type:value predicates no matched instance may satisfy (T-14f)." },
                    { "name": "compare", "in": "query", "schema": { "type": "boolean", "default": false }, "description": "Also report the complement side's findings (T-14f)." }
                ],
                "responses": {
                    "200": { "description": "Findings" },
                    "404": { "description": "Unknown pathway" },
                    "422": { "description": "A malformed or unrecognised contains or excludes predicate" }
                }
            }
        }
    })
}

/// The T-14c journey-variants endpoint — its own function purely to
/// stay under the crate's `too_many_lines` lint once added to
/// `tba_analysis_paths`; logically part of the same TBA analysis
/// surface.
fn variants_paths() -> Value {
    serde_json::json!({
        "/api/care-pathways/{pathway}/variants": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "Journey variants: pathway strings and the frequency/coverage Pareto (T-14c)",
                "description": "Per instance, the ordered stage sequence from segments transformed by named, defaulted, echoed parameters — min_segment_days (short segments dropped), collapse_gap_days (same-stage eras separated by a small gap merge), combination_window_days (an overlap at least this long becomes a canonical alphabetical a+b step; a shorter one is a handoff), min_post_combination_days (stubs dropped), filter (first|changes|all), max_path_length. Output: the variant string, frequency, share, cumulative coverage (renormalised over the unsuppressed variants), and per-position (\"line\") duration quantiles with an overall pseudo-line. Variants below the minimum cell count (T-14k) are folded into suppressed_instances, never listed individually. Nothing is stored.",
                "parameters": [
                    { "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } },
                    { "name": "status", "in": "query", "schema": { "type": "string", "enum": ["open", "closed", "all"] } },
                    { "name": "min_segment_days", "in": "query", "schema": { "type": "number", "default": 0 } },
                    { "name": "collapse_gap_days", "in": "query", "schema": { "type": "number", "default": 30 } },
                    { "name": "combination_window_days", "in": "query", "schema": { "type": "number", "default": 30 } },
                    { "name": "min_post_combination_days", "in": "query", "schema": { "type": "number", "default": 30 } },
                    { "name": "filter", "in": "query", "schema": { "type": "string", "enum": ["first", "changes", "all"], "default": "all" } },
                    { "name": "max_path_length", "in": "query", "schema": { "type": "integer", "default": 10 } }
                ],
                "responses": {
                    "200": { "description": "Variants, coverage, and duration lines" },
                    "404": { "description": "Unknown pathway" },
                    "422": { "description": "Unrecognised filter" }
                }
            }
        }
    })
}

/// The T-14a bulk export codecs (`src/controllers/exports.rs`) —
/// documented here as its own function because the pre-existing
/// `OpenAPI` doc had no entry for either endpoint at all (found rolling
/// T-14k; the same class of gap `instance_paths`'s own doc comment
/// names for the instance/insight surface, closed the same way: by
/// documenting it rather than by undocumenting what already was).
fn export_paths() -> Value {
    serde_json::json!({
        "/api/care-pathways/{pathway}/export/event-log": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "Bulk event-log export (T-14a)",
                "description": "A bupaR/PM4Py-shaped event log over every instance enrolled on this pathway: case_id (the instance pid, never subject_ref), activity, lifecycle, timestamp, category, waste, resource (a segment actor's team role, never the URN), location_ref, and case attributes. Gated as a destructive action and audited as a disclosure on every call; not suppressed (T-14k) — a bulk export of patient-level rows is a bulk-export access-control question, not a small-number one.",
                "parameters": [
                    { "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } },
                    { "name": "format", "in": "query", "schema": { "type": "string", "enum": ["csv", "jsonl"], "default": "jsonl" } },
                    { "name": "status", "in": "query", "schema": { "type": "string", "enum": ["open", "closed", "all"] } }
                ],
                "responses": {
                    "200": { "description": "CSV or JSONL body" },
                    "401": { "description": "Missing bearer token, enforcement on" },
                    "403": { "description": "Policy denied" },
                    "404": { "description": "Unknown pathway" },
                    "422": { "description": "Unrecognised format" }
                }
            }
        },
        "/api/care-pathways/{pathway}/export/journey-features": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "Bulk journey-feature export (T-14a)",
                "description": "One row per instance: LT/VT/PT/%A/%VA/coverage/#HO, per-stage durations, gap count, censored (the clock is still running), and case attributes. anchors_delays (T-14d) is a JSON-encoded {anchors, delays} cell derived from the same instance analysis; variant/conformance columns are still always null pending T-14c's/T-14i's own row-wiring. Gated and audited exactly as the event-log export; not suppressed, for the same reason.",
                "parameters": [
                    { "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } },
                    { "name": "format", "in": "query", "schema": { "type": "string", "enum": ["csv", "jsonl"], "default": "jsonl" } },
                    { "name": "status", "in": "query", "schema": { "type": "string", "enum": ["open", "closed", "all"] } }
                ],
                "responses": {
                    "200": { "description": "CSV or JSONL body" },
                    "401": { "description": "Missing bearer token, enforcement on" },
                    "403": { "description": "Policy denied" },
                    "404": { "description": "Unknown pathway" },
                    "422": { "description": "Unrecognised format" }
                }
            }
        }
    })
}

/// The journey data-quality and missingness report (spec T-14h) —
/// its own function alongside `export_paths`/`variants_paths`/
/// `constraints_paths`, all part of the same TBA analysis surface.
fn data_quality_paths() -> Value {
    serde_json::json!({
        "/api/care-pathways/{pathway}/data-quality": {
            "get": {
                "tags": ["time-based-analysis"],
                "summary": "Journey data-quality and missingness report (T-14h)",
                "description": "Eight closed-vocabulary defect codes (matching data::journeys::DEFECT_CODES name for name) as counts/shares over the cohort -- no_segments, open_segment_past_closure, terminal_without_clock_stop, step_done_before_enrolled, steps_out_of_order, segment_clipped_by_clock, coverage_below_floor, anchors_unreached -- plus per-stage missingness percentage and binary entropy (bits). The report is the finding; it never imputes. Every code row is always present, even at zero -- an empty cell is itself a finding, never an omitted row. anchors_unreached only evaluates with a from_anchor/to_anchor pair (T-14d's own mechanism); an invalid or one-sided pair falls back to \"not evaluated\" with a disclosed anchor_note rather than a 422 or a silent guess. Gated like the sibling cohort views (time-analysis/constraints), not like the bulk exports -- an aggregate count report, not a pull of instance rows.",
                "parameters": [
                    { "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } },
                    { "name": "status", "in": "query", "schema": { "type": "string", "enum": ["open", "closed", "all"] } },
                    { "name": "from_anchor", "in": "query", "schema": { "type": "string", "example": "referral" }, "description": "A stage to anchor the anchors_unreached interval's start on. Requires to_anchor." },
                    { "name": "to_anchor", "in": "query", "schema": { "type": "string", "example": "diagnostics" }, "description": "The stage to anchor the anchors_unreached interval's end on. Requires from_anchor." }
                ],
                "responses": {
                    "200": { "description": "Data-quality report" },
                    "404": { "description": "Unknown pathway" }
                }
            }
        }
    })
}

/// The **operational instance layer** — a patient enrolled on a
/// pathway template, its status/urgency lifecycle, care team, step
/// completion, outcomes, and the derived caseload/overdue/cohort views
/// (`src/controllers/instances.rs`). Was the pre-existing `OpenAPI` gap
/// (`spec/time-based-analysis.md` §17); closed by documenting these
/// alongside the TBA surface rather than by undocumenting that one.
/// Split across three functions purely to stay under the crate's
/// `too_many_lines` lint; together they are one logical path set.
fn instance_paths() -> Value {
    let mut paths = instance_pathway_paths();
    merge_object(&mut paths, instance_action_paths());
    merge_object(&mut paths, instance_record_and_view_paths());
    paths
}

/// The pathway-scoped instance paths: enrolment, the chronic cohort, and
/// outcome analytics.
fn instance_pathway_paths() -> Value {
    json!({
        "/api/care-pathways/{pathway}/instances": {
            "parameters": [{ "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
            "post": {
                "tags": ["instances"],
                "summary": "Enrol a subject on a pathway template",
                "description": "Copies the template's declared steps into the new instance's checklist and starts its time-based-analysis clock. subject_ref must be a person:<uuid> URN.",
                "requestBody": { "required": true, "content": { "application/json": { "schema": {
                    "type": "object", "required": ["subject_ref"],
                    "properties": {
                        "subject_ref": { "type": "string", "description": "person:<uuid> URN" },
                        "urgency": { "type": "string", "enum": ["routine", "urgent", "emergency"], "default": "routine" },
                        "tier": { "type": "string", "enum": ["universal", "targeted", "specialist"], "nullable": true },
                        "enrolled_on": { "type": "string", "format": "date", "nullable": true },
                        "next_review_on": { "type": "string", "format": "date", "nullable": true },
                        "steps": { "type": "array", "items": { "type": "string" }, "description": "Optional initial step labels, in order" }
                    }
                } } } },
                "responses": {
                    "200": { "description": "The enrolled instance" },
                    "404": { "description": "Unknown pathway" },
                    "422": { "description": "subject_ref is not a person:<uuid> URN, or urgency is unknown" }
                }
            },
            "get": {
                "tags": ["instances"],
                "summary": "This template's live instances, newest first",
                "responses": { "200": { "description": "Instances" }, "404": { "description": "Unknown pathway" } }
            }
        },
        "/api/care-pathways/{pathway}/cohort": {
            "get": {
                "tags": ["instances"],
                "summary": "The chronic cohort on one pathway: counts by status/urgency + step completion",
                "parameters": [{ "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "responses": { "200": { "description": "Cohort summary" }, "404": { "description": "Unknown pathway" } }
            }
        },
        "/api/care-pathways/{pathway}/outcomes": {
            "get": {
                "tags": ["instances"],
                "summary": "Outcome analytics for the pathway's closed instances",
                "description": "The recorded-outcome distribution (declared outcomes only; unrecorded counted separately) plus, per recorded measure name, the count and latest-value-per-instance average.",
                "parameters": [{ "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "responses": { "200": { "description": "Outcome analytics" }, "404": { "description": "Unknown pathway" } }
            }
        },
        "/api/care-pathways/{pathway}/screening": {
            "get": {
                "tags": ["instances"],
                "summary": "Screening reach and timing from clock start (T-15c)",
                "parameters": [
                    { "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } },
                    { "name": "instrument", "in": "query", "required": true, "schema": { "type": "string" } },
                    { "name": "within_days", "in": "query", "schema": { "type": "integer", "minimum": 0 } },
                    { "name": "status", "in": "query", "schema": { "type": "string", "enum": ["open", "closed", "all"] } }
                ],
                "responses": { "200": { "description": "Screening reach with attrition and small-cell suppression" }, "404": { "description": "Unknown or restricted pathway" }, "422": { "description": "Unknown instrument or invalid window" } }
            }
        },
        "/api/care-pathways/{pathway}/screening/run-chart": {
            "get": {
                "tags": ["instances"],
                "summary": "Follow-up screening positive share run chart with Shewhart p-chart limits (T-15d)",
                "description": "Always sets design='uncontrolled_before_after'; never imputes missing follow-up measures or computes a causal reduction.",
                "parameters": [
                    { "name": "pathway", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } },
                    { "name": "instrument", "in": "query", "required": true, "schema": { "type": "string" } },
                    { "name": "timepoint", "in": "query", "schema": { "type": "string" } },
                    { "name": "period", "in": "query", "schema": { "type": "string", "enum": ["month", "quarter"], "default": "month" } },
                    { "name": "status", "in": "query", "schema": { "type": "string", "enum": ["open", "closed", "all"] } },
                    { "name": "split_on", "in": "query", "schema": { "type": "string", "format": "date" } },
                    { "name": "contains", "in": "query", "schema": { "type": "string" } },
                    { "name": "excludes", "in": "query", "schema": { "type": "string" } }
                ],
                "responses": { "200": { "description": "Screening run chart with attrition-bias flag and suppression" }, "404": { "description": "Unknown or restricted pathway" }, "422": { "description": "Unknown/unthresholded instrument or invalid parameters" } }
            }
        }
    })
}

/// The `{pid}`-scoped instance-action paths: fetch, the lifecycle move,
/// review, and urgency.
fn instance_action_paths() -> Value {
    let instance_pid = instance_pid_param();
    json!({
        "/api/instances/{pid}": {
            "get": {
                "tags": ["instances"],
                "summary": "One instance with its steps, care team, events, and measures",
                "parameters": [instance_pid.clone()],
                "responses": { "200": { "description": "Instance detail" }, "404": { "description": "Unknown instance" } }
            }
        },
        "/api/instances/{pid}/status": {
            "post": {
                "tags": ["instances"],
                "summary": "The enrolment lifecycle move (active <-> on_hold -> a terminal status)",
                "description": "Closing (to completed or discontinued) stamps closed_on, stops the time-based-analysis clock, and accepts an optional declared outcome.",
                "parameters": [instance_pid.clone()],
                "requestBody": { "required": true, "content": { "application/json": { "schema": {
                    "type": "object", "required": ["to"],
                    "properties": {
                        "to": { "type": "string", "enum": ["active", "on_hold", "completed", "discontinued"] },
                        "reason": { "type": "string", "nullable": true },
                        "outcome": { "type": "string", "nullable": true,
                            "enum": ["improved", "stable", "deteriorated", "deceased", "transferred", "not_achieved", "other"],
                            "description": "Only accepted when `to` is a terminal status" }
                    }
                } } } },
                "responses": {
                    "200": { "description": "Updated instance" },
                    "404": { "description": "Unknown instance" },
                    "422": { "description": "Not a permitted transition, unknown outcome, or an outcome on a non-terminal move" }
                }
            }
        },
        "/api/instances/{pid}/review": {
            "post": {
                "tags": ["instances"],
                "summary": "Record a review and reschedule the next one (the chronic-management cadence)",
                "parameters": [instance_pid.clone()],
                "requestBody": { "required": true, "content": { "application/json": { "schema": {
                    "type": "object", "required": ["next_review_on"],
                    "properties": {
                        "next_review_on": { "type": "string", "format": "date" },
                        "note": { "type": "string", "nullable": true }
                    }
                } } } },
                "responses": {
                    "200": { "description": "Updated instance" },
                    "404": { "description": "Unknown instance" },
                    "422": { "description": "A closed instance is not reviewed" }
                }
            }
        },
        "/api/instances/{pid}/urgency": {
            "post": {
                "tags": ["instances"],
                "summary": "Change urgency; records an escalation/de_escalation event by direction",
                "parameters": [instance_pid.clone()],
                "requestBody": { "required": true, "content": { "application/json": { "schema": {
                    "type": "object", "required": ["to"],
                    "properties": {
                        "to": { "type": "string", "enum": ["routine", "urgent", "emergency"] },
                        "note": { "type": "string", "nullable": true }
                    }
                } } } },
                "responses": { "200": { "description": "Updated instance" }, "404": { "description": "Unknown instance" }, "422": { "description": "Unknown urgency level" } }
            }
        },
        "/api/instances/{pid}/tier": {
            "post": {
                "tags": ["instances"],
                "summary": "Change stepped-care tier (T-15e); records a tier_stepped_up/tier_stepped_down event",
                "parameters": [instance_pid],
                "requestBody": { "required": true, "content": { "application/json": { "schema": {
                    "type": "object", "required": ["to"],
                    "properties": {
                        "to": { "type": "string", "enum": ["universal", "targeted", "specialist"] },
                        "note": { "type": "string", "nullable": true }
                    }
                } } } },
                "responses": { "200": { "description": "Updated instance" }, "404": { "description": "Unknown instance" }, "422": { "description": "Unknown tier level or terminal instance" } }
            }
        }
    })
}

/// The `{pid}`-scoped instance record paths (team, events, measures,
/// step completion) plus the derived views (caseload, overdue
/// reviews, stalled journeys, care-team load) — all but `stalled`
/// unparameterised.
#[allow(clippy::too_many_lines)] // one JSON literal per documented path
fn instance_record_and_view_paths() -> Value {
    let instance_pid = instance_pid_param();
    json!({
        "/api/instances/{pid}/team": {
            "post": {
                "tags": ["instances"],
                "summary": "Add a care-team member",
                "parameters": [instance_pid.clone()],
                "requestBody": { "required": true, "content": { "application/json": { "schema": {
                    "type": "object", "required": ["member_ref", "role"],
                    "properties": {
                        "member_ref": { "type": "string", "description": "worker: / person: / organization: URN" },
                        "role": { "type": "string", "enum": ["lead_clinician", "gp", "specialist", "nurse", "mental_health", "coordinator", "other"] }
                    }
                } } } },
                "responses": {
                    "200": { "description": "The added team-member row" },
                    "404": { "description": "Unknown instance" },
                    "422": { "description": "Invalid member_ref/role, or that (member, role) pair already holds the team" }
                }
            }
        },
        "/api/instances/{pid}/events": {
            "post": {
                "tags": ["instances"],
                "summary": "Record a free event (note, referral, ...); reviews and escalations have their own endpoints",
                "parameters": [instance_pid.clone()],
                "requestBody": { "required": true, "content": { "application/json": { "schema": {
                    "type": "object", "required": ["kind"],
                    "properties": {
                        "kind": { "type": "string", "enum": ["note", "review", "escalation", "de_escalation", "referral", "tier_stepped_up", "tier_stepped_down"] },
                        "note": { "type": "string", "nullable": true }
                    }
                } } } },
                "responses": { "200": { "description": "The recorded event" }, "404": { "description": "Unknown instance" }, "422": { "description": "Unknown event kind" } }
            }
        },
        "/api/instances/{pid}/measures": {
            "post": {
                "tags": ["instances"],
                "summary": "Record a clinical / PROM measure",
                "parameters": [instance_pid.clone()],
                "requestBody": { "required": true, "content": { "application/json": { "schema": {
                    "type": "object",
                    "description": "`name` is required unless `instrument` is given, in which case it defaults to the instrument's name.",
                    "properties": {
                        "name": { "type": "string" },
                        "instrument": { "type": "string", "nullable": true, "description": "A catalogued instrument id (GET /api/instances/instruments). The measure is then that instrument's total score: value_numeric is required and range-checked." },
                        "value_numeric": { "type": "number", "nullable": true },
                        "value_text": { "type": "string", "nullable": true },
                        "unit": { "type": "string", "nullable": true },
                        "recorded_on": { "type": "string", "format": "date", "nullable": true, "description": "Defaults to today" }
                    }
                } } } },
                "responses": {
                    "200": { "description": "The recorded measure, with a derived screen_positive (null where no instrument, threshold or score exists)" },
                    "404": { "description": "Unknown instance" },
                    "422": { "description": "Blank name (with no instrument), neither value_numeric nor value_text given, an unknown instrument, or a score outside the instrument's range" }
                }
            }
        },
        "/api/instances/instruments": {
            "get": {
                "tags": ["instances"],
                "summary": "The instrument catalogue: ranges, screen thresholds, citations, licence status",
                "responses": { "200": { "description": "Reference data. A screen is not a diagnosis; check each licence_note before use." } }
            }
        },
        "/api/instances/{pid}/steps/{step}/complete": {
            "post": {
                "tags": ["instances"],
                "summary": "Mark a checklist step done (stamps done_on; idempotent)",
                "parameters": [
                    instance_pid.clone(),
                    { "name": "step", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }
                ],
                "responses": { "200": { "description": "The step" }, "404": { "description": "Unknown instance or step" } }
            }
        },
        "/api/instances/caseload": {
            "get": {
                "tags": ["instances"],
                "summary": "Open instances (active + on_hold) by care setting and urgency",
                "responses": { "200": { "description": "Caseload summary" } }
            }
        },
        "/api/instances/overdue-reviews": {
            "get": {
                "tags": ["instances"],
                "summary": "Open instances whose next_review_on has passed (or is unset) — the chronic review register",
                "responses": { "200": { "description": "Overdue reviews, most overdue first" } }
            }
        },
        "/api/instances/stalled": {
            "get": {
                "tags": ["instances"],
                "summary": "Stalled journeys (aging WIP, T-14j)",
                "description": "Open instances (active + on_hold) whose last recorded activity -- latest of segment start/end, step done_on, or event occurred_at (a recorded review is an event too, kind=review) -- is strictly older than idle_days, sorted most-idle first, each row naming its last-activity source. Complements overdue-reviews (a due date) with an observed-silence test. The timeout is retroactive: idle-since is the activity time itself, never when the silence happened to be noticed. Never grouped by actor. A closed instance is never listed.",
                "parameters": [
                    { "name": "idle_days", "in": "query", "schema": { "type": "integer", "default": 60, "minimum": 1 }, "description": "Zero, negative, or unparseable falls back to the default." }
                ],
                "responses": { "200": { "description": "Stalled instances, most idle first, with idle_days echoed" } }
            }
        },
        "/api/instances/care-team-load": {
            "get": {
                "tags": ["instances"],
                "summary": "Open-instance count per care-team member, with their roles",
                "responses": { "200": { "description": "Per-member load" } }
            }
        },
    })
}

/// The registry-insight lenses (`src/controllers/insights.rs`): derived,
/// read-only facets over the stored `CarePathway` templates. No
/// migration, no matcher change — facets come from existing DTO fields
/// plus disclosed keyword conventions (`specialty:<x>`,
/// `jurisdiction:<x>`).
fn insight_paths() -> Value {
    json!({
        "/api/care-pathways/insights/directory": {
            "get": {
                "tags": ["insights"],
                "summary": "Pathways faceted by care setting, each with specialty:<x> facet counts",
                "description": "Covers only the pathways the caller may read, masked where their read is; total counts those, not the registry.",
                "responses": { "200": { "description": "Directory" } }
            }
        },
        "/api/care-pathways/insights/coverage": {
            "get": {
                "tags": ["insights"],
                "summary": "Per condition code, which settings have a pathway; disclosed gap findings",
                "description": "Names conditions with no primary-care pathway and no emergency pathway. Covers only the pathways the caller may read, masked where their read is, so a gap may be one that a pathway not shown would fill.",
                "responses": { "200": { "description": "Coverage" } }
            }
        },
        "/api/care-pathways/insights/variants": {
            "get": {
                "tags": ["insights"],
                "summary": "Conditions offered by 2+ providers, with the jurisdiction:<x> facet",
                "description": "A comparison directory. Never a matching signal. Covers only the pathways the caller may read, masked where their read is.",
                "responses": { "200": { "description": "Variants" } }
            }
        },
        "/api/care-pathways/insights/providers": {
            "get": {
                "tags": ["insights"],
                "summary": "Pathways per issuing provider, counted by setting",
                "description": "Covers only the pathways the caller may read, masked where their read is; the counts are of those.",
                "responses": { "200": { "description": "Providers" } }
            }
        },
        "/api/care-pathways/insights/languages": {
            "get": {
                "tags": ["insights"],
                "summary": "Pathways per BCP-47 language, plus the single-language-condition equity lens",
                "description": "Covers only the pathways the caller may read, masked where their read is, so a condition may look single-language because a pathway is not shown.",
                "responses": { "200": { "description": "Languages" } }
            }
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_is_wellformed() {
        let s = spec();
        assert_eq!(s["openapi"], "3.0.3");
        assert!(s["paths"]["/api/care-pathways"]["post"].is_object());
        assert!(s["paths"]["/api/care-pathways/check-duplicates"]["post"].is_object());
        assert!(s["components"]["schemas"]["CarePathway"]["properties"]["name"].is_object());
        assert!(s["components"]["schemas"]["ConditionCode"]["properties"]["code"].is_object());
    }

    #[test]
    fn spec_documents_match_evidence() {
        let s = spec();
        let schemas = &s["components"]["schemas"];
        assert_eq!(
            schemas["ScoredRef"]["properties"]["evidence"]["$ref"],
            "#/components/schemas/Evidence"
        );
        assert!(schemas["Evidence"]["properties"]["strength"]["enum"].is_array());
        assert!(schemas["ReviewQueueItem"]["properties"]["evidence"].is_object());
        assert!(s["paths"]["/api/care-pathways/deduplicate"]["post"].is_object());
    }

    #[test]
    fn spec_documents_core_endpoints() {
        let s = spec();
        let paths = &s["paths"];
        // The seven core CRUD + matching operations.
        assert!(paths["/api/care-pathways"]["get"].is_object());
        assert!(paths["/api/care-pathways"]["post"].is_object());
        assert!(paths["/api/care-pathways/match"]["post"].is_object());
        assert!(paths["/api/care-pathways/check-duplicates"]["post"].is_object());
        assert!(paths["/api/care-pathways/{pid}"]["get"].is_object());
        assert!(paths["/api/care-pathways/{pid}"]["put"].is_object());
        assert!(paths["/api/care-pathways/{pid}"]["delete"].is_object());
    }

    #[test]
    fn spec_documents_audit_and_event_endpoints() {
        let s = spec();
        let paths = &s["paths"];
        assert!(paths["/api/care-pathways/audit/recent"]["get"].is_object());
        assert!(paths["/api/care-pathways/events/recent"]["get"].is_object());
        assert!(paths["/api/care-pathways/{pid}/audit"]["get"].is_object());
    }

    /// The compliance-evidence endpoints (spec §12) are documented, so
    /// an auditor can find them from the API doc rather than the source.
    #[test]
    fn spec_documents_compliance_endpoints() {
        let s = spec();
        let paths = &s["paths"];
        assert!(paths["/api/compliance"]["get"].is_object());
        assert!(paths["/api/compliance/sbom"]["get"].is_object());
        assert!(paths["/api/compliance/audit/verify"]["get"].is_object());
        assert!(paths["/api/care-pathways/{pid}/audit/disclosures"]["get"].is_object());
        assert!(paths["/api/care-pathways/{pid}/erase"]["post"].is_object());
    }

    /// The native bulk import/export surface (§13 T-10) and the
    /// duplicate-review queue it feeds are documented.
    #[test]
    fn spec_documents_the_native_bulk_import_export_surface() {
        let s = spec();
        let paths = &s["paths"];
        assert!(paths["/api/care-pathways/import"]["post"].is_object());
        assert!(paths["/api/care-pathways/import/{id}"]["get"].is_object());
        assert!(paths["/api/care-pathways/export"]["post"].is_object());
        assert!(paths["/api/care-pathways/export/{id}"]["get"].is_object());
        assert!(paths["/api/care-pathways/bulk-jobs"]["get"].is_object());
        assert!(paths["/api/care-pathways/review-queue"]["get"].is_object());
        assert!(paths["/api/care-pathways/review-queue/{id}/decision"]["post"].is_object());
    }

    /// The erasure endpoint's documentation must say it is irreversible
    /// and distinct from the soft delete — the single most consequential
    /// thing a caller could misread about this API.
    #[test]
    fn spec_documents_the_time_based_analysis_surface() {
        let s = spec();
        let paths = &s["paths"];
        for path in [
            "/api/instances/{pid}/segments",
            "/api/instances/{pid}/segments/{seg}/close",
            "/api/instances/{pid}/clock",
            "/api/instances/{pid}/time-analysis",
            "/api/instances/{pid}/timeline",
            "/api/instances/flow",
            "/api/instances/time-standards",
            "/api/care-pathways/{pathway}/time-analysis",
            "/api/care-pathways/{pathway}/constraints",
            "/api/care-pathways/{pathway}/process-map",
            "/api/care-pathways/{pathway}/variants",
        ] {
            assert!(paths[path].is_object(), "{path} is undocumented");
        }
        assert!(paths["/api/instances/{pid}/segments"]["post"].is_object());
        assert!(paths["/api/instances/{pid}/segments"]["get"].is_object());
        // The segment payload schema is where the closed vocabularies
        // are actually published to a client.
        let segment = &s["components"]["schemas"]["SegmentPayload"];
        assert!(segment["properties"]["category"]["enum"].is_array());
        assert!(segment["properties"]["waste"]["enum"].is_array());
        assert!(segment["properties"]["stage"]["enum"].is_array());
    }

    /// The T-14a export codecs had no `OpenAPI` entry at all (found
    /// rolling T-14k). This pins that they now do, including the
    /// `?mode=` parameter T-14k added to the sibling cohort endpoints
    /// and to T-14b's process map, documented alongside them.
    #[test]
    fn spec_documents_the_export_codecs_and_suppression_mode() {
        let s = spec();
        let paths = &s["paths"];
        for path in [
            "/api/care-pathways/{pathway}/export/event-log",
            "/api/care-pathways/{pathway}/export/journey-features",
        ] {
            assert!(paths[path]["get"].is_object(), "{path} is undocumented");
        }
        for path in [
            "/api/care-pathways/{pathway}/time-analysis",
            "/api/care-pathways/{pathway}/constraints",
            "/api/care-pathways/{pathway}/process-map",
        ] {
            let params = paths[path]["get"]["parameters"]
                .as_array()
                .expect("parameters");
            assert!(
                params.iter().any(|p| p["name"] == "mode"),
                "{path} is missing the mode parameter"
            );
        }
    }

    /// The instance layer and the registry-insight lenses were a
    /// pre-existing, spec-acknowledged `OpenAPI` gap
    /// (`spec/time-based-analysis.md` §17) — the TBA surface was
    /// documented and these were not. This pins that they now are.
    #[test]
    fn spec_documents_the_instance_and_insight_surface() {
        let s = spec();
        let paths = &s["paths"];
        for path in [
            "/api/care-pathways/{pathway}/instances",
            "/api/care-pathways/{pathway}/cohort",
            "/api/care-pathways/{pathway}/outcomes",
            "/api/instances/{pid}",
            "/api/instances/{pid}/status",
            "/api/instances/{pid}/review",
            "/api/instances/{pid}/urgency",
            "/api/instances/{pid}/team",
            "/api/instances/{pid}/events",
            "/api/instances/{pid}/measures",
            "/api/instances/instruments",
            "/api/instances/{pid}/steps/{step}/complete",
            "/api/instances/caseload",
            "/api/instances/overdue-reviews",
            "/api/instances/stalled",
            "/api/instances/care-team-load",
            "/api/care-pathways/insights/directory",
            "/api/care-pathways/insights/coverage",
            "/api/care-pathways/insights/variants",
            "/api/care-pathways/insights/providers",
            "/api/care-pathways/insights/languages",
        ] {
            assert!(paths[path].is_object(), "{path} is undocumented");
        }
        assert!(paths["/api/care-pathways/{pathway}/instances"]["post"].is_object());
        assert!(paths["/api/care-pathways/{pathway}/instances"]["get"].is_object());
        // The enrolment payload's URN convention and closed vocabularies
        // are where a client actually learns the wire contract.
        let enroll = &paths["/api/care-pathways/{pathway}/instances"]["post"]["requestBody"]["content"]
            ["application/json"]["schema"];
        assert_eq!(enroll["properties"]["subject_ref"]["type"], "string");
        assert!(enroll["properties"]["urgency"]["enum"].is_array());
    }

    #[test]
    fn the_clock_endpoint_documents_that_there_is_no_pause() {
        // The absence of a pause is the anti-gaming property
        // (spec/time-based-analysis.md §12.3), so it is documented
        // rather than merely omitted — a client that looked for one and
        // found nothing would assume an oversight.
        let s = spec();
        let op = &s["paths"]["/api/instances/{pid}/clock"]["post"];
        let description = op["description"].as_str().unwrap_or_default();
        assert!(
            description.contains("no `pause`"),
            "the clock endpoint must say why there is no pause: {description}"
        );
        let events = &op["requestBody"]["content"]["application/json"]["schema"]["properties"]["event"]
            ["enum"];
        assert_eq!(events, &json!(["start", "stop"]));
    }

    #[test]
    fn erase_endpoint_is_documented_as_irreversible() {
        let s = spec();
        let op = &s["paths"]["/api/care-pathways/{pid}/erase"]["post"];
        let summary = op["summary"].as_str().unwrap_or_default();
        let description = op["description"].as_str().unwrap_or_default();
        assert!(summary.to_lowercase().contains("irreversible"), "{summary}");
        assert!(description.contains("NOT the reversible soft delete"));
        assert!(description.contains("DESTRUCTIVE"));
    }

    /// The security scheme names the credential this family actually
    /// uses. The RS256/JWKS model was decommissioned; a doc that still
    /// advertised it would send an integrator down the wrong path.
    #[test]
    fn security_scheme_describes_paseto_not_jwt() {
        let scheme = &spec()["components"]["securitySchemes"]["bearer"];
        assert_eq!(scheme["bearerFormat"], "PASETO v4.public");
        let description = scheme["description"].as_str().unwrap_or_default();
        assert!(description.contains("PASETO"));
        assert!(!description.contains("RS256"));
        assert!(!description.contains("JWKS"));
    }

    #[test]
    fn spec_documents_search_endpoint() {
        let s = spec();
        let op = &s["paths"]["/api/care-pathways/search"]["get"];
        assert!(op.is_object());
        assert_eq!(op["parameters"][0]["name"], "q");
    }

    #[test]
    fn spec_documents_merge_endpoints() {
        let s = spec();
        assert!(s["paths"]["/api/care-pathways/merge"]["post"].is_object());
        assert!(s["paths"]["/api/care-pathways/merges/recent"]["get"].is_object());
        assert!(s["components"]["schemas"]["MergeRequest"]["properties"]["main_pid"].is_object());
    }

    #[test]
    fn spec_documents_metrics_endpoint() {
        let s = spec();
        let op = &s["paths"]["/metrics.prom"]["get"];
        assert!(op.is_object());
        assert!(op["responses"]["200"]["content"]["text/plain"].is_object());
    }

    #[test]
    fn spec_documents_whoami_with_bearer_security() {
        let s = spec();
        assert!(s["paths"]["/api/care-pathways/whoami"]["get"]["security"][0]["bearer"].is_array());
        assert_eq!(
            s["components"]["securitySchemes"]["bearer"]["scheme"],
            "bearer"
        );
    }
}
