# Tasks — delivery checklist

Status legend: `[x]` done · `[~]` in progress · `[ ]` not started.
Every task traces to design (PF-D*) and requirement (PF-R*) ids.
Three-part rule applies: a behavioural change lands as spec edit +
code + tests in one PR.

## Phase 0 — specification

- [x] PF-T0 Cross-cutting spec round: topic files + SDD trio, both
  edition doc scaffolds, root AGENTS.md wiring. (all PF-D*, PF-R*)
  — landed 2026-07-17.

## Phase 1 — service skeleton & topology (PF-R1, PF-R15)

- [x] PF-T1 Scaffold `patient-flow-service-with-rust`: loco app,
  config, migration crate (CI workflows deferred — nested
  workflows don't run in the monorepo), family
  fixtures (forbid-unsafe, thiserror, tracing/OTLP, `/metrics.prom`,
  OpenAPI + Swagger, `Accepts-version` middleware, health routes).
  (PF-D12)
- [x] PF-T2 Migrations + models + CRUD controllers for Site / Ward /
  Bay / Bed with validation → 422, soft delete, audit + event
  emission seam (`PATIENT_FLOW_EVENT_TRANSPORT=memory`). (PF-D2,
  PF-D3, PF-D9; PF-R1, PF-R13)
- [x] PF-T3 Upstream client seam: `src/clients.rs` — one generic
  `EntityRef`-keyed resolver (not per-service traits/modules) with
  `http` + `stub` modes selected by `PATIENT_FLOW_UPSTREAM_MODE`;
  stub-mode boot test; display-name cache. (PF-D11; PF-R15)
- [x] PF-T4 Seed task: synthetic demo hospital — as landed, 1 site
  ("St Elsewhere General"), 5 wards (2 inpatient, 1 assessment, 1
  escalation, 1 virtual), 76 beds (`cargo run -- task seed`). (PF-R15)

## Phase 2 — bed states & journey (PF-R2, PF-R4–R6)

- [x] PF-T5 Pure `flow/` core: bed state machine + transition table
  + deep-clean propagation; exhaustive unit tests. (PF-D4; PF-R2)
- [x] PF-T6 Bed state transition endpoints wiring the pure core:
  `FOR UPDATE` locking, `state_since`, audit + event in-tx (the
  double-placement race test moved to PF-T17). (PF-D9; PF-R2, PF-R13)
- [x] PF-T7 Stay lifecycle: admit / transfer / discharge-ready /
  discharge controllers + Transfer rows + LOS derivation (request
  tests moved to PF-T17). (PF-D5; PF-R4, PF-R5, PF-R6)
- [x] PF-T8 SAFER fields + Red2Green journal (day rows, ≤2 coded
  reasons, same-day edit window) + DTOC clock in the pure core.
  (PF-D4; PF-R6, PF-R7)

## Phase 3 — demand, reads & capacity (PF-R3, PF-R8–R10)

- [x] PF-T9 BedRequest queue + pure-core allocation eligibility +
  ranking + override-with-reason; eligible-count on open requests.
  (PF-D4, PF-D7; PF-R3)
- [x] PF-T10 Whiteboard + stay-detail + locate reads (`as_of` stamp;
  locate read-audit; ETag conditional GET deferred to PF-T17).
  (PF-D6; PF-R8, PF-R9, PF-R13)
- [x] PF-T11 At-a-glance + capacity metrics + Prometheus gauges +
  handover audit query (`?ward=&since=`). (PF-D6; PF-R10, PF-R13)

## Phase 4 — infection control & virtual ward (PF-R11, PF-R12)

- [x] PF-T12 InfectionFlag CRUD + transfer restriction + deep-clean
  gate + bay/ward `closed_to_admissions` + reopen precondition +
  IPC counts in capacity. (PF-R11)
- [x] PF-T13 Virtual ward: virtual slots, step-up / step-down /
  direct-admission flows, no-clean cycle, census. (PF-D8; PF-R12)

## Phase 5 — auth activation surface (PF-R14)

- [x] PF-T14 `auth.rs`: offline PASETO verify + blanket
  `PATIENT_FLOW_REQUIRE_AUTH` guard (guard-all / deny-unless-public)
  + ABAC + `resource.ward` record-level checks + `mask` obligation
  on whiteboard/locate; full family auth test matrix. (PF-D10)

> Phases 1–5 landed 2026-07-18 in one implementation round
> (`patient-flow-service-with-rust`): 24 src modules, 5 migrations,
> 64 DB-free unit tests (state machine, allocation rules, journey,
> auth matrix), clippy-pedantic clean, verified end-to-end against a
> live Postgres 18 (migrate → seed → admit → red-green → flag →
> discharge-ready → discharge → deep-clean gate → locate → audits →
> events → version negotiation → Prometheus). Notes: concurrency
> pinning relies on `FOR UPDATE` locking (dedicated race test is in
> PF-T17); `/events/recent` reads the ring or the outbox per
> transport.

- [x] PF-T17 Request-test suite + conditional board reads — landed
  2026-07-18. `tests/requests/{topology,flows,boards}.rs` (8 tests,
  `--ignored`, Postgres per family convention): topology CRUD +
  422s, the full request→allocate→admit→Red2Green→ready→discharge→
  deep-clean journey, the **double-placement race** (two concurrent
  admits ⇒ exactly one 200), whiteboard/at-a-glance shape, locate +
  its `locate_read` audit pin; `tests/enforcement.rs` (own process)
  runs the auth-activation matrix over live routes including the
  **masked whiteboard** under an allow-with-`mask` policy. The
  whiteboard and at-a-glance reads gained weak-**ETag conditional
  GETs** (`If-None-Match` ⇒ `304`, tag excludes `as_of`; delivered
  in place of the `updated_since` alternative), consumed by the
  front-end poll and forwarded by the BFF proxy. CI workflows stay
  deferred (nested workflows don't run in the monorepo). (PF-D9;
  spec testing.md, whiteboard.md)

## Phase 6 — front-end (PF-R8 UI)

- [x] PF-T15 Scaffold `patient-flow-front-end-with-svelte`
  (SvelteKit 2 + Svelte 5 runes + TS strict, SPA mode + same-origin
  BFF proxy, copy-adapted from the case front-end — the closest
  dependency-light sibling; drift accepted), routes: home ward list,
  whiteboard (+ chrome-less kiosk route, always masked since 2026-12-05), stay
  detail with SAFER/Red2Green/flag/transfer/discharge actions,
  at-a-glance, bed-request board with ranked eligible beds +
  allocate, locate, audits + handover filter. Landed 2026-07-18.
- [x] PF-T16 vitest `BedCard` state × flags matrix (22 tests) +
  Playwright e2e (7 specs) with the API stubbed via `page.route`
  mirroring the endpoint contract (case-front-end precedent — fails
  loud on contract drift, no Rust service needed); `svelte-check`
  clean. Landed 2026-07-18.
- [x] PF-T15a Follow-on UI, landed 2026-07-19 (no separate PF-R/PF-D;
  same-day extension of PF-T15's route set — see
  [front-end CHANGELOG](../patient-flow-front-end-with-svelte/CHANGELOG.md)):
  Lily Design System chrome (`ThemePicker`/`LocalePicker` in the
  non-kiosk nav, 45-theme catalogue incl. NHS themes, RTL-aware
  locale); a `/wards` index route (SVAR DataGrid + FilterBar); a
  `/edd` route (SVAR Calendar, month view, read-only expected-
  discharge overview). `@svar-ui/svelte-{kanban,gantt,filemanager}`
  are installed as candidate-feature seams with no route yet.
- [x] PF-T18 BFF session + PASETO exchange — landed 2026-07-18,
  copy-adapted from the case front-end: `lib/server/{session,auth}.ts`
  (httpOnly `__Host-mxi_session` cookie helpers; magic-link request /
  verify / signout / token-exchange calls), `/signin` (server action),
  `/verify` (server-side token exchange → cookie → redirect),
  `/signout`, and the proxy now exchanges `locals.sessionId` for a
  short-lived PASETO and injects the bearer. Inert until
  `PATIENT_FLOW_REQUIRE_AUTH` + the auth service are deployed; no
  token ever reaches browser JS. (spec auth.md)

## Phase 7 — cross-service journey (time-based analysis)

- [x] PF-T19 `GET /api/stays/{pid}/time-analysis` — landed 2026-08-24
  ("Add time-based analysis, and the journey links it needs").
  Serves the stitched-journey timeline contract that
  `care-pathway-service`'s `continues_as` link follows across a
  service boundary (its `src/journey.rs`): clock bounds, elapsed
  span, and value-adding time, so a journey that begins on a care
  pathway and continues into an inpatient stay is measured end to
  end. Value-adding time is derived straight from the stay's
  `Red2Green` day classifications — a green day is the value-adding
  time, unclassified days count as non-value-adding (matching the
  denominator rule in
  [`agents/share/time-based-analysis.md`](../../agents/share/time-based-analysis.md)) —
  and the response carries `coverage`/`confidence` so an
  under-classified stay (classification only starts once the board
  is in use) reads as "we do not know" rather than "inefficient". A
  sensitive read like the MDT view: record-level ABAC, audited
  (`stay_time_analysis_read`); the `mask` obligation is deliberately
  not applied since the response carries only durations, no
  identifiers. Covered by `tests/requests/flows.rs`
  (`full_journey_request_to_deep_clean`).
  (src/controllers/stays.rs, src/flow/journey.rs)

## Staff utilisation (permitted 2026-08-25, blocked on inputs)

- [ ] PF-T-U1 **Roster / staff-capacity source**: who is on shift, for
  how long, with non-working time (leave, study leave, non-clinical
  duty) that **subtracts from the denominator** rather than counting as
  idle. Distinct from the `allocation` module, which is **beds**.
- [ ] PF-T-U2 **Effort source**, labelled **asserted** — never inferred
  from bed moves or Red2Green day classifications, which are by-products
  of the work and must stay trustworthy.
- [ ] PF-T-U3 The utilisation figure with the five obligations in
  [`agents/share/time-based-analysis.md` §7.1](../../agents/share/time-based-analysis.md).
  (capacity.md)
  — **Acceptance:** a nurse off for the whole window reports `null` with
  a reason, **not 0%**; a window below the suppression floor is `null`,
  justified as a re-identification control; the response carries
  numerator, denominator and the configuration behind them, and ships
  beside occupancy and the open-request escalation signal; **no endpoint
  returns per-person cycle time, throughput or flow efficiency**, and
  none is derivable by arithmetic from what is returned.

## Follow-on hardening (found 2026-09-04)

- [x] PF-T20 **OpenAPI doc missing `/api/stays/{pid}/time-analysis`.**
  *(resolved 2026-09-05.)*
  `src/openapi.rs` is hand-written and its own `spec_shape` test only
  spot-checks a fixed path list; PF-T19 (landed 2026-08-24) added the
  route to `app.rs` and `stays.rs` but never added a `paths` entry here
  — *(verified: `grep -c time-analysis src/openapi.rs` returns `0`)*. A
  FHIR-agnostic client discovering the API via `/api-docs/openapi.json`
  cannot see this endpoint exists. Three-part: add the `paths` entry
  (mirroring the `/api/locate/{person_ref}` sensitive-read shape already
  documented there) and extend `openapi.rs`'s `spec_shape` test to assert
  `/api/stays/{pid}/time-analysis` is present, closing the exact gap that
  let this drift happen unnoticed.
  - **Resolved.** Added the `paths` entry (audited sensitive-read
    summary, no mask obligation noted per the handler's own doc
    comment) and extended `spec_shape` to assert the path is present.
- [x] PF-T21 **No allowlist test on the time-analysis response shape.** *(resolved 2026-09-05.)*
  `tests/requests/flows.rs::full_journey_request_to_deep_clean` asserts
  the documented fields (`lead_time_ms`, `value_time_ms`, `span_days`,
  `classified_days`, `clock.*`, `confidence`) are *present*, but nothing
  asserts the top-level key set is *exactly* that — so a future change
  could add a per-person rate/throughput field to the response without
  any test failing, silently breaking the family-wide refusal in
  [`agents/share/time-based-analysis.md` §7](../../agents/share/time-based-analysis.md)
  — *(verified by reading the full assertion block in `flows.rs`, lines
  ~99–125: every check is presence-only, none enumerates the object's
  keys)*. This is the same acceptance bar **PF-T-U3** above already
  states for the not-yet-built utilisation endpoint; PF-T19's endpoint
  shipped first and never got the equivalent pin. **Acceptance:** the
  test asserts `timeline.as_object().unwrap().keys()` is a subset of a
  named allowlist (or an exact `BTreeSet` match), so adding an
  undocumented field fails CI rather than shipping silently.
  - **Resolved.** Added an exact `BTreeSet` comparison right after the
    `timeline` fetch in `full_journey_request_to_deep_clean`: the
    response's top-level keys must equal the eleven-entry allowlist
    (`as_of`, `stay`, `note`, `clock`, `lead_time_ms`, `value_time_ms`,
    `span_days`, `classified_days`, `green_days`, `coverage`,
    `confidence`) read off `src/controllers/stays.rs::stay_time_analysis`'s
    actual `json!({...})` body, not guessed from the doc comment. A
    future field addition/removal now fails this assertion instead of
    silently changing the wire contract. Verified against a real
    Postgres 18 via `scripts/ci-check.sh test-db
    patient-flow/patient-flow-service-with-rust`: full DB-gated suite
    passes (1 + 8 tests across the crate's two suites), 0 failed;
    `cargo test --lib`: 72 passed (unchanged), 0 failed; `cargo
    build`/`clippy --all-targets -- -D warnings` clean.
- [x] PF-T22 **Front-end has no page-visit sign-in guard.** *(resolved
  2026-09-05.)* `src/hooks.server.ts` (PF-T18) stashed `locals.sessionId`
  from the cookie but nothing redirected an anonymous visitor away from a
  clinical/PII route (whiteboard, stay detail, bed-request board,
  locate) — *(verified: `grep -rn requireSignedIn src` returned zero
  hits, and no `+layout.server.ts` existed anywhere under `src/routes`)*.
  This matched repo `tasks.md` **WEB-1**'s finding that the
  `requireSignedIn` pattern PRO-H10 added to the ten entity front-ends
  never reached any of the five consumer apps — this is the first of the
  five to close it, following WEB-1's own fix pattern (a stubbed session
  cookie makes guarded pages render in the existing suite rather than
  weakening the guard) and the identical `+layout.server.ts` shape
  already shipped for `workforce-planning-management`
  (WPM-T38)/`contact-relationship-management` (CRM-T26)/
  `content-management-system` (CMS-T31). Today's only real gate remains
  `PATIENT_FLOW_REQUIRE_AUTH` on the API, which defaults off (per
  `agents/share/security.md` §4), so an anonymous visitor with front-end
  access previously saw live patient data.
  **Resolution:** new root `src/routes/+layout.server.ts` redirects
  `303` to `/signin` when `locals.sessionId === null`, except for
  `/signin`, `/verify`, and any path ending `/kiosk` — the whiteboard's
  wall-touchscreen display (`/wards/[pid]/kiosk`, always masked; `auth.md`
  "Kiosk devices") is not redirected, so it stays
  reachable regardless of the `masked` query value, matching the same
  path shape `+layout.svelte` already uses for its own chrome-less
  kiosk rendering. `tests/e2e/board.spec.ts` split into a `sign-in gate`
  describe (no session cookie: a protected page and the home page both
  redirect to `/signin`, `/signin` itself stays reachable, and the
  kiosk's existing masked-mode content assertions now run signed
  **out** to prove the exemption) and a `signed-in smoke coverage`
  describe wrapping every pre-existing test behind a `beforeEach` that
  injects the fake `__Host-mxi_session` cookie (WPM-T38's exact
  pattern — the server checks the cookie's presence only, never its
  validity). Verified: `npm run check` (svelte-check) clean, `npm test`
  (vitest, 22/22) clean, `npx playwright test` 10/10 passed (twice, to
  rule out flake), `npm run lint` clean save for one pre-existing,
  untouched `.d.ts` formatting warning.
- [x] PF-T23 **Zero test coverage on the BFF session/token-exchange
  code.** *(resolved 2026-09-06.)* `src/lib/server/{session,auth}.ts`
  (PF-T18's httpOnly-cookie helpers, magic-link request/verify, and the
  session→PASETO `exchangeToken` call) had no direct unit tests — only
  `bed-card.test.ts` existed when this task was written; `verify.test.ts`
  was added since (the PF-T19 `/verify` network-error-crash fix pass)
  but only exercises `session.ts`/`auth.ts` indirectly through the
  `/verify` `load` function, not their own branches (e.g.
  `sessionIdFromResponse`'s `getSetCookie`-absent fallback,
  `requestMagicLink`'s body shape, `exchangeToken`'s null-token and
  non-ok branches, `signout`'s skip-if-no-token path) — and
  `tests/e2e/board.spec.ts` stubs the proxy wholesale via
  `page.route("**/api/proxy/**", …)` rather than routing through
  `src/routes/api/proxy/[...path]/+server.ts`.
  - **Resolved.** New `tests/unit/session.test.ts` (9 cases) covers
    `parseSessionId`/`sessionIdFromResponse` directly, including the
    `getSetCookie`-unavailable fallback and the cookie-attribute pins;
    new `tests/unit/auth.test.ts` (10 cases) covers `verifyMagicLink`,
    `requestMagicLink`, `exchangeToken`, and `signout` against a
    mocked `fetch`. For the proxy half of the acceptance, rather than
    adding a Playwright e2e test — which would mean either standing up
    the real patient-flow service or restructuring this app's
    deliberately backend-free e2e config (`playwright.config.ts`'s own
    comment: "no running Rust service is required") — new
    `tests/unit/proxy.test.ts` (8 cases) imports and invokes the actual
    `GET`/`POST` route handlers directly (the same no-browser pattern
    `verify.test.ts` already established for `/verify`'s `load`
    function), with only `exchangeToken` mocked: header
    stripping/stamping, the session→Bearer exchange (present, absent,
    and failed-exchange branches), body forwarding, and response
    header allow-listing are all exercised against the real handler
    code, not a `page.route` stub. `npm test` (vitest) 52/52 (was 22);
    `npm run check` clean; `npm run lint` clean save for the
    pre-existing, untouched `svar-filter-augment.d.ts` warning noted in
    PF-T21/T22.
- [x] PF-T24 **Fix: the `/edd` calendar (PF-T15a) never actually showed
  an expected-discharge event.** *(resolved 2026-09-06.)*
  `@svar-ui/calendar-store` requires an all-day event's `end` to be
  strictly after `start`, but `+page.svelte` passed `end: day` — the
  same `Date` object as `start` — so the SVAR Calendar widget silently
  dropped every EDD event it was ever asked to show, and the route had
  zero test coverage to catch it (confirmed: `grep -n "edd" tests/`
  matched only unrelated `BedCard.edd` fixture fields, never the
  `/edd` route or `edd-calendar` testid). The identical bug and fix
  already landed in worker-front-end's and person-front-end's
  `/expiry` calendars. Fixed by computing the following calendar day
  as `end`; new Playwright test stubs one occupied bed with an EDD on
  the 12th of the current month (a fixed date would eventually scroll
  outside the widget's default "today's month" view), asserts the
  event renders, and asserts selecting it navigates to `/stays/{pid}`.
  Verified the assertion actually fails without the fix before
  confirming it passes with it.

- [x] PF-T25 **Optional Keycloak bearer acceptance; PASETO as a feature
  (KC-1, 2026-09-29).** `paseto` (default) and `keycloak` (off) cargo
  features on the service; `PATIENT_FLOW_KEYCLOAK_*` configuration;
  `auth::request_claims` / `auth::enforce_request`;
  `tests/keycloak_guard.rs` (DB-free). Verifier side:
  `authentication-verifier` KC-1; reference: organization-service.

- [x] PF-T26 **Move from SeaORM to sqlx (2026-11-08).** Repo
  `spec/tech-stack/index.md` §5. Every statement is a `query!` /
  `query_as!` / `query_scalar!` literal in `src/models/`, including
  the queries the controllers, the seed task and the truncate used to
  build themselves; `.sqlx/` committed. The five SeaORM schema-builder
  migrations are plain SQL under `migrations/`, written from a
  `pg_dump` of the old schema and proven identical by a second dump.
  `migration/` and `src/models/_entities/` are gone. Wire JSON,
  locking (`FOR UPDATE` on placement), audit + outbox in the mutation's
  transaction, and the error statuses are unchanged. Unit tests 74, DB
  suite 9, both as before. No record-integrity module, so INT-V1 does
  not apply. (PF-D3, PF-D9, PF-D12)

## Found moving to sqlx (2026-11-08)

All five were true under SeaORM too; the move kept them, and they are
fixed here. Repo `tasks.md` carries the same IDs.

- [x] PF-U1 **`updated_at` never changed.** No write set it and there is
  no trigger, so it always equalled `created_at`. Every `UPDATE` in
  `src/models/` (16, soft deletes and the relay ack included) now sets
  `updated_at = now()` in the SQL. DB test
  `an_update_moves_updated_at_forward` (ward `PUT`, bed transition, bay
  `PUT`) failed before, passes after.
- [x] PF-R1 **Concurrent same-day `Red2Green` POSTs answered `409`.** The
  handler read today's row, then inserted or updated it, so two POSTs
  that both read nothing both inserted and the second broke
  `red_green_stay_day`. It is now one
  `INSERT … ON CONFLICT (stay_pid, day) DO UPDATE`
  (`red_green_days::Model::upsert`), in the same transaction as its
  audit and outbox rows, returning the day's row as before; `insert`,
  `reclassify` and the now-unused `for_stay_on` are gone. DB test
  `two_same_day_red_green_writes_give_one_row` holds two transactions
  open before either writes and commits them in order: before, the
  second failed with `23505`; after, one row with the later write.
- [x] PF-C1 **Loco-era `config/production.yaml`.** axa reads no config
  file; the (git-ignored) file is deleted, and the edition spec's
  "Config" line now describes the environment and `src/app.rs`
  defaults. The tests' `#[ignore]` reasons and doc comments that named
  `config/test.yaml` now name `DB_URL`.
- [x] PF-D1 **Stale counts and ignores.** README: 75 unit tests (was
  64), 12 DB tests. `deny.toml`: all 12 advisory ignores were
  `advisory-not-detected` on the axa + sqlx tree and are removed
  (`ignore = []`); `cargo deny check` is clean.
- [x] PF-O1 **Relay poll unused and unpinned.** No relay or drain loop
  exists in this crate, but `spec/integrations.md` and `spec/audit.md`
  specify the outbox → Fluvio relay (Phase 3), so
  `event_outbox::Model::unpublished` / `mark_published` are kept for it
  rather than removed. DB test
  `a_second_relay_does_not_see_rows_the_first_holds` pins the
  `FOR UPDATE SKIP LOCKED` (it fails with the clause removed) and the
  ack. DB suite 9 → 12; unit tests 75, unchanged.

## Production gates (P0 — design-only until a real deployment)

- [ ] PF-T-G1 Clinical safety case (DCB0129/0160) + named CSO.
- [ ] PF-T-G2 IG: DPIA, DSP Toolkit, retention schedule,
  subject-access slice.
- [x] PF-T-G3a Kiosk device identity with mandatory masking (repo
  AUD-G8, 2026-12-05; `auth.md` "Kiosk devices").
- [ ] PF-T-G3 Security activation: REQUIRE_AUTH on, ABAC policy
  mounted, TLS, masked corridor mode verified.
- [ ] PF-T-G4 Resilience: HA deployment + failover test + paper
  fallback procedure.
