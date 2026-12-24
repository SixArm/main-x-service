# Changelog

All notable changes to this crate are documented here.

Format: [Keep a Changelog](https://keepachangelog.com/en/1.0.0/);
versioning: [SemVer](https://semver.org/spec/v2.0.0.html). See also:
[`index.md`](./index.md), [`spec.md`](./spec/index.md), [`README.md`](./README.md).

## [Unreleased]

### Fixed — a merge could overwrite a concurrent edit

- A merge reads both places after it has locked them, so an edit committed while
  it waited is kept. Its history row commits with it. The response shows the survivor as
  stored.
- A `DELETE` on `/api/places` or `/fhir/Location` that waited on another
  delete, or a merge, of the same place is a `404` and leaves the first deletion time.

### Fixed — an update racing a delete restored the record

- A `PUT` on `/api/places` or `/fhir/Location` that ran while the place was being
  deleted or merged away brought it back. It is now a `404`.

### Removed — unused dependencies

- `geo` and `haversine`, which nothing used. Distances come from `src/models/geo.rs`.

### Changed — `axa` 0.25.0

- Upgraded to `axa` 0.25.0 and `axa-test` 0.16.0. TLS, database connections
  included, runs on `aws-lc-rs`.

### Changed — `axa` 0.20 to 0.24 (AXA-24)

- Also `axa-test` 0.11 to 0.15. No source change was needed.
- Production now refuses to boot with a setting `axa` renamed
  (`DATABASE_URL`, `LOCO_ENV`, `BODY_LIMIT_BYTES`,
  `HEADER_READ_TIMEOUT_SECONDS`, `HTTP_CSP`); before, it was ignored.

### Changed (breaking) — a remote Fluvio broker needs TLS (BUS-4)

- Fluvio connections can now use mutual TLS: `PLACE_FLUVIO_TLS_DOMAIN`,
  `_TLS_CA_FILE`, `_TLS_CERT_FILE` and `_TLS_KEY_FILE`. A broker that is not
  on loopback and has none is refused, and the relay does not start,
  unless `PLACE_FLUVIO_ALLOW_INSECURE=true`. Before this, events always
  crossed the network in clear.

### Fixed — record metrics never moved (AUD-M28)

- The `place` created, updated, deleted and matched counters, the match-score
  histogram and the search-duration histogram were exported and never
  updated.

### Fixed — requests were not counted (AUD-M27)

- `http_requests_total` was declared and never incremented. So was `http_request_duration_seconds`. Both now update on every answer.

### Fixed — a write during an index rebuild failed as busy (AUD-M13)

- A rebuild holds the directory's write lock until it is committed or
  dropped, so another engine in the process waits for it.

### Added — batch deduplicate reaches the whole registry (AUD-M22)

- `deduplicate` takes `after` and answers `next_after`, so successive calls
  take every record as a probe; probes are also compared with their blocked
  candidates elsewhere. `max_candidates: 0` is now a `422`.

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
  missed here. New migration, four `place_search_*` metrics,
  `SEARCH_SYNC_INTERVAL_MS` and `SEARCH_SYNC_BATCH_SIZE`. The first start
  after upgrading reads every place once.

### Fixed — search after a merge (AUD-G9)

- A merge did not re-index the surviving place, so it was not found by the
  duplicate's name, identifiers or keywords. Run `task search_reindex` once
  to repair places merged before this.

### Fixed — default event topic (AUD-G13)

- The default topic is now `mxi-place-events`; Fluvio refuses the dots used
  before, so the real-broker relay could not publish with the default.

### Fixed — duplicates missed by name-only candidate selection

- A place sharing a GLN with a new one but not its name was never compared,
  so the duplicate was not flagged. It is now, and a GLN in the
  `global_location_number` field counts as much as one among the identifiers.
  **Creating a place with another's GLN now answers `409`** (AUD-M16).

### Fixed — duplicates missed among namesakes

- With more than 50 name-search matches, a place sharing the exact name of
  a new one could be left out and the duplicate not flagged. Every record
  with that name is now compared too, up to 1,000 (AUD-M12).

### Added — `task search_reindex`

- `place-service task search_reindex` rebuilds the search index from the
  database in one commit. Stop the service first (AUD-M11).

### Fixed — concurrent writes left records out of the search index

- A write arriving while another was indexing failed with `LockBusy`: the
  record was saved but not indexed, so search and duplicate detection could
  not see it. Index writes now take turns (AUD-M10).
  A failed index write is now logged; it was discarded silently.
- To recover records already missed, run `task search_reindex` (below).

### Added — outbox metrics

- `/metrics.prom` now reports the event outbox backlog, the age of the next
  row to send, whether that read worked, and failed sends
  (`place_outbox_*`, AUD-M6).

### Fixed — soft-deleted records were never verified

- `/api/records/verify` skipped every soft-deleted place, so an edit to one,
  or a deletion made directly in the database, went unreported. Delete and
  merge now re-stamp the digests, and verification reads deleted rows.
- **Expect new mismatches:** a place deleted before this change keeps digests
  taken before its deletion, and is now reported as mismatched. That report
  does not show tampering, and does not rule it out.

### Changed — outbound TLS prefers post-quantum key exchange

- TLS now uses `rustls` on `aws-lc-rs` with `prefer-post-quantum`, so the
  hybrid `X25519MLKEM768` is offered first; a peer without it still gets a
  classical group. PostgreSQL connections are **not** covered:
  `sqlx` still takes `ring`. See
  [post-quantum cryptography](../../spec/post-quantum-cryptography/main-x-service.md). Test: `tests/post_quantum_tls.rs`.

### Fixed — a merge carries the duplicate's data to the survivor

- `POST /api/places/merge` stored the survivor unchanged and soft-deleted
  the duplicate, so the duplicate's identifiers, keywords, amenity features
  and opening hours survived only in the merge record's JSON snapshot, not
  on any live place; the repository's `merge` did not write the survivor.
  They are now carried across without duplicates, the duplicate's name
  becomes `alternate_name` when the survivor has none, and the survivor is
  written in the merge's transaction. `same_as`, hierarchy links and a
  `Replaces` link (spec §6.4) need model fields first: open in §13.

### Fixed — an update does not bring a deleted record back (SEC-B13)

- `PUT /api/places/{id}` on a soft-deleted record answered `200` and the
  record was served again, its deletion undone with no audit row or event. A `PUT` with `"is_deleted": true` also deleted a place past the delete path's audit and event.
  It is now `404`, and the deletion columns come from the stored row.

### Fixed — a repeat delete is `404` and keeps the deletion time (SEC-B12)

- `DELETE /api/places/{id}` on an already-deleted record answered `204`,
  re-stamped `deleted_at`, losing when it was really deleted, and emitted a
  second `deleted` event. It is now `404`, and the stored deletion
  time is left alone. `tests/delete_twice.rs`.

### Added — HTTP tests for merge, delete, review decisions and 404s

- `tests/handlers_http.rs`: a merge retires the duplicate, and a
  self-merge is `422` and an unknown side `404`; the masked view, export,
  per-place and recent audit, and both integrity verifiers answer; a
  review-queue decision is first-writer-wins, unknown `404`; every
  single-place endpoint is `404` for an unknown id. Writing it found
  SEC-B12.

### Added — FHIR Location and relay drain tests

- `tests/fhir_crud.rs`, the crate's first FHIR request tests (the
  controller was 30% covered with the DB suite): the `CapabilityStatement`;
  a `Location` create → read → `_id` search → update → delete → `404`; a
  non-JSON body on create and update and an unnamed Location are
  client-error `OperationOutcome`s; a 5000-character name is `422` on
  create and refused on update (the native validation applies); an
  unknown id is `404` on read, update and delete.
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

### Changed — review queue paging (T-20)

- `GET /api/places/review-queue` pages by signed cursor: `?limit=&cursor=`
  and `Link: rel="next"` while more follow, like `GET /api/places`. A
  `limit` above 500 is a `422` where it used to be clamped to 500, so a
  queue longer than 500 can now be read to its end. `total` counts the
  page, as before.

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
- The image's `HEALTHCHECK` uses `/_health/live`.

### Changed — axa 0.10

- `axa` 0.9 → 0.10. Its `testing` feature is gone: the test helpers come from
  the new `axa-test` 0.1 dev-dependency, imported as `axa_test::prelude` or
  `axa_test::TestServer`. Test code only; nothing at run time changes.

### Added

- Match evidence (`agents/share/match-evidence.md`): every scored pair in
  `match`, `check-duplicates`, the create-time `409` and the batch
  `deduplicate` report carries the place-matcher's `evidence`
  (`weight_bits`, `fields_compared`, `contradictions`, `strength`,
  `components`), and `review_queue` stores it in a new nullable
  `evidence` column (migration
  `2026110900000001_add_review_queue_evidence`) returned by
  `GET /api/places/review-queue`. Value frequencies for `name` adjust the
  evidence once 1 000 active places are counted (T-23).

### Changed

- `POST /api/places/deduplicate` takes `auto_merge_threshold` (default
  0.95) and marks a pair `automerged` only when its score clears it and
  its evidence is `proven`; a `consistent` or `contradicted` pair stays
  `pending` at any score. No merge is executed (T-23).
- `place-matcher` is a path dependency rather than crates.io 0.7.1,
  which lacks the evidence API (T-23).

### Security

- `POST /api/places/deduplicate` refuses a `max_candidates` above 1 000
  with `422`. It scores every pair of the records it loads, and had no
  ceiling (T-22).

### Added

- `GET /api/places/{id}/descendants` lists every active place below a
  place in the `contained_in_place` hierarchy, at any depth, in `id`
  order, paged by signed cursor. A soft-deleted place hides the places
  below it (T-2).

- `GET /api/places/{id}/geojson` answers the place as an RFC 7946
  `Feature`, as `application/geo+json`: a `Point` geometry, longitude
  first, and the other fields as properties. A place with no
  coordinates has a `null` geometry. The coordinates keep their stored
  decimal digits (T-7).
- `GET /api/places/search.geojson?bbox=west,south,east,north` answers
  the places inside a box as a `FeatureCollection`, paged by signed
  cursor in `id` order. A box with `west > east` crosses the
  antimeridian. A malformed `bbox` is a `400` (T-7).

### Fixed

- Two concurrent merges can no longer both apply. `merge` locks both
  records and checks they are still active before writing; the loser
  answers `409` `merge_conflict` and changes nothing (repo `tasks.md`
  SEC-B5b).
- `POST /api/places/merge` refuses to merge a record into itself, with
  `422`. It used to apply the survivor and then soft-delete the same
  record, so the request deleted it and answered `500` (repo `tasks.md`
  SEC-B5b).
- Masking no longer panics on a value with a multi-byte character.
  `mask_phone`, which masks telephone and fax numbers, cut the string at a byte offset, so a value such as `"€€€€€€"`
  made the masked view, and any masked list or search holding that
  record, answer `500`. It now counts characters (repo `tasks.md`
  SEC-M9).
- A database failure on `GET /api/places` and
  `POST /api/places/deduplicate` answers `500`. Both answered `200`
  with nothing in it, as if there were no places (T-22).
- `GET /api/places/nearby` reaches every place in the radius. It read
  at most 5 000 bounding-box candidates in no particular order before
  filtering, so once more shared the box it could leave nearer places
  out and answer a page differently twice. The database now computes
  the distance, filters, orders (nearest first, then `id`) and pages.
  A circle near the antimeridian also finds the places across it; the
  box used to stop at ±180 (T-21).

- Two concurrent edits can no longer close a containment cycle between
  them. The cycle check ran before the write's transaction and took no
  lock, so "A inside B" and "B inside A" could each find no cycle and
  both commit. It now runs inside the transaction, after a
  transaction-scoped advisory lock that only writes naming a
  `contained_in_place` take. The walk itself is one `WITH RECURSIVE`
  query instead of a query per level (T-2).

- The outbox relay's ack stamps `published_at` from this process's clock,
  the clock `purge_published` builds its retention cutoff on. It took
  Postgres `CURRENT_TIMESTAMP`, so drift between the two clocks purged
  delivered rows early or kept them late by the drift.

- **A record now verifies the moment it is written** (repo `tasks.md`
  INT-V1, as event's EVT-V1). `GET /api/records/verify` reported every
  new and every updated place as mismatched: the digests were computed
  in `place_row` from the place the caller sent, but the stored row takes
  the server's `created_at` / `updated_at` (which the caller's value did
  not carry, or carried as the serde default), Postgres keeps
  microseconds, and NUMERIC coordinates come back in their stored form.
  Create and update now read the assembled record back inside their own
  transaction and stamp all three digests over it with one `UPDATE` of
  the digest columns; `place_row` no longer computes digests. `places`
  has no `updated_at` trigger, so the stamp changes nothing it digests.
  Audit and outbox behaviour are unchanged. A DB test checks that a fresh
  record and an updated one verify, and that a row edited in SQL is
  still flagged. Records written before this fix keep their wrong
  digests and are still reported.
- **`GET /api/audit/verify` checks the newest rows** (spec §13 LG-A1,
  repo `tasks.md` LG-A1). It ordered by `id`, a random UUID, so "the
  newest N" was an arbitrary N and a tampered recent row could be
  missed. It now orders by `created_at DESC, id DESC`. Digests are
  unchanged. A new DB test, `tests/audit_verify.rs`, failed before the
  fix and passes after.

### Changed — SeaORM replaced by sqlx

- **Persistence is sqlx with no ORM** (spec §10, §13 T-18; the family
  pilot of `spec/tech-stack/index.md` §5). All SQL is in `src/db/`, as
  36 `query!` / `query_as!` / `query_scalar!` literals checked at
  compile time against the committed `.sqlx/`; there is no dynamic SQL.
  `SeaOrmPlaceRepository` is now `PgPlaceRepository`, over a
  `sqlx::PgPool`; `src/db/models.rs` holds plain row structs instead of
  SeaORM entities. The SQL of the two integrity-verification handlers
  and of the relay's retention purge moved into `src/db/`.
- **The `migration/` crate is removed.** The same seven migrations are
  sqlx's flat `migrations/<version>_<name>.up.sql` / `.down.sql`,
  embedded by `sqlx::migrate!` and recorded in `_sqlx_migrations`
  instead of `seaql_migrations`. `db migrate | down | reset | status`
  and the boot auto-migrate run through `axa::sqlx`. The resulting
  schema is identical (`pg_dump --schema-only` diff). An existing
  database migrated by the old code has no `_sqlx_migrations`, so sqlx
  would try to re-create its tables; there is no deployed data, so
  recreate it.
- `axa` takes its `sqlx` feature instead of `sea-orm`; `sea-orm` and
  `sea-orm-migration` are gone from the tree (419 → 386 unique normal
  dependencies).
- A database error's message is now sqlx's text rather than SeaORM's
  (still `Error::Database`, still `500`). A soft delete stamps
  `deleted_at` and `updated_at` from one clock read instead of two.
  `db status` prints one line per migration to stdout.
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

- **Paging is by signed cursor**, through `axa::cursor_pagination`
  (axa's `cursor-pagination` feature), on `GET /api/places`,
  `/api/places/search` and `/api/places/nearby`. A page is `?limit=`
  (default 10, at most 100) and the next one is the `Link: <…>;
  rel="next"` header, sent while more rows follow. Breaking for
  callers: `?offset=` is gone (ignored); no `X-Total-Count`, `X-Limit`
  or `X-Offset` is sent, and the `{results, total}` bodies are now
  `{results}`, because a total counts rows the caller's policy may
  hide; a `limit` above 100, `0`, or one that does not parse is a
  `422` `invalid_page` where it was clamped or defaulted; a cursor
  that was made up, edited, or carried to another query is a `422`;
  the offset bound and its `400` `offset_too_large` are gone. New
  `CURSOR_KEY` (at least 32 bytes) signs cursors and is required in
  production; elsewhere an unset key is random per process.
  `tests/api_nearby_and_search_offset.rs` is now
  `tests/api_nearby_and_search_cursor.rs`.
- (Superseded by the cursor paging above before release.) Paging on
  `GET /api/places`, `/api/places/search` and
  `/api/places/nearby` comes from `axa::pagination` (axa's `pagination`
  feature), replacing the crate's own `with_page_headers`, offset check
  and limit clamping. Defaults, maximums, `MAX_OFFSET`, the
  `{results, total}` bodies, the `X-Total-Count`/`X-Limit`/`X-Offset`
  headers and the `400` `offset_too_large` are unchanged. One change: an
  unparseable `limit` or `offset` now falls back to the default, where
  it was a `400` (`agents/share/restful.md`).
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
  `tracing-opentelemetry` dependencies are gone, as is
  `tests/otlp_middleware.rs`. `App::init_logger` starts export,
  `App::with_telemetry` layers the request metric and `traceparent`
  header, and `App::on_shutdown` sends what is queued.
- **Breaking for deployments:** an unset `OTLP_ENDPOINT` now means export
  is off, where it meant `http://localhost:4317`. Plain `http` to a host
  other than this one stops the service at boot unless
  `OTLP_ALLOW_INSECURE=true`. The exported request span is axa's
  `http-request`, where it was `http.server.request`.

### Changed

- **Breaking: responses are bare JSON, and errors are RFC 9457 problems.**
  The `{success, data, error}` `ApiResponse` envelope is gone: a success is
  the payload itself (including `GET /api/health`), and an error is
  `application/problem+json` with `type`, `title`, `status`, `detail`, a
  lowercase `code` (`not_found`, `duplicate_detected`, `validation`,
  `offset_too_large`, `database_error`, …) and, where there is context,
  `errors` (a duplicate `409` carries its candidates there, a `422` its
  field errors). `validation_error` is now `validation`. A `500` has no
  `detail` and its cause is logged, where the old body sent the database
  error text. Statuses are unchanged, and FHIR errors stay
  `OperationOutcome`. `src/api/mod.rs` has `ok` and `ApiProblem` in place
  of `ApiResponse` and `ApiError`. See `spec/restful` §1.3.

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
  It was previously permissive everywhere.
- Production gains a 60-second request timeout and HSTS, and every response
  gains `x-content-type-options`, `x-frame-options`, and `referrer-policy`.
  `x-powered-by` is gone. Loco's `If-None-Match` comparison is also gone, which
  changes nothing here: this service sets no `ETag` of its own.

### Changed

- MSRV raised 1.96 → 1.97 (current stable 1.99 minus two; `ci/msrv.txt`).

### Added — optional Keycloak bearer acceptance; PASETO is now a feature (KC-1, 2026-09-29)

`keycloak` cargo feature (off by default): the blanket guard and the
`AuthUser` extractor also accept an
`Authorization: Bearer <Keycloak access token>`, verified by
`authentication-verifier`'s `keycloak` module and mapped onto the same
`Claims`, so ABAC, masking and audit are unchanged. Configured by
`PLACE_KEYCLOAK_URL` / `_REALM` / `_AUDIENCES` / `_ROLE_MAP[_FILE]` /
`_REQUIRE_VERIFIED_EMAIL`; unset URL => off; a malformed configuration logs
an error and leaves Keycloak off (fail-closed, service still boots). A token
beginning `v4.` is a PASETO; anything else is offered to Keycloak. An
unmapped Keycloak role grants nothing. New `auth::request_claims` and
`auth::enforce_request` (async) are what the middleware and extractor use;
the sync `enforce` / `bearer_claims` remain for the PASETO tests.

PASETO verification (`Verifier`, the boot key fetch, the rotation refresh)
moved behind the `paseto` feature, **on by default**, so a default build is
unchanged. `--no-default-features --features keycloak` builds a service with
no PASETO code. New `tests/keycloak_guard.rs` (DB-free) pushes real RS256
Keycloak-shaped tokens, served by a local OIDC provider
(`authentication_verifier::test_idp`), through the real guard: editor may
read/write but not delete/merge, admin may, unmapped roles are read-only,
expired / wrong-audience / garbage / PASETO-shaped-junk are 401. See
`agents/share/runbooks/keycloak-sso.md`.

### Added — `GET /api/places`, a real collection-list endpoint (T-17)

Mirrors thing-service's own T-15: `GET /api/places` answered `405`
(no list endpoint existed), and `q="*"` — the front-end's "list
everything" fallback — tokenises to nothing (`src/search/mod.rs`),
so `/places/search` returns zero hits regardless of collection size.
The Places list page showed nothing on load, always.

`src/api/rest/handlers.rs::list_places` pages
[`PlaceRepository::list`] directly (already declared, never wired to
HTTP), reusing this crate's own already-mature pagination scaffolding
verbatim — `MAX_OFFSET`, `offset_too_large`, `with_page_headers` —
since `/places/search` already carried the full family pagination
convention. Registered on both router surfaces and the OpenAPI
document.

Verified live against a real Postgres: `GET /api/places` (previously
`405`) now returns `200` with the correct headers; `?offset=` past
the bound is `400`; the original bug was reproduced unchanged on
`/places/search?q=*` to confirm this is a new surface, not a rewrite
of the broken one. `cargo test --lib` 231/231; the DB-gated suite
gains two request-level tests; `fmt`/`clippy -D warnings`/`deny
check`/`msrv`/`bench --no-run` all clean. See spec §13 T-17.

### Fixed — tantivy 0.26 `TopDocs` no longer implements `Collector` directly (2026-09-07)

Bumping `tantivy` 0.22.1 → 0.26.1 broke both `Searcher::search` call
sites in `src/search/mod.rs`: `TopDocs` dropped its direct `impl
Collector` in favour of requiring an explicit ordering call
(`.order_by_score()`, …) that returns a value which does implement
`Collector`. Both sites destructure `(_score, addr)` from the result,
exactly matching `order_by_score()`'s `Vec<(Score, DocAddress)>` fruit
type (one site combines it with `Count` in a tuple collector), so the
fix is `TopDocs::with_limit(n)` → `TopDocs::with_limit(n).order_by_score()`
at each site. No behaviour change — scoring and ordering are identical
to 0.22's implicit default.

Verified: `cargo build --all-targets`, `cargo test --lib` (231
passed), `cargo clippy --all-targets -- -D warnings`, `cargo fmt
--check`, `cargo deny check` all clean.

### Added — persist and serve the review-queue `score_breakdown` (T-14)

`POST /api/places/deduplicate` always wrote `score_breakdown: None` on
every stored review-queue row even though the `MatchResult` computed
for each pair carries a real per-component breakdown, and the wire
type `ReviewQueueItem` had no `score_breakdown` field to carry one —
so the `JSONB` column the 2026-07-19 migration already declared went
unused. Mirrors `thing-service`'s identical T-12. `MatchBreakdown` now
derives `Serialize`; the scan persists it verbatim, and
`ReviewQueueItem` (both the scan response and
`GET /api/places/review-queue`) now returns it. New
`tests/review_queue_score_breakdown.rs` (DB-gated) round-trips a scan
and asserts the breakdown matches the matcher's own component score.
See spec §13 T-14.

### Security — mask sensitive fields on `check-duplicates` / create's `409` candidates (T-15)

`GET /api/places/search` already honoured `?mask_sensitive=`, but
`check_duplicates`/`find_candidates` returned the full, unmasked stored
record on both `POST /api/places/check-duplicates` and the `409` body
`POST /api/places` returns on a duplicate hit — a caller who cannot see
a place's full record via `GET` could still recover it by posting a
near-duplicate probe (`agents/share/security.md` invariant 5).
`find_candidates` now takes a `mask_sensitive` flag and redacts each
candidate via the existing `mask_place` when set; `check_duplicates`
and `create_place` each accept a matching `?mask_sensitive=` query
parameter (default `false`, same as `search`), so create's own `409`
body honours the flag the caller's create request carries.
`match_place` is deliberately left unmasked — a `/match` caller
supplies the probe explicitly to compare it, so there is no hidden
record to protect there. Mirrors `thing-service`'s identical T-13. See
spec §13 T-15.

### Added — service route test for `check-duplicates` (entity spec E-1)

Three docs once disagreed on this endpoint's path; the code-serves-what
question was settled and the losing docs fixed back in 2026-06-13, but
no **service** route test ever pinned the path itself. New
`tests/check_duplicates_route.rs`: `POST /api/places/check-duplicates`
returns `200` with the `DuplicateCheckResponse` envelope, and the
pre-fix doc-drifted `POST /api/places/duplicates` resolves `405` (that
path matches `/api/places/{id}`, which has no `POST` handler) rather
than serving check-duplicates. See `../spec/13-tasks.md` E-1.

### Added — guard `contained_in_place` against self-reference and cycles (T-16)

`spec/16-open-questions.md` OQ-2 claimed "validation rejects on
insert" for hierarchy cycles, but no such check existed. `validate_place`
now rejects `contained_in_place == Some(place.id)` (a `422`); the
multi-hop case (A contains B, then B is made to contain A) is caught by
a new `SeaOrmPlaceRepository::ancestor_chain_contains` walk up the
parent chain, called from `create` and `update` before the write
transaction opens, returning `409 Conflict` on a hit rather than
silently persisting the cycle.

### Added — real OpenTelemetry OTLP export (T-13, PRO-H12 slice 2 of 7)

- **2026-08-30**: new `src/observability.rs`. This crate carried no
  *working* observability module before this change —
  `opentelemetry`/`opentelemetry-otlp`/`opentelemetry_sdk`/
  `tracing-opentelemetry` were declared at stale 0.27/0.28 pins with
  zero consumers anywhere in `src/` (dead scaffolding from an earlier,
  since-deleted stub), bumped to the family's settled 0.32/0.33 pins in
  the same change. Close port of person-service's, itself a port of
  link-graph-service's original reference. `observability::trace_mw` is
  layered as the outermost middleware on both of this crate's
  router-construction surfaces (`App::after_routes` and
  `api::rest::create_router`).
- Needed the renamed `otlp-test-tonic = { package = "tonic", … }`
  dev-dependency PRO-H9's three crates needed — unlike course (PRO-H12
  slice 1), which needed no rename. This crate already declares
  `tonic = "0.12"` + `tonic-build` in anticipation of the still-open
  T-4 (gRPC implementation), and a declared-but-code-unused dependency
  collides with an unrenamed dev-dependency the same way a genuinely
  used one does.
- `tests/otlp_export.rs` + `tests/otlp_middleware.rs` +
  `tests/otlp_collector/` (ported from person-service) prove real
  export against a real in-process gRPC listener. Verified
  independently: `cargo fmt --check`, `cargo clippy --all-targets -D
  warnings`, `cargo deny check`, the MSRV check, and `cargo bench
  --no-run` all clean; `cargo test --lib` 229/229 (was 221, +8 new);
  `cargo test --test otlp_export --test otlp_middleware` 4/4. See spec
  §13 T-13.

### Added — geo-radius `nearby` search + search `offset` (T-9)

`GET /api/places/nearby?lat=&lon=&radius_km=&limit=&offset=` filters
places within `radius_km` of `(lat, lon)`, nearest-first: a new
`matching::geo::bounding_box` helper computes a coarse rectangular
lat/lon pre-filter (derived from the same mean Earth radius
`GeoCoordinates::distance_to` uses, so the two agree on one sphere),
run as a plain SQL range query over `idx_places_geo`
(`db::PlaceRepository::list_in_bbox`, capped at 5,000 candidate rows —
SEC-M1), then the existing `matching::geo::within_radius` Haversine
check narrows those candidates to the true within-radius set.

`GET /api/places/search` gains `offset` — it was genuinely missing,
not merely undocumented. Both endpoints follow the family pagination
convention (`agents/share/restful.md`): `limit` clamped to a
per-endpoint maximum, an `offset` beyond 10,000 is `400`, and
`X-Total-Count`/`X-Limit`/`X-Offset` response headers (the search
endpoint's `X-Total-Count` is now the true Tantivy match count, not
the page length).

### Changed — geo coordinates are exact decimals, not floats

`GeoCoordinates::latitude` / `longitude` / `elevation` move from `f64` to
`BigDecimal`, and `places.geo_latitude` / `.geo_longitude` /
`.geo_elevation` from `DOUBLE PRECISION` to `NUMERIC` (migration
`m20260822_000001_geo_coordinates_to_numeric`).

A coordinate is a decimal quantity. `DOUBLE PRECISION` cannot hold
`40.7829` — it holds `40.78289999999999793…` — and cannot tell `40.7829`
from `40.78290000000000001` at all. Coordinates now round-trip as the
digits the caller sent, verified against Postgres 18.

**This is not a bug fix, unlike the same change in event-service.** That
crate's `Location` is an internally-tagged enum, so its `f64` coordinates
failed to deserialize once the repository adopted `serde_json`'s
`arbitrary_precision` feature. place-service has no tagged enum or
flattened struct in its request path and was never affected. This is the
same correctness argument applied for its own sake, and so the two
services that model geography agree.

**The wire format is unchanged.** `BigDecimal`'s default serde impl emits
a quoted string, which would have broken every client; the fields opt into
`bigdecimal::impl_serde::arbitrary_precision` (and
`arbitrary_precision_option` for `elevation`) so JSON stays
`"latitude":40.7829`, with `null` for an absent elevation. That holds for
the FHIR `Location.position` surface too, where FHIR's own `decimal` is
arbitrary-precision by spec — leaving it `f64` would have silently thrown
away the precision this change just gained.

Four things worth knowing:

- **`GeoCoordinates::new` keeps its `f64` signature.** All 92 call sites
  are tests, benches, and doctests over literal constants; production
  builds this type from the database and from serde. The constructor
  stores the decimal each literal *denotes*, via Rust's shortest
  round-tripping `Display`. `BigDecimal::from_f64` is deliberately not
  used: it expands the binary approximation to
  `40.7828999999999979308995534665882587432861328125` — forty-six digits
  of representation noise, worse than the `f64` it replaces.
- **Distance is still floating-point.** Haversine is trigonometry, so
  `distance_to` and the matcher adapter convert at that boundary. An
  unrepresentable coordinate yields `NaN`, and every comparison against
  `NaN` is false, so a proximity check fails closed rather than returning
  a plausible wrong distance.
- **Privacy masking now rounds exactly.** `with_scale_round(2, HalfUp)`
  replaces `(x * 100.0).round() / 100.0`, which returned values like
  `40.78000000000000113686…` and whose half-way behaviour depended on
  binary representation rather than the decimal the caller sent (`40.785`
  is really `40.78499999…` as an `f64`, so it rounded *down*). The masked
  radius is unchanged at ~1 km; the tests assert exact values now instead
  of an epsilon.
- **A latent validation hole closes.** `NaN` compares false against both
  range bounds, so a `NaN` latitude passed `validate_place` unnoticed. A
  decimal cannot represent `NaN`, so the type makes it unreachable; `new`
  panics on a non-finite argument rather than inventing a value.

Also added, because the type change removes a bound that used to exist by
accident: `MAX_COORDINATE_SCALE` (10 decimal places, ~10 µm), applied to
latitude, longitude, and elevation. An `f64` capped the digit count
implicitly at ~17 significant digits; an exact decimal does not. Nothing a
client could previously send is newly rejected.

The migration widens exactly — every double has a `NUMERIC` form, so no
stored value is lost, and `idx_places_geo` is rebuilt by Postgres as part
of the type change. Existing rows keep the float artefacts they were
written with; only values written from here on are exact. Rolling back is
lossy by nature.

Three parts, per this crate's SDD discipline: spec (§4 glossary, §5.2.1,
§5.3 invariants, §6, §10.1 — which also records a pre-existing drift found
in passing: the spec lists a `place_geo_coordinates` table the shipped
schema does not have), code, and tests. `cargo test --all-targets`
212/212 plus 47 doctests, DB-gated suite green with all three columns
confirmed `numeric`, `cargo clippy --all-targets -- -D warnings` clean,
`cargo fmt --check`, MSRV 1.95, bench link, `cargo deny`.

