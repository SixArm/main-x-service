# Changelog

All notable changes to this crate are documented here.

Format: [Keep a Changelog](https://keepachangelog.com/en/1.0.0/);
versioning: [SemVer](https://semver.org/spec/v2.0.0.html). See also:
[`index.md`](./index.md), [`spec.md`](./spec/index.md), [`README.md`](./README.md).

## [Unreleased]

### Fixed — a merge could overwrite a concurrent edit

- A merge reads both things after it has locked them, so an edit committed while
  it waited is kept. Its history row commits with it. The response shows the survivor as
  stored.
- A `DELETE` on `/api/things` or `/fhir/Device` that waited on another
  delete, or a merge, of the same thing is a `404` and leaves the first deletion time.

### Fixed — an update racing a delete restored the record

- A `PUT` on `/api/things` or `/fhir/Device` that ran while the thing was being
  deleted or merged away brought it back. It is now a `404`.

### Removed — an unused dependency

- `bigdecimal`, which nothing used.

### Changed — `axa` 0.25.0

- Upgraded to `axa` 0.25.0 and `axa-test` 0.16.0. TLS, database connections
  included, runs on `aws-lc-rs`.

### Changed — `axa` 0.20 to 0.24 (AXA-24)

- Also `axa-test` 0.11 to 0.15. No source change was needed.
- Production now refuses to boot with a setting `axa` renamed
  (`DATABASE_URL`, `LOCO_ENV`, `BODY_LIMIT_BYTES`,
  `HEADER_READ_TIMEOUT_SECONDS`, `HTTP_CSP`); before, it was ignored.

### Changed (breaking) — a remote Fluvio broker needs TLS (BUS-4)

- Fluvio connections can now use mutual TLS: `THING_FLUVIO_TLS_DOMAIN`,
  `_TLS_CA_FILE`, `_TLS_CERT_FILE` and `_TLS_KEY_FILE`. A broker that is not
  on loopback and has none is refused, and the relay does not start,
  unless `THING_FLUVIO_ALLOW_INSECURE=true`. Before this, events always
  crossed the network in clear.

### Fixed — record metrics never moved (AUD-M28)

- The `thing` created, updated, deleted and matched counters, the match-score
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
  missed here. New migration, four `thing_search_*` metrics,
  `SEARCH_SYNC_INTERVAL_MS` and `SEARCH_SYNC_BATCH_SIZE`. The first start
  after upgrading reads every thing once.

### Fixed — search after a merge (AUD-G9)

- A merge did not re-index the surviving thing, so it was not found by the
  duplicate's name or identifiers. Run `task search_reindex` once to repair
  things merged before this.

### Fixed — default event topic (AUD-G13)

- The default topic is now `mxi-thing-events`; Fluvio refuses the dots used
  before, so the real-broker relay could not publish with the default.

### Fixed — duplicates missed by name-only candidate selection

- A thing sharing a globally unique identifier (DOI, ISBN, GTIN, …) with a
  new one but not its name was never compared, so the duplicate was not
  flagged. It is now. **Creating a thing with another's identifier now answers
  `409`** (AUD-M16).

### Fixed — duplicates missed among namesakes

- With more than 50 name-search matches, a thing sharing the exact name of
  a new one could be left out and the duplicate not flagged. Every record
  with that name is now compared too, up to 1,000 (AUD-M12).

### Added — `task search_reindex`

- `thing-service task search_reindex` rebuilds the search index from the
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
  (`thing_outbox_*`, AUD-M6).

### Fixed — soft-deleted records were never verified

- `/api/records/verify` skipped every soft-deleted record, so an edit to one,
  or a deletion made directly in the database, went unreported.
- A deleted record whose digests were never restamped on deletion will now be
  reported as mismatched.

### Changed — outbound TLS prefers post-quantum key exchange

- TLS now uses `rustls` on `aws-lc-rs` with `prefer-post-quantum`, so the
  hybrid `X25519MLKEM768` is offered first; a peer without it still gets a
  classical group. PostgreSQL connections are **not** covered:
  `sqlx` still takes `ring`. See
  [post-quantum cryptography](../../spec/post-quantum-cryptography/main-x-service.md). Test: `tests/post_quantum_tls.rs`.

### Fixed — a merge carries the duplicate's data to the survivor

- `POST /api/things/merge` stored the survivor unchanged, so the
  duplicate's identifiers, `alternate_names`, `same_as` and `images`
  survived only in the merge record's JSON snapshot. They are now carried
  across without duplicates, and the duplicate's name becomes an alternate
  name (spec §6.4). Test names are now wholly random, so test things no
  longer trip the create-time duplicate check.

### Fixed — an update does not bring a deleted record back (SEC-B13)

- `PUT /api/things/{id}` on a soft-deleted record answered `200` and the
  record was served again, its deletion undone with no audit row or event. A `PUT` with `"is_deleted": true` also deleted a thing past the delete path's audit and event.
  It is now `404`, and the deletion columns come from the stored row.

### Added — HTTP tests for merge, delete, review decisions and 404s

- `tests/handlers_http.rs`, ported from place: a merge retires the
  duplicate, a self-merge is `422` and an unknown side `404`; the masked
  view, export, per-thing and recent audit, and both integrity verifiers
  answer; a review-queue decision is first-writer-wins, unknown `404`;
  every single-thing endpoint is `404` for an unknown id.

### Fixed — a repeat delete is `404` and keeps the deletion time (SEC-B12)

- `DELETE /api/things/{id}` on an already-deleted record answered `204`,
  re-stamped `deleted_at`, losing when it was really deleted, and emitted a
  second `deleted` event. It is now `404`, and the stored deletion
  time is left alone. `tests/delete_twice.rs`.

### Added — FHIR Device and relay drain tests

- `tests/fhir_crud.rs`, the crate's first FHIR request tests (the
  controller was 31% covered with the DB suite): the `CapabilityStatement`;
  a `Device` create → read → `_id` search → update → delete → `404`; a
  non-JSON body on create and update and an unnamed Device are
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

### Changed — review queue paging (T-19)

- `GET /api/things/review-queue` pages by signed cursor: `?limit=&cursor=`
  and `Link: rel="next"` while more follow, like `GET /api/things`. A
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

- Match evidence ([`agents/share/match-evidence.md`](../../agents/share/match-evidence.md)):
  every scored pair (the `409` body, `check-duplicates`, `match`, the
  batch scan and stored review items) carries the `thing-matcher`
  crate's `evidence` beside the unchanged `score`. Review items store it
  in a new nullable `review_queue.evidence` column (migration
  `2026110900000001_add_review_queue_evidence`). Name value frequencies
  adjust it once the registry holds at least 1 000 records (T-18).

### Changed

- `POST /api/things/deduplicate` takes an optional `auto_merge_threshold`
  (default 0.95) and marks a pair `automerged` only when its score clears
  it **and** its evidence is `proven`; `consistent` and `contradicted`
  pairs stay `pending`. Before, every pair was `pending`. Marking only:
  the scan merges nothing (T-18).

### Security

- `POST /api/things/deduplicate` refuses a `max_candidates` above 1 000
  with `422`. It scores every pair of the records it loads, and had no
  ceiling (T-17).

### Fixed

- Two concurrent merges can no longer both apply. `merge` locks both
  records and checks they are still active before writing; the loser
  answers `409` `merge_conflict` and changes nothing (repo `tasks.md`
  SEC-B5b).
- `POST /api/things/merge` refuses to merge a record into itself, with
  `422`. It used to apply the survivor and then soft-delete the same
  record, so the request deleted it and answered `500` (repo `tasks.md`
  SEC-B5b).
- Masking no longer panics on a value with a multi-byte character.
  `mask_value`, which masks identifier values, cut the string at a byte offset, so a value such as `"€€€€€€"`
  made the masked view, and any masked list or search holding that
  record, answer `500`. It now counts characters (repo `tasks.md`
  SEC-M9).
- A database failure on `GET /api/things` and
  `POST /api/things/deduplicate` answers `500`. Both answered `200`
  with nothing in it, as if there were no things (T-17).
- The outbox relay's ack stamps `published_at` from this process's clock,
  the clock `purge_published` builds its retention cutoff on. It took
  Postgres `CURRENT_TIMESTAMP`, so drift between the two clocks purged
  delivered rows early or kept them late by the drift.

### Fixed — a freshly written record failed `GET /api/records/verify` (INT-V1)

- **Record digests now cover the record as stored.** The write path
  digested the `Thing` the caller sent, then `create` and `update`
  replaced its `created_at`/`updated_at` with the server's clock, and
  Postgres kept microseconds where that clock gives nanoseconds. The
  record verification reassembles was never the record that was hashed,
  so every new or updated thing was reported as tampered, and a real
  edit could not be told from a fresh row. Create, update and merge (the
  survivor) now read the assembled record back on the write's own
  transaction, through the same read `get_by_id` and verification use,
  and stamp all three digests over it with one `UPDATE` that touches
  only the digest columns. Soft-delete (including merge's duplicate)
  re-stamps too, so the tombstone is covered and resurrecting a deleted
  row in SQL is caught; soft-delete now always runs in one transaction.
  `things` has no `updated_at` trigger, so the stamp cannot change what
  it covers. The pre-image format (`t-r1`) is unchanged, as are audit and
  outbox behaviour.
- **Records written before this fix keep their wrong digests** and are
  still reported as mismatched until they are next written.
- New DB test `a_written_record_verifies`: a fresh record with child rows
  verifies, so does an updated one, and a row edited in SQL is flagged.
  It failed before the fix.

### Fixed — `GET /api/audit/verify` checked an arbitrary sample (LG-A1)

- **`GET /api/audit/verify` checks the newest rows** (spec §13 LG-A1,
  repo `tasks.md` LG-A1). It ordered by `id`, a random UUID, so "the
  newest N" was an arbitrary N and a tampered recent row could be
  missed. It now orders by `created_at DESC, id DESC`. Digests are
  unchanged. A new DB test, `tests/audit_verify.rs`, failed before the
  fix and passes after.

### Changed — SeaORM replaced by sqlx

- **Persistence is sqlx with no ORM** (spec §10, §13 T-16;
  `spec/tech-stack/index.md` §5, after place's pilot). All SQL is in
  `src/db/`, as 35 `query!` / `query_as!` / `query_scalar!` literals
  checked at compile time against the committed `.sqlx/`; there is no
  dynamic SQL. `SeaOrmThingRepository` is now `PgThingRepository`, over
  a `sqlx::PgPool`; `src/db/models.rs` holds plain row structs instead
  of SeaORM entities. The SQL of the two integrity-verification
  handlers and of the relay's retention purge moved into `src/db/`.
- **The `migration/` crate is removed.** The same five migrations are
  sqlx's flat `migrations/<version>_<name>.up.sql` / `.down.sql`,
  embedded by `sqlx::migrate!` and recorded in `_sqlx_migrations`
  instead of `seaql_migrations`. `db migrate | down | reset | status`
  and the boot auto-migrate run through `axa::sqlx`. The resulting
  schema is identical (`pg_dump --schema-only` diff). An existing
  database migrated by the old code has no `_sqlx_migrations`, so sqlx
  would try to re-create its tables; there is no deployed data, so
  recreate it. The crate-local `.github/workflows/quality.yml` loses
  its `migration` clippy job.
- `axa` takes its `sqlx` feature instead of `sea-orm`; `sea-orm` and
  `sea-orm-migration` are gone from the tree (400 → 367 unique normal
  dependencies).
- A database error's message is now sqlx's text rather than SeaORM's
  (still `Error::Database`, still `500`); an update or soft delete
  that finds no row says so in this crate's words instead of SeaORM's
  "None of the records are updated". A soft delete stamps `deleted_at`
  and `updated_at` from one clock read instead of two. `db status`
  prints one line per migration to stdout.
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

- **`GET /api/things` pages by signed cursor** (`axa::cursor_pagination`,
  axa's `cursor-pagination` feature) instead of `?limit=&offset=`.
  `?limit=` (default 10, at most 500) sizes a page and `?cursor=` names
  the next one; while more rows follow the response carries
  `Link: rel="next"`. **Breaking:** the `X-Total-Count`, `X-Limit` and
  `X-Offset` headers are gone, and the `ListResponse` body drops its
  `total` field, leaving `{ "results": [...] }`, because a count
  describes rows the caller's policy may hide. A `limit` that is zero,
  unparseable or above 500 is now a `422` coded `invalid_page` rather
  than clamped or defaulted, as is a cursor this service did not sign
  for this query. `offset` is no longer read, and the offset bound and
  its `400` coded `offset_too_large` are removed. New `CURSOR_KEY`
  signs cursors: at least 32 bytes, required in production, random per
  process elsewhere.
- Handlers take `Json`, `Path` and `Query` from `axa::extract` instead of
  axum. A request they cannot read is answered with a problem whose
  `detail` says what was wrong, without quoting what was sent, where
  axum's rejection reached the caller as a bare status. Statuses are
  unchanged. FHIR handlers keep axum's.
- `GET /api/things` takes its paging from `axa::pagination` (axa's
  `pagination` feature) instead of its own clamping, offset check and
  header stamping. Limits, statuses, the `X-Total-Count`/`X-Limit`/
  `X-Offset` headers and the `ListResponse` body are unchanged, and an
  offset past 10 000 is still a `400` coded `offset_too_large`. An
  unparseable `limit` or `offset` now falls back to the default, as
  `agents/share/restful.md` says, where it was a `400`.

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
  the payload itself, and an error is `application/problem+json` with
  `type`, `title`, `status`, `detail`, a lowercase `code` (`not_found`,
  `duplicate_detected`, `validation`, `offset_too_large`, …) and, where
  there is context, `errors` (a duplicate `409` carries its candidates
  there, and a validation `422` its field errors). The validation code
  `validation_error` is now `validation`. A `500` has no `detail` and its
  cause is logged, where the old body sent the database error text.
  Statuses are unchanged, and FHIR errors stay `OperationOutcome`.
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

`keycloak` cargo feature (off by default): the blanket guard and the
`AuthUser` extractor also accept an `Authorization: Bearer <Keycloak access
token>`, verified by `authentication-verifier`'s `keycloak` module and mapped
onto the same `Claims`, so ABAC, masking and audit are unchanged. Configured
by `THING_KEYCLOAK_URL` / `_REALM` / `_AUDIENCES` / `_ROLE_MAP[_FILE]` /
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

### Added — `GET /api/things`, a real collection-list endpoint (T-15)

A live operator walkthrough of thing-front-end-with-svelte had found
that the Things list page showed nothing on load, always, regardless
of how many records exist: this crate had no plain list endpoint
(`GET /api/things` answered `405`), and `SearchEngine::fuzzy_search`/
`search` both return zero hits for the front-end's `q="*"` "list
everything" query — `tokenise("*")` is `[]`. Recorded as spec §13
T-15 with two candidate fixes; landed as the second one, so
`check-duplicates`'s blocking path (which shares the search engine)
needed no re-verification.

`src/api/rest/handlers.rs::list_things` pages
[`ThingRepository::list`] directly — already used internally by
`/things/deduplicate`'s scan and the FHIR search scan, just never
wired to an HTTP route — carrying the family pagination convention
(`agents/share/restful.md`): `?limit=&offset=`, `X-Total-Count`/
`X-Limit`/`X-Offset` response headers, a clamped oversized `limit`,
and a `400` past the SEC-G7 offset bound. Registered on both router
surfaces and the OpenAPI document.

Verified live against a real Postgres: `GET /api/things` (previously
a bare `405`) now returns `200` with the correct headers, `?offset=`
past the bound is `400`, and the original bug was reproduced
unchanged on `/things/search?q=*` to confirm this is a new surface,
not a rewrite of the broken one. `cargo test --lib` 218/218; the
DB-gated suite gains two request-level tests (list enumerates seeded
things with no `q`; the offset bound is enforced) — 5/5 in that file,
20/20 total; `fmt`/`clippy -D warnings`/`deny check`/`msrv`/`bench
--no-run` all clean. See spec §13 T-15 for the full account.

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

### Changed — MSRV bumped to Rust 1.96, undocumented until now

`Cargo.toml` already declares `rust-version = "1.96"` (matching
`ci/msrv.txt`, the repository's **current stable minus two** floor —
`spec/rust-msrv-n-minus-2/index.md`), but no `CHANGELOG.md` entry ever
recorded the bump from the `[0.6.0]` release's declared `1.95`. Found
while working T-6 (below) — the historical `[0.6.0]` entry is left
as-is (it accurately describes what was true at that release, under
the then-current N-3 policy); this entry documents the bump that
happened after it. Same underlying drift pattern already fixed in
course-service (T-29) and authentication-verifier (AV-3), but a
different shape here: those two crates' stale claim was still in
`[Unreleased]` (so correcting it in place was honest); this crate's
stale claim is under an already-dated, already-released heading, so
rewriting it would misstate history — a new entry is the right fix.

### Added — spec-drift CI guard (T-6)

Copy-adapted `scripts/spec-drift-check.sh` + `.github/workflows/
spec-drift.yml` + `.spec-allow` from the person-service reference
(the same discipline person-matcher/worker-matcher/place-matcher/
event-matcher already carry): fails a PR that changes
`src/matching/**` or `src/models/thing.rs` without also updating
`spec/`, unless the change matches a `.spec-allow` pattern. Verified
against real commits (not by inspection): a code-only change to
`src/models/thing.rs` exits non-zero; adding a `spec/` edit exits `0`.
That exercise found and fixed a real latent bug in the copied script:
`grep -Ev` over an all-comment `.spec-allow` (its documented steady
state) exits `1`, which under `set -e -o pipefail` silently aborted
the script before its intended FAIL message — `(grep … || true) |
paste …` fixes it. The workflow file documents intended CI wiring
(this repo's root `ci.yml` is what GitHub Actions actually runs for a
nested subcrate `.yml`); it is not itself live CI. See spec/13-tasks.md
T-6.

### Added — persist and serve the review-queue `score_breakdown` (T-12)

`POST /api/things/deduplicate` always wrote `score_breakdown: None` on
every stored review-queue row even though the `MatchResult` computed
for each pair carries a real per-component breakdown, and the wire
type `ReviewQueueItem` had no `score_breakdown` field to carry one —
so the `JSONB` column the 2026-07-19 migration already declared went
unused. `MatchBreakdown` now derives `Serialize`; the scan persists it
verbatim, and `ReviewQueueItem` (both the scan response and
`GET /api/things/review-queue`) now returns it. New
`tests/review_queue_score_breakdown.rs` (DB-gated) round-trips a scan
and asserts the breakdown matches the matcher's own component scores.
See spec §13 T-12.

### Security — mask sensitive fields on `check-duplicates` / create's `409` candidates (T-13)

`GET /api/things/search` already honoured `?mask_sensitive=`, but
`check_duplicates`/`find_candidates` returned the full, unmasked stored
record on both `POST /api/things/check-duplicates` and the `409` body
`POST /api/things` returns on a duplicate hit — a caller who cannot see
a thing's full record via `GET` could still recover it by posting a
near-duplicate probe (`agents/share/security.md` invariant 5).
`find_candidates` now takes a `mask_sensitive` flag and redacts each
candidate via the existing `mask_thing` when set; `check_duplicates`
and `create_thing` each accept a matching `?mask_sensitive=` query
parameter (default `false`, same as `search`), so create's own `409`
body honours the flag the caller's create request carries.
`match_thing` is deliberately left unmasked — a `/match` caller
supplies the probe explicitly to compare it, so there is no hidden
record to protect there. See spec §13 T-13.

### Security — GTIN/ISBN/ISSN check-digit verification (T-14)

`validate_gtin`/`validate_isbn`/`validate_issn` previously checked only
length and character class, explicitly documenting "the check digit is
not verified" — so a mistyped or transposed identifier persisted as
valid, and since `thing-matcher`'s deterministic short-circuit fires on
any shared `(property_id, value)` pair, two different physical items
sharing a mistyped GTIN could spuriously match. Added
`gs1_mod10_check_digit_is_valid` (GTIN-8/12/13/14 and ISBN-13, adapted
from the sibling `place-service`'s `gln_is_valid`, generalised from a
fixed 13 digits to any length) and `mod11_check_digit_is_valid`
(ISBN-10 and ISSN, `X` = 10), wired into all three validators. Two
pre-existing test fixtures were checksum-invalid once verification was
added and are now real, checksum-valid identifiers: the dashed ISBN-10
fixture (`0-141-43951-9` → `0-141-43951-3`, the real check digit for
that book) and a GTIN-8 fixture (`12345678` → `12345670`). New unit
tests pin a valid id and a single-digit-transposed invalid one for each
of ISBN-10/ISBN-13/ISSN/GTIN-8/GTIN-13. See spec §5.4 and §13 T-14.

### Changed — `ThingMatcher` trait (T-2)

The concrete matcher facade, formerly `struct ThingMatcher`, is renamed
`ProbabilisticMatcher` (matching the sibling `event-service`/
`worker-service` naming convention). A new `ThingMatcher` trait
(`score`/`is_match`/`threshold`) is implemented for it, and
`AppState::matcher` is now `Arc<dyn ThingMatcher>` rather than
`Arc<ProbabilisticMatcher>`, so an alternative scorer (ML-based,
embedding-based, …) can be substituted with no handler change — every
call site already went through the three trait methods, never the
struct directly. Two new unit tests
(`matching::tests::probabilistic_matcher_implements_thing_matcher`,
`matching::tests::trait_score_matches_the_free_function`) prove the
trait object behaves identically to a direct `compute_match` call.

### Added — real OpenTelemetry OTLP export (T-11, PRO-H12 slice 3 of 7)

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
  dev-dependency, same as PRO-H9's three crates and place's slice
  (PRO-H12 slice 2): this crate already declares `tonic = "0.12"` +
  `tonic-build` in anticipation of the still-open T-3 (gRPC
  implementation), and a declared-but-code-unused dependency collides
  with an unrenamed dev-dependency the same way a genuinely used one
  does.
- `tests/otlp_export.rs` + `tests/otlp_middleware.rs` +
  `tests/otlp_collector/` (ported from place) prove real export
  against a real in-process gRPC listener. Verified independently:
  `cargo fmt --check`, `cargo clippy --all-targets -D warnings`,
  `cargo deny check`, the MSRV check, and `cargo bench --no-run` all
  clean; `cargo test --lib` 205/205 (was 197, +8 new); `cargo test
  --test otlp_export --test otlp_middleware` 4/4. See spec §13 T-11.

## [0.6.0] - 2026-08-27

### Added — declared MSRV (Rust 1.95)

- `Cargo.toml` now declares `rust-version = "1.95"`, the repository's
  **current stable minus three** floor
  (`spec/rust-msrv-n-minus-3/index.md`). Sourced from `ci/msrv.txt` and
  enforced by `scripts/ci-check.sh msrv`, which asserts the declared
  value matches that file and then compiles the crate — `--all-targets`,
  so benches and tests count — against the 1.95 toolchain. Behaviour is
  unchanged; what changes is that the floor is now a checked claim
  rather than an unstated assumption.

### Fixed — `POST /api/things` demanded server-owned fields (QA-SERVER-FIELDS)

- **The JSON extractor required `id`, `is_deleted`, `created_at`,
  `updated_at`, `alternate_names`, `identifiers`, `images`, and
  `same_as` on the wire**, even though the server owns every one of
  them. A hand-written create body (the way a real API client writes
  one) omitting any of them was refused with `422 missing field …`
  before the handler, validation, or the repository ever ran —
  demanding a value it then ignored or discarded. Same defect, same
  fix, as the event service's `created_at`/`updated_at` fix
  (2026-08-01): every server-managed field is now `#[serde(default)]`.
  `name` — the one field the server does not own — is also
  `#[serde(default)]` now, so an omitted `name` reaches the normal
  `validate_thing` path (`422 validation_error`) instead of being
  turned away by the extractor's generic "missing field" error.
- **Making the fields optional alone would have been a new bug**: an
  omitted `id` defaults to the nil UUID, and the repository previously
  persisted whatever `id`/`created_at`/`updated_at` the domain value
  carried verbatim rather than overwriting them — so a second
  hand-written create would have collided on the same nil primary key,
  and an omitted timestamp would have stored the Unix epoch. Fixed
  alongside: `create_thing` mints a fresh id whenever the wire value is
  nil (mirroring the event service's existing pattern), and the
  repository now stamps `created_at`/`updated_at` to "now" on insert
  (preserving `created_at` and refreshing `updated_at` on update)
  rather than trusting the passed-in domain value.
- New DB-gated regression suite `tests/api_integration_test.rs`: a
  minimal hand-built create body succeeds and reads back a fresh id,
  ~now timestamps, and empty collections; two consecutive hand-written
  creates mint distinct ids rather than colliding; an omitted `name`
  still fails, but via `validation_error`, not the JSON extractor.
  Found alongside the same defect in the place service (both surfaced
  while writing place's auth activation proof, whose payload is built
  by serializing `Place::new`/`Thing::new` rather than by hand for
  precisely this reason — `tests/enforcement.rs`'s comment is now
  updated to reflect the fix).

  Suite: 3/3 new + crate-wide green vs Postgres 18 (`scripts/ci-check.sh test-db`).

### Added — Durable event bus, real-broker sink (BUS-3, 2026-08-03)

`FluvioSink` (`src/relay.rs`) — the Phase-3 relay's real-broker
`EventSink`, ported from the case-service reference (BUS-1), behind
this crate's own `fluvio` Cargo feature (off by default; `fluvio`
0.50). One producer per topic, partitioned by record `pid` per
`agents/share/event-bus.md` §7. New env vars: `THING_FLUVIO_ENDPOINT`
(unset ⇒ unchanged `LoggingSink` default) and `THING_EVENT_TOPIC`
(default `mxi.thing.events`). An endpoint configured without the
`fluvio` feature refuses to start the relay rather than silently
falling back to `LoggingSink` — that fallback would mark outbox rows
`published_at` without ever reaching the broker the operator asked
for. `compose.fluvio.yaml` + `Dockerfile.fluvio-cli` provision a local
SC+SPU broker for opt-in manual runs (not part of any automated CI
stage); `tests/fluvio_relay.rs` is a feature-gated, `#[ignore]`d
live-broker round-trip (using this crate's own `DATABASE_URL`-direct
DB-gated-test convention, not case's `loco_rs::testing` harness),
verified by compiling under `--features fluvio` rather than an actual
execution (no broker is stood up in this repo's CI). No
`compliance/soup.tsv` exists in this crate, so no SOUP register update
applies.

### Changed — loco-rs 1.0.1 (2026-08-02)

- **loco-rs 0.16.4 → 1.0.1**: sea-orm 1.1 → 2.0, sea-orm-migration →
  2.0, sea-query → 1.0. Feature renames applied: `auth_jwt` → `auth`,
  `bg_pg` → `worker`.
- **4 raw `Statement` call sites** in `src/db/review_queue.rs` move to
  the `_raw` variants — this crate's only hand-rolled SQL.
- A `useless_conversion` in `src/db/outbox.rs` from a now-redundant
  `.into()`.
- No `EntityTrait`-import gap (`db/models.rs` glob-imports the sea-orm
  prelude per-module, unlike person/place), no `BigDecimal`, no
  `DatabaseConnection::Disconnected`, and the one table already keys
  on `i64` — the smallest fallout of any person-style crate so far.
- No behavioural change; verified with the full DB-gated suite (3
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
- **`spawn_key_refresh`** re-fetches `THING_PASETO_KEYS_URL` every
  `THING_PASETO_KEYS_REFRESH_SECS` (default 3600; `0` disables; a no-op
  when the URL is unset). A failed fetch **keeps the current key set** —
  a transient auth-service outage must not lock every caller out.
- **`policy()` is a `ReloadablePolicy`**, with `reload_policy()` and
  **`spawn_policy_watcher`** polling `THING_ABAC_POLICY_FILE`'s mtime
  every 15 s; a malformed edit falls back to the built-in default rather
  than leaving the service unprotected.
- **`tests/enforcement.rs`** — the activation proof, in its own binary
  because the auth `OnceLock`s are process-wide, and carrying its own
  minimal router builder because this crate has no HTTP test harness.
  With `THING_REQUIRE_AUTH=1` over the **production** router: public paths
  stay open, a protected read and write without a token are `401`, a
  malformed bearer is `401` (not a 500), a valid token with no
  attributes reads `200` and writes `403`, and `access=write` creates.
- New environment variable: `THING_PASETO_KEYS_REFRESH_SECS`. New
  dev-dependencies: `serial_test`, `tower`.


### Added — row-level integrity digests + verify endpoints (2026-07-28)

Third of the eight `*_REQUIRE_AUTH`-family crates to gain tamper
evidence, and the first `api/rest`-shaped one whose records span
several tables.

- **`src/compliance/mac.rs`** — SHA-256, SHA-3, and (when a key is
  configured) a keyed MAC over the **assembled** record — not just the
  root `things` row. A thing's `identifiers` live in a child table and
  are exactly the kind of field worth editing quietly (it is what a
  downstream system matches on), so the digest is recomputed from a
  full repository read, not the row alone. Stamped in `to_active`,
  the single place both `create` and `update` build their active
  model through, so no write path can forget to re-digest.
- **`src/compliance/record_integrity.rs`** / **`audit_integrity.rs`**
  — the verification side: reassemble each record (or audit row),
  recompute its digests, and name any row whose stored digest no
  longer matches its content.
- **`GET /api/records/verify`** and **`GET /api/audit/verify`**
  (`?limit=`, capped at 1000 — lower than the JSONB-shaped services'
  10000 cap, since each row here costs a repository read, not a single
  JSONB fetch) expose the check over HTTP. Landed the same day as a
  same-day follow-up ("Make every integrity verification reachable")
  that swept for the same defect class already fixed twice elsewhere
  and mounted both handlers.
- Digests are written even when no MAC key is configured — the
  unkeyed SHA-256/SHA-3 pair is the only integrity a default
  deployment's audit rows have.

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
- `GET /api/things/review-queue[?status=&limit=]` — list the stored
  queue (newest first, cap 500).
- `POST /api/things/review-queue/{id}/decision`
  (`{"status": "confirmed" | "rejected"}`) — decide a `pending` item;
  first-writer-wins in SQL, `404`/`422` on unknown/already-decided.

### Fixed

- 2026-07-19 — dedup-report drift: `POST /api/things/deduplicate` now returns the family's
  person/worker-shaped report (see the place service entry — same
  change): counts + `auto_merged` + `queued_for_review` +
  `review_items[]` incl. `detection_method` and lowercase `status`
  wire tokens. Serde pin added.

### Security

- **SEC-M1: input-size caps on the `Thing` payload.** The validator
  enforced format/required rules but capped no field's *size*, so a single
  multi-megabyte text field or a huge array could be a CPU/memory `DoS`
  against the matcher's O(n·m) string / Jaccard scoring, amplified across
  the `check-duplicates` / `deduplicate` scan. `validate_thing` now also
  bounds every scalar text field (`MAX_TEXT_LEN = 1024`: `name`,
  `description`, `disambiguating_description`, `additional_type`, `url`,
  `main_entity_of_page`, `owner`, `subject_of`, `potential_action`),
  string-array cardinality + per-entry length (`MAX_ARRAY_LEN = 256` /
  `MAX_ITEM_LEN = 512`: `alternate_names`, `images`, `same_as`), and the
  `identifiers` cardinality + each identifier's `value` / `name` / `url` —
  field-scoped `422`s *before* persist/match. Factored into
  `thing_size_caps` / `cap_*` helpers. Unit tested.

- **SEC-G5: blanket guard is now guard-all (deny-unless-public).** The
  `enforce` decision previously only gated paths under `/api` or `/fhir`,
  silently allowing any out-of-prefix route (e.g. `/`, `/admin`) through
  with no token when enforcement was on. It now denies every path except an
  explicit public allow-list (`is_public_path`: `/_health`, `/_ping`,
  `/api-docs/openapi.json`, `/swagger-ui*`, `/metrics.prom`, `/api/health`,
  `/fhir/metadata`). The now-unused prefix helpers (`API_PREFIX`,
  `FHIR_PREFIX`, `GUARDED_PREFIXES`, `is_guarded_path`, `PUBLIC_API_PATHS`)
  were removed.
- **SEC-G6: trailing-slash normalisation in `derive_action`.** A trailing
  slash (`/api/things/merge/`, `//`) no longer downgrades a destructive
  named POST (`/merge`, `/deduplicate`, `/import`) to `Write`, which would
  have let a non-admin `access=write` caller reach a destructive op; the
  path is `trim_end_matches('/')`-normalised before the suffix check so it
  stays `Destructive`.

- **SEC-B6: relay claims outbox rows with `FOR UPDATE SKIP LOCKED`.** The
  Phase-3 relay drained via a plain unlocked `SELECT … WHERE published_at IS
  NULL`, so with more than one instance every relay would **double-ship** the
  same rows. `drain_once` now runs in a transaction and `unpublished` claims
  rows with `FOR UPDATE SKIP LOCKED` (a second relay skips locked rows; the
  lock releases on commit). Delivery stays at-least-once (consumers dedupe on
  `event_id`).

### Added — authz: ABAC policy authorization inside the blanket guard

- ABAC authorization landed (spec §13 T-4, the final sub-item —
  supersedes the earlier roles sketch; family contract:
  `agents/share/authorization-attributes.md`). When
  `THING_REQUIRE_AUTH` is on, a verified PASETO token is further
  checked by the shared policy engine in `authentication-verifier`
  0.3: the request's action is derived from the HTTP method plus the
  crate's destructive named POSTs (`auth::DESTRUCTIVE_POST_SUFFIXES`
  — `/merge`, `/deduplicate`, `/import`), and the policy is evaluated
  over the token's new `attrs` claim, first-match-wins, defaulting to
  allow-read / deny-mutation.
- New env vars `THING_ABAC_POLICY` (inline JSON) and
  `THING_ABAC_POLICY_FILE` (path), read once at `AppState`
  construction by the new `auth::policy_from_env` (restart to
  change); unset or unparsable ⇒ `tracing::warn!` + the built-in
  default policy (`svc=true` ⇒ everything; `access=admin` ⇒
  destructive+write; `access=write` ⇒ write) — the service always
  boots.
- `auth::enforce` now takes the HTTP method and the policy and
  returns `403` (with the deciding-rule reason) for a valid token the
  policy denies; `401` remains missing/bad credential. `AppState`
  carries the policy (`policy: Arc<Policy>`) alongside the verifier
  and the `require_auth` flag.
- DB-free unit tests pin the family §7 matrix: action derivation,
  empty-`attrs` read-only default, `access=write` / `access=admin` /
  `svc=true` tiers, deny-beats-later-allow, 401-vs-403, bad-policy
  fallback.
- Flag off ⇒ behaviour-neutral: no authn and no authz, exactly as
  before.

### Added — boot-time HTTP fetch of the PASETO key set (2026-07-04)

- Boot-time key-set fetch landed (the fetch part of spec §13 T-4;
  family contract shared with the sibling services). New env var
  `THING_PASETO_KEYS_URL`: when set (non-blank), `App::after_routes`
  calls the new `state::boot_verifier` (async), which fetches the
  key-set JSON once via `Verifier::from_paseto_keys_url` — the
  `authentication-verifier` path dep now enables its `fetch` feature.
  A successful fetch **wins** over any `THING_PASETO_KEYS` env value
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

### Added — offline PASETO v4.public bearer verification

- Peer-side bearer-token verification landed (the verification part of
  spec §13 T-4), per the family-wide design in
  `agents/share/authentication-sessions.md` §5: a new `AuthUser`
  extractor and `GET /api/whoami` endpoint (`src/api/rest/auth.rs`)
  verify **PASETO `v4.public`** (Ed25519) bearer tokens offline —
  signature, footer `kid`, `iss`, `aud`, `exp` — via the monorepo
  `authentication-verifier` 0.2 path dependency. No shared secret, no
  per-request introspection hop.
- The verifier is built from the environment at boot:
  `THING_PASETO_KEYS` (the Ed25519 key set the auth service publishes
  at `/.well-known/paseto-keys`), `THING_TOKEN_ISSUER` (default
  `authentication-service`), `THING_TOKEN_AUDIENCE` (default
  `main-x-service`). Absent/blank/unparseable key set ⇒ empty key set:
  every token is rejected but the service still boots.
  `AppState::with_verifier` swaps in a replacement (e.g. one built from
  a freshly fetched key set).
- New DB-free unit tests in `src/api/rest/auth.rs` mint `v4.public`
  tokens in-process (throwaway Ed25519 key via `rusty_paseto` +
  `ed25519-dalek` dev-deps) and pin valid / missing / non-bearer /
  expired / tampered / no-key outcomes.
- Blanket `/api/*` enforcement has since landed default-off (see the
  next section); roles + published-key HTTP fetch remain open in spec
  §13 T-4.

### Added — blanket `/api/*` auth enforcement (default-off, 2026-07-04)

- The enforcement remainder of spec §13 T-4, per the family contract
  in `agents/share/jwt-enforcement.md`: a pure `auth::enforce`
  decision plus the `auth::require_auth_mw` Axum middleware require a
  valid PASETO `v4.public` bearer token on every `/api/*` route when
  `THING_REQUIRE_AUTH` is truthy (`1`/`true`/`yes`/`on`,
  case-insensitive via `auth::parse_bool`; anything else including
  unset/blank ⇒ off — the default, so behaviour is unchanged until a
  deployment opts in). The flag is read once at `AppState`
  construction (`auth::require_auth_from_env`, carried as
  `AppState::require_auth`); restart to change.
- Public allow-list (`auth::PUBLIC_API_PATHS`): `/api/health` stays
  public inside the enforced prefix; root-level `/_health`, `/_ping`,
  `/api-docs/openapi.json`, `/swagger-ui*`, and `/metrics.prom` sit
  outside the `/api` scope and are never gated (segment-aware prefix
  check, so `/api-docs` is not mistaken for `/api/...`).
- Wired on **both** router surfaces via
  `axum::middleware::from_fn_with_state` — the hand-written
  `create_router` and the loco router in `App::after_routes` — inside
  the CORS layer so preflight requests are still answered.
- New DB-free unit tests in `src/api/rest/auth.rs` pin the full
  matrix: off + no token ⇒ pass; on + public / out-of-scope paths ⇒
  pass; on + protected + no token ⇒ `401`; on + valid token ⇒ pass;
  on + expired / tampered ⇒ `401`; plus the lenient `parse_bool`
  flag-parser semantics.
- Still open in spec §13 T-4: roles (editor / read-only / service)
  and fetching the published Ed25519 key set over HTTP at boot.

### Added — matcher bridge

- New `src/matching/adapter.rs` exposing
  `to_matcher_thing(&service::Thing) -> thing_matcher::Thing`.
  Projects the schema.org-shaped service record into the matcher
  crate's builder shape: 1:1 mapping for `name`, `description`,
  `disambiguating_description`, `url`, `main_entity_of_page`,
  `owner`, `alternate_names`, `same_as`; singular `additional_type`
  / `subject_of` become first entries of the matcher's list fields;
  first `images` entry becomes the matcher's single `image`;
  identifiers map via `map_identifier_property` to schema.org
  canonical tokens (`doi`, `isbn`, `issn`, `gtin`, `sku`, `mpn`,
  `serialNumber`, `uri`, `uuid`; `Custom(s)` passes through
  verbatim); registry-only fields are dropped.
- `src/matching/mod.rs` now re-exports the sibling `thing-matcher` crate
  as `matcher_lib`, so callers can reach `MatchingEngine`,
  `MatchConfig`, `MatchResult`, `MatchBreakdown`, `Confidence`, and
  every public matcher type without taking a separate dependency.
- Field-routing rules are inline-documented in `adapter.rs` and
  pinned by `tests/duplicate_detection.rs`.

### Added — tests

- New `tests/duplicate_detection.rs`. Black-box bridge tests that
  drive service records through `to_matcher_thing` and assert on
  the canonical `MatchingEngine::match_things` output. Covers
  identical clones, name typos (Jaro-Winkler), deterministic
  short-circuits (DOI / ISBN / UUID), negative cases
  (unrelated records, same name + different ISBNs), per-adapter field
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
  (`thing_created_total` / `_updated_total` / `_deleted_total` /
  `_matched_total`, labeled `http_requests_total`) and histograms
  (`http_request_duration_seconds`, `thing_match_score`,
  `thing_search_duration_seconds`).
- **Prometheus metrics endpoint `GET /metrics.prom`.** The previously
  dead `src/metrics.rs` registry is now actually scraped: a new
  `handlers::metrics_prom` handler renders `thing::metrics::METRICS`
  in text-exposition format (`text/plain; version=0.0.4`), served at
  the application **root** path `/metrics.prom` (not under `/api`) so
  a default Prometheus scrape config (`metrics_path: /metrics.prom`)
  finds it. Wired both as a loco controller group
  (`api::rest::metrics_routes`, registered in `App::routes`) and on the
  hand-written Axum router (`create_router`), and added to the
  `OpenAPI` document under a new `observability` tag. The `thing_*`
  counters (`thing_created_total` / `_updated_total` / `_deleted_total`
  / `_matched_total`) and the latency/score histograms are now
  externally observable. New DB-free tests pin the `/metrics.prom`
  `OpenAPI` path and the root loco-route binding (`api::rest::tests`).
  Brings parity with the older Axum services, which already expose
  Prometheus metrics.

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

- The thing-matcher crates.io 0.3.0 API drift (Sweden personnummer
  renamed from `se_personnummer` to `se_workernummer`,
  `united_kingdom_national_health_service_number` shortened to
  `uk_nhs_number`) is now caught at the matcher level by each
  matcher's `tests/adapter_contract.rs` — see the matcher
  CHANGELOG.

### Removed

- The unused `jsonwebtoken` dependency (never referenced in `src/` or
  `tests/`). The family auth design has pivoted from RS256 JWT / JWKS
  to cookie sessions + short-lived PASETO v4.public tokens (see
  `agents/share/authentication-sessions.md`); the still-pending auth
  task in `spec/13-tasks.md` T-4 now targets PASETO verification via
  the `authentication-verifier` crate.
