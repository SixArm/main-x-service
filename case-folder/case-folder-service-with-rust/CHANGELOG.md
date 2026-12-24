# Changelog

All notable changes to this crate are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec/index.md](./spec/index.md) — single source of truth;
> [README.md](./README.md) — user-facing intro; [AGENTS.md](./AGENTS.md) — agent guide.

## [Unreleased]

### Fixed — upstream failures reported as something else (UPD-8)

- `POST /api/moves` and `POST /api/volumes/{id}/move` with a `worker_id`
  now answer `503` when the Main Worker Service cannot be read and `422`
  when the id is malformed or names no worker, before writing anything.
  Before, the move was saved under the typed `moved_by` instead. A move
  with no `worker_id` still records `moved_by`.
- `POST /api/volumes` answers `503`, not a `422` blaming the title, when the
  Main Thing Service cannot create the volume. A taken title is still a
  `422`.
- `PATCH /api/volumes/{id}` answers `503`, not `404`, when the lookup or the
  write fails.
- `DELETE /api/volumes/{id}/folders/{fid}` answers `503`, not `200`, when
  the folder could not be taken out of the volume.
- `POST /api/places` answers `503`, not a `422` blaming the name, when the
  Main Place Service cannot create the place.

### Fixed — a cabinet that could not be looked up was recorded as "In transit"

- `POST /api/moves`, `POST /api/volumes/{id}/move`, `POST /api/folders` and
  `POST /api/volumes` now answer `503` when the Main Place Service cannot be
  read and `422` when the cabinet does not exist, before writing anything.
  Before, the move or folder was saved with the label "In transit" for good.
- A malformed `cabinet_id` on `POST /api/folders` and `POST /api/volumes` is
  now a `422`. Before, it was read as no cabinet.

### Changed — `axa` 0.25.0

- Upgraded to `axa` 0.25.0 and `axa-test` 0.16.0. TLS, database connections
  included, runs on `aws-lc-rs`.

### Changed — `axa` 0.20 to 0.24 (AXA-24)

- Also `axa-test` 0.11 to 0.15. No source change was needed.
- Production now refuses to boot with a setting `axa` renamed
  (`DATABASE_URL`, `LOCO_ENV`, `BODY_LIMIT_BYTES`,
  `HEADER_READ_TIMEOUT_SECONDS`, `HTTP_CSP`); before, it was ignored.

### Added — Prometheus metrics (AUD-M8)

- `GET /metrics.prom` reports `case_folder_http_requests_total` by status
  class. It needs no session and carries no paths or identifiers.

### Fixed — Thing service failures on folder creation (AUD-G15)

- When the requested volume could not be looked up, the folder was created
  outside it with a `201`. It is now a `503` and nothing is created.
- When the folder could not be created for any reason other than a taken
  title, the answer was a `422` blaming the title. It is now a `503`.

### Fixed — a folder could be created with no audit entry (AUD-G12)

- `POST /api/folders` answered `201` when the "Folder created" event could
  not be recorded. It now answers `503`, names the folder, and says to record
  the event with `POST /api/moves` instead of creating the folder again.

### Fixed — a half-saved move reported success (AUD-G5)

- `POST /api/moves` answered `201`, and a volume move `200`, when the move
  event was recorded but a cabinet update failed, leaving the folder shown in
  its old place with nothing to correct it. Both now answer `503`, say what was
  saved, and can be repeated.

### Fixed — the server did not build outside tests

- `axa`'s `ratelimit` feature was enabled only under `[dev-dependencies]`,
  so `cargo build` failed on `axa::ratelimit` while tests and clippy passed.

### Added — a container image

- `Dockerfile`, built from the repository root (AUD-M5). There was none.

### Fixed — a long history could lose its newest moves

- Moves were read through relevance-ranked search, so past 500 the set was
  arbitrary and "latest move", presence and alerts could be wrong. They are
  now read newest first from `event-service`'s `GET /api/events?keyword=`.
- **Upgrade `event-service` first.** Against one without that listing, every
  history view fails.

### Fixed — move history silently cut off

- History stopped at 500 moves, or at the first short search page, without
  saying so. The client now follows `has_more` from `event-service`, and
  affected responses carry `truncated` or `history_truncated`.
- `GET /api/moves/{id}` fetches the event by id; it returned `404` for a move
  outside the first 500.
- The front-end does not yet show the new fields.

### Changed — outbound TLS prefers post-quantum key exchange

- TLS now uses `rustls` on `aws-lc-rs` with `prefer-post-quantum`, so the
  hybrid `X25519MLKEM768` is offered first; a peer without it still gets a
  classical group. PostgreSQL connections are **not** covered:
  `sqlx` still takes `ring`. See
  [post-quantum cryptography](../../spec/post-quantum-cryptography/main-x-service.md). Test: `tests/post_quantum_tls.rs`.

