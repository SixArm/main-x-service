# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Security — wards were open to callers who may not read or change them

With `PATIENT_FLOW_REQUIRE_AUTH` on:

- Creating or updating a ward or bay, and creating a bed, now takes the
  record-level write decision on the ward, or answers `403`. A new ward is
  decided on its own attributes; a ward update on the ward both as stored and as
  it would become. Creating a site takes the decision with no ward. A caller who
  must read masked can do none of these.
- `GET /api/wards/{pid}` and `GET /api/beds/{pid}` are `403` for a caller who may
  not read the ward, and `GET /api/wards` leaves the ward out.
- The eligible beds of a request, and their count on the demand board, leave out
  beds on wards the caller may not read.
- `GET /api/at-a-glance` and `GET /api/capacity/metrics` leave those wards' rows
  out. The site tiles still count the whole estate.

### Security — audit and event feeds

- `GET /api/audits/recent` and `GET /api/events/recent` were open to any
  signed-in caller. With `PATIENT_FLOW_REQUIRE_AUTH` on they now need an
  allow for `destructive` (`svc=true` or `access=admin` by default), or
  answer `403`.
- A caller who must read masked now gets audit snapshots without names,
  alerts, organisms, notes or override reasons, and events without `name`.

### Security — `mask:<group>` was ignored

- An obligation such as `mask:identity`, or a malformed `mask:`, returned the
  record unmasked and allowed writes. Either is now the full mask.

### Fixed — deleting a bed stranded its patient

- An occupied or reserved bed is no longer deleted (`422`), nor is a site,
  ward or bay that still has children. Before, the patient could not be
  moved or discharged afterwards.
- Deleting a ward, bay or bed now takes the ward's record-level write
  decision, and creating one checks its parent under a lock.

### Fixed — concurrent changes to one stay

- Each change now locks the stay and checks its status, bed and infection
  flags under the lock. Before, two at once could alter a discharged stay,
  or miss a new infection flag and skip the deep clean.

### Fixed — one person could hold two active stays

- A second admission is `422`, however the person's UUID is spelled.
  Readmission after discharge works. Existing double stays are not repaired.

### Changed — `axa` 0.25.0

- Upgraded to `axa` 0.25.0 and `axa-test` 0.16.0. TLS, database connections
  included, runs on `aws-lc-rs`.

### Changed — `axa` 0.20 to 0.24 (AXA-24)

- Also `axa-test` 0.11 to 0.15. No source change was needed.
- Production now refuses to boot with a setting `axa` renamed
  (`DATABASE_URL`, `LOCO_ENV`, `BODY_LIMIT_BYTES`,
  `HEADER_READ_TIMEOUT_SECONDS`, `HTTP_CSP`); before, it was ignored.

### Added — OTLP export (AUD-M8)

- Spans and request durations export over OTLP/gRPC when `OTLP_ENDPOINT`
  is set, and responses carry a `traceparent`.

### Fixed — releasing or closing a reserved bed kept its request (AUD-M23)

- The request stayed `allocated`, so the bed could be allocated again and
  the first patient still admitted into it. The request now returns to
  `open` with no bed (`bed_request_reopened`, audited and emitted).
  Requests already left `allocated` this way are not repaired.

### Fixed — a reserved bed could take another patient (AUD-G11)

- An admission that named no bed request went into a `reserved` bed, and a
  transfer moved any patient into one. Both are now `422`, so an
  allocation and a direct admission racing for one bed no longer both
  succeed. A transfer into the patient's own reserved bed fulfils the
  request, which was left `allocated` before.
- A manually held bed (`transition: allocate`, no bed request) now has to
  be released before anyone is admitted to it.
- Tests: `tests/requests/reservations.rs`, `tests/write_set.rs` (a refused
  request changes no row; an accepted one writes its audit and outbox rows).

### Security — kiosk device identity (AUD-G8)

- A token with `device=kiosk` may read a ward whiteboard only, and gets it
  masked without `?masked=1`.

### Added — a container image