### Added — declared MSRV (Rust 1.95)

- `Cargo.toml` now declares `rust-version = "1.95"`, the repository's
  **current stable minus three** floor
  (`spec/rust-msrv-n-minus-3/index.md`). Sourced from `ci/msrv.txt` and
  enforced by `scripts/ci-check.sh msrv`, which asserts the declared
  value matches that file and then compiles the crate — `--all-targets`,
  so benches and tests count — against the 1.95 toolchain. Behaviour is
  unchanged; what changes is that the floor is now a checked claim
  rather than an unstated assumption.
  *(Corrected 2026-09-06: `Cargo.toml` now declares `rust-version =
  "1.96"`, matching `ci/msrv.txt` and the repository's current **N-2**
  policy (`spec/rust-msrv-n-minus-2/index.md`) — the policy tightened
  from N-3 to N-2 after this entry was written. No behaviour change;
  `Cargo.toml`, `ci/msrv.txt`, and `scripts/ci-check.sh msrv` already
  agreed on 1.96 before this correction.)*

### Fixed — `POST /api/places` demanded server-owned fields (QA-SERVER-FIELDS)

- **The JSON extractor required `id`, `is_deleted`, `created_at`,
  `updated_at`, `keywords`, `identifiers`, `amenity_features`, and
  `opening_hours` on the wire**, even though the server owns every one
  of them. A hand-written create body (the way a real API client
  writes one) omitting any of them was refused with `422 missing field
  …` before the handler, validation, or the repository ever ran —
  demanding a value it then ignored or discarded. Same defect, same
  fix, as the event service's `created_at`/`updated_at` fix
  (2026-08-01): every server-managed field is now `#[serde(default)]`.
  `name` — the one field the server does not own — is also
  `#[serde(default)]` now, so an omitted `name` reaches the normal
  `validate_place` path (`422 validation_error`) instead of being
  turned away by the extractor's generic "missing field" error.
