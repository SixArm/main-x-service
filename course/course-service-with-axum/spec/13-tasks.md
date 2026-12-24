## 13. Tasks

- [x] **An automatic merge is judged on what it merges.** *(done 2026-12-24)* The batch scan judged a pair `proven` on copies read before the merge locked the rows, so an edit in between could leave it merging a pair no longer proven. The merge now scores the pair again from the two courses it read under the lock (`handlers::auto_merge`); a pair that no longer qualifies is queued as `Pending` instead. An operator's merge is unchanged. `a_pair_edited_out_of_proof_is_queued_instead` in `tests/deduplicate_merges.rs` fails without it.
- [x] **A merge reads what it folds under its row locks (UPD-3).** *(done 2026-12-24)* The merge locked both courses but folded copies read before that, so an edit committed in between was overwritten; a soft delete filtered on the id alone, so one that waited on another re-stamped `deleted_at`; and the `course_merge_records` row was written after the merge had committed. The repository's `merge` now locks, reads both, calls the fold, and writes everything, the history row included, in one transaction, and a soft delete that matches no live row is `404`. Batch deduplicate takes the same path (`handlers::merge_and_publish`). `tests/write_races.rs` fails without it.
- [x] **A merge moves instances, syllabus sections and links (UPD-5).** *(done 2026-12-24)* FR-8 said so, but they stayed with the deleted duplicate. Rules in §6 "What a merge moves". Because instances now move, creating one holds its course's live row, and updating or deleting one matches its course too. An automatic merge now counts in `course_merged_total`. `tests/merge_children.rs`, `tests/deduplicate_merges.rs` and `tests/write_races.rs` fail without it.
- [x] **A deleted course's instances go with it.** *(done 2026-11-21)* After `DELETE /api/courses/{id}`, listing its instances was a `404` but `GET`, `PUT` and `DELETE /api/courses/{id}/instances/{instance_id}` still answered `200` against the deleted parent. Those three now check the parent first, as create and list did. `a_deleted_courses_instances_are_not_served` in `tests/instances_http.rs` fails without the fix. Merge was checked across person, worker, place, thing, event and course for the same hole: merging a deleted record in either role is already a `404`.
- [x] **An update racing a delete does not bring the record back.** *(done 2026-12-24)* SEC-B13's check ran before the update's transaction, and the `UPDATE` filtered on the id alone while writing `deleted_at` back, so a `PUT` that waited on a delete or merge restored the course and answered `200`; an instance update did the same. Both `UPDATE`s now also require `deleted_at IS NULL` and answer `404` when no row matches. Two race tests in `tests/delete_twice.rs` fail without it.
- [x] **Batch deduplicate keeps what each merge transferred.** *(done 2026-12-24)* An auto-merge folded the duplicate into the scan's page copy of the survivor, so a second merge overwrote what the first had transferred. It also ran an update and a soft delete in two transactions, and never emitted `merged` under the outbox transport. It now reads both courses afresh, merges through `CourseRepository::merge`, and skips a pair either side of which is no longer active. `tests/deduplicate_merges.rs` fails without it.
- [x] **SEC-B5 — a merge locks and rechecks both courses.** *(done 2026-12-24)* `merge` wrote from records read earlier, so two concurrent merges of one duplicate both applied. It now locks both rows in id order, requires both active, and otherwise writes nothing and answers `409`, as event, worker, place and thing do. `a_merge_waits_for_a_concurrent_delete_and_then_refuses` in `src/db/mod.rs` fails without it. Repo `tasks.md` SEC-B5b.
- [x] **SEC-B13 — an update does not bring a deleted record back.** *(done 2026-11-21)* `PUT /api/courses/{id}` on a deleted record answered `200` and it was served again; it is now `404`, and the deletion columns come from the stored row, not the request. `tests/delete_twice.rs` fails without the fix. Repo `tasks.md` SEC-B13.
- [x] **An instance created with the nil id no longer blocks the next one.** *(done 2026-11-21)* `POST /api/courses/{id}/instances` stored a client-sent all-zeros `id` verbatim, so the first such instance took the nil id and every later one, under any course, was a `500` on the primary key; course create already minted a fresh id for the nil sentinel, and instance create now does the same. `tests/instances_http.rs` fails without the fix; `instance_subresource_round_trips` had passed only on a fresh database.
- [x] **SEC-B12 — a repeat delete is `404`.** *(done 2026-11-21)* `DELETE /api/courses/{id}` on an unknown or already-deleted record answered `204`, re-stamped `deleted_at` and emitted another `deleted` event. It is now `404` and the stored deletion time is kept. `tests/delete_twice.rs` fails without the fix. Repo `tasks.md` SEC-B12.
- [x] **SEC-M1 (security): input-size caps on the `Course` payload.**
  `validate_course`/`validate_instance` now bound every scalar text field
  (`MAX_TEXT_LEN = 1024`), string-array cardinality + per-entry length
  (`MAX_ARRAY_LEN = 256` / `MAX_ITEM_LEN = 512`), and the cardinality of the
  language/struct lists (`identifiers`, `syllabus_sections`, `instances`,
  `links`) → field-scoped `422` before persist/match, closing the O(n·m)
  matcher `DoS`. Caps factored into `course_size_caps`/`cap_*`. `course_code`
  keeps FR-22, BCP-47 entries keep FR-24. Unit tested. (Repo tasks.md Phase 5
  SEC-M1.)
