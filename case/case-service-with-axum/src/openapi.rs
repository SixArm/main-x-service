//! Hand-written `OpenAPI` 3 description of the case REST API.
//!
//! The request/response `Case` body is the `case_matcher::Case` shape.
//! That crate is intentionally dependency-light (no `utoipa`), so the
//! schema is authored here by hand rather than derived — which also keeps
//! the doc accurate to the wire format.

use serde_json::{Value, json};

/// The full `OpenAPI` document, served at `/api-docs/openapi.json`.
#[must_use]
pub fn spec() -> Value {
    json!({
        "openapi": "3.0.3",
        "info": {
            "title": "Case Service API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Registry of governmental case identities: CRUD + matching. The request/response body for a case is the case-matcher Case shape. Validation failures (blank title, malformed opened_date, blank identifier value, blank subjects/keywords) return 422."
        },
        "paths": paths(),
        "components": components(),
    })
}

/// The `paths` object of the `OpenAPI` document, composed from the
/// CRUD/matching paths, the auxiliary (auth/audit/events/metrics) paths,
/// and the bulk import/export paths.
fn paths() -> Value {
    let mut paths = crud_paths();
    merge_object(&mut paths, aux_paths());
    merge_object(&mut paths, bulk_paths());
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
            "/api/cases": {
                "get": {
                    "tags": ["cases"],
                    "summary": "List active cases (capped at 100)",
                    "responses": { "200": { "description": "List of references",
                        "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/CaseRef" } } } } } }
                },
                "post": {
                    "tags": ["cases"],
                    "summary": "Create a case",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Case" } } } },
                    "responses": {
                        "200": { "description": "Created", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/CaseRef" } } } },
                        "422": { "description": "Validation failure: blank title, malformed opened_date, or blank identifier/subject/keyword" }
                    }
                }
            },
            "/api/cases/search": {
                "get": {
                    "tags": ["cases"],
                    "summary": "Case-insensitive title search (Postgres ILIKE, cap 50)",
                    "parameters": [{ "name": "q", "in": "query", "required": true, "schema": { "type": "string" } }],
                    "responses": {
                        "200": { "description": "Matches", "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/CaseRef" } } } } },
                        "400": { "description": "Missing or blank `q`" }
                    }
                }
            },
            "/api/cases/match": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Rank a query against an explicit candidate list (no persistence)",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/MatchRequest" } } } },
                    "responses": { "200": { "description": "Ranked results (index + MatchResult)" } }
                }
            },
            "/api/cases/check-duplicates": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Match a query against stored cases",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Case" } } } },
                    "responses": { "200": { "description": "Scored matches",
                        "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/ScoredRef" } } } } } }
                }
            },
            "/api/cases/deduplicate": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Batch-scan stored cases (search-blocked) and persist candidate pairs to the review queue",
                    "description": "A pair is marked `automerged` only when its score reaches `auto_merge_threshold` AND its evidence strength is `proven` (agents/share/match-evidence.md §4). `consistent` and `contradicted` pairs stay `pending` whatever their score. No merge is executed.",
                    "requestBody": { "required": false, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/BatchDeduplicationRequest" } } } },
                    "responses": { "200": { "description": "Scan report with the stored review items",
                        "content": { "application/json": { "schema": { "$ref": "#/components/schemas/BatchDeduplicationResponse" } } } } }
                }
            },
            "/api/cases/review-queue": {
                "get": {
                    "tags": ["matching"],
                    "summary": "List the stored duplicate review queue (newest first)",
                    "parameters": [
                        { "name": "status", "in": "query", "required": false, "schema": { "type": "string", "enum": ["pending", "confirmed", "rejected", "automerged"] } },
                        { "name": "limit", "in": "query", "required": false, "schema": { "type": "integer" } }
                    ],
                    "responses": {
                        "200": { "description": "Review items", "content": { "application/json": { "schema": { "type": "object", "properties": {
                            "items": { "type": "array", "items": { "$ref": "#/components/schemas/ReviewQueueItem" } },
                            "total": { "type": "integer" } } } } } },
                        "422": { "description": "Unknown status token" }
                    }
                }
            },
            "/api/cases/merge": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Merge a confirmed duplicate into a surviving case",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/MergeRequest" } } } },
                    "responses": {
                        "200": { "description": "The survivor's merged payload + the merged pids" },
                        "404": { "description": "main_pid or duplicate_pid not found" },
                        "422": { "description": "main_pid and duplicate_pid are equal" }
                    }
                }
            },
            "/api/cases/merges/recent": {
                "get": { "tags": ["matching"], "summary": "Recent merge-history records", "responses": { "200": { "description": "Merge records" } } }
            }
    })
}