- **Making the fields optional alone would have been a new bug**: an
  omitted `id` defaults to the nil UUID, and the repository previously
  persisted whatever `id`/`created_at`/`updated_at` the domain value
  carried verbatim rather than overwriting them — so a second
  hand-written create would have collided on the same nil primary key,
  and an omitted timestamp would have stored the Unix epoch. Fixed
  alongside: `create_place` mints a fresh id whenever the wire value is
  nil (mirroring the event service's existing pattern), and the
  repository now stamps `created_at`/`updated_at` to "now" on insert
  (preserving `created_at` and refreshing `updated_at` on update)
  rather than trusting the passed-in domain value.
- New DB-gated regression suite `tests/api_integration_test.rs`: a
  minimal hand-built create body succeeds and reads back a fresh id,
  ~now timestamps, and empty collections; two consecutive hand-written
  creates mint distinct ids rather than colliding; an omitted `name`
  still fails, but via `validation_error`, not the JSON extractor.
  Found while writing the auth activation proof
  (`tests/enforcement.rs`), whose payload is built by serializing
  `Place::new` rather than by hand for precisely this reason — that
  comment is now updated to reflect the fix.

  Suite: 3/3 new + 9/9 crate-wide green vs Postgres 18 (`scripts/ci-check.sh test-db`).

### Added — Durable event bus, real-broker sink (BUS-3, 2026-08-03)

Ports the case-service reference (BUS-1) onto this crate's relay:

- **`FluvioSink`** (`src/relay.rs`) — the Phase-3 relay's real-broker
  `EventSink`, behind this crate's own `fluvio` Cargo feature (off by
  default; `fluvio` 0.50). One producer per topic, partitioned by record
  `pid` per `agents/share/event-bus.md` §7. New env vars:
  `PLACE_FLUVIO_ENDPOINT` (unset ⇒ unchanged `LoggingSink` default) and
  `PLACE_EVENT_TOPIC` (default `mxi.place.events`).
