# RESTful API Reference

## Library API

The crate exposes a public library API for use in Rust applications.

### Models

Core domain models are in `src/models/`:

- `Worker` — Central worker identity record with name, identifiers, addresses, contacts, documents, emergency contacts
- `HumanName` — Name with family, given, prefix, suffix, use type
- `Identifier` — External identifier (MRN, SSN, DL, NPI, PPN, TAX)
- `IdentityDocument` — Identity document (passport, birth certificate, etc.)
- `EmergencyContact` — Emergency contact with name, relationship, telecom
- `Organization` — Healthcare organization
- `MergeRequest` / `MergeResponse` — Worker merge operations
- `ReviewQueueItem` — Deduplication review queue
- `Consent` — Worker consent management

### Matching

Matching API is in `src/matching/`:

- `WorkerMatcher` trait — `match_workers()`, `find_matches()`, `is_match()`
- `ProbabilisticMatcher` — Weighted fuzzy matching with configurable thresholds
- `DeterministicMatcher` — Rule-based exact matching
- `MatchResult` — Score + breakdown per component


### Adapter to the canonical `worker-matcher` crate

The service embeds the sibling `worker-matcher` crate and re-exports it
from `src/matching/mod.rs` as `matcher_lib`. Pair it with
`adapter::to_matcher_worker` to score two service records through the
canonical algorithm:

```rust
use worker_service::matching::adapter::to_matcher_worker;
use worker_service::matching::matcher_lib::{MatchingEngine, MatchConfig};

let engine = MatchingEngine::new(MatchConfig::default());
let result = engine.match_workers(
    &to_matcher_worker(&a),
    &to_matcher_worker(&b),
);
// result.score: f64 in [0.0, 1.0]
// result.is_match: bool
// result.confidence: High | Medium | Low
// result.breakdown: per-field Option<f64>
```

Field-routing rules are documented inline in
[`src/matching/adapter.rs`](../src/matching/adapter.rs) and pinned by
[`tests/duplicate_detection.rs`](../tests/duplicate_detection.rs).

### Validation

Validation API is in `src/validation/`:

- `validate_worker(&Worker) -> Vec<ValidationError>` — Comprehensive validation
- `normalize_phone(&str, &str) -> String` — E.164-like normalization
- `standardize_address(&Address) -> Address` — Address standardization

### Privacy

Privacy API is in `src/privacy/`:

- `mask_worker(&Worker) -> Worker` — Mask sensitive fields
- `export_worker_data(&Worker) -> Value` — GDPR data export
- `has_active_consent(&[Consent], ConsentType) -> bool` — Consent checking


### Prometheus metrics

| Method | Path             | Description                                                                  |
| ------ | ---------------- | ---------------------------------------------------------------------------- |
| GET    | `/metrics.prom`  | Prometheus text-exposition format (`text/plain; version=0.0.4`) for scraping |

Configure your scraper with `metrics_path: /metrics.prom`. The metric
inventory (entity-CRUD counters, HTTP request counter, latency
histograms) is in [`src/metrics.rs`](../src/metrics.rs). The handler
is [`api::rest::handlers::metrics_prom`](../src/api/rest/handlers.rs).

## RESTful API Endpoints

API URLs are version-free; select the version with the `Accepts-version` header (default `1.0`) — see [`agents/share/api-versioning.md`](../../../agents/share/api-versioning.md).

### Health

| Method | Path             | Description  |
| ------ | ---------------- | ------------ |
| GET    | `/api/health` | Health check |

### Auth

| Method | Path             | Description                                                          |
| ------ | ---------------- | -------------------------------------------------------------------- |
| GET    | `/api/whoami` | Echo the verified bearer-token claims (`401` without a valid token) |

Bearer tokens are PASETO `v4.public` (Ed25519) minted by the central
authentication-service and verified **offline** against its published
key set (`/.well-known/paseto-keys`) via the `authentication-verifier`
crate — no shared secret, no introspection call. Configure with
`WORKER_PASETO_KEYS` (key-set JSON), `WORKER_TOKEN_ISSUER`, and
`WORKER_TOKEN_AUDIENCE`. Handlers opt in by taking an `AuthUser`
argument (`src/api/rest/auth.rs`).