- `Dockerfile`, built from the repository root (AUD-M5). There was none.

### Changed — outbound TLS prefers post-quantum key exchange

- TLS now uses `rustls` on `aws-lc-rs` with `prefer-post-quantum`, so the
  hybrid `X25519MLKEM768` is offered first; a peer without it still gets a
  classical group. PostgreSQL connections are **not** covered:
  `sqlx` still takes `ring`. See
  [post-quantum cryptography](../../spec/post-quantum-cryptography/main-x-service.md). Test: `tests/post_quantum_tls.rs`.

### Added — infection-flag and audit tests

- `tests/requests/infection_flags.rs`: an open transmissible flag refuses a
  transfer to an ordinary bed, and once cleared the move succeeds; a flag
  clears once and only through its own stay; the clear is in the flag's
  audit trail and the ward-scoped handover query.

### Added — demand board and cancellation tests

- `tests/requests/bed_requests.rs`: open requests list emergency, urgent,
  routine with a live eligible-bed count; cancelling an allocated request
  releases its reserved bed; an open request cancels too; a second cancel
  is `422` and an unknown request `404`; cancelled requests count no
  eligible beds.

### Added — bed transfer tests

- `tests/requests/transfers.rs`: a transfer relocates the stay, occupies
  the new bed and vacates the old one; an unknown reason, an override with
  no stated reason, the current bed as destination, a vacated bed awaiting
  cleaning, and an unknown stay are refused (the transfer handler was the
  largest uncovered path in the crate, at 84.73% overall).

### Fixed — patients and staff resolve to names, not URNs

- The display-name lookup read only string `display_name` / `name` /
  `title` fields, but person and worker answer with `name` as an object
  (`{"family": …, "given": […]}`), so every patient and staff member was
  shown as a bare `EntityRef` URN. The object is now rendered as given
  names then family; place and organization, which answer with a string,
  are unchanged.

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

### Fixed

- **`updated_at` now moves on every update** (PF-U1). No statement set
  it and there is no trigger, so it always equalled `created_at`. Every
  `UPDATE` in `src/models/` sets `updated_at = now()` in the SQL,
  soft deletes and the outbox ack included.
- **Concurrent same-day `Red2Green` POSTs no longer answer `409`**
  (PF-R1). `POST /api/stays/{pid}/red-green` read today's row and then
  inserted it, so a second POST that had also read nothing broke the
  `red_green_stay_day` index. It is one
  `INSERT … ON CONFLICT (stay_pid, day) DO UPDATE` now, in the same
  transaction as its audit and outbox rows; the response is still the
  day's row, and the later write wins. `red_green_days::Model::insert`,
  `reclassify` and `for_stay_on` are replaced by `upsert`.
- **`config/production.yaml` is gone** (PF-C1): loco-era YAML that axa
  never read. The edition spec and the tests' `#[ignore]` notes no longer
  describe `config/*.yaml`.
- **README and `deny.toml` brought up to date** (PF-D1): 75 unit tests
  (not 64) and 12 DB tests; the 12 advisory ignores, none of which
  matched anything on this tree, are removed.
- **The outbox relay poll is pinned** (PF-O1). `unpublished` /
  `mark_published` stay, for the outbox → Fluvio relay the spec
  describes; no relay runs yet. A DB test proves a second relay does not
  see rows the first holds (`FOR UPDATE SKIP LOCKED`).

### Changed — SeaORM replaced by sqlx

- **Persistence is sqlx with no ORM** (`../spec/tasks.md` PF-T26;
  repo `spec/tech-stack/index.md` §5). All SQL is in `src/models/`, as
  73 `query!` / `query_as!` / `query_scalar!` literals checked at
  compile time against the committed `.sqlx/`; there is no dynamic SQL
  and no `ci/sql-allowlist.txt` entry. The queries the topology, stay,
  bed-request and board controllers, the seed task and `App::truncate`
  built themselves moved into one module per table, each with a plain
  `Model` row struct in place of the SeaORM entity. The whiteboard's
  `IN` lists are `= ANY($1)`; an empty list still matches nothing.