- **No silent fallback.** An endpoint configured without the `fluvio`
  feature refuses to start the relay rather than silently falling back
  to `LoggingSink` — that fallback would mark outbox rows
  `published_at` without ever reaching the broker the operator asked
  for. The initial connection retries indefinitely instead of falling
  back, for the same reason.
- `compose.fluvio.yaml` + `Dockerfile.fluvio-cli` provision a local
  SC+SPU broker for opt-in manual runs (not part of any automated CI
  stage; identical layout to case-service's, container names
  `mxi-place-fluvio-*`).
- `tests/fluvio_relay.rs` is a feature-gated, `#[ignore]`d live-broker
  round-trip, verified by compiling under `--features fluvio` rather
  than an actual execution (no broker is stood up in this repo's CI).
- No behavioural change to a default build: `cargo build --lib` and
  `cargo test --lib` pass counts are unchanged; only `--features
  fluvio` adds the new sink to the dependency tree and build output.

### Changed — loco-rs 1.0.1 (2026-08-02)

- **loco-rs 0.16.4 → 1.0.1**: sea-orm 1.1 → 2.0, sea-orm-migration →
  2.0, sea-query → 1.0. Feature renames applied: `auth_jwt` → `auth`,
  `bg_pg` → `worker`.
- **4 raw `Statement` call sites** in `src/db/review_queue.rs` move to
  the `_raw` variants — this crate's only hand-rolled SQL; unlike
  person/worker there's no separate audit-chain or erasure module.
- **A pre-existing missing `EntityTrait` import surfaced in three
  `db/models.rs` submodules** (`place_merge_records` and two others),
  same class of latent bug as person-service: sea-orm 1.1's
  `DeriveEntityModel` expansion tolerated the gap, 2.0's doesn't.
- A `useless_conversion` in `src/db/outbox.rs` from a now-redundant
  `.into()`.
- No `BigDecimal`, no `DatabaseConnection::Disconnected`, and this
  crate's tables already key on `i64` (not loco's `PkAuto` DSL), so
  none of person/worker's other fixes were needed here.