**Boot-time key fetch** — set `WORKER_PASETO_KEYS_URL` to the auth
service's `/.well-known/paseto-keys` URL to fetch the key set once at
boot instead of injecting it via env. Precedence: unset/blank URL ⇒
the `WORKER_PASETO_KEYS` env path exactly as before; URL set and the
fetch succeeds ⇒ the fetched key set **wins** over
`WORKER_PASETO_KEYS`; URL set but the fetch fails (network / HTTP /
parse) ⇒ a warning is logged and the env path is used — the service
**always boots**; auth-service downtime never prevents startup. The
fetch is one-shot (no refresh loop; restart to pick up a rotation).

**Blanket enforcement (default off).** Setting `WORKER_REQUIRE_AUTH`
to a truthy value (`1`/`true`/`yes`/`on`, case-insensitive; anything
else — including unset, blank, `0`, or junk — means off) requires a
valid PASETO bearer token on **every** route and returns
`401` otherwise. The flag and the verifier are captured **once, at
router construction** — changing the flag requires a process restart.
The public allow-list (`PUBLIC_PATHS` / `PUBLIC_PATH_PREFIXES` in
`src/api/rest/auth.rs`) stays token-free even when enforcement is on:

- `/_health/live`, `/_health/ready`, `/_health/startup` (axa health probes)
- `/api/health` (this crate's health endpoint)
- `/api-docs/openapi.json` (OpenAPI document)
- `/swagger-ui*` (Swagger UI + assets)
- `/metrics.prom` (Prometheus scrape)

The `/fhir` surface is deliberately **not** on the allow-list — it
serves worker PII. Family-wide contract:
`agents/share/jwt-enforcement.md`.

#### Authorization (ABAC)

Inside the same guard (so only when `WORKER_REQUIRE_AUTH` is on), a
verified token is authorized by **attribute-based access control**
per `agents/share/authorization-attributes.md`: the request's action
is derived from the HTTP method plus the crate's destructive named
POSTs (`auth::DESTRUCTIVE_POST_SUFFIXES` — `/merge`, `/deduplicate`,
`/import`), and the shared engine in `authentication-verifier` 0.3
evaluates the policy over the token's `attrs` claim. Configure with
`WORKER_ABAC_POLICY` (inline JSON) or `WORKER_ABAC_POLICY_FILE`
(path); unset or unparsable ⇒ warn-log + the built-in default policy
(any authenticated subject reads; `access=write` writes;
`access=admin` adds DELETE/merge/deduplicate; `svc=true` does
everything). Read once at router construction — restart to change.
`401` = missing/bad credential; `403` = valid credential, policy
denied (the body names the deciding rule).

### Worker CRUD

| Method | Path                   | Description                                        |
| ------ | ---------------------- | -------------------------------------------------- |
| POST   | `/api/workers`      | Create worker (with real-time duplicate detection) |
| GET    | `/api/workers`      | **List** active workers, paginated (`?limit=&offset=&mask_sensitive=`) — database-backed via `WorkerRepository::list_active`, deliberately **not** the Tantivy index (see `CHANGELOG.md`) |
| GET    | `/api/workers/{id}` | Get worker by ID                                   |
| PUT    | `/api/workers/{id}` | Update worker                                      |
| DELETE | `/api/workers/{id}` | Soft delete worker                                 |

### Search

| Method | Path                     | Description                                 |
| ------ | ------------------------ | ------------------------------------------- |
| GET    | `/api/workers/search` | Search workers (full-text, fuzzy, phonetic) |

**Query Parameters:** `q` (query), `limit` (default 10, max 100), `offset`, `fuzzy` (bool), `phonetic` (bool), `mask_sensitive` (bool)

**Not a list-all mechanism** — `q` has no "match everything" value and
the Tantivy index can drift from the database. Use `GET /api/workers`
(above) to enumerate the collection. See `CHANGELOG.md`.

### Matching & Deduplication

| Method | Path                               | Description                           |
| ------ | ---------------------------------- | ------------------------------------- |
| POST   | `/api/workers/match`            | Match worker against existing records |
| POST   | `/api/workers/check-duplicates` | Check for duplicates without creating |
| POST   | `/api/workers/merge`            | Merge two worker records; the survivor comes back masked as `GET` masks it, `null` where the read is denied |
| POST   | `/api/workers/deduplicate`      | Batch deduplication scan              |
| GET | `/api/workers/review-queue` | Stored review queue (filter `status`, `limit`) |
| POST | `/api/workers/review-queue/{id}/decision` | Decide a pending review item (`confirmed` / `rejected`) |

### Cross-service links

Worker is a link **originator** in the federated cross-service graph
([cross-service linking](../../../agents/share/cross-service-linking.md)).

| Method | Path | Description |
| ------ | ---- | ----------- |
| POST   | `/api/workers/{pid}/links` | Create/upsert an outbound edge (`same_identity` → person, `employed_by` → organization) |
| GET    | `/api/workers/{pid}/links` | List this worker's outbound edges |
| DELETE | `/api/workers/{pid}/links/{id}` | Soft-delete an edge (emits `unlinked`) |
| GET    | `/api/workers/links` | Bulk reconciliation pull for the link-graph aggregator (record-level ABAC, classified `destructive`) |

Writes are **optimistic** — the assertion is stored and a `linked` /
`unlinked` event is published on the existing event envelope; the
target service is **not** called. Like every other worker REST
endpoint, all four answer bare JSON on success and an RFC 9457 problem
on failure; the bulk aggregator endpoint (`GET /api/workers/links`)
returns `{"edges": [...]}` for the link-graph aggregator's HTTP
client. See
[spec §9.1](../spec/09-api-surface.md#91-cross-service-link-endpoints)
for the full contract.

### Assessments

Aptitude / personality / psychometric / selection tests recorded against
a worker. Every route loads the worker first and authorizes at the
**worker** level (record-level ABAC), so an assessment can never be read
or written by a caller who could not read or write the worker itself.
Lookups are worker-scoped: an `assessment_id` from another worker is a
`404`. Reads honour the `mask` obligation on **every** path (bands
survive; raw scores, percentiles, narratives, and operator notes do
not), and every read and mutation is audited.

| Method | Path | Description |
| ------ | ---- | ----------- |
| POST   | `/api/workers/{id}/assessments` | Record an administration (`201`) |
| GET    | `/api/workers/{id}/assessments` | List live assessments |
| GET    | `/api/workers/{id}/assessments/{assessment_id}` | Fetch one |
| PUT    | `/api/workers/{id}/assessments/{assessment_id}` | Update (status move, scoring, corrections) |
| DELETE | `/api/workers/{id}/assessments/{assessment_id}` | Withdraw (soft delete) |
| GET    | `/api/workers/{id}/assessment-profile` | Derived cross-category profile |

**List query parameters:** `category` (`aptitude` / `personality` /
`psychometric` / `selection`), `status` (`scheduled` / `in_progress` /
`completed` / `expired` / `cancelled`), `valid_on` (`YYYY-MM-DD` — keep
only assessments current on that date). An unknown token is a `422`
naming the closed vocabulary.

**Profile query parameters:** `as_of` (`YYYY-MM-DD`, default today).
The response reports, per category, the count recorded and current, the
**current reading per scale** (most recently administered current
assessment reporting it), the scales with no current reading, and —
across current selection assessments — `selection_suitability`, the mean
percentile. Derived from real scores only; a missing score is `null`,
never zero. A `derivation` string in the payload states the rule.

**Update semantics:** omitted fields are untouched; an explicit `null`
on `provider` / `notes` / `administered_by` / the dates clears the
stored value. Status changes go through the lifecycle machine (`422` on
an illegal move, naming the current state) and the merged record is
re-validated before persisting.

### Privacy

| Method | Path                          | Description        |
| ------ | ----------------------------- | ------------------ |
| GET    | `/api/workers/{id}/export` | GDPR data export   |
| GET    | `/api/workers/{id}/masked` | Masked worker view |

### Audit

| Method | Path                         | Description              |
| ------ | ---------------------------- | ------------------------ |
| GET    | `/api/workers/{id}/audit` | Worker audit logs        |
| GET    | `/api/audit/recent`       | Recent audit activity    |
| GET    | `/api/audit/user`         | User-specific audit logs |

With `WORKER_REQUIRE_AUTH` on, the export and the worker's audit logs take
the record-level decision `GET /api/workers/{id}` takes; a `mask` obligation
masks the export and drops `old_values` / `new_values` from the logs. The
recent and per-user logs need `access=admin`.

**Audit Query Parameters:** `limit` (default 50, max 500), `user_id` (for user endpoint)

## FHIR R5 Endpoints

> **Status:** the handlers below are implemented in
> `src/api/fhir/handlers.rs` (wire `resourceType: "Practitioner"`, the
> standard FHIR R5 type per `agents/share/fhir.md` §3) and are
> **mounted** on the axa router — `App::routes` registers
> `workers_routes()`, `fhir_routes()`, and `metrics_routes()`. Pinned by
> `tests/api_integration_test.rs::test_fhir_practitioner_route_is_mounted`
> (un-gated, asserts the route is reachable) and
> `::test_fhir_worker_not_found_returns_operation_outcome` (DB-gated,
> asserts a FHIR `OperationOutcome`). Closes spec §13 T-9 / entity T-1.

| Method | Path                      | Description               |
| ------ | ------------------------- | ------------------------- |
| GET    | `/fhir/Practitioner/{id}` | Get FHIR Practitioner     |
| POST   | `/fhir/Practitioner`      | Create FHIR Practitioner  |
| PUT    | `/fhir/Practitioner/{id}` | Update FHIR Practitioner  |
| DELETE | `/fhir/Practitioner/{id}` | Delete FHIR Practitioner  |
| GET    | `/fhir/Practitioner`      | Search FHIR Practitioners |
| GET    | `/fhir/metadata`          | CapabilityStatement       |

**FHIR Search Parameters:** `name`, `family`, `given`, `identifier`, `birthdate`, `gender`, `_count`

## Response Format

A success is the payload as bare JSON:

```json
{ "id": "…", "name": { "family": "Smith", "given": ["Jane"] } }
```

An error is an RFC 9457 problem, `application/problem+json`:

```json
{
  "type": "about:blank",
  "title": "Conflict",
  "status": 409,
  "detail": "Potential duplicate workers found. Review matches before proceeding.",
  "code": "duplicate_detected",
  "errors": { "has_duplicates": true, "potential_matches": [ … ] }
}
```

`code` is a stable lowercase token. A `500` has no `detail`; its cause is
logged. FHIR errors stay `OperationOutcome`.

## HTTP Status Codes

| Code | Meaning                                 |
| ---- | --------------------------------------- |
| 200  | Success                                 |
| 201  | Created                                 |
| 204  | Deleted (no content)                    |
| 400  | Bad request / invalid FHIR              |
| 404  | Not found                               |
| 409  | Conflict (duplicate detected on create) |
| 422  | Validation error                        |
| 500  | Internal server error                   |

## Source Files

- `src/api/mod.rs` — `ok` and `ApiProblem`, the response helpers
- `src/api/rest/mod.rs` — REST API setup, router configuration
- `src/api/rest/handlers.rs` — All REST handler implementations
- `src/api/rest/routes.rs` — Route organization
- `src/api/rest/state.rs` — AppState (shared application state)
- `src/api/rest/links.rs` — Cross-service link controllers (create/list/delete + bulk pull)
- `src/api/rest/assessments.rs` — Assessment controllers
- `src/db/entity_links.rs` — `entity_links` persistence (edges this worker originates)
- `src/api/fhir/mod.rs` — FHIR module, FhirWorker, conversions
- `src/api/fhir/handlers.rs` — FHIR endpoint handlers
- `src/api/fhir/resources.rs` — FHIR resource converters
- `src/api/fhir/bundle.rs` — FHIR bundle handling
- `src/api/fhir/search_parameters.rs` — FHIR search parameter support
- `src/api/grpc/mod.rs` — gRPC server (stub)