### Fixed — records rooms and cabinets can be created against place-service

- The place client sent `place_type` as a bare `"FileCabinet"` or
  `"RecordsRoom"`; place-service's `PlaceType` is a tagged enum that names
  neither, so it answered `422` and no room or cabinet could be created.
  A type place-service does not name is now sent as `{"Other": …}`.

### Fixed — cabinet search reads place-service's `results` key

- place-service answers search with `{"results": [...], "total": n}`; the
  place client read only `places`, so every cabinet search against the
  real service was silently empty. Both keys are accepted.

### Added — volume list and folder create tests

- `GET /api/volumes` lists every volume and filters by NHS Number in any
  spacing and by a case-insensitive term over title and patient name; a
  volume with no cabinet reads "In transit".
- `POST /api/folders` refuses a blank title first, then names each missing
  new-patient field (`patient_name`, `date_of_birth`); a folder joins a
  volume only of its own patient (another patient's is `422`, an unknown
  id is ignored).

### Found — the folder store does not match thing-service (CF-X1, open)

- The thing client's fields, `PATCH` and `{"things": [...]}` envelope are
  not thing-service's contract; recorded in `spec/tasks.md` for a decision.

### Changed — axa 0.11

- `axa` 0.10 → 0.11 and `axa-test` 0.1 → 0.2. **Deploy settings change before
  the new binary goes out**: the database is `DB_URL`, not `DATABASE_URL`
  (production refuses to boot without it), and the test suites read `DB_URL`
  too. `HTTP_CSP`, `BODY_LIMIT_BYTES` and `HEADER_READ_TIMEOUT_SECONDS` are now
  `HTTP_CONTENT_SECURITY_POLICY`, `HTTP_REQUEST_BODY_LIMIT_BYTE_COUNT` and
  `HTTP_REQUEST_HEADER_READ_TIMEOUT_SECONDS`, and `LOCO_ENV` is not read.
- The health routes are `/_health/live`, `/_health/ready` and
  `/_health/startup`; `/_ping`, `/_health` and `/_readiness` answer `404`.
- A database that cannot serve answers `503` with `Retry-After: 5`, not `500`.
  Responses carry `cross-origin-opener-policy`, `cross-origin-resource-policy`
  and `permissions-policy`, and a response that sets a cookie is `no-store`.

### Changed — axa 0.10

- `axa` 0.9 → 0.10. Its `testing` feature is gone: the test helpers come from
  the new `axa-test` 0.1 dev-dependency, imported as `axa_test::prelude` or
  `axa_test::TestServer`. Test code only; nothing at run time changes.

### Fixed

- `POST /api/volumes/{id}/move` no longer repoints a volume while moving
  none of its folders. A Main Thing Service failure listing the folders
  read as an empty volume and answered `200`; it is now a `503` before
  any write. Each folder's move event is recorded before its cabinet
  changes, and the first failed event stops the move with a `503`
  naming how many folders moved (T-20).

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

- The person, worker, place, thing, and event clients read those services'
  bare JSON responses. They no longer expect the `{success, data, error}`
  envelope, which the services dropped for RFC 9457 problems.

### Changed

- axa 0.6.1. Every error axa answers is an RFC 9457 problem,
  `application/problem+json`, with `code` in place of `error` and `detail` in
  place of `description`. Axum's own refusals, such as an unknown route's `404`,
  are problems too, and a violated unique or foreign key constraint answers
  `409`, not `500`. Successes, this service's own envelope, and FHIR errors do
  not change.

### Changed — Loco replaced by axa