- No behavioural change; verified with the full DB-gated suite (3
  tests, unchanged count) against a freshly migrated Postgres 18.

### Added — key rotation and policy hot-reload without a restart (2026-08-01)

AU-1, following the person service (the axum-style reference).

- **One reloadable verifier.** The PASETO verifier left `AppState` for a
  process-wide `ReloadableVerifier` that the blanket guard **and** the
  `AuthUser` / `MaybeAuthUser` extractors read per request. `EnforcementState` no longer snapshots the verifier or the policy either; it carries only the flag.
- **`spawn_key_refresh`** re-fetches `PLACE_PASETO_KEYS_URL` every
  `PLACE_PASETO_KEYS_REFRESH_SECS` (default 3600; `0` disables; a no-op
  when the URL is unset), so a key rotation needs no restart. A failed
  fetch **keeps the current key set** — a transient auth-service outage
  must not lock every caller out.
- **`policy()` is a `ReloadablePolicy`**, with `reload_policy()` and
  **`spawn_policy_watcher`** polling `PLACE_ABAC_POLICY_FILE`'s mtime
  every 15 s. A malformed edit falls back to the built-in default rather
  than leaving the service unprotected.
- **`tests/enforcement.rs`** — the activation proof, in its own binary
  because the auth `OnceLock`s are process-wide. With
  `PLACE_REQUIRE_AUTH=1` over the real router: public paths stay open, a
  protected read and write without a token are `401`, a malformed bearer
  is `401` (not a 500), a valid token with no attributes reads `200` and
  writes `403` — the 401/403 split the ABAC contract requires — and
  `access=write` creates. This crate had no HTTP test harness at all — its `tests/` are library tests over pure functions — so the proof brings a minimal one that builds the **production** router, which is the thing whose wiring is in question.
