# Changelog

Repo-level change summary. **Each subproject's `CHANGELOG.md` is the
authoritative, detailed history for that subproject** (Keep a
Changelog format); this file records monorepo-wide events only.
Milestone narrative lives in [NEWS.md](NEWS.md).

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed — `axa` 0.33 and current dependencies

- Upgraded to `axa` 0.33 and `axa-test` 0.24, and refreshed every committed `Cargo.lock`.
- Every front end and the documentation site use `@lilydesignsystem/themes` 0.18.1 and `svelte-picker-bar` 0.13.2; the
  front ends use `svelte-headless` 0.27.2. Svelte is 5.63.1.
- The case-folder front end stays on TypeScript 6: `typescript-eslint` and `openapi-typescript` do not support 7 yet.

### Changed — TypeScript 7 in the front ends

- The case, care-pathway, course, event, organization, patient-flow, person, place, thing and worker front ends use
  TypeScript 7.1 with `@sveltejs/ts-content-mapper`. `src/lib/svar.ts` keeps SVAR's optional props optional.

### Changed — Rust 1.101.0, MSRV 1.99, `axa` 0.31

- The toolchain is pinned to Rust 1.101.0 and the minimum supported Rust version is 1.99 (N-2).
- Upgraded to `axa` 0.31 and `axa-test` 0.22.
- **Operators:** check the unique indexes on `axa_queue` before deploying over an existing database; see
  axa's `help/upgrading-to-0.31`.

### Changed — `axa` 0.29

- Upgraded to `axa` 0.29 and `axa-test` 0.20.
- Operators and clients: a request that writes (`POST`, `PUT`, `PATCH`,
  `DELETE`) and runs past its time limit now answers `504`, not `408`. The
  `code` is still `request_timeout`. A `504` does not say the write failed.

### Changed — `axa` 0.25.0

- Upgraded to `axa` 0.25.0 and `axa-test` 0.16.0. TLS, database connections
  included, runs on `aws-lc-rs`.
- All 13 axa crates. Database connections now negotiate `X25519MLKEM768`
  (PQC-1). Bulk-import timeouts and lost bulk jobs needed fixes; see the service
  changelogs.
- Operators: a bulk job lost with its worker is left `needs_review` in
  `axa_queue`. Do not release it with `queue::retry`; submit again.

### Added — `scripts/ci-container.sh` (LCI-5)

- Runs a CI stage inside the hosted CI image under Podman, on either
  platform, on a copy of the tree. Measured in `spec/local-ci` §4.5.

### Fixed — the Codeberg front-end step could not run

- `.woodpecker.yml` ran `corepack` in `node:26-bookworm`, which no longer
  ships it. It installs pnpm 11.0.8 with npm instead. Not yet seen on a real
  Woodpecker runner.

### Changed — every service is on `axa` 0.24.2 (AXA-24)

- No source change was needed. Production now refuses to boot with a setting
  `axa` renamed (for example `DATABASE_URL` or `LOCO_ENV`): run
  `<service> check` with the deploy settings before upgrading.
- `axa` now installs `ring` when nothing else has installed a TLS provider.
  Every binary installs `aws-lc-rs` first, and the docs gate now requires it.

### Changed (breaking) — a remote Fluvio broker needs TLS (BUS-4)

