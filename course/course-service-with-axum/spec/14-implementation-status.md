## 14. Implementation Status

| Area | Status |
|---|---|
| Skeleton (compiles, binary runs end-to-end) | ✅ |
| axa conversion (axa boot, native controllers, environment configuration, Postgres queue) | ✅ family reference; migrations run by `sqlx::migrate!` since T-31 |
| Persistence | ✅ `PgCourseRepository`: sqlx `query!` CRUD with transactions, soft delete; 7 row structs (`src/db/models.rs`); plain-SQL `sqlx::migrate!` migrations; all SQL in `src/db/` (§10, T-31) |
| Repository CRUD | ✅ courses + identifiers + links + instances + merge records; syllabus_sections still UI-only, except that a merge moves them |
| Search engine | ✅ index / fuzzy / exact / blocking-query / delete |
| Validation | ✅ FR-21..FR-28 |
| Matching adapter | ✅ drives `course_matcher::MatchingEngine` (with T-6 Soundex bonus) |
| REST handlers | ✅ FR-1..FR-9 + FR-14..FR-18 (+ OpenAPI/Swagger UI) |
| Audit / streaming | ✅ in-memory MVP (T-9) **plus** the durable transactional-outbox bus (`course_outbox`, T-21), its relay + retention (T-22), and a real-broker `FluvioSink` behind the `fluvio` cargo feature (T-23, off by default) |
| Privacy | ✅ mask + GDPR export (FR-15, FR-16) |
| Row-level integrity | ✅ record + audit-log digests + keyed MAC, default off (T-24) |
| FHIR | ✅ deliberately non-standard `Basic` surface (T-20) |
| API versioning | ✅ `Accepts-version` header negotiation (T-25) |
| gRPC | – not built, not even a stub (§2.2) |
| OpenTelemetry export | ✅ real OTLP/gRPC traces + metrics via `axa::opentelemetry` (T-26; the crate's own `src/observability.rs` was replaced 2026-11-07) |
| Bulk import / export | – designed (§9.2) but not built (T-19) |
| Metrics | ✅ Prometheus `GET /metrics.prom` (T-16) — process-wide registry; `course_{created,updated,deleted,merged}_total` counters + labelled `http_requests_total{path,status}`, counted on every answer by an outermost middleware (T-18, AUD-M27) |
| Tests | ✅ 130 unit + 3 DB-gated `#[ignore]` unit (`db::outbox_atomicity_tests`, `db::outbox::relay_poll`) + 14 bridge + 1 Keycloak guard + 3 OTLP export + 13 `#[ignore]` integration + 1 `#[ignore]` auth-activation (`tests/enforcement.rs`) + 1 feature-gated `#[ignore]` Fluvio round-trip (`tests/fluvio_relay.rs`) + 3 criterion benches — counted 2026-11-07 (T-31); run `cargo test` for the live count |