- New environment variable: `PLACE_PASETO_KEYS_REFRESH_SECS`.


### Changed — `Config::from_env` gained a testable seam and more variables (2026-07-23)

- The env overlay moved into a pure `Config::from_source(lookup)`;
  `from_env` is now a two-line delegation to it. This makes the
  variable-to-field mapping unit-testable without mutating the process
  environment — which matters because `std::env::set_var` is `unsafe`
  in the 2024 edition (this crate forbids `unsafe`) and process env is
  global state that makes parallel tests flaky.
- Added variables: `SEARCH_CACHE_SIZE_MB`, `STREAMING_BROKER_URL`,
  `STREAMING_TOPIC` (the previously-unreachable config fields).
- A blank or whitespace-only value now counts as **unset** rather than
  overwriting the default with an empty string, and typed values
  tolerate surrounding whitespace (a `.env` line like `SERVER_PORT = 9090 `).
- Pinned by five unit tests; behaviour is otherwise unchanged.

### Added — stored review queue + decision endpoints (2026-07-19)

- `review_queue` table (migration `m20260719_000001_create_review_queue`):
  the batch-dedup scan persists its candidate pairs (normalized pair
  order, UNIQUE upsert — re-scans refresh scores, decided rows keep
  their decision, ids stay stable) and the scan response now reports
  the **stored** rows.
- `GET /api/places/review-queue[?status=&limit=]` — list the stored
  queue (newest first, cap 500).
- `POST /api/places/review-queue/{id}/decision`
  (`{"status": "confirmed" | "rejected"}`) — decide a `pending` item;
  first-writer-wins in SQL, `404`/`422` on unknown/already-decided.

### Fixed

- 2026-07-19 — dedup-report drift: `POST /api/places/deduplicate` now returns the family's
  person/worker-shaped report: `auto_merged` (always 0),
  `queued_for_review`, and `review_items[]` with pair ids, score,
  quality band, `detection_method`, lowercase `status` wire tokens,
  and `created_at` — previously the response carried only counts,
  so the front-end's declared report shape was aspirational.
  Serde wire-token pin added in-file.

### Security

- **SEC-M1: input-size caps on the `Place` payload.** The validator
  enforced format/range rules but capped no field's *size*, so a single
  multi-megabyte text field or a huge array could be a CPU/memory `DoS`
  against the matcher's O(n·m) string / Jaccard scoring, amplified across
  the `check-duplicates` / `deduplicate` scan. `validate_place` now also
  bounds every scalar text field (`MAX_TEXT_LEN = 1024`: `name`,
  `alternate_name`, `description`, `telephone`, `fax_number`, `url`,
  `branch_code`, and the nested `address.*`), string-array cardinality +
  per-entry length (`MAX_ARRAY_LEN = 256` / `MAX_ITEM_LEN = 512`:
  `keywords`), and the inner text + cardinality of the struct arrays
  (`identifiers`, `amenity_features`, `opening_hours`) — field-scoped
  `422`s *before* persist/match. `global_location_number` (GLN 13-digit)
  and `opening_hours` times (5-char) keep their stricter existing bounds;
  geo lat/lon range checks are untouched. Factored into `place_size_caps`
  / `cap_*` helpers. Unit tested.