- Events carry record labels and the actor, and were always sent in clear.
  The nine relays and the link-graph consumer now take mutual TLS settings,
  and refuse a remote broker without them unless
  `<PREFIX>_FLUVIO_ALLOW_INSECURE=true`. See
  [event-bus.md](agents/share/event-bus.md#fluvio-connection-security).

### Added — every outbound HTTP, S3, SMTP and Keycloak client is measured (PQC-3)

- Each negotiates `X25519MLKEM768` against a local TLS server. Documented,
  not fixed: Fluvio connections use no TLS (BUS-4), and the Keycloak
  bearer-token path trusts public certificate authorities only.

### Fixed — OpenID Connect sign-in could not reach an `https` provider

- authentication-service built with `oidc` had no TLS in its OpenID Connect
  client. Found by the PQC-3 handshake test. See its changelog and the
  Keycloak runbook.

### Added — measuring the negotiated key exchange (PQC-3, part)

- `scripts/check-ingress-pqc.py` checks that a deployed endpoint negotiates
  `X25519MLKEM768`.
- The verifier's `tests/post_quantum_handshake.rs` records what its key-set
  fetch negotiates with a local TLS server. It failed with `X25519` when the
  `prefer-post-quantum` feature was removed. `rcgen` is a new
  dev-dependency there.

### Changed — example Postgres servers offer the post-quantum hybrid (PQC-2)

- The `examples/compose` Postgres servers set
  `ssl_groups=X25519MLKEM768:X25519:prime256v1`. Those stacks run without
  TLS, so nothing changes for them. The first-deployment runbook says how to
  set it where TLS is on, and its `CURSOR_KEY` row now names every service
  that needs one.

### Changed — nothing of ours selects `ring`

- Every service's `sqlx` line takes `tls-rustls-aws-lc-rs`, worker's column
  encryption uses `aws-lc-rs` (stored data still opens), and the verifier's
  Keycloak client no longer asks for `ring`. The inventory check fails if
  any of that returns. `ring` is still compiled in through dependencies,
  and database connections still use it (PQC-1, PQC-6).
- The data widgets' icon and text fonts are served by each front end, and
  `cdn.svar.dev` is no longer allowed (AUD-M9).

### Fixed — request metrics, and the down-migration check (AUD-M27, AUD-M8)

- An erased person or worker record now verifies: digests cover the
  tombstone (AUD-C14).
- `cargo doc` warnings fixed in the last eleven services; every crate is
  now checked by the `rustdoc` stage (AUD-M8).
- authentication and patient-flow export OTLP like the other services
  (AUD-M8).
- person, worker, event, place and thing now update their record, match and
  search metrics, none of which had ever moved (AUD-M28).
- Ten services now count every answer in `http_requests_total`; nine had
  declared it and never incremented it.
- The new down-migration check failed on services with a job queue, because
  `axa` creates its queue objects itself; they are now excluded.

### Example Prometheus alert rules (AUD-M8, part)

- `examples/prometheus/mxi-alerts.yml`: scrape failures, server errors,
  outbox, search index, SIEM export and link-graph reconciliation.
  `scripts/test_alert_rules.py` fails if a rule names a metric no service
  declares. The server-error rule covers two services only (AUD-M27).

### CI scans for committed credentials (AUD-M8, part)

- The `docs` stage runs `scripts/check-secrets.py` over every tracked and
  unignored file for recognisable credential formats; it reports the file,
  line and rule, never the value. It does not read history, and cannot see a
  secret with no fixed shape.

### CI fails on rustdoc warnings (AUD-M8, part)

- New `rustdoc` stage in both pipelines and `make ci`: `cargo doc` with
  warnings as errors. Eleven crates that do not yet pass are listed in
  `ci/rustdoc-exempt.txt`; five small ones were fixed.

### CI runs the down migrations (AUD-M8, part)

- `scripts/ci-check.sh test-db` migrates up, down and up again before the
  tests; anything a down migration leaves behind
  (`scripts/db-leftovers.sql`) fails the stage.

### Security — public signing seeds in the example stacks (AUD-M20)

- `full-family.yml` gave authentication a default token signing seed while
  running in production mode, so anyone with the repository could sign tokens
  it accepted. `TOKEN_PRIVATE_KEY_SEED` is now required. **Replace the old
  seed wherever it was used; it stays in git history.**
- `authentication-dev.yml` publishes on `127.0.0.1` only, because
  development signs with a public seed.

### Fixed — example stacks and database images (CUR-3, PG-IMG)

- The example compose stacks now require `CURSOR_KEY`: export it before any
  `compose` command. Without it eight registries do not start in production.
- `enforced.yml` named the extracted portfolio service, so the enforced stack
  did not parse. It does now.
- Crate workflows pin `postgres:18`; schema headers name the tested version.

### Added — event delivery failure tests and a real-broker gate (AUD-G4)

- Each registry's `relay_drain` test covers a send that fails partway (nothing
  overtakes it) and a send that cannot be recorded (it is sent again).
- A live link-graph test keeps a poison record and applies the next one.
- `scripts/fluvio-release-gate.sh`, run by hand, runs every live-broker test
  and a link-graph stop and restart.
- Fixed: place's `masking_check_duplicates` failed in `test-db` because
  another suite creates the same name, which is now a duplicate.

### Fixed — the local Fluvio broker set up nothing and said it had (AUD-G14)

