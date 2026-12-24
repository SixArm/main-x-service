//! Hand-written OpenAPI 3 description of the organization REST API.
//!
//! The request/response `Organization` body is the
//! `organization_matcher::Organization` shape. That crate is
//! intentionally dependency-light (no `utoipa`), so the schema is
//! authored here by hand rather than derived — which also keeps the doc
//! accurate to the wire format.

use serde_json::{Value, json};

/// The full `OpenAPI` document, served at `/api-docs/openapi.json`.
#[must_use]
pub fn spec() -> Value {
    json!({
        "openapi": "3.0.3",
        "info": {
            "title": "Organization Service API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Registry of organization identities (schema.org/Organization): CRUD + matching. The request/response body for an organization is the organization-matcher Organization shape."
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
#[allow(clippy::too_many_lines)] // linear JSON path table
fn crud_paths() -> Value {
    json!({
            "/api/organizations": {
                "get": {
                    "tags": ["organizations"],
                    "summary": "List active organizations (capped at 100)",
                    "responses": { "200": { "description": "List of references",
                        "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/OrgRef" } } } } } }
                },
                "post": {
                    "tags": ["organizations"],
                    "summary": "Create an organization",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Organization" } } } },
                    "responses": {
                        "200": { "description": "Created", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/OrgRef" } } } },
                        "422": { "description": "Validation failure: name is required" }
                    }
                }
            },
            "/api/organizations/search": {
                "get": {
                    "tags": ["search"],
                    "summary": "Full-text search (Tantivy) over name, legal name, alternate names, identifiers, keywords, address, and URL",
                    "parameters": [
                        { "name": "q", "in": "query", "required": true, "schema": { "type": "string" } },
                        { "name": "fuzzy", "in": "query", "required": false, "description": "Typo-tolerant retrieval (Levenshtein distance <= 2)", "schema": { "type": "boolean", "default": false } },
                        { "name": "phonetic", "in": "query", "required": false, "description": "Phonetic (Soundex) retrieval; takes precedence over `fuzzy`", "schema": { "type": "boolean", "default": false } }
                    ],
                    "responses": {
                        "200": { "description": "Matches, ranked by relevance (max 50)",
                            "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/OrgRef" } } } } },
                        "400": { "description": "Missing or blank `q`" },
                        "503": { "description": "The search index is unavailable" }
                    }
                }
            },
            "/api/organizations/{pid}/masked": {
                "get": {
                    "tags": ["privacy"],
                    "summary": "The masked view: telephone, email, street line, and fiscal identifiers redacted",
                    "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                    "responses": {
                        "200": { "description": "The redacted organization", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Organization" } } } },
                        "403": { "description": "Record-level policy denied the read" },
                        "404": { "description": "Unknown pid" }
                    }
                }
            },
            "/api/organizations/{pid}/export": {
                "get": {
                    "tags": ["privacy"],
                    "summary": "GDPR right-of-access export (audited; redacted when the caller's policy carries the `mask` obligation)",
                    "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                    "responses": {
                        "200": { "description": "Export envelope: entity, pid, exported_at, masked, record, note",
                            "content": { "application/json": { "schema": { "type": "object", "properties": {
                                "entity": { "type": "string" },
                                "pid": { "type": "string", "format": "uuid" },
                                "exported_at": { "type": "string", "format": "date-time" },
                                "masked": { "type": "boolean" },
                                "record": { "$ref": "#/components/schemas/Organization" },
                                "note": { "type": "string" } } } } } },
                        "403": { "description": "Record-level policy denied the read" },
                        "404": { "description": "Unknown pid" }
                    }
                }
            },
            "/api/organizations/match": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Rank a query against an explicit candidate list",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/MatchRequest" } } } },
                    "responses": { "200": { "description": "Ranked results (index + MatchResult)" } }
                }
            },
            "/api/organizations/check-duplicates": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Match a query against stored organizations (candidates blocked via the search index)",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Organization" } } } },
                    "responses": {
                        "200": { "description": "Scored matches",
                            "content": { "application/json": { "schema": { "type": "array", "items": { "$ref": "#/components/schemas/ScoredRef" } } } } },
                        "503": { "description": "The search index is unavailable, so duplicates cannot be checked" }
                    }
                }
            },
            "/api/organizations/deduplicate": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Batch-scan stored organizations pairwise and persist likely duplicates in the review queue",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": {
                        "type": "object", "properties": {
                            "threshold": { "type": "number", "format": "double", "nullable": true },
                            "auto_merge_threshold": { "type": "number", "format": "double", "nullable": true,
                                "description": "Score at or above which a pair whose evidence is `proven` is marked `automerged`. Absent: none is marked. `consistent` and `contradicted` pairs stay `pending` at any score (agents/share/match-evidence.md §4)." },
                            "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "nullable": true,
                                "description": "Most records scanned as probes (default 1000)." },
                            "after": { "type": "string", "format": "uuid", "nullable": true,
                                "description": "The previous response's `next_after`." } } } } } },
                    "responses": { "200": { "description": "Scan report over the STORED review rows (stable ids)",
                        "content": { "application/json": { "schema": { "$ref": "#/components/schemas/BatchDeduplicationResponse" } } } } }
                }
            },
            "/api/organizations/review-queue": {
                "get": {
                    "tags": ["matching"],
                    "summary": "List the stored deduplication review queue (newest first)",
                    "parameters": [
                        { "name": "status", "in": "query", "required": false, "schema": { "type": "string", "enum": ["pending", "confirmed", "rejected", "automerged"] } },
                        { "name": "limit", "in": "query", "required": false, "schema": { "type": "integer", "minimum": 1, "maximum": 500 } }
                    ],
                    "responses": {
                        "200": { "description": "The stored review items", "content": { "application/json": { "schema": {
                            "type": "object", "properties": {
                                "items": { "type": "array", "items": { "$ref": "#/components/schemas/ReviewQueueItem" } },
                                "total": { "type": "integer" } } } } } },
                        "422": { "description": "Unknown status token" }
                    }
                }
            },
            "/api/organizations/review-queue/{id}/decision": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Decide a pending review item (confirmed / rejected; first writer wins)",
                    "parameters": [ { "name": "id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } } ],
                    "requestBody": { "required": true, "content": { "application/json": { "schema": {
                        "type": "object", "required": ["status"], "properties": { "status": { "type": "string", "enum": ["confirmed", "rejected"] } } } } } },
                    "responses": {
                        "200": { "description": "The decided item", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/ReviewQueueItem" } } } },
                        "403": { "description": "Record-level policy denied the write on one of the two" },
                        "404": { "description": "No review item with that id, or one naming a record the caller may not read" },
                        "422": { "description": "Item already decided" }
                    }
                }
            },
            "/api/organizations/merge": {
                "post": {
                    "tags": ["matching"],
                    "summary": "Merge a confirmed duplicate into a surviving organization",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/MergeRequest" } } } },
                    "responses": {
                        "200": { "description": "The survivor's merged payload + the merged pids" },
                        "403": { "description": "Record-level policy denied the merge of one of the two, or masks it for the caller" },
                        "404": { "description": "main_pid or duplicate_pid not found" },
                        "422": { "description": "main_pid and duplicate_pid are equal" }
                    }
                }
            },
            "/api/organizations/merges/recent": {
                "get": { "tags": ["matching"], "summary": "Recent merge-history records", "responses": { "200": { "description": "Merge records" } } }
            }
    })
}