- **SEC-G6: trailing slash can no longer downgrade a destructive POST.**
  `derive_action` classified `/merge` / `/deduplicate` / `/import` via
  `path.ends_with`, so a trailing slash (`POST …/merge/`) fell through to
  `Write` — a non-admin `access=write` caller could reach a destructive op.
  The path is now `trim_end_matches('/')`-normalised first. Test extended.

- **SEC-B6: relay claims outbox rows with `FOR UPDATE SKIP LOCKED`.** The
  Phase-3 relay drained via a plain unlocked `SELECT … WHERE published_at IS
  NULL`, so with more than one instance every relay would **double-ship** the
  same rows. `drain_once` now runs in a transaction and `unpublished` claims
  rows with `FOR UPDATE SKIP LOCKED` (a second relay skips locked rows; the
  lock releases on commit). Delivery stays at-least-once (consumers dedupe on
  `event_id`).

### Added — authz: ABAC policy authorization inside the blanket guard

- ABAC authorization landed (spec §13 T-8, the final sub-item —
  supersedes the earlier roles/RBAC sketch; family contract:
  `agents/share/authorization-attributes.md`). When
  `PLACE_REQUIRE_AUTH` is on, a verified PASETO token is further
  checked by the shared policy engine in `authentication-verifier`
  0.3: the request's action is derived from the HTTP method plus the
  crate's destructive named POSTs (`auth::DESTRUCTIVE_POST_SUFFIXES`
  — `/merge`, `/deduplicate`, `/import`), and the policy is evaluated
  over the token's new `attrs` claim, first-match-wins, defaulting to
  allow-read / deny-mutation.
- New env vars `PLACE_ABAC_POLICY` (inline JSON) and
  `PLACE_ABAC_POLICY_FILE` (path), read once at router construction
  by the new `auth::policy_from_env` (restart to change); unset or
  unparsable ⇒ `tracing::warn!` + the built-in default policy
  (`svc=true` ⇒ everything; `access=admin` ⇒ destructive+write;
  `access=write` ⇒ write) — the service always boots.
- `auth::enforce` now takes the HTTP method and the policy and
  returns `403` (with the deciding-rule reason) for a valid token the
  policy denies; `401` remains missing/bad credential.
  `EnforcementState` carries the policy alongside the verifier.
- DB-free unit tests pin the family §7 matrix: action derivation,
  empty-`attrs` read-only default, `access=write` / `access=admin` /
  `svc=true` tiers, deny-beats-later-allow, 401-vs-403, bad-policy
  fallback.
- Flag off ⇒ behaviour-neutral: no authn and no authz, exactly as
  before.

### Added — auth: boot-time HTTP fetch of the PASETO key set

- Boot-time key-set fetch landed (spec §13 T-8, the fetch sub-item;
  family contract shared with the sibling services). New env var
  `PLACE_PASETO_KEYS_URL`: when set (non-blank),
  `app.rs::after_routes` calls the new `state::boot_verifier` (async),
  which fetches the key-set JSON once via
  `Verifier::from_paseto_keys_url` — the `authentication-verifier`
  path dep now enables its `fetch` feature. A successful fetch **wins**
  over any `PLACE_PASETO_KEYS` env value (`tracing::info!` records the
  source URL and key count); any fetch failure `tracing::warn!`s and
  falls back to the env path (else the empty reject-all key set) — the
  service **always boots**. Unset/blank URL ⇒ previous behaviour
  exactly.
- Boot order matters and is now explicit: the fetched verifier is
  installed with `AppState::with_verifier` **before**
  `EnforcementState::from_app_state` and the shared-store insert, so
  both router surfaces (the blanket-enforcement middleware and the
  `FromRef` handler extraction) consult the fetched key set.
- Fetch happens once at boot; there is deliberately no refresh loop —
  key-rotation re-fetch is a roadmap item (spec §15).
- New DB-free tokio tests in `src/api/rest/auth.rs`: a local
  ephemeral-port axum listener serves the in-process test key set and
  the fetch-built verifier accepts a token signed by that key; a
  fast-failing URL (`http://127.0.0.1:1/`) falls back to the env/empty
  path without panicking.

### Added — auth: offline PASETO v4.public bearer verification

- Peer bearer-token verification landed, per the family-wide design in
  `agents/share/authentication-sessions.md` (§5; spec §13 T-8, the
  verification half). New `src/api/rest/auth.rs`: an `AuthUser` Axum
  extractor plus `GET /api/whoami` verify **PASETO `v4.public`**
  (Ed25519) bearer tokens **offline** — signature, footer `kid`, `iss`,
  `aud`, `exp` — via the monorepo `authentication-verifier` 0.2 path
  dependency (`Verifier::from_paseto_keys_value`). No shared secret, no
  per-request introspection hop. Handlers opt in by taking an `AuthUser`
  argument; blanket `/api/*` enforcement landed the same day (next
  section).
- The verifier rides on `AppState` and is built from the environment at
  boot: `PLACE_PASETO_KEYS` (the Ed25519 key set the auth service
  publishes at `/.well-known/paseto-keys`), `PLACE_TOKEN_ISSUER`
  (default `authentication-service`), `PLACE_TOKEN_AUDIENCE` (default
  `main-x-service`). Absent/blank/unparseable key set ⇒ empty key set:
  every token is rejected but the service still boots.
  `AppState::with_verifier` swaps in a replacement (e.g. one built from
  a freshly fetched key set).
- `GET /api/whoami` is registered in both routers (`create_router` and
  the loco `places_routes`) and in the OpenAPI document under a new
  `auth` tag, with a `bearer` (PASETO) security scheme added via a
  utoipa `SecurityAddon` modifier.
- New DB-free unit tests: `src/api/rest/auth.rs` mints `v4.public`
  tokens in-process (throwaway Ed25519 key via `rusty_paseto` +
  `ed25519-dalek` + `base64` dev-deps) and pins valid / missing /
  non-bearer / expired / tampered / no-key outcomes;
  `src/api/rest/state.rs` pins the empty-key-set fallback and the
  `env_or` default; `src/api/rest/mod.rs` pins that OpenAPI advertises
  `/api/whoami` and defines the `bearer` scheme.

### Added — auth: blanket `/api/*` enforcement (default-off)

- Blanket auth enforcement landed, per the family-wide contract in
  `agents/share/jwt-enforcement.md` (spec §13 T-8, the enforcement
  half). `src/api/rest/auth.rs` gains a pure `enforce(require_auth,
  path, headers, verifier)` decision — `Ok(())` lets the request
  through, `Err((401, msg))` rejects — plus `parse_bool` /
  `require_auth_from_env` (lenient flag parse: `1`/`true`/`yes`/`on`
  case-insensitive ⇒ on; unset/blank/`0`/junk ⇒ off) and a
  `require_auth_middleware` Axum middleware carrying an
  `EnforcementState { require_auth, verifier }`.