- The CLI came from an install script that no longer resolves, and setup ended
  in `exit 0`. `ci/fluvio/` now holds one CLI image (release 0.18.1, checked by
  SHA-256) and one setup script that registers the SPU, creates the topics and
  fails otherwise; the brokers are pinned to 0.18.1.
- `scripts/fluvio-test-broker.sh up|down|logs <crate>` replaces the raw compose
  commands; `up` fails when the topics cannot be made. The ten
  `Dockerfile.fluvio-cli` copies are gone.
- All nine relay tests and link-graph's consumer test passed against it,
  run by hand.

### Fixed — default event topics were names Fluvio refuses (AUD-G13)

- Every default topic is now `mxi-<entity>-events`, with underscores written
  as hyphens, in the nine relays and link-graph. The old `mxi.<entity>.events`
  names could not be created, so no deployment can hold data under them.
  `scripts/test_event_topics.py` keeps the defaults valid.

### Fixed — link-graph lost unreadable bus records (AUD-G4, part)

- link-graph keeps a record it can never apply in `dead_letters` instead of
  acknowledging and dropping it (link-graph CHANGELOG).

### Security — kiosk masking and the policy check (AUD-G8)

- patient-flow: the kiosk is always masked, and a `device=kiosk` identity can
  read nothing but a ward whiteboard (patient-flow CHANGELOGs).
- The NHS Wales conformance check passed any non-empty policy file path. It now
  reads and validates the policy, and fails when an inline policy overrides it.

### Added — service images are booted, not only inspected (AUD-G6)

- New `image-smoke` stage: builds a service image, boots it in production mode
  against a throwaway Postgres, runs the image's migrations and calls
  readiness and a database route.
- Five Dockerfiles (authentication, care-pathway, case, course, organization)
  now build with `--locked`.

### Fixed — case-folder half-saved moves; its contract test in CI (AUD-G5)

- A move whose cabinet update failed now answers `503`, not success
  (case-folder CHANGELOG).
- New `upstream-contract` stage runs case-folder's live test against thing and
  event services, which nothing ran before.

### Fixed — CI discovery failing silently (AUD-G7)

- A failed or empty crate or front-end discovery could leave a pipeline green
  with nothing checked. The scripts and both pipelines now fail.
- The `docs` stage runs every `scripts/test_*.py`, not a chosen few. One of
  those it had skipped was failing: it still expected eleven service images,
  where case-folder and patient-flow have since gained theirs.

### Fixed — CI never built the `fluvio` feature (AUD-G2)

- The `clippy` stage now also lints a crate with a `fluvio` feature with it on,
  so a broken real-broker sink or consumer fails CI. The live-broker tests are
  compiled but still not run.

### Fixed — eight matchers accepted an unusable evidence bar (AUD-G3)

- Every matcher but person's let a zero or negative `proof_bits` mark a pair
  `Proven`, which permits a merge. All now refuse it, as person's does.

### Fixed — CI stages hiding failures (AUD-G1)

- Run over every crate, a stage reported success when an early step failed and
  a later one passed, for example a service whose `cargo clippy` failed. A
  command reading standard input could also skip the remaining crates.
- `tasks.md` ended with a conflict marker and a stale open copy of a finished
  task, left by a merge. The `docs` stage now fails on conflict markers.

### Fixed — duplicates sharing an identifier (AUD-M17, person and worker)

- Both now compare records holding the same tax ID, identifier or document
  number under a different family name.
- course and event now compare records sharing a decisive identifier too.

### Fixed — duplicates sharing an identifier (AUD-M16)

- place and thing now compare records that share a decisive identifier under a
  different name. Creating such a record answers `409`.

### Fixed — duplicates missed among namesakes (AUD-M15)

- person, worker, course, event, care-pathway, case and organization compare
  namesakes beyond the search candidates when those are full.

### Fixed — duplicates missed among namesakes (AUD-M12)

- place and thing compare every record with the same name when their
  50-hit name search is full. Seven other services still cap candidates
  (AUD-M15).

### Fixed — concurrent writes dropped from the search index (AUD-M10)

- course, event, place, thing and worker saved a record but failed to index
  it when two writes overlapped, so duplicate detection could not see it.
  place and thing said nothing.
- The same five gained `task search_reindex` to recover records already
  missed (AUD-M11).

### Added — outbox backlog and send-failure metrics (AUD-M6)

- The nine registries with a relay report outbox depth, the age of the next
  row to send and failed sends on `/metrics.prom`, each with a database
  test of the scrape.