/// The auth / audit / events / single-record / metrics paths.
fn aux_paths() -> Value {
    json!({
            "/api/organizations/whoami": {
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
            "/api/organizations/audit/recent": {
                "get": { "tags": ["audit"], "summary": "Recent audit-log entries", "responses": { "200": { "description": "Audit entries" } } }
            },
            "/api/organizations/events/recent": {
                "get": { "tags": ["audit"], "summary": "Recent events; one about a record the caller may not read is left out", "responses": { "200": { "description": "Events" } } }
            },
            "/api/organizations/{pid}": {
                "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": { "tags": ["organizations"], "summary": "Fetch an organization",
                    "responses": { "200": { "description": "Organization", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Organization" } } } }, "404": { "description": "Not found" } } },
                "put": { "tags": ["organizations"], "summary": "Replace an organization's payload",
                    "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Organization" } } } },
                    "responses": { "200": { "description": "Updated", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/OrgRef" } } } }, "403": { "description": "Record-level policy denied the write, or masks the record for the caller" }, "404": { "description": "Not found" }, "422": { "description": "Validation failure: name is required" } } },
                "delete": { "tags": ["organizations"], "summary": "Soft-delete an organization", "responses": { "200": { "description": "Deleted" }, "403": { "description": "Record-level policy denied the delete, or masks the record for the caller" }, "404": { "description": "Not found, or already deleted" } } }
            },
            "/api/organizations/{pid}/audit": {
                "parameters": [{ "name": "pid", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
                "get": { "tags": ["audit"], "summary": "Audit trail for one organization", "responses": { "200": { "description": "Audit entries" }, "403": { "description": "Record-level policy denied the read" } } }
            },
            "/metrics.prom": {
                "get": {
                    "tags": ["observability"],
                    "summary": "Prometheus metrics (text-exposition format)",
                    "description": "Process-wide metric registry in Prometheus text-exposition format (`text/plain; version=0.0.4`). Mounted at the application root and public even under blanket auth enforcement, so scraping needs no bearer token. Configure your scraper with metrics_path: /metrics.prom.",
                    "responses": { "200": { "description": "Prometheus metrics",
                        "content": { "text/plain": { "schema": { "type": "string" } } } } }
                }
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
                "OrgRef": { "type": "object", "required": ["pid", "name"], "properties": {
                    "pid": { "type": "string", "format": "uuid" }, "name": { "type": "string" } } },
                "ScoredRef": { "type": "object", "properties": {
                    "pid": { "type": "string" }, "name": { "type": "string" },
                    "score": { "type": "number", "format": "double" }, "confidence": { "type": "string" },
                    "is_match": { "type": "boolean" },
                    "evidence": { "$ref": "#/components/schemas/Evidence" } } },
                "Evidence": { "type": "object",
                    "description": "How much the compared data proves, beside the similarity score (agents/share/match-evidence.md). Component names and bits only, never field values.",
                    "required": ["weight_bits", "fields_compared", "contradictions", "strength"],
                    "properties": {
                        "weight_bits": { "type": "number", "format": "double" },
                        "fields_compared": { "type": "integer" },
                        "contradictions": { "type": "array", "items": { "type": "object", "required": ["field"],
                            "properties": { "field": { "type": "string" } } } },
                        "strength": { "type": "string", "enum": ["contradicted", "proven", "consistent", "non_match"] },
                        "components": { "type": "array", "items": { "type": "object",
                            "required": ["component", "bits", "correlated", "frequency_adjusted"],
                            "properties": {
                                "component": { "type": "string" },
                                "bits": { "type": "number", "format": "double" },
                                "correlated": { "type": "boolean" },
                                "frequency_adjusted": { "type": "boolean" } } } } } },
                "ReviewQueueItem": { "type": "object", "properties": {
                    "id": { "type": "string", "format": "uuid" },
                    "organization_id_a": { "type": "string", "format": "uuid" },
                    "organization_id_b": { "type": "string", "format": "uuid" },
                    "match_score": { "type": "number", "format": "double" },
                    "match_quality": { "type": "string" },
                    "detection_method": { "type": "string" },
                    "score_breakdown": { "type": "object", "nullable": true },
                    "status": { "type": "string", "enum": ["pending", "confirmed", "rejected", "automerged"] },
                    "provenance": { "type": "string" },
                    "evidence": { "allOf": [{ "$ref": "#/components/schemas/Evidence" }], "nullable": true,
                        "description": "Stored at detection time; null for a row queued before evidence was recorded." },
                    "reviewed_by": { "type": "string", "nullable": true },
                    "created_at": { "type": "string", "format": "date-time" },
                    "reviewed_at": { "type": "string", "format": "date-time", "nullable": true } } },
                "BatchDeduplicationResponse": { "type": "object", "properties": {
                    "organizations_scanned": { "type": "integer" },
                    "all_records_scanned": { "type": "boolean", "description": "Every active record was loaded as a scan probe." },
                    "all_pairs_compared": { "type": "boolean", "description": "Every pair of active records was scored." },
                    "next_after": { "type": "string", "format": "uuid", "description": "Pass as `after` to continue; absent when no record is left." },
                    "duplicates_found": { "type": "integer" },
                    "auto_merged": { "type": "integer" },
                    "queued_for_review": { "type": "integer" },
                    "review_items": { "type": "array", "items": { "$ref": "#/components/schemas/ReviewQueueItem" } } } },
                "MergeRequest": { "type": "object", "required": ["main_pid", "duplicate_pid"], "properties": {
                    "main_pid": { "type": "string", "format": "uuid" },
                    "duplicate_pid": { "type": "string", "format": "uuid" },
                    "reason": { "type": "string", "nullable": true } } },
                "MatchRequest": { "type": "object", "required": ["query", "candidates"], "properties": {
                    "query": { "$ref": "#/components/schemas/Organization" },
                    "candidates": { "type": "array", "items": { "$ref": "#/components/schemas/Organization" } } } },
                "OrgIdentifier": { "type": "object", "required": ["scheme", "value"], "properties": {
                    "scheme": { "description": "Lei | Duns | Iso6523 | Gln | Wikidata | Ror | Isni | Vat | TaxId | Naics | IsicV4 | Sic | {Custom: string}" },
                    "value": { "type": "string" } } },
                "PostalAddress": { "type": "object", "properties": {
                    "street_address": { "type": "string", "nullable": true },
                    "locality": { "type": "string", "nullable": true },
                    "region": { "type": "string", "nullable": true },
                    "postal_code": { "type": "string", "nullable": true },
                    "country": { "type": "string", "nullable": true } } },
                "Organization": { "type": "object", "required": ["name"], "properties": {
                    "name": { "type": "string" },
                    "legal_name": { "type": "string", "nullable": true },
                    "alternate_names": { "type": "array", "items": { "type": "string" } },
                    "identifiers": { "type": "array", "items": { "$ref": "#/components/schemas/OrgIdentifier" } },
                    "url": { "type": "string", "nullable": true },
                    "same_as": { "type": "array", "items": { "type": "string" } },
                    "address": { "allOf": [{ "$ref": "#/components/schemas/PostalAddress" }], "nullable": true },
                    "jurisdiction": { "type": "string", "nullable": true, "description": "ISO 3166 country" },
                    "founding_date": { "type": "string", "nullable": true },
                    "telephone": { "type": "string", "nullable": true },
                    "email": { "type": "string", "nullable": true },
                    "keywords": { "type": "array", "items": { "type": "string" } } } }
            }
    })
}

/// Pins on the hand-written spec: that it is well-formed and that the
/// load-bearing endpoints/schemas/security are present, so edits to the
/// `json!` literal can't silently drop them.
#[cfg(test)]
mod tests {
    use super::*;

    /// The document advertises `OpenAPI` 3.0.3 and includes the core
    /// create endpoint and the `Organization.name` schema property.
    #[test]
    fn spec_is_wellformed() {
        let s = spec();
        assert_eq!(s["openapi"], "3.0.3");
        assert!(s["paths"]["/api/organizations"]["post"].is_object());
        assert!(s["components"]["schemas"]["Organization"]["properties"]["name"].is_object());
    }

    /// Match evidence is documented on the duplicate-check hit and the
    /// review-queue item (`agents/share/match-evidence.md`).
    #[test]
    fn spec_documents_match_evidence() {
        let s = spec();
        let schemas = &s["components"]["schemas"];
        assert_eq!(
            schemas["ScoredRef"]["properties"]["evidence"]["$ref"],
            "#/components/schemas/Evidence"
        );
        assert!(schemas["ReviewQueueItem"]["properties"]["evidence"].is_object());
        assert_eq!(
            schemas["Evidence"]["properties"]["strength"]["enum"],
            json!(["contradicted", "proven", "consistent", "non_match"])
        );
    }

    /// The merge endpoints and the `MergeRequest` schema are documented.
    #[test]
    fn spec_documents_merge_endpoints() {
        let s = spec();
        assert!(s["paths"]["/api/organizations/merge"]["post"].is_object());
        assert!(s["paths"]["/api/organizations/merges/recent"]["get"].is_object());
        assert!(s["components"]["schemas"]["MergeRequest"]["properties"]["main_pid"].is_object());
    }

    /// The Prometheus metrics endpoint is documented at the root path.
    #[test]
    fn spec_documents_metrics_endpoint() {
        let s = spec();
        assert!(s["paths"]["/metrics.prom"]["get"].is_object());
    }

    /// `whoami` carries the bearer security requirement and the matching
    /// `bearer` security scheme is declared.
    #[test]
    fn spec_documents_whoami_with_bearer_security() {
        let s = spec();
        assert!(s["paths"]["/api/organizations/whoami"]["get"]["security"][0]["bearer"].is_array());
        assert_eq!(
            s["components"]["securitySchemes"]["bearer"]["scheme"],
            "bearer"
        );
    }
}