- **The `migration/` crate is removed.** Its five migrations were
  SeaORM schema-builder Rust (four through axa's `create_table`, one
  already SQL); they are now plain SQL in sqlx's flat
  `migrations/<version>_<name>.up.sql` / `.down.sql` layout, written from
  a `pg_dump --schema-only` of the database the old code built, in the
  same order. They are recorded in `_sqlx_migrations` instead of
  `seaql_migrations`, and the schema is otherwise identical (a second
  `pg_dump` diff is empty). A database the old code migrated has no
  `_sqlx_migrations`, so recreate it.
- `axa` takes its `sqlx` feature instead of `sea-orm`, so `ctx.db` is a
  `sqlx::PgPool`; `sea-orm` and `sea-orm-migration` are gone (291 → 252
  unique normal dependencies). `chrono` names its own `serde` feature,
  which SeaORM used to turn on. Every row serializes exactly as before,
  `beds.virtual` included (still `is_virtual` on the wire).
- Library API: `models::ModelError` / `ModelResult` replace axa's
  SeaORM-only ones and convert into the same `axa::Error`, so a missing
  row is still `404` and a broken constraint still `409`. Helpers take an
  `axa::sqlx::Db` instead of a `ConnectionTrait`, and
  `streaming::emit_on` likewise; handlers pass `&mut *txn`, so the
  change, its audit row and its outbox row still share one transaction.
  `controllers::topology::persist_outcome` takes a `&mut PgConnection`.
- Partial `PUT` updates (ward, bay, stay) are one `UPDATE` with
  `COALESCE($n, col)` per field, so a field left out stays as it was, as
  with SeaORM's `ActiveModel`. One difference: an empty update body now
  runs an `UPDATE` that changes nothing, where SeaORM skipped the
  statement and re-read the row. The response is the same. An update or
  soft delete that matches no row is still an error (`500`); SeaORM
  called it "record not updated", sqlx "no rows returned".
- Bed locks are still `SELECT … FOR UPDATE` inside the handler's
  transaction, and the unused relay poll is still `FOR UPDATE SKIP
  LOCKED`.
- `db status` prints one tab-separated line per migration to stdout
  (SeaORM logged it). `db reset` and the test boot recreate the schema
  with `axa::sqlx::dangerously_recreate` in place of SeaORM's `fresh`.
- `database.enable_logging` no longer reaches the driver: a plain sqlx
  pool logs each statement at `DEBUG` (target `sqlx::query`) and a slow
  one at `WARN`.
- `[profile.release.build-override] strip = false`: with stripping on,
  macOS cannot load the stripped `sqlx-macros` dylib and a release build
  fails. The shipped binary is unchanged.

### Changed

- The seed task runs only in development or test
  (`Task::development_only`). axa refuses it anywhere else, so made-up
  records cannot reach a real database.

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
  `x-powered-by` is gone. The ward board keeps its `ETag`, which it has always
  handled itself.

### Changed

- MSRV raised 1.96 → 1.97 (current stable 1.99 minus two; `ci/msrv.txt`).

### Added — optional Keycloak bearer acceptance; PASETO is now a feature (KC-1, PF-T25, 2026-09-29)

`keycloak` cargo feature (off by default): the blanket guard and the
`AuthUser` / `MaybeAuthUser` extractors also accept an
`Authorization: Bearer <Keycloak access token>`, verified by
`authentication-verifier`'s `keycloak` module and mapped onto the same
`Claims`, so ABAC, masking and audit are unchanged. Configured by
`PATIENT_FLOW_KEYCLOAK_URL` / `_REALM` / `_AUDIENCES` / `_ROLE_MAP[_FILE]` /
`_REQUIRE_VERIFIED_EMAIL`; unset URL => off; a malformed configuration logs
an error and leaves Keycloak off (fail-closed, service still boots). A token
beginning `v4.` is a PASETO; anything else is offered to Keycloak. An
unmapped Keycloak role grants nothing. New `auth::request_claims` and
`auth::enforce_request` (async) are what the middleware and extractors use;
the sync `enforce` / `bearer_claims` remain for the PASETO tests.