### Fixed — two services had no image, and one did not build (AUD-M5)

- patient-flow and case-folder now have a `Dockerfile`, so the container
  scan covers all thirteen services. The docs stage fails if a service has
  none, or does not copy a local crate it depends on.
- case-folder's server did not compile at all outside tests. The clippy
  stage now also runs `cargo check` on every crate with a `Dockerfile`.

### Security — headers on all twelve front ends (AUD-M4)

- Each front end now sets a content security policy and frame protection.
  Eleven have a Playwright test of the headers that also fails on a policy
  violation; case-folder has a unit test, since its Playwright suite needs a
  live service.

### Added — cross-service authentication smoke test

- `scripts/ci-check.sh auth-smoke`, in both CI pipelines: a token from the
  authentication service is accepted by an enforcing peer, and bad ones are
  refused (`AUD-M3`).

### Fixed — front-end sign-in and CSRF

- Ten front ends sent no `X-CSRF-Token` on the token exchange, so a
  signed-in user's requests reached the services anonymous and sign-out did
  not revoke the session. Five of them also had no CSRF check in their
  proxy. Both fixed (`AUD-M1`, `AUD-M2`).

### Fixed — restore drill passing over unchecked rows

- The drill verified the newest 1,000 audit rows and 100 records and passed,
  whatever the backup held. It now reads both checks page by page to the
  last one, and reports `UNVERIFIED` unless every restored row was checked.
  A backup with erased people cannot pass until `AUD-C14`.

### Fixed — hosted CI

- `scripts/ci-check.sh` exited 1, printing nothing, before running cargo for
  every crate with no committed `Cargo.lock`, so their clippy, test and MSRV
  checks did not run. `scripts/test_ci_check.py` (`docs` stage) covers it.
- The authentication SIEM export database test now accepts `DB_URL`, which is
  what CI sets.
- Prettier formatting in the course front-end's `MatchResultsList.svelte`.

### Fixed — restore drill passing without independent evidence

- A drill from an archive passed using a checkpoint taken from the restored
  service, with row parity and outbox checks that compared nothing. It now
  takes `--manifest` and `--checkpoint-file`, reports each control as `PASS`,
  `FAIL` or `UNVERIFIED`, and the Markdown shows the same results as the
  verdict.
- **Breaking:** exit status 3 means `UNVERIFIED`. The JSON record adds
  `checks` and `verdict`.

### Fixed

- `scripts/run-restore-drill.py` could overwrite the backup it was given:
  `--ephemeral` with `--dump-file` ran `pg_dump -f` onto that file. It now
  exits 2 before starting anything for that pair, for
  `--source-db-url`/`--restore-db-url` with `--ephemeral`, and for a report
  path that is the archive or the MAC key (`tasks.md` AUD-C1). Its unit tests
  now run in the `docs` CI stage.

### Added

- course-service, place-service, and thing-service: real OpenTelemetry
  OTLP export (`tasks.md` PRO-H12 slices 1–3 of 7) — `src/observability.rs`,
  ported from person-service; the fourth, fifth, and sixth entity
  registries with a working exporter alongside person/worker/event
  (PRO-H9). place and thing both needed the `otlp-test-tonic`
  package-rename PRO-H9's three crates needed (despite showing `–` on
  `overview.md`'s gRPC-stub capability row — that row tracks a stub
  module, not a declared `tonic` dependency, and both already declare
  one for their own not-yet-built gRPC task) and both had stale,
  zero-consumer 0.27/0.28 OpenTelemetry dependency pins bumped to the
  family's settled 0.32/0.33 in the same change. See each crate's own
  `CHANGELOG.md` for the full record; `agents/share/{overview.md,
  observability.md,rust-tracing-opentelemetry-stack.md}` updated (also
  correcting a stale claim found while landing course — those docs
  still described worker/event as carrying PRO-H9's dead stub after
  PRO-H9 had already replaced both, 2026-08-28).

### Fixed

- `tasks.md` bookkeeping: **seven** Phase 8 items (PRO-P1, PRO-P8,
  PRO-P10, PRO-P15, PRO-P24, PRO-P28, PRO-P30) had already landed on
  `main` in earlier commits but were never checked off — found while
  working the queue in order, verified each against the actual
  commit/diff rather than trusting the title match, and closed with
  result notes. Also documented (`agents/share/rust-loco-stack.md`) that the family's
  "PostgreSQL NOT SQLite" rule holds at the runtime-driver level, not
  the compiled-code level: `loco-rs`'s own `with-db` feature hardcodes
  `sqlx-sqlite` for every loco-based crate regardless of what that
  crate's own manifest requests (found while verifying PRO-P28).