- **Loco removed.** The service is now plain Axum plus shared helpers from
  [`axa`](https://github.com/publicprojects-io/axa). It no longer needs
  PostgreSQL at boot, so the empty `migration/` crate, `src/models/`,
  `compose.test.yaml`, and the `config/*.yaml` files are gone.
- **The 50 request tests run in plain `cargo test`.** They were `#[ignore]`d
  only because Loco needed a database connection to boot.
- **Configuration comes from the environment.** `AUTH_ALLOWLIST` replaces the
  YAML allowlist as a JSON array of `{email, name, role}`, and `APP_ENV`
  replaces `LOCO_ENV` (still read).
- **Production now refuses to boot without `AUTH_SECRET`.** This was previously
  a warning, which allowed tokens signed with an empty secret.
- Responses gain `x-content-type-options`, `x-frame-options`,
  `referrer-policy`, and lose `x-powered-by`. CORS is off in production unless
  `CORS_ALLOWED_ORIGINS` lists origins.

### Changed

- MSRV raised 1.96 → 1.97 (current stable 1.99 minus two; `ci/msrv.txt`).

### Removed — dead nested CI workflows (LT-17)

`.github/workflows/{quality,security}.yml` were never referenced by
either root pipeline (`grep -rl case-folder .github/workflows/
.woodpecker.yml` found nothing) — this repo has no Actions runner
configured to pick up a nested `.github/`, so both were pure
duplication of root CI stages this crate already gets for free
(`fmt`/`clippy` via `scripts/ci-crates.sh`'s generic discovery;
`cargo deny check` via the root `deny` stage, backed by this crate's
own `deny.toml`) that never actually ran. Deleted both, matching
`patient-flow-service-with-rust`'s PF-T1 precedent. See spec
`tasks.md` LT-17 (cross-referenced at the project level as `T-17`).

### Fixed — stale unit-test count in `testing.md`/`README.md` (LT-19)

`testing.md`'s summary table and `README.md`'s `cargo test` comment
both said `21` unit tests, but `src/auth/crypto.rs`'s 2 HS256
sign/verify tests were never counted — the actual total is `23`.
Corrected both counts and added the missing `src/auth/crypto.rs`
section to `testing.md`'s inventory. Doc-only; `cargo test --lib`
confirms 23 passing. See spec `tasks.md` LT-19.

### Fixed — `openapi.yaml`'s misdeclared `bearerFormat: JWT` (LT-18)

The `bearerAuth` security scheme declared `bearerFormat: JWT`, but
`src/auth/mod.rs::bearer_token`/`identity_from_headers` treat the
bearer value as the same raw opaque session id `sessionCookie` looks
up — never a decoded JWT. The only JWT this service issues is the
short-lived magic-link token, accepted only at `POST /api/auth/verify`,
never as a bearer credential elsewhere. Removed the field and added a
comment recording why, rather than misdeclaring a credential shape
this service doesn't use. Docs-only; no code change.

### Fixed — `openapi.yaml` logout security override (LT-11)

Audited the existing `openapi.yaml` against every live route and
response struct; it was already complete but had one real drift:
`POST /api/auth/logout` inherited the document's default `security`
requirement even though the handler never checks for a session and
always returns `204` (logout is idempotent). Added `security: []`,
matching `/healthz` and the other pre-session auth routes. Closes
LT-11 — the document itself predates this pass but was never marked
done.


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

### Fixed — DOC-7 doc audit (2026-08-04)

- **Unit-test count was undercounted family-wide in this crate's own
  docs**: `spec/testing.md`'s table and unit-test breakdown, and this
  file's inaugural "Added" Tests bullet, both said "14" and listed only
  `src/nhs.rs` (8) + `src/controllers/alerts.rs` (6), omitting
  `src/auth/mod.rs`'s 7 session-lifecycle tests entirely — a whole test
  file uncounted. Live `cargo test --lib` is 21. Only `README.md` had it
  right. Fixed `spec/testing.md` (table row + a new "auth session
  lifecycle" subsection listing the 7 tests) and the CHANGELOG bullet
  above. No source change; verified with `cargo test --lib` (21 passed)
  and, against the crate's `compose.test.yaml` Postgres, `cargo test --
  --ignored` (50 passed).

### Changed — loco-rs 1.0.1 (2026-08-02)

- **loco-rs 0.16 → 1.0.1**: sea-orm 1.1 → 2.0, sea-orm-migration →
  2.0, sea-query → 1.0. This crate owns no domain tables (it's a pure
  aggregator over five upstream services; `migration/` is an empty
  migrator kept only so loco's boot works), so the PK-width and
  raw-Statement fallout that hit every entity-registry crate in this
  migration doesn't apply here — no source change beyond the two
  `Cargo.toml`s.
- No behavioural change; verified with the full DB-gated suite (50
  tests, unchanged count) — Postgres only needs to be reachable, no
  tables are asserted against.

### Fixed

- `src/auth/mod.rs` had rustfmt drift that broke the crate's
  `cargo fmt --check` gate. Reformatted with `cargo fmt`; no
  behavioural change, tests unchanged and green.

### Changed

- **Doc/test harmonization pass.** Added the missing `CLAUDE.md`
  (one-line `@AGENTS.md` include, matching every sibling subproject).
  Rewrote the `AGENTS.md` "Sibling projects" bullet to match the spec:
  the Svelte sibling is a **client** of this API and its Playwright
  suite runs against this service in stub mode (`USE_UPSTREAM_STUBS=1`)
  — dropped the stale "own back-end shim / future P1" wording.
  Renumbered the duplicate `### 8.` working rule to `### 9.`. Corrected
  the inaugural v0.1.0 "Added" Tests bullet (it still said "6 unit");
  it now reads 14 unit + the live request count. Added the missing
  `POST /api/auth/logout` request test
  (`logout_clears_the_session_cookie`: `204` + cleared `cts_session`
  cookie), bumping request tests 49 → 50. Added worked `examples.md`
  recipes for the volume-move flow (`POST /api/volumes/{id}/move` plus
  the assign/remove/rename companions) and for `GET /api/alerts`
  (geofence breaches). No behaviour change.


- **LT-16 / T-16 — Geofence-breach derivation made pure + unit-tested.**
  Extracted the cross-building alert logic behind `GET /api/alerts` from the
  controller into a pure `detect_geofence_breaches` function (plus a
  `cabinet_buildings` cabinet→room→building resolver). Added 6 in-crate tests
  covering every branch of the boundary-crossing rule (cross-building breach,
  same-building suppression, `None`-endpoint in-transit/created-in-place,
  unknown cabinet, orphan-room hierarchy, mixed-log filtering). Lib tests
  8→14; no behaviour change — the logic was previously reachable only through
  Postgres-gated request tests. Also corrected stale doc counts in
  `spec/testing.md` and `README.md` (unit 6→14, request 29→49).
- **LT-6 / T-15 — Modulus-11 hardening.** `src/nhs.rs` now has 8 lib tests
  (was 6). Added explicit coverage for the `check == 10 → invalid` branch
  (`999 000 0140`), the documented invalid number `614 309 0431`,
  grouped/bare-form parity, and the empty-input case. No behaviour change;
  the validator was already correct — this closes a coverage gap on a
  documented core invariant (`spec/nhs-number.md`).

### Added

- **Inaugural scaffold (v0.1.0).** Loco / Axum / SeaORM **JSON API** for
  Case Tracking — a pure-aggregator back-end that tracks the physical
  location of NHS paper case-note folders. Owns no domain tables; every
  entity lives in one of five external Main-X-Services.
  - **Upstream service clients** (`src/main_{patient,place,worker,thing,event}_service/`):
    each a `Client` trait + projection types + an `http` implementation +
    an in-process `stub`. Swappable at boot.
  - **Stub mode** (`USE_UPSTREAM_STUBS=1`, `src/initializers/bootstrap_stubs.rs`):
    swaps every client for an in-process stub, auto-seeded with demo
    data, so the API boots fully functional with no external services —
    used by the Svelte sibling's Playwright suite and local UI iteration.
  - **Controllers**: `folders` (list/create/show/history), `moves`
    (list/create/show), `volumes` (list/create/show/rename + folder
    assign/remove + move-whole-volume), `patients` (list/show), `places`
    (list/create/show + cabinet presence history), `workers` (list/show),
    `stats`, `alerts` (cross-building/geofence), `healthz`.
  - **Magic-link auth** (`src/auth/`, `src/controllers/auth.rs`):
    stateless signed tokens, allowlist identity, session-cookie guard,
    dev mailer that logs the link. `GET /api/auth/me` always requires a
    session; domain routes honour the configurable `require_session`.
  - **NHS Number** Modulus 11 validator + formatter (`src/nhs.rs`).
  - **Snapshotting**: patient/cabinet/worker labels are snapshotted into
    every move event at record time so the audit trail survives upstream
    renames and outages.
  - **Seed task** (`cargo run -- task seed`): registers 3 buildings /
    4 rooms / 5 cabinets, 6 patients, 9 folders, and 9 initial moves
    across all five services; idempotent; soft-falls-back to placeholder
    UUIDs when an upstream is unreachable.
  - **Hand-written OpenAPI 3** document (`openapi.yaml`) covering all 29
    operations; kept accurate to the mounted routes.
  - **Tests**: 21 unit (8 NHS Modulus 11 + 6 geofence breach + 7 auth
    session lifecycle) + 50 Postgres-backed request tests
    (`tests/requests/*`) exercising every controller against the
    in-process stubs. (The NHS/geofence unit count started at 6 and was
    raised to 14 by the LT-6 / LT-16 entries above; the 7 `src/auth/mod.rs`
    session tests shipped with the inaugural auth cut but were never
    counted in this bullet or in `spec/testing.md` until this pass
    brought both to the real 21; request tests grew from 29 → 49 → 50.)

### Notes

- PostgreSQL is a **boot-time-only** dependency: Loco needs a connection
  at startup but the tracker creates no local tables (`migration/` is
  intentionally empty).
- **Demo software.** Not a regulated medical record — see
  [spec/regulatory.md](./spec/regulatory.md) for the production gates.
