# Changelog

All notable changes to this crate are documented here.

Format: [Keep a Changelog](https://keepachangelog.com/en/1.0.0/);
versioning: [SemVer](https://semver.org/spec/v2.0.0.html). See also:
[`index.md`](./index.md), [`spec.md`](./spec/index.md), [`README.md`](./README.md).

## [Unreleased]

### Fixed — the batch scan could merge a pair that was no longer proven

- An automatic merge scores the pair again from the two events it has locked.
  If an edit since the scan read them means the pair may no longer be merged
  automatically, nothing is merged, the row stays `pending` and it counts in
  `auto_merge_failed`.

### Fixed — a merge could overwrite a concurrent edit

- A merge reads both events after it has locked them, so an edit committed while
  it waited is kept. The response shows the survivor as
  stored.
- A `DELETE` on `/api/events` or `/fhir/Appointment`, or over gRPC, that waited on another
  delete, or a merge, of the same event is a `404` and leaves the first deletion time.

### Fixed — an update racing a delete restored the record

- A `PUT` on `/api/events` or `/fhir/Appointment` that ran while the event was being
  deleted or merged away brought it back. It is now a `404`.

### Fixed — a missing search index directory

- The service creates `SEARCH_INDEX_PATH` at boot. It failed to start when the
  directory did not exist, as on a fresh checkout.

### Changed — `axa` 0.25.0

- Upgraded to `axa` 0.25.0 and `axa-test` 0.16.0. TLS, database connections
  included, runs on `aws-lc-rs`.

### Changed — `axa` 0.20 to 0.24 (AXA-24)

- Also `axa-test` 0.11 to 0.15. No source change was needed.
- Production now refuses to boot with a setting `axa` renamed
  (`DATABASE_URL`, `LOCO_ENV`, `BODY_LIMIT_BYTES`,
  `HEADER_READ_TIMEOUT_SECONDS`, `HTTP_CSP`); before, it was ignored.

### Changed (breaking) — a remote Fluvio broker needs TLS (BUS-4)

- Fluvio connections can now use mutual TLS: `EVENT_FLUVIO_TLS_DOMAIN`,
  `_TLS_CA_FILE`, `_TLS_CERT_FILE` and `_TLS_KEY_FILE`. A broker that is not
  on loopback and has none is refused, and the relay does not start,
  unless `EVENT_FLUVIO_ALLOW_INSECURE=true`. Before this, events always
  crossed the network in clear.

### Changed — search and the review queue page by signed cursor (CUR-1)

- **Breaking:** `GET /api/events/search` no longer takes or returns
  `offset`. Follow `Link: rel="next"`. `limit` goes up to 500 (it was
  clamped to 100), and above that or zero is a `422`.
- `GET /api/events/review-queue` now pages past its first 500 rows.

### Changed — a proven pair is flagged whatever its score (AUD-M18)

- A candidate whose evidence is `proven`, such as one sharing a unique
  identifier, now appears in `check-duplicates`, refuses a create with
  `409` and is queued `pending` by `deduplicate`, even when its score is
  low. It is never merged on that account.

### Fixed — record metrics never moved (AUD-M28)

- The `event` created, updated, deleted and matched counters, the match-score
  histogram and the search-duration histogram were exported and never
  updated.

### Fixed — requests were not counted (AUD-M27)

- `http_requests_total` was declared and never incremented. So was `http_request_duration_seconds`. Both now update on every answer.

### Fixed — a write during an index rebuild failed as busy (AUD-M13)

- A rebuild holds the directory's write lock until it is committed or
  dropped, so another engine in the process waits for it.

### Added — batch deduplicate reaches the whole registry (AUD-M22)

- `deduplicate` takes `limit` and `after` and answers `next_after`, so
  successive calls take every active record as a probe; probes are also
  compared with their blocked candidates.

### Fixed — request-path index writes run off the runtime (AUD-M21)

- A handler's search index write waited for the writer lock and committed on
  a runtime thread. It now runs on the blocking pool, and the response still
  waits for it.

### Added — `deduplicate` says what it covered (AUD-M19)

- The response has `all_records_scanned` and `all_pairs_compared`. A scan
  reads only part of a large registry, and nothing said so before. The
  coverage itself is unchanged.

### Fixed — search catch-up blocked the async runtime

- Catch-up wrote the index on an async worker thread. A slow write could hold
  up other tasks, the one returning a database connection included, until
  requests timed out waiting for one. The write now runs off the runtime.
- Two search engines on one index directory in one process now share a write
  lock, instead of the second failing with `LockBusy`.

### Added — search catch-up (AUD-G9)

- Each replica now catches its search index up with writes made elsewhere or
  missed here. New migration, four `event_search_*` metrics,
  `SEARCH_SYNC_INTERVAL_MS` and `SEARCH_SYNC_BATCH_SIZE`. The first start
  after upgrading reads every event once.

### Fixed — stale names in search (AUD-G9)

- An update or merge added a second search document and kept the old one, so
  an event was still found by a replaced name. Indexing now replaces the
  document. Run `task search_reindex` once to clear old copies.

### Fixed — default event topic (AUD-G13)

- The default topic is now `mxi-event-events`; Fluvio refuses the dots used
  before, so the real-broker relay could not publish with the default.

### Fixed — duplicates missed by name-only candidate selection

- An event with a stored one's identifier was compared only when name and day
  also matched. It is now compared regardless; the matcher's score still
  decides whether it is flagged (AUD-M17).
- Migration `2026120500000003` indexes identifier values.

### Fixed — duplicates missed among namesakes

- When more events matched a name than the name search returns, a duplicate
  could be left out and not flagged. Every event with exactly that name is now
  compared too, up to 1,000 (AUD-M15). A match response still holds at most 100. New index migration
  `2026120500000002`.

### Added — `task search_reindex`

- `event-service task search_reindex` rebuilds the search index from the
  database in one commit. Stop the service first (AUD-M11).

### Fixed — concurrent writes left records out of the search index

- A write arriving while another was indexing failed with `LockBusy`: the
  record was saved but not indexed, so search and duplicate detection could
  not see it. Index writes now take turns (AUD-M10).
- To recover records already missed, run `task search_reindex` (below).

### Added — outbox metrics

- `/metrics.prom` now reports the event outbox backlog, the age of the next
  row to send, whether that read worked, and failed sends
  (`event_outbox_*`, AUD-M6).

### Added — a newest-first event listing

- `GET /api/events`, latest `start_date` first, optionally filtered by one
  `keyword`, paged by signed cursor. Search is ranked by relevance and could
  not give a caller the newest events.

### Changed — **breaking**

- Production now refuses to start without `CURSOR_KEY` (at least 32 bytes,
  the same on every replica).
- Search refuses an `offset` above 10,000 (`422`); it was unbounded.

### Fixed — soft-deleted records were never verified

- `/api/records/verify` skipped every soft-deleted event, so an edit to one,
  or a deletion made directly in the database, went unreported. Delete and
  merge now re-stamp the digests, and verification reads deleted rows.
- **Expect new mismatches:** a event deleted before this change keeps digests
  taken before its deletion, and is now reported as mismatched. That report
  does not show tampering, and does not rule it out.

### Added — search says whether more hits follow

- `GET /api/events/search` returns `has_more`. A page can be short because
  filters or deleted rows removed hits, so its length never said this.

### Changed — outbound TLS prefers post-quantum key exchange

- TLS now uses `rustls` on `aws-lc-rs` with `prefer-post-quantum`, so the
  hybrid `X25519MLKEM768` is offered first; a peer without it still gets a
  classical group. PostgreSQL connections are **not** covered:
  `sqlx` still takes `ring`. See
  [post-quantum cryptography](../../spec/post-quantum-cryptography/main-x-service.md). Test: `tests/post_quantum_tls.rs`.

### Fixed — a multi-byte postal code no longer panics the address scorer (SEC-M11)

- `matching::algorithms::location_matching::match_address` compared
  postal-code prefixes by byte, so a multi-byte character at the fifth or
  third byte panicked. It now compares by character. Not reachable from a
  request: no request path scores with this module since T-16.

### Added — unit tests for search locations and date ranges

- Every location kind is indexed (a place's name and city, a bare
  address's city, a virtual venue's name, free text) and found by field,
  since free-text search covers names, not locations, by design; a deleted
  event is no longer found; the date range is inclusive at both ends with
  either end open, and a malformed bound is an error (the module was 81%
  covered).

### Added — unit tests for the matcher adapter

- Every event type and status maps to the matcher's; identifier schemes
  come from the system URI and otherwise travel as `Other` carrying type
  and system; a postal address maps with `state` as `county`, a place's
  address and a text venue come across, and an empty location maps to
  nothing (the adapter was 79% covered).

### Added — unit tests for the validators

- Addresses need a city, postal code or country, bare or on a place, and
  are capped; virtual locations need an http(s) URL; offers check
  currency, price, ISO 4217 shape and a forward validity window;
  identifiers and every party role need their fields; contact points by
  system; phone normalisation. Found, and left open in spec §13, that a
  national trunk `0` survives normalisation.

### Added — unit tests for the standalone matching algorithms

- Every location variant pairing, postal-code prefixes, geo proximity,
  parties, identifiers, references and end dates (the module was 69%
  covered).

### Fixed — an update does not bring a deleted record back (SEC-B13)

- `PUT /api/events/{id}` on a soft-deleted record answered `200` and the
  record was served again, its deletion undone with no audit row or event. Updating an unknown id was a `500`.
  It is now `404`, and the deletion columns come from the stored row.

### Added — HTTP tests for search, match, update, merge and audit

- `tests/handlers_http.rs`: search finds and match scores a created event;
  an update is stored; masked view, per-event, recent and per-user audit,
  both integrity verifiers and batch deduplication answer; a merge retires
  the duplicate and refuses a self-merge or an unknown side; every
  single-event endpoint is `404` for an unknown id. Writing it found
  SEC-B13.

### Fixed — a repeat delete is `404` and keeps the deletion time (SEC-B12)

- `DELETE /api/events/{id}` on an already-deleted record answered `204`,
  re-stamped `deleted_at`, losing when it was really deleted, and emitted a
  second `deleted` event. An id that never existed did the same, and published a `Deleted` event for it. It is now `404`, and the stored deletion
  time is left alone. `tests/delete_twice.rs`.

### Added — FHIR Appointment and relay drain tests

- `tests/fhir_crud.rs` (the FHIR controller was 30% covered with the DB
  suite): the `CapabilityStatement`; an `Appointment` create → read →
  `_id` search → update → delete → `404`; a non-JSON body on create and
  update and an Appointment with no description are client-error
  `OperationOutcome`s; a 5000-character description is `422` on create
  and refused on update (the native validation applies); an unknown id is
  `404` on read, update and delete.
- `tests/relay_drain.rs`: a failing sink publishes nothing, a working one
  stamps `published_at` without resending, and the retention purge removes
  published rows; no broker needed.

### Changed — timestamp conversions are total (SEC-M10)

- `db/convert.rs` converted between `chrono` and `time` through an `i64`
  of nanoseconds, which ends in 2262, and panicked past it. It now goes
  through seconds and the sub-second part, covering every year `time`
  holds, with a fallible `try_ts_to_offset` for caller input. No caller
  input reaches it here today; worker and person panicked on a far-future
  `since` through the same code.

### Added — persisted review queue (T-15)

- The batch `POST /api/events/deduplicate` stores every pair it finds in
  a new `review_queue` table (migration
  `2026111000000001_create_review_queue`) and returns the stored rows,
  whose ids are stable across scans. A re-scan never changes a stored
  pair's status, so a person's decision stands.
- `GET /api/events/review-queue[?status=&limit=]` lists the queue newest
  first (default 100, at most 500; `0` or more than 500 is a `422`), and
  `POST /api/events/review-queue/{id}/decision` confirms or rejects a
  `pending` item, first writer wins.
- A proven pair is now really merged, where `automerged` used to be a
  label: through the same path as `POST /api/events/merge`, into the
  older event. A merge that fails leaves the pair `pending` and is
  counted in the new `auto_merge_failed` response field.

### Changed — axa 0.11

- `axa` 0.10 → 0.11 and `axa-test` 0.1 → 0.2. **Deploy settings change before
  the new binary goes out**: the database is `DB_URL`, not `DATABASE_URL`
  (production refuses to boot without it), and the test suites read `DB_URL`
  too. `HTTP_CSP`, `BODY_LIMIT_BYTES` and `HEADER_READ_TIMEOUT_SECONDS` are now
  `HTTP_CONTENT_SECURITY_POLICY`, `HTTP_REQUEST_BODY_LIMIT_BYTE_COUNT` and
  `HTTP_REQUEST_HEADER_READ_TIMEOUT_SECONDS`, and `LOCO_ENV` is not read.
- The health routes are `/_health/live`, `/_health/ready` and
  `/_health/startup`; `/_ping`, `/_health` and `/_readiness` answer `404`. The
  auth guard's public allow-list moved with them, and now also leaves
  readiness and startup public, so a probe needs no token.
- A database that cannot serve answers `503` with `Retry-After: 5`, not `500`.
  Responses carry `cross-origin-opener-policy`, `cross-origin-resource-policy`
  and `permissions-policy`, and a response that sets a cookie is `no-store`.

### Changed — axa 0.10

- `axa` 0.9 → 0.10. Its `testing` feature is gone: the test helpers come from
  the new `axa-test` 0.1 dev-dependency, imported as `axa_test::prelude` or
  `axa_test::TestServer`. Test code only; nothing at run time changes.

### Changed

- Matching defers to the `event-matcher` crate: score, `is_match`,
  quality and breakdown are the matcher's, so a component neither event
  holds is skipped instead of scored `0`. Two identical events with no
  shared identifier now score `1.0` and a second create is a `409`;
  before, they scored `0.75` and got through (T-16). The service's own
  scorers (`ProbabilisticScorer`, `DeterministicScorer`,
  `DeterministicMatcher`, `MatchQuality`) are removed.
- `score_breakdown` takes the matcher's components, each `null` when not
  compared (`performers_score`, `event_ids_score`, `category_score`, …);
  `performer_score`, `attendee_score` and `identifier_score` are gone.
  Quality labels follow the matcher's bands: `certain` ≥ 0.90,
  `probable` ≥ 0.75.
- Identifiers of the service's own types are matched per system: two
  systems' references no longer count as one scheme.

### Added

- Match evidence (`agents/share/match-evidence.md`) on every match
  result — the `409` body, `check-duplicates`, `match` and batch
  `deduplicate` items — and in the OpenAPI schema (T-23).
- A batch item is `automerged` only when its score clears
  `auto_merge_threshold` and its evidence is `proven`; `consistent` and
  `contradicted` pairs stay `pending` (T-23). The review queue is still
  not persisted (T-15), so evidence is in the response only.
- Value frequencies for the name's evidence weight, counted from active
  records (none below 1 000), cached for ten minutes and rebuilt in the
  background (T-23).

### Fixed

- Events can carry booking, confirmation, ticket, encounter, transaction
  and external identifiers. The repository wrote the identifier type in a
  spelling the database's CHECK constraint refuses, so saving any of
  them failed (T-19).
- The duplicate check on create works. It searched for an event's whole
  name as one word, so no name of two words or more found a candidate,
  and it could not see an event indexed a moment before (T-20, T-21).
- `POST /api/events/deduplicate` honours a `threshold` below `0.85`
  (T-22).

- Two concurrent merges can no longer both apply. `merge` locks both
  records and checks they are still active before writing; the loser
  answers `409` `merge_conflict` and changes nothing (repo `tasks.md`
  SEC-B5b).
- `POST /api/events/merge` refuses to merge a record into itself, with
  `422`. It used to apply the survivor and then soft-delete the same
  record, so the request deleted it and answered `500` (repo `tasks.md`
  SEC-B5b).
- Masking no longer panics on a value with a multi-byte character.
  `mask_value`, which masks identifier values and party e-mails, cut the string at a byte offset, so a value such as `"€€€€€€"`
  made the masked view, and any masked list or search holding that
  record, answer `500`. It now counts characters (repo `tasks.md`
  SEC-M9).
- The outbox relay's ack stamps `published_at` from this process's clock,
  the clock `purge_published` builds its retention cutoff on. It took
  Postgres `CURRENT_TIMESTAMP`, so drift between the two clocks purged
  delivered rows early or kept them late by the drift.

- **A record now verifies the moment it is written** (repo `tasks.md`
  EVT-V1). `GET /api/records/verify` reported every new event as
  mismatched: the digests covered the event the caller sent, but the
  stored row takes the server's timestamps, and the `updated_at` trigger
  rewrites that column on any `UPDATE`. The write path now reads the
  assembled record back inside its transaction, takes `updated_at` from
  the transaction's `CURRENT_TIMESTAMP` the trigger will write, stamps all
  three digests over that, and refuses the write if the trigger wrote
  anything else. A DB test checks a fresh record and an updated one
  verify, and a row edited in SQL is still flagged. Records written
  before this fix keep their wrong digests and are still reported.
- **REST writes honour `EVENT_EVENT_TRANSPORT`** (EVT-T1). `AppState`
  built the repository without it, so REST stayed on the memory transport
  and never wrote the outbox. A DB test runs a REST create under
  `outbox` and finds its row.
- **`cargo doc -D warnings` is clean** (EVT-D1). Outer `///` comments on
  `pub mod` lines were merged with each module's own `//!` docs, so their
  links resolved in the parent's scope; those outer comments are gone,
  links to private items are plain code, and the explicit targets that
  worked around it are removed.
- **`GET /api/audit/verify` checks the newest rows** (spec §13 LG-A1,
  repo `tasks.md` LG-A1). It ordered by `id`, a random UUID, so "the
  newest N" was an arbitrary N and a tampered recent row could be
  missed. It now orders by `timestamp DESC, id DESC`. Digests are
  unchanged. A new DB test, `tests/audit_verify.rs`, failed before the
  fix and passes after.

### Changed — SeaORM replaced by sqlx

- **Persistence is sqlx with no ORM** (spec §10, §13 T-17;
  `spec/tech-stack/index.md` §5, after place's pilot and thing). All SQL
  is in `src/db/`, as 38 `query!` / `query_as!` / `query_scalar!`
  literals checked at compile time against the committed `.sqlx/`;
  there is no dynamic SQL. `SeaOrmEventRepository` is now
  `PgEventRepository`, over a `sqlx::PgPool`; `src/db/models.rs` holds
  plain row structs instead of SeaORM entities. The SQL of the two
  integrity-verification handlers and of the relay's retention purge
  moved into `src/db/`. The outbox's `Model::recent` / `unpublished` /
  `mark_published` are free functions in `db::outbox`, which also gains
  `purge_published` and `rows_for`. The unused `src/db/schema.rs` and
  `diesel.toml` are removed. The gRPC server is unchanged.
- **The `migration/` crate is removed.** The same eleven migrations are
  sqlx's flat `migrations/<version>_<name>.up.sql` / `.down.sql`, the
  version prefixes and names kept, embedded by `sqlx::migrate!` and
  recorded in `_sqlx_migrations` instead of `seaql_migrations`.
  `drop_dead_organizations`, whose SQL was inline in its Rust wrapper,
  is now `2026090600000001_drop_dead_organizations.{up,down}.sql`.
  `db migrate | down | reset | status` and the boot auto-migrate run
  through `axa::sqlx`. The resulting schema is identical (`pg_dump
  --schema-only` diff). An existing database migrated by the old code
  has no `_sqlx_migrations`, so sqlx would try to re-create its tables;
  there is no deployed data, so recreate it. The crate-local
  `quality.yml` loses its `migration` clippy job, and `test.yml`
  migrates with `event-service db migrate` instead of `sea-orm-cli`.
- `axa` takes its `sqlx` feature instead of `sea-orm`; `sea-orm` and
  `sea-orm-migration` are gone from the tree (387 → 352 unique normal
  dependencies). `time` now names its `serde` feature itself, which
  SeaORM used to enable.
- The audit endpoints' JSON is unchanged: `timestamp` is still the
  `time` crate's serialization of the instant, as when the row was a
  SeaORM model.
- A database error's message is now sqlx's text rather than SeaORM's
  (still `Error::Database`, still `500`). An update or soft delete that
  finds no row is still an error with SeaORM's message, "None of the
  records are updated". `db status` prints one line per migration to
  stdout.
- `[profile.release.build-override] strip = false`: with `strip = true`
  reaching proc macros, macOS refuses to load the stripped `sqlx-macros`
  dylib and a release build fails. The shipped binary is still stripped.

### Added

- Request limits per client through `axa::ratelimit`, in
  `src/client_limits.rs`, both off unless set: `RATE_LIMIT_PER_MINUTE`
  counts a client's requests, and `LOCKOUT_AFTER_FAILURES` the `401`s it
  earns in fifteen minutes. A client past either gets a `429` problem with
  `Retry-After`. Behind a proxy, `TRUSTED_PROXIES` must list it. A bad
  value stops the service at boot.

### Changed

- Handlers take `Json`, `Path` and `Query` from `axa::extract` instead of
  axum. A request they cannot read is answered with a problem whose
  `detail` says what was wrong, without quoting what was sent, where
  axum's rejection reached the caller as a bare status. Statuses are
  unchanged. FHIR handlers keep axum's.

### Changed

- API version negotiation comes from `axa::versioning` (axa's `versioning`
  feature). The crate's own version module is gone; it behaved the same,
  serving only `1.0` on `/api` paths. **An unsupported `Accepts-version`
  is now an RFC 9457 problem**, with `code` `unsupported_api_version` and
  `requested` and `supported` as members, where it was a plain JSON
  `{error, requested, supported}`.

### Changed

- **OTLP export comes from `axa::opentelemetry`** (axa's `opentelemetry`
  feature). `src/observability.rs` and its direct `opentelemetry*` and
  `tracing-opentelemetry` dependencies are gone. `App::init_logger` starts
  export, `App::with_telemetry` layers the request metric and `traceparent`
  header, and `App::on_shutdown` sends what is queued.
- **Breaking for deployments:** an unset `OTLP_ENDPOINT` now means export
  is off, where it meant `http://localhost:4317`. Plain `http` to a host
  other than this one stops the service at boot unless
  `OTLP_ALLOW_INSECURE=true`. The exported request span is axa's
  `http-request`, where it was `http.server.request`.

### Changed

- **Breaking: responses are bare JSON, and errors are RFC 9457 problems.**
  The `{success, data, error}` `ApiResponse` envelope is gone: a success is
  the payload itself, and an error is `application/problem+json` with
  `type`, `title`, `status`, `detail`, a lowercase `code` (`not_found`,
  `duplicate_detected`, `validation`, …) and, where there is context,
  `errors` (a duplicate `409` carries its candidates there). A `500` has no
  `detail` and its cause is logged, where the old body sent the database
  error text. A `204` has no body. Statuses are unchanged, and FHIR errors
  stay `OperationOutcome`; the gRPC server never used the envelope.
  `src/api/mod.rs` has `ok` and `ApiProblem` in place of `ApiResponse` and
  `ApiError`. See `spec/restful` §1.3.

### Changed

- axa 0.6.1. Every error axa answers is an RFC 9457 problem,
  `application/problem+json`, with `code` in place of `error` and `detail` in
  place of `description`. Axum's own refusals, such as an unknown route's `404`,
  are problems too, and a violated unique or foreign key constraint answers
  `409`, not `500`. Successes, this service's own envelope, and FHIR errors do
  not change.

### Changed — Loco replaced by axa

- **Loco removed.** The service is now plain Axum plus shared helpers from
  [`axa`](https://github.com/publicprojects-io/axa). `App` holds ordinary
  functions, and `config/*.yaml` is gone: settings come from the environment
  (`APP_ENV`, `PORT`, `DATABASE_URL`, and the others listed in `axa::config`).
- **CORS is off in production** unless `CORS_ALLOWED_ORIGINS` lists origins.
- Production gains a 60-second request timeout and HSTS, and every response
  gains `x-content-type-options`, `x-frame-options`, and `referrer-policy`.
  `x-powered-by` is gone. Loco's `If-None-Match` comparison is also gone, which
  changes nothing here: this service sets no `ETag` of its own.

### Changed

- MSRV raised 1.96 → 1.97 (current stable 1.99 minus two; `ci/msrv.txt`).

### Added — optional Keycloak bearer acceptance; PASETO is now a feature (KC-1, 2026-09-29)

`keycloak` cargo feature (off by default): the blanket guard, the
`AuthUser` extractor and the gRPC surface also accept an
`Authorization: Bearer <Keycloak access token>`, verified by
`authentication-verifier`'s `keycloak` module and mapped onto the same
`Claims`, so ABAC is unchanged. Configured by
`EVENT_KEYCLOAK_URL` / `_REALM` / `_AUDIENCES` / `_ROLE_MAP[_FILE]` /
`_REQUIRE_VERIFIED_EMAIL`; unset URL => off; a malformed configuration logs
an error and leaves Keycloak off (fail-closed, service still boots). A token
beginning `v4.` is a PASETO; anything else is offered to Keycloak. An
unmapped Keycloak role grants nothing. New `auth::request_claims`,
`auth::claims_from_token` and `auth::enforce_request` (async) are what the
middleware, extractor and gRPC `grpc_enforce` use; the sync `enforce` /
`bearer_claims` remain for the PASETO tests.

PASETO verification (`Verifier`, the boot key fetch, the rotation refresh)
moved behind the `paseto` feature, **on by default**, so a default build is
unchanged. `--no-default-features --features keycloak` builds a service with
no PASETO code. New `tests/keycloak_guard.rs` (DB-free) pushes real RS256
Keycloak-shaped tokens, served by a local OIDC provider
(`authentication_verifier::test_idp`), through the real guard: editor may
read/write but not delete/merge, admin may, unmapped roles are read-only,
expired / wrong-audience / garbage / PASETO-shaped-junk are 401. See
`agents/share/runbooks/keycloak-sso.md`.

### Fixed — `Event`'s missing `#[serde(default)]`s: QA-SERVER-FIELDS, never landed here (T-16)

Every other `*-service-with-axum` crate (person, thing, place, worker)
already carries the QA-SERVER-FIELDS fix; `Event` never got it. A
hand-written `POST /api/events` body carrying only `name` and
`start_date` failed with a cascading `422 missing field id`, then
`active`, then `event_status`, and so on — the JSON extractor refusing
the request before the handler's own nil-`id` mint or validation ever
ran, for fields the server owns or that are genuinely optional.

Added `#[serde(default)]` to every `Option<T>`/`Vec<T>` field lacking
it, plus `id` (the nil sentinel `create_event` already mints a fresh
id for) and the three status/mode/type enums, each of which already
`derive`s `Default` with a sensible variant — just never wired to the
field via `serde`. `active: bool` needed a custom default function
(`true`), since `bool::default()` (`false`) is the wrong domain
default for a newly created event.

Verified live against a real Postgres: a minimal hand-written body
now returns `201` with every omitted field reading back its
documented default. `cargo test --lib` 167/167; DB-gated suite gains
one request-level test asserting every default by name; the gRPC
integration suite (unaffected — it builds `proto::Event` via Rust
struct literals) stayed green 4/4; `fmt`/`clippy -D warnings`/`deny
check`/`msrv`/`bench --no-run` all clean. See spec §13 T-16.

### Fixed — prost 0.14 / tonic 0.14 migration (tonic-prost split) (2026-09-07)

Dependabot `prost` 0.13 → 0.14.4 and `tonic-build` 0.12.3 → 0.14.6
bumps together broke `src/api/grpc/`: tonic 0.12's generated-code
shape does not compile against prost 0.14. tonic 0.14 split its prost
codec out of the core crate into `tonic-prost` (the runtime
`ProstCodec`, which generated server/client code now names directly)
+ `tonic-prost-build` (the `build.rs` codegen crate, replacing
`tonic-build`), so the real fix is moving the whole gRPC stub to
`tonic = "0.14"` + `tonic-prost = "0.14"` + `tonic-prost-build`
together, mirroring person-service's and worker-service's identical
fix.

This also **removes** the PRO-H9 `otlp-test-tonic = { package = "tonic",
version = "0.14" }` rename: it existed only to dodge a version
collision between the main gRPC stub's `tonic = "0.12"` and the OTLP
collector tests' `tonic = "0.14"`; with both now on 0.14 there is
nothing to rename, so `tests/otlp_collector/mod.rs` goes back to a
plain `use tonic::{...}`. This crate carries no SOUP register (unlike
person's/worker's), so no register update was needed. See
`spec/13-tasks.md` for the task record and `AGENTS.md`'s OTLP/gRPC
sections for the updated adaptation notes.

Verified: `cargo build --all-targets`, `cargo test --lib` (167
passed) + `cargo test --test otlp_export --test otlp_middleware` (4
passed), `cargo clippy --all-targets -- -D warnings`, `cargo fmt
--check`, `cargo bench --no-run`, `cargo deny check` all clean.

### Removed — the dead `organizations` table cluster and `Organization` model (T-14)

`db::models::organizations` (plus its three child tables
`organization_addresses`/`organization_contacts`/
`organization_identifiers`) and the standalone
`crate::models::Organization` domain struct were migrated and defined
but never written to by any code path — genuinely dead, not merely
unwired (verified against a real Postgres: all four tables were empty
and no `ActiveModel`/`Entity::insert` call exists anywhere in `src/`).
Removed the model (`src/models/organization.rs`), its `models::mod.rs`
registration, its entry in `src/api/rest/mod.rs`'s OpenAPI schema list
(found during removal — the original task's grep missed it on a
`models::organization` vs. `models::Organization` capitalisation
mismatch), and the four SeaORM entity modules from `src/db/models.rs`.
Added `migration/m20260906_000001_drop_dead_organizations.rs` (a new
migration, not an edit to the original create migration) to actually
drop the four tables; its `down()` recreates them verbatim from the
original `up.sql`. Verified end-to-end against a real Postgres in both
directions. See spec/13-tasks.md T-14.

### Fixed — T-12's stale "dead code" verification (doc-only correction)

T-12 claimed `to_matcher_event`/`matcher_lib` were called only from
`src/matching/adapter.rs`'s own inline `#[cfg(test)]` block, based on a
`grep -rn ... src/` that never looked in `tests/`. In fact
`tests/duplicate_detection.rs` is a 514-line, always-run (no
`#[ignore]`), 18-test integration suite explicitly documented as the
"event-service ↔ event-matcher bridge", exercising the adapter and
matcher engine extensively (`cargo test --test duplicate_detection` —
18/18 passing). No code changed: the adapter and its production-wiring
question are exactly as they were: this only corrects the task's
factual premise so a future pass doesn't delete well-tested code (or
invent new wiring) on the strength of an incomplete grep. See
spec/13-tasks.md T-12.

### Removed — the unused `match_window_overlap` time scorer (T-13)

`matching::algorithms::time_matching::match_window_overlap` (Jaccard
ratio of two events' `[start, end]` windows) was implemented and unit
tested but never called from `scoring::ProbabilisticScorer`, which
scores `start_date`/`end_date` independently instead. Wiring it in
would mean unilaterally resolving `event-matcher`'s own still-open
OQ-C (whether the matcher should score window overlap instead of, or
in addition to, independent endpoint proximity) at the service level.
Removed rather than left half-built with no caller; the decision is
recorded in `agents/matching.md`. `cargo test --lib` / `cargo clippy
--all-targets -- -D warnings` / `cargo fmt --check` clean. See
spec/13-tasks.md T-13.

### Fixed — doc drift: stale MSRV 1.95/N-3 reference (2026-09-06)

`Cargo.toml` already declares `rust-version = "1.96"` (matching
`ci/msrv.txt` and the repository's current **N-2** policy), but the
`[0.6.0] - 2026-08-27` entry below still says `"1.95"` and "current stable minus
three" — the policy in effect when that entry was written, since
tightened. That entry is left as-written (a dated record of what was
true then); this entry is the correction, matching the pattern already
used elsewhere in the family (e.g. course-service T-29,
authentication-verifier AV-3, organization-matcher). No behaviour
change — `Cargo.toml`, `ci/msrv.txt`, and `scripts/ci-check.sh msrv`
already agreed on 1.96 before this change.

### Verified — timezone correctness of the date-proximity scorer (T-2)

T-2 asked to "replace naive UTC offsets with `chrono-tz` conversions in
the date-proximity scorer." Checked directly rather than assumed: no
such defect exists — `Event::start_date`/`end_date` are `DateTime<Utc>`,
an absolute instant already resolved from whatever offset the input
carried at the parse boundary, uniformly across the REST, gRPC, and
FHIR intake paths. What was missing was proof: a new unit test,
`matching::algorithms::tests::cross_timezone_same_instant_matches_exactly`,
constructs a `2026-03-01 09:00 America/New_York` instant via the
`chrono-tz` crate (new dev-dependency; DST-aware, real IANA tz
database — not a hand-picked fixed offset), confirms it equals
`2026-03-01 14:00 UTC`, and confirms the scorer rates the pair a match.

### Added — a real gRPC server (T-6, repo `tasks.md` PRO-H11)

`src/api/grpc/` is a working `tonic::transport::Server`, replacing the
commented-out stub — following person-service's and worker-service's
reference implementations for this repo's gRPC rollout.
`proto/event.proto` defines `EventService` (`CreateEvent` /
`GetEvent` / `ListEvents` / `DeleteEvent`), compiled by a new
`build.rs` (`tonic-build`, already correctly pinned to the 0.12 line
matching the main `tonic` dependency). `App::after_routes` spawns the
server on `GRPC_PORT` (config `server.grpc_port`, default `50051`)
alongside the REST router, sharing a cloned `AppState`; a bind/serve
failure is logged, not fatal.

Every RPC delegates to the exact same code REST's handlers call — no
duplicated business logic: `crate::validation::validate_event`, the
duplicate-detection core (`handlers::check_duplicates_internal`,
bumped from private to `pub(crate)` rather than copied), and the same
`EventRepository` trait methods (no `AuditContext` parameter, like
worker's). `ListEvents` calls `EventRepository::list_active` directly
— this crate has no REST list endpoint at all to mirror, so the RPC
delegates to the repository method itself. A new `grpc_enforce`
function (`src/api/grpc/service.rs`) mirrors this crate's blanket-guard
`require_auth_mw`, gated by the same `EVENT_REQUIRE_AUTH` flag; unlike
person's/worker's gRPC slices, there is no record-level ABAC pass to
add, since this crate's own REST handlers have none either.
`event_status` parses via the domain enum's existing `serde`
implementation in both directions rather than a hand-rolled mapping.

The proto `Event` message is a deliberate partial projection —
identification + the time-window fields that define an event's
identity (id, name, start/end date, `event_status`, timestamps) — not
a 1:1 mirror of every field the schema.org/Event domain model or REST
carry; extending it, adding `UpdateEvent`, and match/merge/search/FHIR
over gRPC are documented follow-up (spec §13 T-6), not silent gaps.

Verified live, not merely compiled: `tests/grpc_integration_test.rs`
binds the server on an OS-assigned port and drives it with a real
`EventServiceClient` over an actual HTTP/2 connection — a
Create→Get→List→Delete→Get(`NOT_FOUND`) round trip against the same
database/search-index the REST integration suite uses, plus a blank
name → `INVALID_ARGUMENT` proof, an unrecognised `event_status` →
`INVALID_ARGUMENT` proof, and a malformed id → `INVALID_ARGUMENT`
proof (not `INTERNAL`). All pass against a real Postgres
(`scripts/ci-check.sh test-db event/event-service-with-axum`, full
DB-gated suite green). `cargo test --lib` 167/167 (unchanged — this
crate has no SOUP register to gain a new dependency annotation, unlike
person's/worker's); `cargo fmt --check` / `cargo clippy --all-targets
-- -D warnings` clean.

### Fixed — missing raw-SQL counterpart for the coordinate-column rename (CI red on `main`)

`migration/src/m20260824_000001_coordinate_columns_name_their_units.rs`
(the sea-orm-migration crate) renames `event_locations.latitude` →
`latitude_as_decimal_degrees` (and `longitude` likewise), but this
crate's `test-db` CI stage does not drive the sea-orm migrator — it
applies `migrations/*/up.sql` in lexicographic order
(`scripts/ci-check.sh`). No `migrations/2026082400000001_.../up.sql`
counterpart was ever added, so CI's database stayed at the old column
names while the code already queried the new ones:
`db::repositories::tests::merge_enqueues_merged_with_merged_from_and_deleted`
failed with `column event_locations.latitude_as_decimal_degrees does
not exist` on every `main` CI run since the rename landed
(2026-08-24) — found while checking CI status before merging several
open PRs. Added the missing `migrations/2026082400000001_coordinate_columns_name_their_units/{up,down}.sql`,
mirroring the sea-orm migration's SQL. Verified against a real
Postgres: `scripts/ci-check.sh test-db event/event-service-with-axum`
now green (was the one persistently failing job).

## [0.6.0] - 2026-08-27

### Changed — geo coordinates are exact decimals, not floats

`Place::latitude` / `Place::longitude` move from `f64` to `BigDecimal`,
and `event_locations.latitude` / `.longitude` from `DOUBLE PRECISION` to
`NUMERIC` (migration `m20260822_000001_location_coordinates_to_numeric`).

A coordinate is a decimal quantity. `DOUBLE PRECISION` cannot hold
`37.87` — it holds `37.869999999999997` — and cannot tell `37.87` from
`37.8700000000000001` at all. Coordinates now round-trip as the digits
the caller sent.

The immediate trigger was a real failure, not a tidy-up. The repository
adopted `serde_json`'s `arbitrary_precision` feature
(`spec/serde-json-float-roundtrip-arbitrary-precision`), under which
every number is represented internally as a one-key map. `Location` is an
internally-tagged enum (`#[serde(tag = "kind")]`), so serde buffers the
variant's fields through `Content` — and an `f64` read back from that
buffer fails with `invalid type: map, expected f64`. Concretely,
`POST /api/events` with real coordinates stopped deserializing;
`models::event::tests::roundtrip_serde` was the only thing in the tree
that caught it. An exact decimal has no such problem.

**The wire format is unchanged.** `BigDecimal`'s default serde impl emits
a quoted string, which would have broken every client; these fields opt
into `bigdecimal::impl_serde::arbitrary_precision_option` instead, so the
JSON stays `"latitude":37.87` (and `null` when absent), exactly as the
`f64` produced. The SvelteKit front-end types these as `number | null`
and needs no change. OpenAPI continues to advertise a number
(`#[schema(value_type = Option<f64>)]`).

Matching is unaffected in substance: the matcher scores geo distance with
Haversine, which is floating-point, so the adapter converts at that
boundary. A coordinate not representable as `f64` is dropped from scoring
rather than approximated into a wrong position — exactness is a property
of what is stored and returned, not of the distance score.

Also added, because the type change removes a bound that used to exist by
accident: `MAX_COORDINATE_SCALE` (10 decimal places, ~10 µm). An `f64`
capped the digit count implicitly at ~17 significant digits; an exact
decimal does not, so without this a caller could post a latitude with
thousands of fraction digits and have every one stored. Nothing a client
could previously send is newly rejected.

The migration widens exactly — every double has a `NUMERIC` form, so no
stored value is lost. Existing rows keep the float artefacts they were
written with (`37.869999999999997` stays); only values written from here
on are exact. Back-filling a rounder number would be inventing precision
the caller never sent. Rolling back is lossy by nature, which is the
argument for the direction taken.

Three parts, per this crate's SDD discipline: spec (§5.2.1, §5.3
invariants, §10.1), code, and tests — seven new cases pinning the JSON
number representation, the tagged-enum round-trip that regressed, exact
decimal round-tripping, `null`/absent handling, inclusive range bounds,
and the scale cap, plus one on the event-stream envelope (`EventEvent` is
also internally tagged and carries a whole `Event`, so bus consumers had
the identical latent break with nothing covering it).
`cargo test --all-targets` 159/159,
`cargo clippy --all-targets -- -D warnings` clean, `cargo fmt --check`
clean.

### Added — declared MSRV (Rust 1.95)

- `Cargo.toml` now declares `rust-version = "1.95"`, the repository's
  **current stable minus three** floor
  (`spec/rust-msrv-n-minus-3/index.md`). Sourced from `ci/msrv.txt` and
  enforced by `scripts/ci-check.sh msrv`, which asserts the declared
  value matches that file and then compiles the crate — `--all-targets`,
  so benches and tests count — against the 1.95 toolchain. Behaviour is
  unchanged; what changes is that the floor is now a checked claim
  rather than an unstated assumption.

### Removed — dead `EventRepository::search` SQL method (QA-CUST-SQL)

Audited for the same MySQL-placeholder footgun fixed in
`authentication-service` (`Expr::cust_with_values("LOWER(email) = ?", …)`
— a `?` placeholder Postgres rejects). This crate's `search()`
(`src/db/repositories.rs`) already spelled `"LOWER(name) LIKE $1"` —
Postgres-style — so the specific defect did not apply. But `grep -rn`
across the crate (handlers, tests, benches — this crate has no bulk
module) found **zero callers**: `/api/events/search` goes through
Tantivy, not this method, and no test ever exercised it either. Rather
than leave a plausible-looking, DB-syntax-unverified method sitting
unregarded, it is removed — along with its now-orphaned `escape_like`
SEC-G4 helper and `Expr`/`cust_with_values` import, which existed only
to support it. Verified: `scripts/ci-check.sh test-db` still green
(7/7), `cargo fmt --check`, and
`cargo clippy --all-targets -- -D warnings` clean.

### Added — Durable event bus, real-broker sink (BUS-3, 2026-08-03)

`FluvioSink` (`src/relay.rs`) — the Phase-3 relay's real-broker
`EventSink`, behind this crate's own `fluvio` Cargo feature (off by
default; `fluvio` 0.50). Ported from case-service's BUS-1 reference
implementation. One producer per topic, partitioned by record `pid`
per `agents/share/event-bus.md` §7. New env vars:
`EVENT_FLUVIO_ENDPOINT` (unset ⇒ unchanged `LoggingSink` default) and
`EVENT_EVENT_TOPIC` (default `mxi.event.events`, matching this crate's
existing doubled `EVENT_EVENT_*` naming for domain-event settings). An
endpoint configured without the `fluvio` feature refuses to start the
relay rather than silently falling back to `LoggingSink` — that
fallback would mark outbox rows `published_at` without ever reaching
the broker the operator asked for. `compose.fluvio.yaml` +
`Dockerfile.fluvio-cli` provision a local SC+SPU broker (ports
9203/9210/9211) for opt-in manual runs (not part of any automated CI
stage); `tests/fluvio_relay.rs` is a feature-gated, `#[ignore]`d
live-broker round-trip, verified by compiling under `--features
fluvio` rather than an actual execution (no broker is stood up in this
repo's CI) — it drives `SeaOrmEventRepository` directly under
`EventTransport::Outbox` rather than case's loco `request::<App, _,
_>` helper, since this crate keeps the older hand-rolled
`AppState`/repository layout. `cargo build`/`clippy --all-targets -D
warnings`/`fmt --check`/`test --lib` all clean under both default
features and `--features fluvio` (152 tests passed, 1 ignored,
identical count both ways); full DB-gated suite green, zero
regressions. `cargo deny check` carries the same single pre-existing
`RUSTSEC-2023-0071` (via `loco-rs` → `jsonwebtoken` → `rsa`) with and
without the feature — confirmed by diff, so `fluvio` introduces no new
advisory. This crate has no `compliance/soup.tsv`, so no SOUP register
update applies (unlike case's BUS-1 landing).

### Changed — loco-rs 1.0.1 (2026-08-02)

- **loco-rs 0.16.4 → 1.0.1**: sea-orm 1.1 → 2.0, sea-orm-migration →
  2.0, sea-query → 1.0. Feature renames applied: `auth_jwt` → `auth`,
  `bg_pg` → `worker`.
- **`with-bigdecimal`** added to the `sea-orm` feature list — offer
  `price` is stored as `bigdecimal::BigDecimal`, same fix as person
  and worker's match-score columns.
- A `useless_conversion` in `src/db/outbox.rs` from a now-redundant
  `.into()`.
- No raw `Statement` calls anywhere in this crate (no review-queue
  module here), and no `EntityTrait`-import gap — `db/models.rs`
  glob-imports the sea-orm prelude per submodule.
- This crate is the last of the six person-style services to migrate
  (course, person, worker, place, thing, event) — closes out that half
  of the family-wide rollout.
- No behavioural change; verified with the full DB-gated suite (7
  tests, unchanged count) against a freshly migrated Postgres 18.

### Added — key rotation and policy hot-reload without a restart (2026-08-01)

AU-1, completing the five axum-style services (person was the reference).

- **One reloadable verifier, one reloadable policy.** Both left
  `AppState` for process-wide holders that the blanket guard **and** the
  `AuthUser` / `MaybeAuthUser` extractors read per request. Snapshotting
  them in the state meant a rotation or a policy edit could reach one
  path and not the other; only the `require_auth` flag is still a boot
  value, because turning enforcement on or off mid-flight is not
  something to do without a restart.
- **`spawn_key_refresh`** re-fetches `EVENT_PASETO_KEYS_URL` every
  `EVENT_PASETO_KEYS_REFRESH_SECS` (default 3600; `0` disables; a no-op
  when the URL is unset). A failed fetch **keeps the current key set** —
  a transient auth-service outage must not lock every caller out.
- **`policy()` is a `ReloadablePolicy`**, with `reload_policy()` and
  **`spawn_policy_watcher`** polling `EVENT_ABAC_POLICY_FILE`'s mtime
  every 15 s; a malformed edit falls back to the built-in default rather
  than leaving the service unprotected.
- **`tests/enforcement.rs`** — the activation proof, in its own binary
  because the auth `OnceLock`s are process-wide, and carrying its own
  minimal router builder because this crate has no HTTP test harness.
  With `EVENT_REQUIRE_AUTH=1` over the **production** router: public paths
  stay open, a protected read and write without a token are `401`, a
  malformed bearer is `401` (not a 500), a valid token with no
  attributes reads `200` and writes `403`, and `access=write` creates.
- New environment variable: `EVENT_PASETO_KEYS_REFRESH_SECS`. New
  dev-dependencies: `serial_test`, `tower`.

### Fixed — the DB-gated suite ran for the first time (2026-08-01)

- **`POST /api/events` demanded values it then ignored.** `created_at`
  and `updated_at` are server-managed — the repository stamps them on
  insert and refreshes them on update — but they were required on the
  wire, so an otherwise valid create was refused with `422 missing field
  created_at`. Both are now `#[serde(default)]`.
- The create round-trip test now reads the response body **before**
  asserting the status, so a refusal reports the server's reason instead
  of `422 != 201`. That is how the above was diagnosed in one run.

  Suite: 6/6 green vs Postgres 18; crate enrolled in
  [`ci/db-suites.txt`](../../ci/db-suites.txt).

### Added — row-level integrity digests + verify endpoints (2026-07-28)

*Landed but never recorded here until this DOC-2 docs pass
(2026-08-04) found the gap — shipped, tested, and reachable, but with
no `spec/13` task, no `spec/14` row, no `spec/12` compliance-table row,
no `agents/restful.md` endpoint entry, and no `CHANGELOG.md` entry.*

- **`src/compliance/mac.rs`** — this crate's binding to the shared
  `integrity-mac` crate: SHA-256, SHA3-256, and (when a key is
  configured) a keyed HMAC-SHA256 MAC, HKDF-domain-separated per
  (service, domain).
- **`src/compliance/record_integrity.rs`** — hashes the **assembled**
  `Event` record (the same value `GET /api/events/{id}` returns), not
  just the root `events` row, since an event's identifiers/location/
  parties live in child tables and are exactly the kind of field worth
  editing quietly.
- **`src/compliance/audit_integrity.rs`** — the same digest/MAC
  treatment for `audit_log` rows.
- **`GET /api/records/verify`** and **`GET /api/audit/verify`** —
  guarded like every other `/api` route.
- **Default off**: with no `EVENT_INTEGRITY_MAC_KEY` (or
  `EVENT_INTEGRITY_MAC_KEY_FILE`, which takes precedence) configured,
  no MAC is written and affected rows report `mac_absent` rather than
  a mismatch. Other env vars: `EVENT_INTEGRITY_MAC_KEY_ID`,
  `EVENT_INTEGRITY_MAC_KEYS_RETIRED`.
- Unlike person / worker / care-pathway / case, this crate has no hash
  chain (`prev_hash`/`hash`) and takes no external-witness checkpoint —
  a MAC proves a row's content is unchanged since it was written, and
  says nothing about a row deleted wholesale.

### Added — `Config::from_env` now loads the environment (2026-07-23)

- `Config::from_env` was a stub (`// TODO: Implement environment
  variable loading`) that returned `Config::default()` and ignored the
  process environment entirely — so `DATABASE_URL`, `SERVER_PORT`, and
  every other documented variable had **no effect**. It now layers the
  environment (and a best-effort `.env`) over the defaults.
- Variables: `DATABASE_URL`, `DATABASE_MAX_CONNECTIONS`,
  `DATABASE_MIN_CONNECTIONS`, `SERVER_HOST`, `SERVER_PORT`,
  `GRPC_PORT`, `SEARCH_INDEX_PATH`, `SEARCH_CACHE_SIZE_MB`,
  `MATCHING_THRESHOLD`, `OTLP_SERVICE_NAME`, `OTLP_ENDPOINT`,
  `RUST_LOG`, `STREAMING_BROKER_URL`, `STREAMING_TOPIC`.
- A blank or whitespace-only value counts as **unset** (an empty
  `SERVER_HOST` must not bind the server to nothing). A malformed typed
  value is **refused** with `Error::Config` naming the variable and its
  raw value, rather than silently falling back to a default the
  operator did not ask for.
- Pinned by five unit tests against a pure `Config::from_source` seam
  (defaults, every variable, blank-as-unset, malformed-by-name,
  whitespace tolerance) — no process-environment mutation, so they are
  parallel-safe and need no `unsafe` (`std::env::set_var` is `unsafe`
  in the 2024 edition, which this crate forbids).

### Security

- **SEC-M1: input-size caps on the `Event` payload.** The validator
  enforced format/time-window rules but capped no field's *size*, so a
  single multi-megabyte text field or a huge array could be a CPU/memory
  `DoS` against the matcher's O(n·m) string / Jaccard scoring, amplified
  across the `check-duplicates` / `deduplicate` scan. `validate_event` now
  also bounds every scalar text field (`MAX_TEXT_LEN = 1024`: `name`,
  `description`, `disambiguating_description`, `url`, `duration`,
  `time_zone`, `typical_age_range`), string-array cardinality + per-entry
  length (`MAX_ARRAY_LEN = 256` / `MAX_ITEM_LEN = 512`: `alternate_names`,
  `image`, `same_as`, `keywords`), and the inner text + cardinality of the
  nested object arrays (`identifiers`, the `location` union, the six party
  lists, `about`/`works` references, `offers`, `sub_events`, `links`) —
  field-scoped `422`s *before* persist/match. `offers[i].price_currency`
  (3-char) and `in_language` (2-char) keep their stricter existing bounds;
  time-window checks are untouched. Factored into `event_size_caps` /
  per-group `cap_*` helpers. Unit tested.

- **SEC-G5: switch the blanket auth guard from prefix-gate to guard-all
  (deny-unless-public).** `enforce` previously returned `Ok` (bypassing auth)
  for any path **not** under `/api` or `/fhir`, so a route mounted outside
  those prefixes was silently unguarded (allow-unless-in-prefix). It now
  denies unless the path is in an explicit public allow-list (new
  `is_public_path`: `/_health`, `/_ping`, `/api-docs/openapi.json`,
  `/swagger-ui*`, `/metrics.prom`, `/api/health`, `/fhir/metadata`). Removed
  the now-unused `is_api_path` / `is_fhir_path` / `PUBLIC_API_PATHS` /
  `API_PREFIX` / `FHIR_PREFIX`. New test
  `test_enforce_on_guards_non_api_non_public_paths_is_401` pins `/`,
  `/admin`, `/secret`, `/foo/bar` ⇒ `401` when enforcement is on.
- **SEC-G6: normalise a trailing slash in `derive_action`.** A destructive
  named POST was classified via `path.ends_with(suffix)`, so
  `POST /api/events/merge/` (trailing slash) fell through to `Write`, letting
  an `access=write` (non-admin) caller reach a destructive op. `derive_action`
  now `trim_end_matches('/')`s the path first, so `/merge/` and `/merge//`
  still classify as `Destructive`. Pinned in `test_derive_action_matrix`.
- **SEC-B6: relay claims outbox rows with `FOR UPDATE SKIP LOCKED`.** The
  Phase-3 relay drained via a plain unlocked `SELECT … WHERE published_at IS
  NULL`, so with more than one instance every relay would **double-ship** the
  same rows. `drain_once` now runs in a transaction and `unpublished` claims
  rows with `FOR UPDATE SKIP LOCKED` (a second relay skips locked rows; the
  lock releases on commit). Delivery stays at-least-once (consumers dedupe on
  `event_id`).
- **SEC-G4: escape `LIKE` wildcards in the repository name search.** The
  fallback `search` (`db/repositories.rs`) built its pattern as
  `format!("%{}%", query.to_lowercase())` with no escaping, so `%` matched
  every row and `_`×N forced expensive scans (wildcard injection / DoS;
  the value was already a bound parameter). It now escapes `\`/`%`/`_` via
  a new `escape_like` helper. Unit test `escape_like_neutralises_wildcards`.

### Added — authz: ABAC policy authorization inside the blanket guard (2026-07-05)

- ABAC authorization landed (spec §13 authorization item — supersedes
  the earlier RBAC scheduler / admin / read-only / service sketch;
  family contract: `agents/share/authorization-attributes.md`). When
  `EVENT_REQUIRE_AUTH` is on, a verified PASETO token is further
  checked by the shared policy engine in `authentication-verifier`
  0.3: the request's action is derived from the HTTP method plus the
  crate's destructive named POSTs (`auth::DESTRUCTIVE_POST_SUFFIXES`
  — `/merge`, `/deduplicate`, `/import`), and the policy is evaluated
  over the token's new `attrs` claim, first-match-wins, defaulting to
  allow-read / deny-mutation.
- New env vars `EVENT_ABAC_POLICY` (inline JSON) and
  `EVENT_ABAC_POLICY_FILE` (path), read once at `AppState`
  construction (restart to change); unset or unparsable ⇒
  `tracing::warn!` + the built-in default policy (`svc=true` ⇒
  everything; `access=admin` ⇒ destructive+write; `access=write` ⇒
  write) — the service always boots.
- `auth::enforce` now takes the HTTP method and the policy and
  returns `403` (with the deciding-rule reason) for a valid token the
  policy denies; `401` remains missing/bad credential.
- DB-free unit tests pin the family §7 matrix: action derivation,
  empty-`attrs` read-only default, `access=write` / `access=admin` /
  `svc=true` tiers, deny-beats-later-allow, 401-vs-403, bad-policy
  fallback.
- Flag off ⇒ behaviour-neutral: no authn and no authz, exactly as
  before.

### Added — boot-time HTTP fetch of the PASETO key set (2026-07-04)

- Boot-time key-set fetch landed (the fetch part of spec §13 T-8;
  family contract shared with the sibling services). New env var
  `EVENT_PASETO_KEYS_URL`: when set (non-blank), `App::after_routes`
  calls the new `state::boot_verifier` (async), which fetches the
  key-set JSON once via `Verifier::from_paseto_keys_url` — the
  `authentication-verifier` path dep now enables its `fetch` feature.
  A successful fetch **wins** over any `EVENT_PASETO_KEYS` env value
  (`tracing::info!` records the source URL and key count); any fetch
  failure `tracing::warn!`s and falls back to the env path (else the
  empty reject-all key set) — the service **always boots**.
  Unset/blank URL ⇒ previous behaviour exactly.
- Boot order matters and is now explicit: the fetched verifier is
  installed with `AppState::with_verifier` **before** the shared-store
  insert and before `require_auth_mw` captures the state, so both
  router surfaces (the loco router's enforcement middleware and the
  `FromRef` handler extraction) consult the fetched key set.
- Fetch happens once at boot; there is deliberately no refresh loop —
  key-rotation re-fetch is a roadmap item (spec §15).
- New DB-free tokio tests in `src/api/rest/auth.rs`: a local
  ephemeral-port axum listener serves the in-process test key set and
  the fetch-built verifier accepts a token signed by that key; a
  fast-failing URL (`http://127.0.0.1:1/`) falls back to the env/empty
  path without panicking.

### Added — offline PASETO v4.public bearer verification (2026-07-04)

- New `src/api/rest/auth.rs`: an `AuthUser` Axum extractor plus
  `GET /api/v1/whoami` verify PASETO **`v4.public`** (Ed25519) bearer
  tokens **offline** — signature, footer `kid`, `iss`, `aud`, `exp` —
  via the monorepo `authentication-verifier` 0.2 path dependency, per
  the family-wide design in `agents/share/authentication-sessions.md`
  (§5, §9 step 4; spec §13 T-8, verification part). Handlers opt in by
  taking an `AuthUser` argument; blanket `/api/v1/*` enforcement has
  since landed default-off (see the next section) — roles +
  published-key HTTP fetch remain open T-8 items.
- The verifier is built from the environment at boot and carried on
  `AppState`: `EVENT_PASETO_KEYS` (the Ed25519 key set the auth service
  publishes at `/.well-known/paseto-keys`), `EVENT_TOKEN_ISSUER`
  (default `authentication-service`), `EVENT_TOKEN_AUDIENCE` (default
  `main-x-service`). Absent/blank/unparseable key set ⇒ empty key set:
  every token is rejected but the service still boots.
  `AppState::with_verifier` swaps in a replacement (e.g. one built from
  a freshly fetched key set).
- New DB-free unit tests in `src/api/rest/auth.rs` mint `v4.public`
  tokens in-process (throwaway Ed25519 key via `rusty_paseto` +
  `ed25519-dalek` dev-deps) and pin valid / missing / non-bearer /
  expired / tampered / no-key outcomes.

### Added — blanket `/api/v1/*` auth enforcement (default-off, 2026-07-04)

- The enforcement remainder of spec §13 T-8, per the family contract
  in `agents/share/jwt-enforcement.md`: a pure `auth::enforce`
  decision plus the `auth::require_auth_mw` Axum middleware require a
  valid PASETO `v4.public` bearer token on every `/api/v1/*` route
  when `EVENT_REQUIRE_AUTH` is truthy (`1`/`true`/`yes`/`on`,
  case-insensitive via `auth::parse_bool`; anything else including
  unset/blank ⇒ off — the default, so behaviour is unchanged until a
  deployment opts in). The flag is read once at `AppState`
  construction (`auth::require_auth_from_env`, carried as
  `AppState::require_auth`); restart to change.
- Public allow-list (`auth::PUBLIC_API_PATHS`): `/api/v1/health` stays
  public inside the enforced prefix; root-level `/_health`, `/_ping`,
  `/api-docs/openapi.json`, `/swagger-ui*`, `/metrics.prom`, and the
  `/fhir/*` `501 Not Implemented` stubs sit outside the `/api/v1`
  scope and are never gated (the FHIR surface mounts at `/fhir`, not
  under the enforced API prefix, so it deliberately stays public until
  it grows beyond stubs).
- Wired on **both** router surfaces via
  `axum::middleware::from_fn_with_state` — the hand-written
  `create_router` and the loco router in `App::after_routes` — inside
  the CORS layer so preflight requests are still answered.
- New DB-free unit tests in `src/api/rest/auth.rs` pin the full
  matrix: off + no token ⇒ pass; on + public / out-of-scope paths
  (incl. `/fhir/*`) ⇒ pass; on + protected + no token ⇒ `401`; on +
  valid token ⇒ pass; on + expired / tampered ⇒ `401`; plus the
  lenient `parse_bool` flag-parser semantics.
- Still open in spec §13 T-8: scheduler / admin / read-only / service
  roles and fetching the published Ed25519 key set over HTTP at boot.

### Added — matcher bridge

- New `src/matching/adapter.rs` exposing
  `to_matcher_event(&service::Event) -> event_matcher::Event`.
  Projects the schema.org/Event-shaped service record into the matcher
  crate's flat builder shape: `DateTime<Utc>` → RFC 3339 strings for
  the time fields (`start_date`, `end_date`, `door_time`,
  `previous_start_date`); `event_status` / `event_attendance_mode` /
  `event_type` → matcher enums (`map_event_type`, with operational
  subtypes flowing through as `Other(name)`); `Vec<Location>` → the
  first populated variant dispatched variant-aware (Place / virtual
  URL / PostalAddress / Text); `organizers[0].name` → matcher
  `organizer`; `performers` → `Vec<String>`; identifiers routed via
  `map_identifier_scheme` (system-URI hints — Eventbrite, Meetup,
  Ticketmaster, Songkick, Bandsintown, Facebook, Luma, Google
  Calendar, Wikidata, iCalendar UID — else `IdentifierType` enum →
  `Other(name)`). Language tags follow the ET-8 divergence: only the
  first `in_language` entry is projected, data-only (never scored).
- `src/matching/mod.rs` now re-exports the sibling `event-matcher` crate
  (crates.io `0.6.1`, per `Cargo.toml`) as `matcher_lib`, so callers
  can reach `MatchingEngine`, `MatchConfig`, `MatchResult`,
  `Confidence`, and every public matcher type without taking a
  separate dependency.
- Field-routing rules are inline-documented in `adapter.rs` and
  pinned by `tests/duplicate_detection.rs`.

### Added — tests

- New `tests/duplicate_detection.rs`. Black-box bridge tests that
  drive service records through `to_matcher_event` and assert on
  the canonical `MatchingEngine::match_events` output. Covers
  identical clones, name typos (Jaro-Winkler), deterministic
  short-circuits (national / strong identifiers), negative cases
  (unrelated records, divergent demographics), per-adapter field
  routing, and config-preset invariants (strict ⊆ lenient).

### Added — bridge benchmarks

- New `benches/bridge_bench.rs` (Criterion). Three groups:
  `bridge_adapter_only` (projection cost on minimal vs. rich
  records), `bridge_end_to_end` (adapter + engine call), and
  `bridge_one_to_many` (single query vs. 10 / 50 / 100 candidates).
  Regression guard for the duplicate-check hot path.

### Added — observability

- New `src/metrics.rs` exposing a process-wide `LazyLock<Metrics>`
  Prometheus registry. Standard counters
  (`event_created_total` / `_updated_total` / `_deleted_total` /
  `_matched_total`, labeled `http_requests_total`) and histograms
  (`http_request_duration_seconds`, `event_match_score`,
  `event_search_duration_seconds`).
- New `GET /metrics.prom` route on the web router serving Prometheus
  text-exposition format (`text/plain; version=0.0.4`). This is the
  only metrics surface — there is no HTML dashboard (this is a
  backend-only loco service with no view tier); configure scrapers
  with `metrics_path: /metrics.prom`.

### Changed — Loco background jobs

- Dropped the `bg_redis` and `bg_sqlt` features from the `loco-rs`
  dependency. Background jobs are now backed exclusively by
  PostgreSQL (`bg_pg`), using the same database as application data
  — no external Redis broker. `config/development.yaml` and
  `config/production.yaml` updated to `queue.kind: Postgres` with
  `uri: DATABASE_URL`. Removes the `rusty-sidekiq` →
  `redis 0.22.3` future-incompat warning chain.

### Changed — documentation

- Reduced healthcare / clinical / patient / hospital / clinician /
  practitioner framing across spec.md, AGENTS.md, agents/*, README,
  CLAUDE.md, and index.md. Preserved: FHIR R5 resource and field
  names (e.g. `Patient.birthPlace`, `Practitioner` resource),
  national-identifier proper nouns (United Kingdom National Health
  Service Number, Australia IHI), paper citations, the
  `compliance-for-healthcare.md` doc, and `HIPAA` / `NHS` / `PHI`
  as compliance regimes.
- `spec.md §11 Testing Strategy` now lists the bridge integration
  tests; `agents/testing.md` gained a `## Bridge Integration Tests`
  section; `agents/restful.md` gained adapter + Prometheus blocks;
  `index.md` gained a worked example showing the canonical bridge
  in action.

### Documentation + tests harmonization (2026-06-15)

- Rewrote `index.md` (and its `README.md` symlink) from the spec:
  replaced leftover Person-template content (date-of-birth / gender /
  address match components, `MRN`/`SSN`/national-ID identifiers,
  `birth_date`/`gender` JSON payloads, `MATCHING_GENDER_WEIGHT` /
  `MATCHING_DOB_WEIGHT` env vars, `/api/events/*` paths) with the
  event-shaped equivalents: event identifier types, the §6.2 match
  components, event-record create/match JSON, `/api/v1/` paths, and a
  worked bridge example (`to_matcher_event` → `MatchingEngine`).
- Corrected the FHIR claim from "partial compliance" to the spec
  §6.8 reality: `/fhir/Event/*` returns `501 Not Implemented`.
- Mounted the FHIR R5 stub routes (`/fhir/Event` + `/fhir/Event/{id}`)
  in both `create_router` and the loco-native `routes()` so an
  unmatched request yields `501` (not `404`), matching spec §6.8/§9.
- Corrected the matcher-bridge entry above (was Person/FHIR-shaped) and
  removed the `Added — UI` themes section and the "canonical `/metrics`
  HTML dashboard" phrasing — none of that exists in this backend-only
  service.
- Removed the stale `Fixed` note about event-matcher `0.3.0`
  national-identifier API drift (that was Person-matcher content;
  `Cargo.toml` pins `event-matcher = 0.6.1`).
- Added unit tests for the `Mixed` attendance-mode / location coupling
  (physical + virtual required) and the `remaining ≤ total` capacity
  invariant (`src/validation/mod.rs`); added a FHIR-501 integration
  test (`tests/api_integration_test.rs`). Refreshed stale test counts
  in `agents/testing.md`.

### Removed

- The unused `jsonwebtoken` dependency (never referenced in `src/` or
  `tests/`). The family auth design has pivoted from RS256 JWT / JWKS
  to cookie sessions + short-lived PASETO v4.public tokens (see
  `agents/share/authentication-sessions.md`); the still-pending auth
  task in `spec/13-tasks.md` T-8 now targets PASETO verification via
  the `authentication-verifier` crate.

### Fixed

- `tests/api_integration_test.rs` had rustfmt drift that broke the
  crate's `cargo fmt --check` gate. Reformatted with `cargo fmt`; no
  behavioural change, tests unchanged and green.