PASETO verification (`Verifier`, the boot key fetch, the rotation refresh)
moved behind the `paseto` feature, **on by default**, so a default build is
unchanged. `--no-default-features --features keycloak` builds a service with
no PASETO code. New `tests/keycloak_guard.rs` (DB-free) pushes real RS256
Keycloak-shaped tokens, served by a local OIDC provider
(`authentication_verifier::test_idp`), through the real guard. See
`agents/share/runbooks/keycloak-sso.md`.

### Added — exact key-set allowlist on the time-analysis response (PF-T21)

`tests/requests/flows.rs::full_journey_request_to_deep_clean` asserted
the documented `time-analysis` fields were *present*, but nothing
asserted the top-level key set was *exactly* that — so a future change
could have added a per-person rate/throughput field without any test
failing, silently breaking the family-wide refusal in
[`agents/share/time-based-analysis.md` §7](../../agents/share/time-based-analysis.md).
Added an exact `BTreeSet` comparison against the eleven documented
top-level keys, read off the handler's actual response body rather
than guessed from prose.

### Fixed — OpenAPI doc was missing `/api/stays/{pid}/time-analysis` (PF-T20)

The route landed in PF-T19 but `src/openapi.rs`'s hand-written `paths`
map never gained an entry for it, so a client discovering the API via
`/api-docs/openapi.json` could not see the endpoint exists. Added the
`paths` entry (mirroring the `/api/locate/{person_ref}` sensitive-read
shape) and extended `spec_shape`'s assertion list to catch the same
drift recurring. See `../spec/tasks.md` PF-T20.

### Added — the stitched-journey timeline (`GET /api/stays/{pid}/time-analysis`)

This service now serves the timeline contract `care-pathway-service`
follows across a `continues_as` link, so a journey that begins on a care
pathway and continues into an inpatient stay can be measured end to end
instead of stopping at the service boundary.

**A green Red2Green day is the value-adding time.** Nothing new had to
be invented: time-based analysis asks what share of an episode was *the
work*, and Red2Green already answers exactly that in the NHS's own
vocabulary — a green day moves the patient toward discharge, a red day
does not. Deriving it any other way would have meant this service making
a clinical judgement it is not entitled to make.

**Unclassified days count as non-value-adding**, matching the consuming
service's denominator rule: elapsed calendar time is the denominator and
unrecorded time counts against you, because the alternative rewards
recording less. The figure is therefore a **floor**, and the response
carries `coverage` and `confidence` — an unclassified stay and a
genuinely red one both report little value-adding time, and only the
confidence tells them apart. That distinction matters: one calls for
filling in the board, the other for fixing the delay.

Four edges are handled in the pure derivation rather than left to the
caller: a same-day stay is one day of care and its value time is capped
at the elapsed span (a whole green day would put the consuming ratio
above 1); a classification outside the stay's own span is ignored rather
than counted, which would push coverage past 1; a duplicated day counts
once; and a reversed clock reports zero rather than a negative duration
that would flow into a stitched journey's arithmetic.

The endpoint is a **sensitive read** like the MDT view — record-level
ABAC, audited — so a caller assembling a cross-service journey leaves
the same trail as one opening the record. The `mask` obligation is
deliberately not applied: the response carries no identifiers, only
durations, so there is nothing in it to redact.

**A coverage ceiling worth knowing about:** `red-green` classifies
*today* and takes no `day`, so a stay admitted before the board was in
use can never be fully classified retrospectively. Its coverage is
capped by when classification started, not by ward diligence — which is
why the confidence label matters more here than a bare percentage.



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

### Changed — loco-rs 1.0.1 (2026-08-02)