- **Off by default.** `PLACE_REQUIRE_AUTH` is read once at router
  construction (restart to change). When on, every route requires a
  valid PASETO `v4.public` bearer token except the public allow-list,
  documented in the `PUBLIC_PATHS` / `PUBLIC_PATH_PREFIXES` constants:
  `/api/health`, loco's `/_health` / `/_ping`,
  `/api-docs/openapi.json`, `/swagger-ui*` (prefix), and the
  root-mounted `/metrics.prom`. When off, behaviour is unchanged
  (opt-in `AuthUser` per handler).
- Wired on **both** router surfaces via
  `axum::middleware::from_fn_with_state`: the `create_router` Axum
  surface (`src/api/rest/mod.rs`) and the loco router
  (`src/app.rs::after_routes`), so the flag guards the service however
  it is mounted.
- New DB-free unit tests in `src/api/rest/auth.rs` reuse the in-process
  PASETO minting helpers and pin the required matrix: off + no token ⇒
  Ok; on + each public path ⇒ Ok; on + protected (incl. `/api/whoami`)
  + no token ⇒ `401`; on + protected + valid token ⇒ Ok; on +
  expired/tampered token ⇒ `401`; plus the `parse_bool`
  truthy/falsy parser pin.

### Added — observability

- **Prometheus metrics endpoint — `GET /metrics.prom`.** The process-wide
  `prometheus::Registry` in [`src/metrics.rs`](./src/metrics.rs) (reached
  via the `METRICS` `LazyLock`) is now served at the application **root**
  path `/metrics.prom` in text-exposition format
  (`text/plain; version=0.0.4`) by the handler
  `api::rest::handlers::metrics_prom`, registered both in the loco route
  table via `api::rest::metrics_routes()` and in the `create_router` Axum
  surface — not under `/api`, so a default scraper
  (`metrics_path: /metrics.prom`) finds it. The metric set:
  `place_created_total`, `place_updated_total`, `place_deleted_total`,
  `place_matched_total` plus a labelled `http_requests_total`
  (`method`/`path`/`status`) and latency/score histograms. The path is
  added to the OpenAPI document under a new `observability` tag. Before,
  the registry was built but never exposed over HTTP, so the counters
  were dead. New DB-free test
  `api::rest::tests::openapi_includes_metrics_prom_path` (the existing
  `metrics::tests` already pins registry render + counter increment).
  Brings parity with the sibling person-service, which already exposes
  this endpoint.

### Changed — validation

- Opening-hours times are now validated. `validate_place` checks every
  `OpeningHoursSpecification.opens` / `.closes` against a real 24-hour
  `HH:MM` clock via the new public helper `validation::time_is_valid(&str)`
  (2 ASCII digits, colon, 2 ASCII digits; hours `00..=23`, minutes
  `00..=59`), reporting indexed field paths (`opening_hours[i].opens` /
  `.closes`). Previously these were free strings, so `"25:99"` / `"5pm"`
  were accepted. Closes the drift between `CLAUDE.md` (which already
  listed "Opening hours validation") and the code (which did none); spec
  §6.5 + §14.1 now list the check. Added unit + integration coverage.
- GLN validation now verifies the GS1 mod-10 check digit, not just the
  13-digit length. New public helper `validation::gln_is_valid(&str)`;
  `validate_place` rejects a GLN whose check digit is wrong with
  "GLN must be exactly 13 digits with a valid GS1 check digit". This
  closes the drift between spec §6 / §14 (which already promised a "GLN
  check digit") and the code (which only counted digits). Tests updated
  to use real GS1 GLNs (`0614141999996`, `4006381333931`); added
  check-digit unit + integration coverage.

### Added — matcher bridge

- New `src/matching/adapter.rs` exposing
  `to_matcher_place(&service::Place) -> place_matcher::Place`.
  Projects the FHIR/schema.org-shaped service record into the matcher
  crate's builder shape: name flattening (`HumanName` → flat
  `given_name`/`family_name`/`middle_name`), telecom sampling
  (first phone / sms / email of each system),
  identifier routing by FHIR-style `system` URI (schema.org / FHIR system URI → matcher scheme enum
  with type-based fallbacks), GLN, FIPS, GNIS, OSM IDs and address field
  renaming (`state` → `county`, `postal_code` → `postcode`).
- `src/matching/mod.rs` now re-exports the sibling `place-matcher` crate
  as `matcher_lib`, so callers can reach `MatchingEngine`,
  `MatchConfig`, `MatchResult`, `MatchBreakdown`, `Confidence`, and
  every public matcher type without taking a separate dependency.
- Field-routing rules are inline-documented in `adapter.rs` and
  pinned by `tests/duplicate_detection.rs`.

### Added — tests

- New `tests/duplicate_detection.rs`. Black-box bridge tests that
  drive service records through `to_matcher_place` and assert on
  the canonical `MatchingEngine::match_places` output. Covers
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
  (`place_created_total` / `_updated_total` / `_deleted_total` /
  `_matched_total`, labeled `http_requests_total`) and histograms
  (`http_request_duration_seconds`, `place_match_score`,
  `place_search_duration_seconds`).
- New `GET /metrics.prom` route on the web router serving Prometheus
  text-exposition format (`text/plain; version=0.0.4`). The
  canonical `/metrics` continues to render the HTML dashboard;
  configure scrapers with `metrics_path: /metrics.prom`.

### Added — UI

- `assets/static/css/themes/` ships 39 standalone Lily Design System
  themes (light, dark, dracula, nord, cyberpunk, … + four
  United Kingdom NHS variants). The layout's theme picker now lists
  all 39; default is `light`. Selection swaps the `<link href>` of
  `<link id="lily-theme-css">` at runtime; persisted in
  `localStorage["lily-theme"]`. The command palette also lists all
  39 themes.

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

### Fixed

- The place-matcher crates.io 0.3.0 API drift (Sweden personnummer
  renamed from `se_personnummer` to `se_workernummer`,
  `united_kingdom_national_health_service_number` shortened to
  `uk_nhs_number`) is now caught at the matcher level by each
  matcher's `tests/adapter_contract.rs` — see the matcher
  CHANGELOG.
- `tests/integration_geo_radius.rs` used `vec![]` for two fixed
  candidate collections that are only iterated, tripping
  `clippy::useless_vec` and breaking the crate's clippy-clean gate
  (`--all-targets -- -D warnings`). Now plain arrays, reformatted with
  `cargo fmt` (the same file also had pre-existing rustfmt drift); no
  behavioural change, tests unchanged and green.

### Removed

- The unused `jsonwebtoken` dependency (never referenced in `src/` or
  `tests/`). The family auth design has pivoted from RS256 JWT / JWKS
  to cookie sessions + short-lived PASETO v4.public tokens (see
  `agents/share/authentication-sessions.md`); `spec/13-tasks.md` T-8's
  PASETO-verification and blanket-enforcement halves are now delivered
  (see the *Added — auth* sections above); roles + boot-time HTTP key
  fetch remain open.