- `.github/workflows/ci.yml`'s `supply-chain` job now runs the same
  `scripts/ci-check.sh evidence` stage `.woodpecker.yml` does, closing
  a CI-platform divergence that made root AGENTS.md's "byte-identical
  commands" claim false (`tasks.md` PRO-R5).
- Root `AGENTS.md` + `agents/share/overview.md` doc corrections
  (PRO-R6): the "matchers run to §25" claim was false for six of nine
  matcher crates (place/thing/event stop at §13; organization/
  care-pathway/case/portfolio are each still one `spec/index.md`) —
  replaced with the real spread. The Library-crates tables claimed
  entity-ref was "not yet published to crates.io"; checking crates.io
  directly found it **was** published (`entity-ref` 0.2.0, 2026-08-05)
  — fixed that row and added the missing note that integrity-mac, by
  contrast, genuinely isn't published.

### Added

- `examples/compose/authentication-dev.yml`: a new family-reusable
  compose stack running authentication-service in
  `LOCO_ENV=development` — the only mode that logs a real magic-link
  URL to the console (SEC-A3) instead of silently emailing it, for
  anything that needs to complete a real passwordless sign-in without
  SMTP. person-front-end-with-svelte's live-integration suite is the
  first consumer (`tasks.md` PRO-P32; see that crate's own CHANGELOG
  for the full record).
- Dependabot enabled per `spec/dependabot`: GitHub Dependabot security
  updates (`automated-security-fixes`) turned on at the repo level
  (vulnerability alerts were already on), plus a generated
  `.github/dependabot.yml` covering every one of the ~64 Cargo
  workspaces (main crate + `migration/` + `fuzz/` sub-crates, since
  this repo has no root `Cargo.toml` for Dependabot to walk on its
  own) and all 16 SvelteKit front-ends' `npm` packages, plus
  `github-actions`, on a weekly schedule with routine minor/patch
  updates grouped per directory. `scripts/dependabot-generate.sh`
  regenerates the file from the live tree (same discovery pattern as
  `scripts/ci-crates.sh`) so it stays in sync as crates/front-ends are
  added, removed, or moved.
- `.github/FUNDING.yml`: GitHub Sponsors enabled (`joelparkerhenderson`).
  Open Collective intentionally omitted — no collective exists yet.
  CONTRIBUTING.md and NEWS.md updated to match (`spec/free-open-source-funding`).
- Documented the Trusted Publishing intent (`spec/trusted-publishing`):
  a "Publishing" section in README.md and SECURITY.md stating the
  current manual `cargo publish` reality and the plan to adopt
  OIDC-based publishing once it's production-ready across every forge
  and target we use. No publishing behaviour changed.
- Root special files per `spec/special-files-for-public-repos`:
  LICENSE.md, CITATION.cff, CONTRIBUTING.md, SECURITY.md,
  MAINTAINERS.md, GOVERNANCE.md, CODEOWNERS, AI_STATEMENT.md, NEWS.md,
  INSTALL.md, COMPARISONS.md, BENCHMARKS.md, RFC.md, and this file
  (2026-08-26, tasks.md PRO-R3).
- `tasks.md` Phase 8: the professionalization audit queue (2026-08-26)
  — full-tree verification snapshot plus 35 evidence-backed tasks.

### Changed

- Finished the `spec/` reorg: `agents-directory-name-is-lowercase` and
  `rust-msrv-n-minus-3` are directories with `index.md`; all
  repo-wide references swept; the `docs` CI stage exclusion updated
  (PRO-R1/PRO-R2).
- Tightened the Rust MSRV policy from N-3 to **N-2**: the floor moves
  from 1.95 to **1.96**, `ci/msrv.txt` and all 46 non-`fuzz`
  `Cargo.toml` manifests updated, `spec/rust-msrv-n-minus-3/` replaced
  by `spec/rust-msrv-n-minus-2/` (PRO-H13).
- `spec/index.md` now lists the geo-naming, decimal-coordinate,
  serde-float, and special-files specs.

### Removed

- `task.org` (committed editor scratch) from the repo root (PRO-R4).