- **loco-rs 0.16 → 1.0.1**: sea-orm 1.1 → 2.0, sea-orm-migration →
  2.0, sea-query → 1.0. No feature-list changes (this crate uses
  loco's default feature set, not an explicit list).
- **loco's `ColType::PkAuto` now generates a 64-bit primary key.** All
  10 domain tables move from `i32` to `i64`: `sites`, `wards`, `bays`,
  `beds`, `stays`, `transfers`, `bed_requests`, `red_green_days`,
  `infection_flags`, `audit_logs`. `event_outbox` stays `i32` — its
  migration writes raw SQL (`id SERIAL PRIMARY KEY`) rather than the
  loco schema DSL, the same pattern as every entity-registry crate in
  this migration.
- A `useless_conversion` in `src/models/event_outbox.rs` and a
  pre-existing `needless_borrows_for_generic_args` in
  `src/controllers/mod.rs`, both surfaced by the same clippy run.
- No behavioural change; verified with the full DB-gated suite (9
  tests, unchanged count) against a freshly migrated Postgres 18.

### Fixed

- 2026-07-18 — **Unknown-pid reads returned 500, not 404** (loco 0.16
  does not map `ModelError::EntityNotFound`): the shared
  `records::find_*` finders and `records::parse_pid` now return
  `Error::NotFound` directly, so every `GET /…/{pid}` contract is an
  honest 404. Pinned in the topology request test (ghost UUIDs +
  malformed pid). Part of a family-wide fix (case, care-pathway,
  project-portfolio-management; organization was already correct).


### Added

- 2026-07-18 — PF-T17: weak-**ETag conditional GETs** on the
  whiteboard and at-a-glance reads (`If-None-Match` ⇒ `304`; the tag
  covers everything except `as_of`), and the DB-gated request-test
  suite: `tests/requests/{topology,flows,boards}.rs` (topology CRUD +
  422s; the full request→allocate→admit→Red2Green→ready→discharge→
  deep-clean journey; the double-placement race — two concurrent
  admits, exactly one 200; board shapes + the ETag 200/304/refresh
  cycle; locate + its `locate_read` audit pin) plus
  `tests/enforcement.rs` (auth-activation matrix over live routes:
  401/403 splits, action gating, and the **masked whiteboard** under
  an allow-with-`mask` policy). All 9 verified against Postgres 18.
- 2026-07-18 — PF-T1–T14 implementation round: the full Loco service.
  Migrations for sites / wards / bays / beds / stays / transfers /
  bed_requests / red_green_days / infection_flags / audit_logs /
  event_outbox; the pure `src/flow/` core (bed state machine with
  deep-clean propagation, allocation rules 1–5 with overridable sex /
  ward-fit and side-room-conserving ranking, Red2Green validation,
  DTOC clock, LOS); controllers for topology CRUD, bed state
  transitions, the stay lifecycle (admit / update / transfer /
  discharge-ready / discharge), Red2Green, infection flags, bed
  requests + eligible + allocate + cancel, whiteboard, at-a-glance,
  capacity metrics, locate, audits + handover query, events;
  transactional audit + event emission (`memory` ring / `outbox`
  rows); offline PASETO + blanket `PATIENT_FLOW_REQUIRE_AUTH` guard +
  ABAC with ward-scoped record checks and the `mask` obligation;
  stub-first upstream display-name clients; the synthetic demo-
  hospital seed task; OpenAPI + Swagger UI; `Accepts-version`
  negotiation; Prometheus counters + capacity gauges. 64 DB-free unit
  tests; clippy-pedantic clean; verified end-to-end against Postgres
  18 (migrate → seed → full patient journey → deep-clean gate →
  locate → audits → events → 406 on `Accepts-version: 2.0`).
  Remaining: PF-T17 request-test suite; PF-T15/T16 front-end.
- 2026-07-17 — PF-T0 specification round: cross-cutting spec
  ([../spec/](../spec/index.md)) with domain model, bed state
  machine, patient journey (SAFER / Red2Green / DTOC), whiteboard,
  infection control, virtual ward, capacity, auth/audit posture, and
  the phased PF-T* task queue; this edition's doc scaffold. No code
  yet — implementation begins at PF-T1.