/// The auth / audit / events / single-record / metrics paths.
fn aux_paths() -> Value {
    json!({
            "/api/cases/whoami": {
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
            "/api/cases/audit/recent": {
                "get": { "tags": ["audit"], "summary": "Recent audit-log entries across all cases", "responses": { "200": { "description": "Audit entries" } } }
            },
            "/api/cases/events/recent": {
                "get": { "tags": ["audit"], "summary": "Recent events about the cases the caller may read", "responses": { "200": { "description": "Events" } } }
            },
            "/api/cases/{pid}": {
                "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": { "tags": ["cases"], "summary": "Fetch the stored case",
                    "responses": { "200": { "description": "Case", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Case" } } } }, "404": { "description": "Not found" } } },
                "put": { "tags": ["cases"], "summary": "Replace a case's payload",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Case" } } } },
                    "responses": { "200": { "description": "Updated", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/CaseRef" } } } }, "403": { "description": "The caller may not write this case, or may read it only masked" }, "404": { "description": "Not found" }, "422": { "description": "Validation failure" } } },
                "delete": { "tags": ["cases"], "summary": "Soft-delete a case", "responses": { "200": { "description": "Deleted" } } }
            },
            "/api/cases/{pid}/audit": {
                "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": { "tags": ["audit"], "summary": "Audit trail for one case", "responses": { "200": { "description": "Audit entries" } } }
            },
            "/metrics.prom": {
                "get": {
                    "tags": ["observability"],
                    "summary": "Prometheus metrics (text-exposition format)",
                    "description": "Process-wide metric registry rendered as text/plain; version=0.0.4. Mounted at the root (not under /api) and public even under blanket JWT enforcement. Configure your scraper with metrics_path: /metrics.prom.",
                    "responses": { "200": { "description": "Prometheus text exposition",
                        "content": { "text/plain": { "schema": { "type": "string" } } } } }
                }
            }
    })
}

/// The bulk import/export paths (BLK-5; `agents/share/bulk-import-export.md`).
fn bulk_paths() -> Value {
    json!({
            "/api/cases/import": {
                "post": {
                    "tags": ["bulk"],
                    "summary": "Submit a bulk import job (multipart JSONL/CSV upload)",
                    "description": "A declared destructive named POST (auth::DESTRUCTIVE_POST_SUFFIXES). Fields: file (required), format (jsonl|csv, default jsonl), dry_run. A row that would replace a stored case the submitter may not write, or may read only masked, is refused, with code forbidden in the error report.",
                    "responses": {
                        "202": { "description": "Job accepted", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/JobAccepted" } } } },
                        "400": { "description": "Missing file / unsupported format / oversized upload" }
                    }
                }
            },
            "/api/cases/import/{id}": {
                "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": { "tags": ["bulk"], "summary": "Import job status + counts + errors_url",
                    "responses": { "200": { "description": "Job status", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/BulkJobView" } } } }, "404": { "description": "Not found" } } }
            },
            "/api/cases/export": {
                "post": {
                    "tags": ["bulk"],
                    "summary": "Submit a bulk export job",
                    "description": "Body: format (jsonl|csv), q, limit, offset, masking_profile (masked|full), include_soft_deleted. The unmasked full profile or include_soft_deleted requires elevated (Destructive) authorisation. A case the submitter may not read is left out, and one it may read only masked is masked whatever the profile.",
                    "responses": {
                        "202": { "description": "Job accepted", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/JobAccepted" } } } },
                        "403": { "description": "Privileged export requested without elevated authorisation" }
                    }
                }
            },
            "/api/cases/export/{id}": {
                "parameters": [{ "name": "id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": { "tags": ["bulk"], "summary": "Export job status + download_url",
                    "responses": { "200": { "description": "Job status", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/BulkJobView" } } } }, "404": { "description": "Not found" } } }
            },
            "/api/cases/bulk-jobs": {
                "get": { "tags": ["bulk"], "summary": "Recent bulk jobs, newest first",
                    "description": "The caller's own jobs, or every job for a caller allowed destructive actions.",
                    "responses": { "200": { "description": "Bulk jobs", "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/BulkJobView" } } } } } } }
            }
    })
}

/// The `components` object of the `OpenAPI` document.
fn components() -> Value {
    json!({
            "securitySchemes": {
                "bearer": { "type": "http", "scheme": "bearer", "bearerFormat": "JWT",
                    "description": "RS256 access token from the authentication-service, verified offline against its JWKS." }
            },
            "schemas": {
                "CaseRef": { "type": "object", "required": ["pid", "title"], "properties": {
                    "pid": { "type": "string", "format": "uuid" }, "title": { "type": "string" } } },
                "JobAccepted": { "type": "object", "required": ["job_id"], "properties": {
                    "job_id": { "type": "string", "format": "uuid" } } },
                "BulkJobView": { "type": "object", "properties": {
                    "id": { "type": "string", "format": "uuid" },
                    "kind": { "type": "string", "description": "import | export" },
                    "entity": { "type": "string" },
                    "format": { "type": "string", "description": "jsonl | csv" },
                    "status": { "type": "string", "description": "queued | running | completed | completed_with_errors | failed" },
                    "rows_total": { "type": "integer", "nullable": true },
                    "rows_processed": { "type": "integer" },
                    "rows_created": { "type": "integer" },
                    "rows_upserted": { "type": "integer" },
                    "rows_to_review": { "type": "integer" },
                    "rows_errored": { "type": "integer" },
                    "download_url": { "type": "string", "nullable": true },
                    "errors_url": { "type": "string", "nullable": true } } },
                "ScoredRef": { "type": "object", "properties": {
                    "pid": { "type": "string" }, "title": { "type": "string" },
                    "score": { "type": "number", "format": "double" }, "confidence": { "type": "string" },
                    "is_match": { "type": "boolean" },
                    "evidence": { "$ref": "#/components/schemas/Evidence" } } },
                "Evidence": { "type": "object",
                    "description": "How much the compared data proves, beside the similarity score (agents/share/match-evidence.md). Component names and bits only, never field values. On a candidate the caller may read only masked, it is reduced to its aggregate: `contradictions` and `components` are emptied, so it does not reveal which identifier schemes the hidden fields hold.",
                    "properties": {
                        "weight_bits": { "type": "number", "format": "double", "description": "Sum of the log-likelihood weights, in bits" },
                        "fields_compared": { "type": "integer", "description": "Components both records held (identifiers count as one)" },
                        "contradictions": { "type": "array", "items": { "type": "object", "properties": { "field": { "type": "string", "description": "e.g. identifier:docket" } } } },
                        "strength": { "type": "string", "enum": ["contradicted", "proven", "consistent", "non_match"] },
                        "components": { "type": "array", "items": { "type": "object", "properties": {
                            "component": { "type": "string" }, "bits": { "type": "number", "format": "double" },
                            "correlated": { "type": "boolean" }, "frequency_adjusted": { "type": "boolean" } } } } } },
                "BatchDeduplicationRequest": { "type": "object", "properties": {
                    "threshold": { "type": "number", "format": "double", "nullable": true, "description": "Score threshold overriding the matcher's is_match verdict" },
                    "auto_merge_threshold": { "type": "number", "format": "double", "default": 0.95, "description": "Score at or above which a `proven` pair is marked automerged" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "nullable": true, "description": "Most records scanned as probes (default 1000)." },
                    "after": { "type": "string", "format": "uuid", "nullable": true, "description": "The previous response's `next_after`." } } },
                "BatchDeduplicationResponse": { "type": "object", "properties": {
                    "cases_scanned": { "type": "integer" },
                    "all_records_scanned": { "type": "boolean", "description": "Every active record was loaded as a scan probe." },
                    "all_pairs_compared": { "type": "boolean", "description": "Every pair of active records was scored." },
                    "next_after": { "type": "string", "format": "uuid", "description": "Pass as `after` to continue; absent when no record is left." },
                    "duplicates_found": { "type": "integer" },
                    "auto_merged": { "type": "integer" }, "queued_for_review": { "type": "integer" },
                    "review_items": { "type": "array", "items": { "$ref": "#/components/schemas/ReviewQueueItem" } } } },
                "ReviewQueueItem": { "type": "object", "properties": {
                    "id": { "type": "string", "format": "uuid" },
                    "case_id_a": { "type": "string", "format": "uuid" }, "case_id_b": { "type": "string", "format": "uuid" },
                    "match_score": { "type": "number", "format": "double" }, "match_quality": { "type": "string" },
                    "detection_method": { "type": "string" }, "score_breakdown": { "type": "object", "nullable": true },
                    "status": { "type": "string", "enum": ["pending", "confirmed", "rejected", "automerged"] },
                    "provenance": { "type": "string", "description": "operator | import | matcher_suggested" },
                    "evidence": { "allOf": [{ "$ref": "#/components/schemas/Evidence" }], "nullable": true, "description": "Null for rows queued before evidence was recorded" },
                    "reviewed_by": { "type": "string", "nullable": true },
                    "created_at": { "type": "string", "format": "date-time" },
                    "reviewed_at": { "type": "string", "format": "date-time", "nullable": true } } },
                "MatchRequest": { "type": "object", "required": ["query", "candidates"], "properties": {
                    "query": { "$ref": "#/components/schemas/Case" },
                    "candidates": { "type": "array", "items": { "$ref": "#/components/schemas/Case" } } } },
                "MergeRequest": { "type": "object", "required": ["main_pid", "duplicate_pid"], "properties": {
                    "main_pid": { "type": "string", "format": "uuid" },
                    "duplicate_pid": { "type": "string", "format": "uuid" },
                    "reason": { "type": "string", "nullable": true } } },
                "CaseIdentifier": { "type": "object", "required": ["scheme", "value"], "properties": {
                    "scheme": { "description": "Docket | ExternalCaseId | Uri | Uuid | AgencyCaseNumber | LocalId | {Custom: string}" },
                    "value": { "type": "string", "description": "Must be non-blank." } } },
                "Case": { "type": "object", "required": ["title"], "properties": {
                    "title": { "type": "string" },
                    "alternate_titles": { "type": "array", "items": { "type": "string" } },
                    "case_number": { "type": "string", "nullable": true, "description": "Agency-scoped local case number" },
                    "agency_id": { "type": "string", "nullable": true },
                    "agency_name": { "type": "string", "nullable": true },
                    "case_type": { "type": "string", "nullable": true, "description": "Benefit | Legal | SocialServices | Healthcare | Housing | Immigration | Licensing | Complaint | Appeal | Investigation | Tax | Employment | {Custom: string}" },
                    "status": { "type": "string", "nullable": true, "description": "Open | InProgress | Pending | OnHold | Closed | Resolved | Rejected | Withdrawn | {Custom: string}" },
                    "priority": { "type": "string", "nullable": true, "description": "Low | Normal | High | Urgent" },
                    "opened_date": { "type": "string", "nullable": true, "description": "ISO-8601 YYYY or YYYY-MM-DD" },
                    "subjects": { "type": "array", "items": { "type": "string" }, "description": "Opaque involved-party identifiers; each must be non-blank" },
                    "keywords": { "type": "array", "items": { "type": "string" }, "description": "Each must be non-blank" },
                    "identifiers": { "type": "array", "items": { "$ref": "#/components/schemas/CaseIdentifier" } },
                    "same_as": { "type": "array", "items": { "type": "string" } },
                    "in_language": { "type": "array", "items": { "type": "string" }, "description": "BCP-47 language codes" } } }
            }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins the document's basic shape: `OpenAPI` version 3.0.3 and the
    /// presence of the core create path and `Case`/`CaseIdentifier` schemas.
    #[test]
    fn spec_is_wellformed() {
        let s = spec();
        assert_eq!(s["openapi"], "3.0.3");
        assert!(s["paths"]["/api/cases"]["post"].is_object());
        assert!(s["paths"]["/api/cases/check-duplicates"]["post"].is_object());
        assert!(s["components"]["schemas"]["Case"]["properties"]["title"].is_object());
        assert!(s["components"]["schemas"]["CaseIdentifier"]["properties"]["value"].is_object());
    }

    /// Pins that the seven core CRUD + matching operations are all
    /// documented (keeps the hand-written spec from drifting from routes).
    #[test]
    fn spec_documents_core_endpoints() {
        let s = spec();
        let paths = &s["paths"];
        // The seven core CRUD + matching operations.
        assert!(paths["/api/cases"]["get"].is_object());
        assert!(paths["/api/cases"]["post"].is_object());
        assert!(paths["/api/cases/match"]["post"].is_object());
        assert!(paths["/api/cases/check-duplicates"]["post"].is_object());
        assert!(paths["/api/cases/{pid}"]["get"].is_object());
        assert!(paths["/api/cases/{pid}"]["put"].is_object());
        assert!(paths["/api/cases/{pid}"]["delete"].is_object());
    }

    /// Pins that the audit + event-stream endpoints are documented.
    #[test]
    fn spec_documents_audit_and_event_endpoints() {
        let s = spec();
        let paths = &s["paths"];
        assert!(paths["/api/cases/audit/recent"]["get"].is_object());
        assert!(paths["/api/cases/events/recent"]["get"].is_object());
        assert!(paths["/api/cases/{pid}/audit"]["get"].is_object());
    }

    /// Pins that the five bulk import/export endpoints (BLK-5) and their
    /// two schemas are documented.
    #[test]
    fn spec_documents_bulk_endpoints() {
        let s = spec();
        let paths = &s["paths"];
        assert!(paths["/api/cases/import"]["post"].is_object());
        assert!(paths["/api/cases/import/{id}"]["get"].is_object());
        assert!(paths["/api/cases/export"]["post"].is_object());
        assert!(paths["/api/cases/export/{id}"]["get"].is_object());
        assert!(paths["/api/cases/bulk-jobs"]["get"].is_object());
        assert!(s["components"]["schemas"]["JobAccepted"]["properties"]["job_id"].is_object());
        assert!(s["components"]["schemas"]["BulkJobView"]["properties"]["status"].is_object());
    }

    /// Pins that the title-search endpoint is documented with its `q`
    /// query parameter.
    #[test]
    fn spec_documents_search_endpoint() {
        let s = spec();
        let op = &s["paths"]["/api/cases/search"]["get"];
        assert!(op.is_object());
        assert_eq!(op["parameters"][0]["name"], "q");
    }

    /// Pins that match evidence is documented on every match result.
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
        assert!(s["paths"]["/api/cases/deduplicate"]["post"].is_object());
        assert!(s["paths"]["/api/cases/review-queue"]["get"].is_object());
    }

    /// Pins that both merge endpoints and the `MergeRequest` schema are
    /// documented.
    #[test]
    fn spec_documents_merge_endpoints() {
        let s = spec();
        assert!(s["paths"]["/api/cases/merge"]["post"].is_object());
        assert!(s["paths"]["/api/cases/merges/recent"]["get"].is_object());
        assert!(s["components"]["schemas"]["MergeRequest"]["properties"]["main_pid"].is_object());
    }

    /// Pins that the Prometheus `/metrics.prom` endpoint is documented
    /// under the root path (not `/api`).
    #[test]
    fn spec_documents_metrics_endpoint() {
        let s = spec();
        let op = &s["paths"]["/metrics.prom"]["get"];
        assert!(op.is_object());
        assert!(op["responses"]["200"]["content"]["text/plain"].is_object());
    }

    /// Pins that `/whoami` carries a bearer security requirement and that
    /// the `bearer` security scheme is declared.
    #[test]
    fn spec_documents_whoami_with_bearer_security() {
        let s = spec();
        assert!(s["paths"]["/api/cases/whoami"]["get"]["security"][0]["bearer"].is_array());
        assert_eq!(
            s["components"]["securitySchemes"]["bearer"]["scheme"],
            "bearer"
        );
    }
}