- [x] T-1: Scaffold skeleton (Cargo.toml, src/, migrations, Dockerfile, docker-compose, spec, AGENTS docs).
- [x] T-2: SeaORM entity modules in `db/models.rs` matching the migration schema. *(Since T-31, plain sqlx row structs.)*
- [x] T-3: `SeaOrmCourseRepository` (since T-31 `PgCourseRepository`) CRUD + soft-delete (courses + identifiers + links round-trip; transactional). Audit-log writes landed with T-9.
- [x] T-4: Tantivy `SearchEngine::index_course` + `search` + `fuzzy_search` + `search_by_name_and_provider` + `delete_course` (reader-reload after every commit).
- [x] T-5: Validation module enforcing FR-21..FR-28 (`src/validation/`; nested-instance errors carry path prefixes).
- [x] T-6: Adapter `matching::adapter::to_matcher_course` + `CourseMatcher` drives `course_matcher::MatchingEngine` (1:1 enum routing for `IdentifierScheme` / `EducationalLevel` / `LearningResourceType`).
- [x] T-7: REST handlers — FR-1..FR-9 all wired (create with duplicate detection, get, update, soft-delete, search, match-against-existing, check-duplicates, merge, batch dedup with auto-merge above `auto_merge_threshold` + review queue items returned in response).
- [x] T-8: Instance sub-resource handlers FR-10..FR-13 — `CourseRepository::{list,get,create,update,soft_delete}_instance` + four handlers under `/api/courses/{id}/instances`. FR-10 ordering done in-memory after JSONB hydration.
- [x] T-9: Audit handlers + event-stream publisher — `AuditLogRepository` writes `audit_log` rows on create/update/delete (Course + CourseInstance); `InMemoryEventPublisher` (`Arc<dyn EventPublisher>` on AppState) emits `CourseEvent` per FR-18. `GET /api/courses/{id}/audit` and `GET /api/audit/recent` wired. The durable transactional-outbox bus (T-21/T-22) plus its real-broker `FluvioSink` (T-23) have since landed alongside this in-memory MVP — see those tasks.
- [x] T-10: Privacy module — `mask_course` (clears `provider_id`, instance `instructor_ids`, masks `instructor_names`) + `export_course` (GDPR Article-15 envelope). `GET /api/courses/{id}/masked` (FR-16) + `GET /api/courses/{id}/export` (FR-15) wired.
- [x] T-11: Bridge test pinning matcher contract + per-field routing (`tests/duplicate_detection.rs`, 14 tests covering identical / typo / deterministic short-circuits / negatives / routing / config presets).
- [x] T-12: Integration test — `tests/api_integration_test.rs` (12 `#[ignore]`-tagged tokio tests covering health, lifecycle, validation/422, search, check-duplicates, match, merge, batch dedup, instance sub-resource round-trip, audit log, masked view, GDPR export). `tests/common/mod.rs` builds the full router against env-configured Postgres + a process-shared Tantivy temp dir. Run with `cargo test --test api_integration_test -- --ignored`.
- [x] T-13: Criterion benchmark suite — `benches/matching_bench.rs` (pair scoring + deterministic short-circuit + rank-of-100), `benches/search_bench.rs` (index + exact + fuzzy + blocking query on a 100-row index), `benches/validation_bench.rs` (populated-record pass).
- [x] T-14: OpenAPI schema via utoipa derive annotations. Every wired handler carries `#[utoipa::path]`; every public domain type derives `ToSchema`; `SearchQuery` + `AuditQuery` derive `IntoParams`. `ApiDoc` aggregator + Swagger UI at `/swagger-ui`, raw spec at `/api-docs/openapi.json`.
- [x] T-15: Authentication + authorization blanket guard — adopt the family-wide auth rollout ([`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md), [`agents/share/jwt-enforcement.md`](../../../agents/share/jwt-enforcement.md), [`agents/share/authorization-attributes.md`](../../../agents/share/authorization-attributes.md)). Offline **PASETO v4.public** (Ed25519) bearer verification via the `authentication-verifier` crate (no shared secret, no introspection hop) + **ABAC** authorization over the token's `attrs` claim (shared policy engine). `src/api/rest/auth.rs`: `bearer_claims` extractor + `AuthUser` + `GET /api/whoami` + the `require_auth_mw` blanket guard (`enforce`) wired on both router surfaces (`create_router` and the loco router in `app.rs`), layered inside CORS so preflights pass. Blanket enforcement is **default-off** via `COURSE_REQUIRE_AUTH`; when on, every `/api/*` and `/fhir/*` route requires a valid bearer token except the public `/api/health` and `/fhir/metadata` (root `/_health`, `/_ping`, `/api-docs/*`, `/swagger-ui*`, `/metrics.prom` are out of the enforced scope). Verifier finalised in `after_routes` via `state::boot_verifier` (boot-time HTTP key fetch when `COURSE_PASETO_KEYS_URL` is set; falls back to `COURSE_PASETO_KEYS` env; always boots). ABAC policy from `COURSE_ABAC_POLICY` / `COURSE_ABAC_POLICY_FILE` (unset/unparsable ⇒ built-in default: read for any subject, `access=write` writes, `access=admin` adds destructive, `svc=true` does everything). `401` = missing/bad credential; `403` = valid credential, policy denied. Destructive named POSTs (`auth::DESTRUCTIVE_POST_SUFFIXES` = `/merge`, `/deduplicate`, `/import`). **Done (2026-07-08):** module copied from the event service reference and renamed `EVENT_*`→`COURSE_*`; full auth test matrix passes (mint→verify, enforce off/on, 401 vs 403, ABAC empty-attrs read-only / `access=write` / `access=admin` / `svc=true`, first-match deny, FHIR paths guarded + `/fhir/metadata` public, boot-time key fetch). `cargo test --lib` green (85 passed); `cargo clippy --lib` clean under pedantic. Not rewired: per-handler audit `actor` from token (optional future enhancement).
- [x] T-16: Prometheus metrics — `GET /metrics.prom`. Process-wide `prometheus::Registry` (`src/metrics.rs`, behind a `OnceLock` reached via `Metrics::global()`) served at the application **root** in text-exposition format (`text/plain; version=0.0.4`) by a loco controller route (`metrics_routes()` in `api/rest/mod.rs`, mounted at root alongside the docs; also wired into `create_router` for the Axum test surface). Counters `course_created_total`, `course_updated_total`, `course_deleted_total`, `course_merged_total` (one `.inc()` per success path in the create/update/delete/merge handlers) plus a labelled `http_requests_total{path,status}`, wired to the live request path by T-18. DB-free tests: registry render + counter increment (`metrics::tests`); root-mounting of the metrics route + a live `GET /metrics.prom` (via `tower::oneshot`) asserting `200` + `text/plain; version=0.0.4` + a reflected increment (`api::rest::tests`).
- [x] T-17: Harmonize the SeaORM time-type feature across the six first-converted loco services (course / event / person / thing / place / worker) from `with-time` to the `with-chrono` loco-service default prescribed by `rust-loco-stack.md`. Must land uniformly to avoid time-type drift between siblings; see §10 "Time types". Not a course-only change. *(Superseded 2026-11-07 by T-31: this crate no longer uses SeaORM, and its row structs map timestamps to `chrono` through sqlx.)*
- [x] T-18 (2026-08-29, PRO-P8): **Request-path observability middleware**, landed. `crate::metrics::track_http_requests_mw` (`src/metrics.rs`) increments `http_requests_total{path,status}` on the live request path, layered via `route_layer` (not `layer`) on both router surfaces — the loco production router (`App::after_routes` in `src/app.rs`) and the `tower::oneshot` test router (`create_router` in `src/api/rest/mod.rs`). `route_layer` is required rather than the family's usual top-level `layer`, because reading `axum::extract::MatchedPath` (used for the `path` label, so a course `pid` never mints its own label series) only resolves *after* route matching. DB-free test `track_http_requests_mw_labels_by_matched_route_template` (`metrics::tests`) pins that a dynamic-segment route is labelled by its template, not the concrete id in the URL. **Deviation from the original wording**: family-wide investigation (PRO-P8) found no sibling loco service actually wires this counter either — `http_requests_total` is declared-but-dead in all nine other entity services too — so there was no existing pattern to "match"; this is a fresh, from-scratch implementation, offered as the copy source for the family-wide rollout instead of the reverse. The end-to-end create→scrape integration-test half of this task (asserting `course_created_total`/`course_merged_total` increment after a real create/merge through the API) remains deferred to the `#[ignore]` integration suite, as originally scoped — out of PRO-P8's remit. **Superseded 2026-12-05 (AUD-M27):** the production router now layers the counter outermost, so refusals and unmatched paths count too.
- [ ] T-19: Bulk import / export. See §9.2, §10.5 and [bulk import/export](../../../agents/share/bulk-import-export.md).
  - [ ] Migration creating the `bulk_jobs` table (shared doc §3 schema, with the `UNIQUE (entity, kind, idempotency_key)` key).
  - [ ] The five endpoints (§9.2): `POST`/`GET` `/api/courses/import`, `POST`/`GET` `/api/courses/export`, `GET /api/courses/bulk-jobs`.
  - [ ] `bg_pg` worker draining jobs `queued → running → completed | completed_with_errors | failed`, with progress updates.
  - [ ] JSONL (lossless reference) + CSV (flattening per §9.2: dotted single-nested `provider.*`, JSON-in-cell arrays incl. `syllabus_sections` + `instances`) codecs; Parquet **export-only**, feature-gated.
  - [ ] Per-row pipeline reusing the single-create validators (T-5) + matcher (T-6) + review queue (T-7): upsert by stable key (deterministic `CourseIdentifier` scheme, `(provider_id, course_code)`, or `pid`, §9.2); keyless / unmatched rows → duplicate detection → review queue with `provenance = import`; events + audit (T-9) not bypassed.
  - [ ] CourseInstance sub-resource handled as the nested `instances` array of its parent course row — upserted transactionally with the parent (reusing `CourseRepository::{create,update}_instance`, T-8), never as standalone bulk rows; no instance-only import in v1.
  - [ ] Downloadable per-row error report (`row_number, source_line, field, code, message`); one bad row never aborts the load; counts reconcile (`rows_total = created + upserted + to_review + errored`).
  - [ ] Export masking + audit: `masking_profile` (light `mask_course` default per T-10/FR-16, full gated), `include_soft_deleted` gated, every export audited (even zero-row); single-record GDPR export (FR-15) becomes the `filter = one pid` special case.
  - **Acceptance:** integration tests cover idempotent re-import (same file re-upserts to the same state, including nested instances), the per-row error report, a keyless dedupe-to-review row (`provenance = import`), masked vs full export, and that a zero-row export still writes an audit record.
- [x] T-20: **FHIR R5 API** (`Basic`, `code = course` — **non-standard**) — adopt the family contract ([`agents/share/fhir.md`](../../../agents/share/fhir.md)). **Best-effort, explicitly non-standard** (§3): no FHIR R5 resource models an educational course, so wrap the stored `course_matcher` DTO as a FHIR **`Basic`** resource with `code` = a local coding `{code: "course"}` and a documented profile. Carry course name, `course_code`, educational level, keywords/`teaches` via a documented profile / extensions; `CourseIdentifier`s (DOI, Wikidata, …) → `identifier` (token `system|value`, from `property_id`/`value`). New `src/fhir/` module (resource structs, `to_fhir_basic`/`from_fhir_basic`, `FhirOperationOutcome`, searchset `Bundle`, search-param parsing) + a mounted `src/controllers/fhir.rs` (`routes()` in `app.rs`): read/create/update/delete/search at `/fhir/Basic{,/{id}}` (course-scoped) + `GET /fhir/metadata` `CapabilityStatement` that clearly declares the non-standard `Basic`+profile surface. Reuses native model helpers, validators (T-5), event/audit (T-9), and the blanket auth+ABAC guard (§8; `/fhir/*` guarded, action from HTTP method). Supported search params: `_id`, `_lastUpdated`, `_count`, `identifier`, `code`, `name`. Tests: DTO↔`Basic` round-trip, each interaction, search→Bundle, `OperationOutcome` on 404/400/422, `CapabilityStatement` matches routes.
  - **Done (2026-07-07):** `src/fhir/{resources,mod,search}.rs` (non-standard `Basic`, `code = {urn:mxi:resource | course}`, profile `mxi-course`; name/level/keywords/`teaches` via `urn:mxi:course:*` extensions; `course_code` + `CourseIdentifier`s → `identifier` tokens with a reversible scheme↔system map) + a mounted controller at `src/api/rest/fhir.rs` (`fhir_routes()` wired in `app.rs`) serving read/create/update/delete/search at `/fhir/Basic{,/{id}}` + `/fhir/metadata`. Writes reuse the native repository, `validate_course`, audit, event stream, and metrics; non-2xx bodies are `OperationOutcome`; search returns a searchset `Bundle`. DB-free tests: scheme round-trip, DTO↔`Basic` round-trip, missing-name rejected, search predicate, routes mounted, `CapabilityStatement` matches routes + labelled non-standard. `cargo test --lib` green (54 passed); `cargo clippy --lib` clean under pedantic. Note: crate has no `src/controllers/` dir (hand-written Axum surface under `src/api/rest/`), so the controller lives there, not `src/controllers/fhir.rs`. Fidelity gaps (no `Basic` home, not emitted): description, about, url, same_as, assesses, competency_required, credits, status, active, provider, credentials, syllabus, instances.
- [x] T-21: **Durable event bus — Phase 2 (transactional outbox)** — adopt the family contract ([`agents/share/event-bus.md`](../../../agents/share/event-bus.md) §3–§7). Copies the completed **event-service** reference, adapting to course's `dyn CourseRepository` + normalized multi-table writes. New `course_outbox` migration (`migrations/2026070800000001_create_course_outbox/` + `migration/src/m20260708_000001_create_course_outbox.rs`, registered) + SeaORM entity (`db::models::course_outbox`). New `src/streaming/envelope.rs`: the canonical versioned `Envelope` (`entity` is `&'static str` with `#[serde(skip_deserializing, default="default_entity")]`; carries `merged_from` for merges), `EventKind` (lowercase `created`/`updated`/`deleted`/`merged` wire tokens — distinct from the legacy PascalCase `CourseEvent` `EventKind`, **not** re-exported at the streaming root to avoid a clash), `EventView` projection, and `EventTransport`/`transport()` reading `COURSE_EVENT_TRANSPORT` once. New `src/db/outbox.rs`: pure `OutboxInsert::from_envelope`/`for_event`/`for_merge` (DB-free), `ConnectionTrait`-generic `insert_on`, and `Model::recent`/`unpublished`/`mark_published` (last two are the Phase-3 relay poll+ack — roadmap). `SeaOrmCourseRepository` gains a `transport` field + `with_transport` builder + `enqueue_outbox<C: ConnectionTrait>`; the outbox row is written **inside** each write's transaction — `create`/`update` reuse their existing tx, `soft_delete` opens one only under the outbox transport (memory keeps the tx-free update). New atomic `CourseRepository::merge(survivor, duplicate_id)`: applies the survivor update + duplicate soft-delete + (under outbox) a `Merged`(+`merged_from`) row for the survivor and a `Deleted` row for the duplicate, all in **one** transaction; the `/api/courses/merge` handler now calls it (replacing the separate `update` + `soft_delete`) while keeping search re-index, `record_merge`, audit, in-memory events, and metrics. `AppState::new` wires `with_transport(streaming::transport())`. **Default `memory`** ⇒ behaviour-neutral until `COURSE_EVENT_TRANSPORT=outbox`; the in-memory `CourseEvent` publish is unchanged (outbox is additive). CourseInstance sub-resource writes/events are **not** wired to the outbox (follow-up). **Done (2026-07-08):** DB-free tests (`OutboxInsert::from_envelope` mapping incl. merged/deleted/non-UUID reject; envelope `for_event`/`for_merge`/`EventView`/transport parse) + DB-gated `#[ignore]` atomicity tests (create→`created` row; merge→`merged`+`merged_from`+`deleted`) that compile under a bare `cargo test`. `cargo test --lib` green (98 passed, 2 ignored); `cargo clippy --lib --tests` clean under pedantic. **Phase 3 (done, see T-22):** the relay worker draining `course_outbox` + `COURSE_EVENT_RETENTION_DAYS` retention sweep. **The real-broker sink is done too (see T-23).** Remaining follow-up: wiring the CourseInstance sub-resource onto the outbox.
- [x] T-22: **Durable event bus — Phase 3 (outbox relay + retention)** — copy-adapts the completed **organization-service** reference (`src/relay.rs` + wiring). New `src/relay.rs`: the `EventSink` trait (the broker seam) + the no-broker `LoggingSink`; `drain_once` (poll `Model::unpublished` → `sink.send(entity, pid, payload)` → `Model::mark_published`, stopping at the first send failure to preserve per-pid order, at-least-once); `purge_published` (delete published rows older than `COURSE_EVENT_RETENTION_DAYS`, using `time::OffsetDateTime` to match the outbox column type); the `COURSE_EVENT_RELAY` / `COURSE_EVENT_RELAY_INTERVAL_SECS` / `COURSE_EVENT_RETENTION_DAYS` config parsers; and `spawn(db)` — the background `tokio` loop (drain each tick, purge every 60 ticks) gated on `transport().is_outbox() && relay_enabled()`, so it is a **no-op** under the default `memory` transport. Wired via `pub mod relay;` in `src/lib.rs` and `crate::relay::spawn(ctx.db.clone())` in `App::after_routes`. **Done (2026-07-08):** 3 DB-free unit tests (logging sink ok; capturing sink records `(entity, key)`; config defaults — relay off, interval 5, retention 7). `cargo test --lib` green (101 passed, 2 ignored); `cargo clippy --lib --tests` clean under pedantic. **The `FluvioSink` follow-up landed as T-23.** Wiring the CourseInstance sub-resource onto the outbox remains.
- [x] T-24: **Row-level integrity — record digests + audit-log MAC (default off)** — `src/compliance/` (`mac.rs`, `record_integrity.rs`, `audit_integrity.rs`), verified via `GET /api/records/verify` and `GET /api/audit/verify` (§12.4z-style control, this crate's first). Each `Course` and `audit_log` row carries SHA-256 + SHA3-256 (unkeyed, structurally diverse) + a keyed HMAC-SHA256 MAC over the assembled record (via the shared `integrity-mac` crate); the MAC is the value an adversary holding only the database cannot forge. No hash chain (unlike person/worker/care-pathway/case) — states the limit rather than implying one. Default off: no `COURSE_INTEGRITY_MAC_KEY[_FILE]` ⇒ no MAC written, rows report `mac_absent`; a soft-deleted course clears its digests and reports `unhashed`. **Landed 2026-07-28** (had no §13 entry, no CHANGELOG entry, and no mention in §9/§12/`agents/restful.md` until this DOC-2 pass). 11 unit tests (`compliance::{mac,record_integrity,audit_integrity}::tests`).
- [x] T-25: **Header-based API versioning (`Accepts-version`)** — adopts the family contract ([`agents/share/api-versioning.md`](../../../agents/share/api-versioning.md)). `src/api/rest/version.rs`: pure `resolve_version` over `SUPPORTED_API_VERSIONS = ["1.0"]` / `CURRENT_API_VERSION = "1.0"` (bare-major alias, case-insensitive) + `require_version_mw`, layered on both router surfaces alongside the auth guard. No header ⇒ current version; an unsupported explicit version ⇒ `406`; the resolved version is echoed back on the response. Only `/api/*` paths are versioned (`/fhir/*` is exempt per the shared contract). **Landed 2026-07-08** alongside T-15/T-20/T-21 (had no §13 entry until this DOC-2 pass, though `agents/restful.md` already documented it). 5 unit tests (`api::rest::version::tests`).
- [x] AU-2: **Key rotation + ABAC policy hot-reload without a restart** — the loco-style half of the family AU-1/AU-2 rollout (case was the reference; the five axum-style services landed the same day as AU-1). The verifier and the ABAC policy became reloadable holders (`ReloadableVerifier` / `ReloadablePolicy`) read per-request by the blanket guard and the bearer extractors, replacing boot-only `OnceLock` snapshots. `spawn_key_refresh` re-fetches `COURSE_PASETO_KEYS_URL` every `COURSE_PASETO_KEYS_REFRESH_SECS` (default 3600; `0` disables); a failed fetch keeps the current key set. `spawn_policy_watcher` polls `COURSE_ABAC_POLICY_FILE`'s mtime every 15s and reloads; a malformed edit falls back to the built-in default. `tests/enforcement.rs` is the activation proof (its own binary, `#[ignore]`d — needs a database). **Landed 2026-08-01** (see `CHANGELOG.md`; had no §13 entry until this DOC-2 pass).
- [x] T-23: **Durable event bus — Phase 3, `FluvioSink` (BUS-3)** — copy-adapts the completed **case-service** reference (`agents/share/event-bus.md` §5/§8; `case/case-service-with-axum/src/relay.rs`, BUS-1). Correction en route: the family capability matrix (`agents/share/overview.md`) had claimed course carries "in-memory events only, no durable outbox" — false since T-21/T-22 landed the real `course_outbox` table + working `EventTransport::Outbox` switch + a relay already wired into `App::after_routes`; course is a legitimate `FluvioSink` target like every other outbox-carrying service. The real-broker `impl EventSink`, behind this crate's own `fluvio` Cargo feature (off by default; `fluvio` 0.50) — a default build's dependency tree and behaviour are unchanged. One producer per topic (`fluvio::Fluvio::connect_with_config` + `topic_producer`, held for the sink's lifetime), partitioned by record `pid` per §7. New config: `COURSE_FLUVIO_ENDPOINT` (the broker's SC address; unset ⇒ `LoggingSink`, unchanged default behaviour) and `COURSE_EVENT_TOPIC` (default `mxi-course-events`). **No silent fallback**: an endpoint configured **without** the `fluvio` feature refuses to start the relay at all (logged at `error`), rather than a `LoggingSink` masquerade that would mark outbox rows `published_at` without ever reaching the broker the operator asked for — the same shape as the family's artifact-store "no fallback on an explicit backend choice" rule (`agents/share/bulk-import-export.md` §12). The initial connection retries indefinitely rather than falling back, for the same reason. `compose.fluvio.yaml` + `Dockerfile.fluvio-cli` provision a local SC+SPU broker (Fluvio's own documented Docker Compose layout, translated to this repo's Podman conventions, `mxi-course-fluvio-*` container names) for opt-in manual runs; **not** wired into any automated CI stage. This crate has no `compliance/soup.tsv` (unlike case), so no SOUP register update. **Done (2026-08-03):** `cargo build`/`clippy --all-targets -D warnings`/`fmt --check` clean under both default features and `--features fluvio` (the real `fluvio` 0.50 API compiling is the actual verification of correct usage); `cargo test --lib` passes the same count under both configs. `tests/fluvio_relay.rs` is a `#![cfg(feature = "fluvio")]`-gated, `#[ignore]`d round-trip (enqueue via `SeaOrmCourseRepository::create` under the outbox transport → `FluvioSink` → `drain_once` → assert `published_at`), verified by compiling under the feature, not by an actual execution (no automated run in this repo stands up a broker) — same posture as case's `fluvio_relay_publishes_an_outbox_row_to_a_real_topic` (BUS-1) and person's `s3_round_trip_against_a_live_endpoint` (BLK-4). Deviation from the case template: course has no loco `request::<App, _, _>` test harness, so the test drives `SeaOrmCourseRepository` directly against a `DB_URL`-configured Postgres, matching this crate's existing `outbox_atomicity_tests` shape rather than case's loco-request pattern. Full DB-gated suite (`scripts/ci-check.sh test-db course/course-service-with-axum`) green with zero regressions. Remaining: BUS-2 (link-graph Fluvio consumer, cross-cutting) and wiring the CourseInstance sub-resource onto the outbox.
- [x] T-26 (2026-08-30, PRO-H12 slice 1 of 7): **OpenTelemetry OTLP export.** New `src/observability.rs` — this crate carried no observability module at all before this change (unlike person/worker/event, PRO-H9, which each had a dead stub to replace). Close port of person-service's `src/observability.rs` (itself ported from link-graph-service's, the family's original reference): the `tracing-opentelemetry` bridge over an OTLP/gRPC `SdkTracerProvider`/`SdkMeterProvider`, export-on-by-default at `OTLP_ENDPOINT` (default `http://localhost:4317`) with `service.name` from `OTLP_SERVICE_NAME` (default `course-service`), both deliberately unprefixed per the shared doc. `App::init_logger`/`on_shutdown` (`src/app.rs`) install/flush it; `observability::trace_mw` is layered as the outermost middleware on **both** of this crate's router-construction surfaces (`App::after_routes` and `api::rest::create_router`) — the same two-surface adaptation person/worker/event needed, confirmed rather than assumed identical. Unlike person/worker/event, **no `tonic` dev-dependency rename was needed**: this crate carries no gRPC stub of its own (`agents/share/overview.md`'s capability matrix), so the in-process OTLP collector tests' `tonic = "0.14"` dev-dependency is a plain, un-renamed dependency — proof the rename PRO-H9 needed is conditional on the gRPC-stub collision, not a fixed step of the port. `tests/otlp_export.rs` + `tests/otlp_middleware.rs` + `tests/otlp_collector/` (ported from person-service) prove real export against a real in-process gRPC listener in a normal `cargo test` run — a `tracing` span and a metric both reach the collector's decoded protobuf, and a served request's `traceparent` header matches its exported span's trace id. Verified independently: `cargo fmt --check` clean, `cargo clippy --all-targets -- -D warnings` clean, `cargo deny check` clean, MSRV check (`cargo +1.96 check --all-targets`) clean, `cargo test --lib` 132/132 (was 124, +8 new `observability::tests`), `cargo test --test otlp_export --test otlp_middleware` 4/4. `agents/share/{overview.md,observability.md,rust-tracing-opentelemetry-stack.md}` updated to reflect course as the fourth crate carrying a real exporter (PRO-H12's remaining scope: place, thing, organization, care-pathway, case, portfolio).
- [x] T-27: Persist the review queue to `course_match_scores` + add
  list/decision endpoints. `POST /api/courses/deduplicate` classifies
  pairs into the review band and returns `ReviewQueueItem`s in the
  response (`src/models/review_queue.rs`,
  `src/api/rest/handlers.rs`), but never writes them anywhere — the
  `course_match_scores` SeaORM table exists precisely to hold these
  rows (`src/db/models.rs`, doc comment: "backs `ReviewQueueItem`";
  `spec/10-persistence.md` lists it as "historical match scores /
  review queue") and is referenced nowhere outside its own definition.
  *(verified: `grep -rn "course_match_scores" src/` matches only
  `src/db/models.rs`; no INSERT/SELECT anywhere.)* Add
  `CourseRepository::{upsert_review_item, list_review_items,
  decide_review_item}`, wire `POST /api/courses/deduplicate` to
  persist candidates it finds, and add `GET /api/courses/review-queue`
  + `POST /api/courses/review-queue/{id}/decision` mirroring the
  family pattern (`agents/share/match-search-merge.md`:
  `pending`/`confirmed`/`rejected`/`automerged`, first-writer-wins).
  - **Acceptance:** a batch dedup run's candidates survive a process
    restart (queryable via `GET /api/courses/review-queue`); a
    `pending` item can be confirmed or rejected exactly once; a
    re-scan upserts (refreshes score, keeps a decided row's decision)
    per the shared UNIQUE-upsert convention.
  - **Resolved (2026-09-06).** `CourseRepository` gained
    `upsert_review_items` / `list_review_items` / `decide_review_item`
    (`src/db/mod.rs`), backed by a **typed** SeaORM `ActiveModel` +
    `on_conflict(...).exec_with_returning(...)` upsert and a guarded
    `update_many().col_expr(...).filter(status = 'Pending')` decision —
    deliberately not case-service's raw-SQL `review_queue.rs` pattern,
    since `course_match_scores` is already a full `DeriveEntityModel`
    entity (see `agents/share/observability.md`-style per-crate
    verification: check the actual code, not another crate's template).
    `run_batch_dedup` (`src/api/rest/handlers.rs`) now collects
    `NewReviewItem`s during the scan and upserts them in one batch after
    paging completes, replacing the old in-memory-only
    `response.review_items.push(...)`. `GET /api/courses/review-queue`
    (optional `?status=&limit=`) and
    `POST /api/courses/review-queue/{id}/decision` (body
    `{ "status": "Confirmed" | "Rejected", "reviewed_by": Option<String> }`)
    are wired on both router surfaces + `ApiDoc`.
    **Two deliberate deviations from the family pattern this task cited**,
    both load-bearing and verified against this crate's own code rather
    than assumed from case/organization's shape: (1) pair order is
    normalized in **application code** (`models::review_queue::
    canonical_pair`, shared with the batch scan's own `seen_pairs` set)
    against the migration's existing plain `UNIQUE (course_id,
    candidate_id)` constraint, rather than a schema change to a
    normalized-pair constraint — the migration was not touched; (2) the
    stored/wire status tokens stay this crate's pre-existing **PascalCase**
    (`"Pending"`/`"Confirmed"`/`"Rejected"`/`"AutoMerged"`, `ReviewStatus`'s
    existing serde form with no `rename_all`) rather than switching to the
    family's lowercase tokens, because the migration's own column default
    is `DEFAULT 'Pending'` — switching casing would have broken that
    default and the OpenAPI schema this crate already publishes. There is
    no `provenance` column (course has no bulk-import pipeline routing
    keyless duplicates here, unlike case/organization) and no
    `MaybeAuthUser` extractor (unlike case), so `reviewed_by` is
    client-supplied on the decision request body, mirroring this crate's
    existing `MergeRequest::merged_by` convention rather than derived
    from a bearer token. 3 new unit tests (`models::review_queue::tests`:
    `is_decision` gating, the PascalCase wire-token pin, and
    `reviewed_by` defaulting) plus a new DB-gated integration test
    (`tests/api_integration_test.rs`:
    `review_queue_persists_across_a_rescan_and_decides_once` — seeds two
    near-duplicate courses directly through the repository + search index
    to route around the create endpoint's own real-time duplicate check,
    runs a batch scan, confirms the item, pins first-writer-wins via a
    second decision attempt (`422`) and an unknown id (`404`), then
    re-scans and confirms the `Confirmed` status survives the upsert).
    `cargo test --lib` 135/135 (was 132); `cargo clippy --all-targets --
    -D warnings` clean; `cargo fmt --check` clean; `cargo doc --no-deps`
    adds no new warnings; the full DB-gated suite
    (`scripts/ci-check.sh test-db course/course-service-with-axum`)
    green including the new integration test. The `migration/` sub-crate
    is untouched (no schema change), so its own separate CI checks were
    unaffected — verified independently rather than assumed.
- [ ] T-28: Wire the `syllabus_sections` sub-resource to persistence +
  CRUD endpoints. The domain field is validated on every create/update
  (`src/validation/mod.rs:153`, `cap_array`) and the DB schema is
  fully built (`syllabus_sections` + `course_syllabus_text_values`
  tables, FK relations in `src/db/models.rs`), but `hydrate_course`
  hard-codes `syllabus_sections: vec![]` on every read
  (`src/db/mod.rs:707,766`) and no repository method or route ever
  writes a row — a client's submitted syllabus is silently accepted by
  validation and then dropped. *(verified: `grep -n "syllabus"
  src/api/rest/mod.rs` has zero route matches; `grep -rn
  "syllabus_sections" src/db/mod.rs` shows only the hydrate-empty
  comment.)* Add `CourseRepository::{list,get,create,update,soft_delete}_syllabus_section`
  (mirroring T-8's instance pattern, including the self-referential
  `parent_id` tree) and mount
  `/api/courses/{id}/syllabus-sections{,/{section_id}}`.
  - **Acceptance:** a created syllabus section round-trips through
    `GET /api/courses/{id}` (`syllabus_sections` non-empty) and
    through its own sub-resource endpoints; a nested (child) section
    persists its `parent_id`; existing validation caps
    (`MAX_ARRAY_LEN`) still apply pre-persist.
- [x] T-29: Fix stale implementation-status and changelog drift. *(resolved 2026-09-06.)*
  `spec/14-implementation-status.md`'s "OpenTelemetry export" row
  still reads `– OTLP_* config parses but is unused; no exporter`,
  which was true before T-26 (2026-08-30) but is false now —
  `src/observability.rs` is a real exporter with `trace_mw` layered on
  both router surfaces. *(verified: `src/observability.rs` exists with
  the tracing-opentelemetry bridge; T-26 above is marked `[x]`.)*
  Separately, `CHANGELOG.md`'s `[Unreleased]` section still carries a
  `### Added — declared MSRV (Rust 1.95)` entry citing
  `spec/rust-msrv-n-minus-3/index.md`, a doc that no longer exists —
  the repo's MSRV policy moved to N-2 and this crate's own
  `Cargo.toml` already declares `rust-version = "1.96"` matching
  `ci/msrv.txt`. *(verified: `find spec -iname "*msrv*"` → only
  `spec/rust-msrv-n-minus-2`; `grep -n rust-version Cargo.toml` →
  `1.96`.)*
  - **Acceptance:** `spec/14-implementation-status.md`'s OpenTelemetry
    row says ✅ with a T-26 pointer; the CHANGELOG's stale MSRV-1.95
    entry is corrected or folded into a dated MSRV-1.96 entry so
    `[Unreleased]` no longer contradicts `Cargo.toml`.
  - **Resolved.** `spec/14-implementation-status.md`'s OpenTelemetry
    row now reads `✅ real OTLP/gRPC traces + metrics via
    src/observability.rs (T-26)`. `CHANGELOG.md`'s `### Added —
    declared MSRV` entry now cites 1.96/`ci/msrv.txt` (no more
    `spec/rust-msrv-n-minus-3` dangling reference), with a note
    explaining the correction rather than silently rewriting history.
    Along the way, found and fixed the same underlying drift in
    `spec/02-scope.md` §2 (still said "**Not** OpenTelemetry export")
    and §2.2 (still listed OTLP as out-of-scope, contradicting T-26,
    which the task's own acceptance criterion didn't name but is the
    identical stale claim) — added a new §2.1d documenting the real
    exporter, mirroring §2.1b's FHIR-reversal note style. Doc-only; no
    code or behaviour change.
- [x] T-30: *(resolved 2026-09-06.)* Add `TODO`-marked fidelity-gap
  comments in `src/fhir/mod.rs` per the family FHIR contract.
  `agents/share/fhir.md` §2 requires "every drop of fidelity is a
  documented, `TODO`-marked gap, never silent," but the gaps in
  `to_fhir_basic` (listed in T-20 above) were recorded only as prose in
  a doc comment (`src/fhir/mod.rs:118-120`).
  - **Resolved.** Converted the documented gap list into `//
    TODO(fhir):` markers at the end of both `to_fhir_basic` (before
    the `basic` return) and `from_fhir_basic` (before `Ok(course)`),
    one line per field, so a future extension pass or a repo-wide
    `TODO` sweep finds them mechanically. **Corrected in passing:**
    the original task text said "twelve listed fidelity gaps", but the
    doc comment's own comma-separated list is thirteen distinct
    fields/gaps (`description`, `about`, `url`, `same_as`, `assesses`,
    `competency_required`, `number_of_credits`, `status`, `active`,
    `provider_id`, `credentials`, syllabus sections, and the
    `instances` sub-resource) — a miscount in the original prose, not
    a change in scope. All thirteen got a `TODO` marker in both
    functions (26 total).
  - **Acceptance met:** `cargo check --all-targets`, `cargo clippy
    --all-targets -- -D warnings`, and `cargo fmt --check` all clean;
    `cargo test --lib` 132/132, unchanged pass count — no behavioural
    change, doc comments only.

- [x] **KC-1: optional Keycloak bearer acceptance; PASETO as a feature
      (2026-09-29).** `paseto` (default) and `keycloak` (off) cargo
      features; `COURSE_KEYCLOAK_*` configuration; `request_claims` /
      `enforce_request` used by the middleware and extractors;
      `tests/keycloak_guard.rs`. Verifier side: `authentication-verifier`
      KC-1; reference: organization-service.

- [x] **T-31 (M) — SeaORM → sqlx.** *(Done 2026-11-07;
  spec/tech-stack §5, following place, thing and event.)* Replaced
  SeaORM with direct sqlx so a reviewer can read every statement the
  service runs (§10). All SQL is in `src/db/` as 49 `query!` /
  `query_as!` / `query_scalar!` literals, compile-checked against the
  committed `.sqlx/`; no `QueryBuilder`, `raw_sql` or `AssertSqlSafe`,
  so no `ci/sql-allowlist.txt` entry. `SeaOrmCourseRepository` became
  `PgCourseRepository` over a `sqlx::PgPool`; the fifteen SeaORM entity
  modules in `src/db/models.rs` became seven plain row structs, and the
  persistence boundary maps timestamps to `chrono` directly instead of
  through the `time` crate. Two handler queries (`GET /api/records/verify`,
  `GET /api/audit/verify`) and the relay's retention delete moved into
  `src/db/`. The `migration/` crate is gone: its seven migrations are
  the same SQL in sqlx's flat `.up.sql` / `.down.sql` layout (the
  seventh's SQL had been duplicated inline in Rust; its existing
  `.sql` file is the one kept), run by `sqlx::migrate!` through
  `axa::sqlx` (`db migrate | down | reset | status`, boot
  auto-migrate). Proved: a `pg_dump --schema-only` of a database
  migrated by the old code and one migrated by the new code is
  identical once the bookkeeping tables are excluded. Compliance
  behaviour unchanged and its tests not edited to pass: the only test
  edits replace SeaORM connections, the `ActiveModel` assertion and
  outbox-row lookups with `sqlx::PgPool`, the `CourseRow` and
  `db::outbox::rows_for`, keeping every assertion. One test changed
  shape: the relay poll's `FOR UPDATE SKIP LOCKED` pin read the SQL
  SeaORM generated, which a `query!` literal does not expose, so it
  became a DB-gated test proving a second relay skips rows the first
  holds. Unit tests 152 → 151, DB-gated suite 16 → 17, all passing.
  Dependencies 377 → 342 unique normal crates. The crate-local
  `quality.yml` loses its `migration` clippy job, and `test.yml` builds
  with `SQLX_OFFLINE=true`.
- [x] **T-32 (S) — record digests cover the record as stored
  (repo `tasks.md` INT-V1).** *(Done 2026-11-07.)* A fresh course
  failed `GET /api/records/verify`: its digests were computed from the
  caller's course before it was stored, and Postgres truncates the
  caller's nanosecond timestamps to microseconds, so the value read
  back was never the value hashed. `course_row` no longer computes
  digests; `create` and `apply_course_update` (so `update` and `merge`'s
  survivor) call `stamp_digests`, which reads the assembled course back
  on the write's transaction through `read_course` (the read `get_by_id`
  and verification use), digests it, and writes the three columns with
  one `UPDATE`. No `updated_at` trigger exists on `courses`, and the
  stamp changes no digested column. `load_links` gained
  `ORDER BY created_at, id`, since the digest covers link order. The
  pre-image format (`c-r1`) is unchanged, and `CourseInstance` rows
  carry no digests. Records written before the fix keep their wrong
  digests and are still reported as mismatched. DB test
  `a_written_record_verifies` (create with identifiers, links and
  keywords, update, then a raw-SQL edit that must be flagged) failed
  before the fix and passes after.
- [x] **LG-A1 (S) — audit verify examines the newest rows.** *(Done
  2026-11-08; repo `tasks.md` LG-A1, found in link-graph, fixed here in
  course-service.)* `GET /api/audit/verify` was meant to check the newest
  `limit` audit rows but `AuditLogRepository::rows_for_verification`
  ordered by `id DESC`, a random UUID, so it checked an arbitrary sample
  and a tampered recent row could go unexamined. It now orders by
  `created_at DESC, id DESC` (`id` breaks same-microsecond ties). The audit
  pre-image and digests are unchanged. `tests/audit_verify.rs` records
  12 rows, gives the newest the nil UUID so `id DESC` sorts it last
  (`id` is outside the pre-image), tampers with it in SQL, and asserts
  `?limit=3` reports it; it failed before the fix (`verified: true`,
  `mismatched: []`).
- [x] **T-33 (M) — carry match evidence through the service.**
  *(Done 2026-11-09; [`match-evidence.md`](../../../agents/share/match-evidence.md)
  §10 step 4.)* `matching::MatchResult` carries the matcher's evidence
  through `from_matcher_result` as `MatchEvidence` (an `OpenAPI`-schema'd
  mirror whose JSON is the matcher's own); `ScoredCandidate` (`409`,
  match, check-duplicates) and `ReviewQueueItem` return it. The batch
  scan's auto-merge is now `dedup_disposition`: score at or above
  `auto_merge_threshold` **and** `proven`, otherwise `Pending`. Merged
  pairs are stored as `AutoMerged` with their evidence and returned in
  `auto_merged_items`. Migration `2026110900000001_add_review_evidence`
  adds `course_match_scores.evidence`. Value frequencies over the
  course name come from `matching::frequencies` (`CourseFrequencies`,
  `FrequencyCache`; §6.1). Tests: DB-free disposition, frequency and
  old-JSON tests; DB tests for a name-only pair kept `Pending` as
  `consistent`, a shared-DOI pair auto-merged as `proven`, a
  conflicting-DOI pair kept `Pending` as `contradicted`, and evidence
  on `check-duplicates` and the `409`.
