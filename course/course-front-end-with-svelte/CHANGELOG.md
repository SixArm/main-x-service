# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec.md](./spec/index.md) — single source of truth (numbered §1–§18; live work queue in §13); [README.md](./README.md) — user-facing intro; [AGENTS.md](./AGENTS.md) — agent guide.

## [Unreleased]

### Fixed — Load more on the course list (UPD-9)

- An answer that arrives after a newer search no longer joins or replaces its
  rows, and no longer brings back **Load more** for the old one.
- **Load more** no longer shows a row twice when a course is created between
  two pages.
- On `/courses`, changing the toggle no longer replaces a typed search with the
  one in the URL (UPD-9).

### Fixed — sign-out when the authentication service is down

- Signing out works when the authentication service cannot be reached. It
  used to answer a 500 and leave you signed in. The local cookies now
  always go, and the failed revocation is logged without any credential.

### Changed — links use the Lily theme's link colours

Links take `--lily-link` and its `-hover`, `-active` and `-visited` states
from `@lilydesignsystem/themes` (0.13), which every theme checks at 4.5:1
against the page, in place of the primary fill colour, which in some themes
fell below that. The old colour stays as the fallback before a theme loads.
The two NHS Wales DHCW themes (light and dark) that came with
`@lilydesignsystem/svelte-picker-bar` 0.12 are now in the theme picker.

The commented Lily `Button` example in the root layout imports from the
package's own path (`@lilydesignsystem/svelte-headless/Button`), the form
svelte-headless 0.19 publishes; the old `src/lib/...` path no longer exists.

### Changed — the list loads further pages (CUR-1)

- `/courses` follows the service's `Link: rel="next"` with a "Load more"
  button; the proxy relays the header. `search` no longer takes `offset`.

### Security — widget fonts served by this app (AUD-M9)

- The SVAR widgets' icon font and Open Sans are served from `static/svar/`,
  every widget theme is given `fonts={false}`, and `cdn.svar.dev` is no
  longer in the content security policy.

### Security — content security policy and frame protection

- Every page now carries a content security policy,
  `x-frame-options: DENY`, `x-content-type-options: nosniff` and
  `referrer-policy: same-origin`. Before, none was set (AUD-M4).
- A deployment that framed this app, or added a script, font or API from
  another origin, must change `src/lib/security-headers.ts`.

### Fixed — sign-in could not get a token, so requests went out anonymous

- The BFF sent no `X-CSRF-Token` on `POST /api/auth/token`, so the
  authentication service answered `403`: the proxy forwarded requests
  without a bearer token, and **sign-out cleared the cookie but left the
  session live**. The session's own token is now kept at sign-in and sent
  on each exchange. Reproduced and re-checked against a real
  authentication service.
- Anyone signed in before this change must sign in again. Their old
  sessions stay valid until they expire.

### Changed

- The API client reads the service's new responses: a success is the bare
  body, and an error is an RFC 9457 problem, whose `detail` (else `title`)
  becomes `ApiError.message`, `code` becomes `ApiError.code`, and `errors`
  becomes `ApiError.details`. `ApiResponse` and `ApiErrorBody` are replaced
  by `Problem`.

### Changed — PickerBar now uses Lily's default themes and text sizes, not app-specific lists

`spec/lily-design-system-svelte-with-picker-bar/index.md` calls for
"all Lily default themes (not any application-specific custom
themes)" and "all Lily default text sizes." Removed the hand-maintained
`THEMES`/`THEME_LABELS` (41 slugs — the DaisyUI catalogue plus this
project's own NHS England/Scotland/Wales patient & practitioner
themes, but still a subset of Lily's own 45, missing `adobe-spectrum`,
`mozilla-protocol`, and the UK/US government themes) and
`SIZES`/`SIZE_LABELS` (a custom 4-step `small`/`medium`/`large`/
`x-large` scale) arrays; `PickerBar` now gets no `themes`/`sizes` prop
at all, so it uses its own `DEFAULT_THEMES` (45, alphabetical, UK/US
government themes grouped at the end — this project's NHS themes are
part of that same default catalogue) and `DEFAULT_SIZES` (the 7-step
`largest`…`smallest` scale) directly — a superset of what was offered
before, not a behavioural narrowing.

`src/app.css`'s `[data-text-size]` rules rewritten for the new 7-step
scale (was 3 rules for `small`/`large`/`x-large`; `medium`/`normal`
unscaled either way).

### Changed — chrome consolidated onto Lily `PickerBar`; locale picker restored

The top-of-page chrome (theme, text-size, share pickers) previously
wired `ThemePicker`/`TextSizePicker`/`SharePicker` individually in
`+layout.svelte`. Replaced with the single Lily
`lily-design-system-svelte-picker-bar` component, which composes all
four pickers — theme, locale, text-size, share — as one row.

This restores a locale picker to the chrome: it was removed some time
ago in favour of share/text-size (see the stale comment previously in
`src/lib/i18n.svelte.ts`), and `PickerBar` bundles all four
unconditionally with no way to omit one. Wired with `applyDir={false}`
and `onChange={(code) => i18n.set(code)}`, since this app's own
`i18n.svelte.ts` store already reflects `lang`/`dir` onto `<html>`.
The locale label reuses this project's existing `chrome.language` key
(already translated in every locale — course never had person's
`nav.language` naming).

`SHARE_TARGETS` gained an `email` (`mailto:`) target and now orders
Email / LinkedIn / Reddit / Bluesky / Mastodon; the Mastodon target
now points at `mastodonshare.com` instead of `mastodon.social/share`
(a generic sharer rather than one specific instance).

New dependencies: `lily-design-system-svelte-locale-picker`,
`lily-design-system-svelte-picker-bar` (both `file:` deps on the
sibling Lily checkout, same pattern as the existing four).

Also added `en_US` ("English (United States)") to `src/lib/i18n.svelte.ts`'s
`LOCALES`/`LOCALE_LABELS`/`STRINGS` (a duplicate of `en`'s copy — `en`'s
own strings were already American-spelled, so this is a distinct
locale-picker entry, not a spelling fork) and taught `normaliseLocale`
to match a region variant like `en_US`/`en-US` exactly before falling
back to stripping to its primary subtag (previously `en_US` would have
silently collapsed to `en`, since only the primary subtag was ever
checked).

### Fixed — `/verify` crashed with a raw 500 when the authentication service was unreachable (T-35)

`src/routes/verify/+page.server.ts` called `await verifyMagicLink(fetch,
token)` with no `try`/`catch`. A network-level failure (the
authentication service unreachable, timed out, connection reset) makes
`fetch` throw rather than resolve — uncaught, that propagated out of
`load` and SvelteKit rendered its generic 500 error page instead of
this route's own friendly UI. The same bug class was found and fixed
first in `place-front-end-with-svelte` (T-26) and
`thing-front-end-with-svelte` (T-23); ported here: a `try`/`catch`
around the call, a new `"serviceUnavailable"` error variant, and its
message in `+page.svelte`. New `tests/unit/verify.test.ts` unit-tests
the `load` function directly (missing token / service unavailable /
invalid token), verified to fail with the `try`/`catch` reverted and
pass with it restored. See spec §13 T-35.

### Fixed — `/calendar` silently dropped a same-day instance window (T-34)

`src/routes/calendar/+page.svelte` set an all-day window event's `end`
to `schedule.end_date ?? schedule.start_date` — with no `end_date`
(the common case), `end` equalled `start` exactly, and the SVAR
`@svar-ui/calendar-store` all-day path requires a strictly later `end`
(`!(e.end > start)` silently drops the event), so the instance's
schedule window never rendered. Same bug class already found and
fixed in the person/worker/event/project-portfolio-management/
patient-flow/contact-relationship-management front-ends this session.
`end` is now computed as one calendar day past the later of
`start_date`'s and `end_date`'s day, so both a same-day window and a
genuinely multi-day one render correctly. New Playwright test in
`tests/e2e/courses.spec.ts`, verified to fail without the fix and pass
with it. See spec §13 T-34.

### Added — Playwright smoke coverage for `/board`, `/calendar`, and the course detail/audit shells (T-30, T-31)

Pure test-writing, no behaviour change. `/board` and `/calendar`
landed 2026-07-19 but `tests/e2e/courses.spec.ts` never gained a case
for either (T-30); `/courses/[id]` was only touched incidentally by
the GDPR-export test (which never asserted the heading, Edit link, or
Audit link) and `/courses/[id]/audit` was never visited by any test at
all (T-31). Four new tests: `/board` stubs an empty search result and
asserts the `course-board` Kanban wrap plus all four lifecycle column
headings (draft/published/archived/retired — the columns are the
fixed `COURSE_STATUSES` list, independent of course data, so an empty
result set is enough to exercise the render path); `/calendar` stubs
an empty search result (which short-circuits the `listInstances()`
fan-out) and asserts the `instance-calendar` wrap; the course detail
test stubs one record and asserts the heading plus the Edit and Audit
links; the audit test stubs one entry and asserts the heading and the
entry's action text. See spec/13-tasks.md T-30/T-31.

### Added — GDPR export download on the detail page (T-20)

A button on `/courses/[id]` fetches `GET /api/courses/{id}/export` through the
existing `CourseRepository.exportGdpr(id)` and saves the payload as
`course-<id>-export.json` (Blob object URL + synthetic anchor; the button is
disabled while the request is in flight). New i18n keys across all 13
locales; a repository test pins the endpoint and a Playwright smoke test
asserts the real browser download — filename and saved bytes.
Copy-adapted from person's reference (repo `tasks.md` WEB-5).

### Changed — T-13, T-16, T-17 closed (2026-09-03, repo WEB-6)

Three tasks open word-for-word in six front-ends, closed with reasons
rather than left as identical unticked rows: T-13 (SSR-safe loads)
contradicts this project's CSR-only + BFF design (`ssr = false`); T-16
(a theme module) is superseded by the Lily `ThemePicker` adopted
2026-07-31; T-17 (check-duplicates preview) is already delivered by
T-6 — `POST` answers `409` with the candidates without creating, and
the form shows them. T-17's investigation found a real gap that is
the service's, not this app's: no override exists to create past a
`409`. Doc-only; no behaviour.

### Fixed

- **2026-08-29 — PRO-P8: `COURSE_API_URL`'s code fallback (`src/lib/server/config.ts`) fixed from `http://localhost:5150` to `http://localhost:8084`, T-28.** The old fallback silently pointed an unconfigured dev environment at the family's shared generic loco port rather than at `course-service-with-axum`'s own documented dev port; no explicit-choice rationale for 5150 exists anywhere in this project's docs, so this was a copy-paste bug from a sibling front-end, not a deliberate convention. `.env.example`, `README.md`, and `index.md` updated to match (they already documented 8084 as the "real" default and flagged the fallback as wrong).

### Documentation

- **2026-08-29 — PRO-P8: corrected the false "the service has no FHIR surface" claim in `AGENTS.md`.** `course-service-with-axum` mounts `/fhir/Basic{,/{id}}` + `/fhir/metadata` (T-20, landed and tested). The absence of a FHIR viewer here is a front-end scope choice — the resource is a deliberately non-standard best-effort `Basic` wrapper (`agents/share/fhir.md` §3), and every sibling front-end likewise ships no FHIR UI — not evidence the backend lacks one.
- **2026-08-04 — DOC-4 pass: recorded the 2026-06-18 BFF auth + i18n
  landing that had never been written down here.** The family-wide
  auth-migration commit (2026-06-18) added this app's full BFF —
  `src/hooks.server.ts`, `src/lib/server/{auth,config,session}.ts`,
  `/signin` + `/verify`, the `/api/proxy` reverse proxy injecting a
  server-exchanged PASETO — plus the 13-locale i18n catalog
  (`src/lib/i18n.svelte.ts`) and the `ThemePicker`/`LocalePicker` in
  the layout shell. None of it was ever recorded here, and
  `spec/01-purpose-and-vision.md`, `spec/02-scope.md` (which flatly
  listed auth, i18n, and the theme switcher as **out of scope**),
  `spec/03-stakeholders-and-users.md`, `spec/12-compliance.md`,
  `spec/13-tasks.md` (T-24 still `[ ]`), `spec/15-roadmap.md` (auth
  still listed as a future v0.4), and `AGENTS.md` all still described
  it as unshipped. Also fixed: `.env.example` and `index.md`
  documented a stale `PUBLIC_API_BASE_URL` (port 8084) env var that
  the BFF code doesn't read — the real server-only vars are
  `COURSE_API_URL`/`AUTH_API_URL`, which `README.md` already named
  right but with the wrong default for `COURSE_API_URL`: it (and
  `index.md`) listed `5150`, mirroring `src/lib/server/config.ts`'s
  own fallback, but `course-service-with-axum` is the one service in
  the family whose dev config overrides the loco default to `8084`
  (confirmed live against `course-service-with-axum/config/development.yaml`)
  — a developer who skips `cp .env.example .env` gets silently routed
  to the wrong port. Docs now state the real `8084` default; the
  code's own fallback constant is untouched and flagged as T-28
  rather than silently changed. `README.md`'s Stack/Project-layout
  sections still named the removed `wx-svelte-grid`/`wx-svelte-core`
  packages (migrated to `@svar-ui/svelte-*` 2026-07-19) and undercounted
  the unit-test suite (27 vs the real 35 — `i18n.test.ts` and
  `layout.test.ts` were uncounted). New spec tasks T-25 (retroactive
  record), T-26 (CSRF + route-level auth guard — neither exists yet),
  T-27 (`/signin`/`/verify` are still English-only by design).

### Added

- 2026-07-19 — SVAR moderate fit: new **/calendar** route (nav-linked): every course instance's
  schedule window as an all-day span plus its concrete sessions as
  timed events in the SVAR Calendar (read-only; courses via search,
  instances fanned in per course); selecting an entry opens the
  course. And a new **/board** route: courses as SVAR Kanban cards
  by lifecycle status (draft / published / archived / retired) —
  drag writes the status via the full-record PUT and reloads.
  +nav.calendar/nav.board x 13 locales, and a new
  `listInstances(id)` client method.

- 2026-07-19 — SVAR component seams: **@svar-ui/svelte-calendar**,
  **@svar-ui/svelte-kanban**, **@svar-ui/svelte-gantt**, and
  **@svar-ui/svelte-filemanager** are installed (no routes yet —
  candidate features are catalogued per project; see the roadmap).

- 2026-07-19 — SVAR DataGrid + Filter: the courses index grid migrates from `wx-svelte-grid` to
  **@svar-ui/svelte-grid**, with a **@svar-ui/svelte-filter**
  FilterBar above it (client-side filtering). Legacy `wx-svelte-*`
  deps removed.

### Documentation

- **Harmonization pass: propagated the v0.2.0 phonetic-search removal
  into the spec and docs.** FR-2 and §2 (Scope) still required /
  listed a `phonetic` toggle that the code removed in v0.2.0 (the
  service documents `phonetic` as a no-op). FR-2 now requires only the
  `fuzzy` toggle and records the omission; §2.1 drops `phonetic` and
  §2.2 lists it as out of scope; README + `index.md` route maps no
  longer advertise phonetic search. New §13 T-22 tracks re-adding the
  toggle once the service grows a real Soundex search path.
- **Relaxed FR-9 to match the merge code.** FR-9 said the merge page
  MUST issue a preview GET *before* POST `/api/courses/merge`,
  implying preview is a precondition. The code makes preview an
  optional "Load preview" action; `doMerge()` validates both IDs are
  present and differ, `confirm()`s, then merges without requiring a
  preview. FR-9 reworded to "MUST offer a per-ID GET preview"; §13
  T-23 captures the alternative (gate Merge on a successful preview)
  if that policy is ever wanted.
- **Rewrote `agents/testing.md` to match reality.** It documented a
  third "Integration" layer with a `tests/integration/` directory and
  a `pnpm test:integration` script (neither exists), named unit files
  `apiClient.test.ts` / `coursesRepository.test.ts` /
  `createForm.test.ts` (actual: `client.test.ts` / `courses.test.ts`),
  showed the `ApiClient` constructor with positional args
  (`new ApiClient("http://test", fetchMock)` — it takes an options
  object), pinned the duplicate-check endpoint as `/duplicates`
  (actual: `/check-duplicates`), and referenced `pnpm svelte-check`
  (actual: `pnpm check`). All corrected; the Integration section is
  now the manual live-integration pass that spec §11 already records.
- **`index.md` worked-example drift.** The match-check flow described
  a "display threshold slider"; the page uses a numeric input
  (`<input type="number">`), not a slider. Corrected, and the
  search worked-flow now notes the single Fuzzy toggle (no phonetic).
- **`README.md` Project-layout block carried sibling copy-adapt
  artefacts.** It listed a `types.ts` exporting `HumanName` and a
  `HumanNameInput.svelte` component — neither exists. Replaced with
  `CourseIdentifier` and `CourseIdentifierInput.svelte`; dropped
  "phonetic" from the `/courses` row.
- **v0.1.0 entry asserted Person/Thing domain shapes.** Added a note
  (below) clarifying the real Course identifier schemes,
  `DETERMINISTIC_TYPES`, `MatchBreakdown` components, and the
  `/check-duplicates` endpoint, since the original entry was copied
  from a sibling project before the Course types were finalised.

### Added

- **Extracted `CourseForm` validation + wire-normalisation into a pure
  module** (`src/lib/components/courseFormValidate.ts`, exporting
  `validateCourse` + `normalizeForWire`). `CourseForm.svelte` now
  imports them instead of defining them inline. No behaviour change —
  the move makes the FR-4 rules unit-testable without a DOM mount.

### Tests

- Added unit coverage for previously-untested spec'd behaviour (9 → 27
  vitest tests):
  - `courseFormValidate.test.ts` — `CourseForm` validation rules
    (FR-4: required name, http(s) URL fields on `url` /
    `additional_type` / `license`, `course_code` ≤ 100,
    `number_of_credits` ≥ 0) and the `normalizeForWire` blank→undefined
    sweep (incl. nested identifier `url`/`name`).
  - `form.test.ts` — the `createForm` controller: deep-clone of
    `initial`, validate-blocks-submit, onSubmit-runs-on-valid,
    submit-error capture + `submitting` reset, per-field error
    set/clear, `update`/`setValue`, and `reset`.
  - `courses.test.ts` — two new cases pinning
    `CourseRepository.search` query-param wiring (FR-1/FR-2:
    `q` / `fuzzy` / `limit` / `offset` / `phonetic` forwarded; unset
    params omitted). `phonetic` is still accepted by the client type
    for service parity (the list-page toggle stays removed — §13 T-22).

### Fixed

- Prettier formatting drift across `src/` (left behind by recent
  BFF/auth-era edits) broke the `pnpm lint` (`prettier --check src`)
  gate. Reformatted with `pnpm format`; no behavioural change —
  `svelte-check` and the vitest suite are unchanged and green.
- **`API_BASE_URL` default pointed at the wrong service.** The
  fallback was `http://localhost:8080` — the person-service slot in
  the Main X Index family. Course Service runs on host port 8084
  (docker-compose default + every README / index.md / AGENTS doc).
  A developer running `pnpm dev` without setting
  `PUBLIC_API_BASE_URL` silently routed every API call to the
  wrong service (or to nothing). Default updated to 8084 with a
  comment explaining the family-port-allocation gotcha.
- **README + `.env.example` carried the same 8080 mistake.** README
  prereq + configuration table both said default 8080; `.env.example`
  shipped `PUBLIC_API_BASE_URL=http://localhost:8080` AND a leftover
  "Person Service" comment from the sibling copy-adapt. All three
  realigned to 8084 with notes on the family port allocation.
- **spec.md §7 + §10 SSR pointers named T-7 instead of T-13.** T-7
  was "Detail / edit / soft-delete" (already shipped). The SSR /
  `event.fetch` follow-up lives at §13 T-13. Both pointers re-aimed.
- **spec.md §16 OQ-4 was stale.** Said "revisit when the third
  sibling front-end ships" — six entity front-ends have long since
  shipped (person / worker / place / thing / event / course). The
  trigger condition fired iterations ago. Marked resolved with a
  note that the drift policy held up: this session's shape-
  mismatch sweep (e.g. `ScoredCandidate` adding `name` +
  `course_code`) fixed cleanly per-project without needing a
  shared package. No `mxi-svelte-core`; copy-adapt per project.

- **spec.md §15 Roadmap was misaligned with the just-cut v0.2.0.**
  Said v0.2 would carry "SSR-safe load functions; Lily Dialog/
  Combobox integration; identifier/address edit UI" — none of
  those shipped in v0.2 (which was bug fixes + realignment). The
  v0.4 bullet talked about scaffolding sibling front-ends "for
  Worker / Place / Course / Event" — but this IS the Course
  front-end and the other five entity front-ends already exist
  in the family. Re-cut: v0.2 = shipped; v0.3 = SSR + Lily +
  instance/syllabus edit UI; v0.4 = auth; v0.5+ = batch dedup UI,
  masked toggle, GDPR download.

## [0.2.0] — 2026-06-05

### Fixed

- **Blank optional URL fields would 422 on create/edit.** The form
  bound `<input type="url">` to optional Course fields, so leaving
  `url` / `license` / `additional_type` blank shipped `""` on the
  wire. The service's FR-25 scheme check
  (`url.starts_with("http://")`) rejects empty strings — users who
  filled only the required `name` field got 422 from a benign
  blank URL. Added a `normalizeForWire` step on submit that maps
  blank strings on every optional text field
  (`description`, `disambiguating_description`, `url`, `license`,
  `additional_type`, `course_code`, `typical_age_range`,
  `time_required`, `version`, `audience`, `educational_use`) to
  `undefined` so the omitted-key branch of the service's serde
  default fires. The same normalisation runs over nested
  `identifiers[*].url` and `identifiers[*].name` — an identifier
  row whose URL was tabbed-through-but-left-blank had the same
  failure mode.

### Changed

- **spec §14 test counters were off** — unit tests claimed 8 (real
  is 9: 5 client + 4 courses), Playwright smoke claimed 6 (real is
  5). `pnpm install` / `pnpm test` "pending manual verification"
  ticks marked as verified — both have been running clean through
  every change in the recent session.
- **spec §13 T-15 named Person-shape sub-records.** Leftover from
  copy-adaption from a sibling project — `address` and
  `emergency-contact` aren't Course fields. Re-scoped to instance /
  syllabus-section edit UI which is the genuine remaining gap;
  identifier add/remove already shipped via `CourseIdentifierInput`.
- **README "Status: MVP scaffold"** updated to reflect that the
  routes are live and the testing harness is verified; only
  instance / syllabus-section edit UI and the operator walkthrough
  remain.
- **Stale comment about duplicate-detection response shape.** The
  create page's 409 handler still claimed the service wrapped
  candidates in `{ has_duplicates, potential_matches }`. The
  Course Service ships a flat `MatchResult[]` directly under
  `error.details`. Comment updated to reflect the actual contract;
  the wrapper-tolerant code stays as forward-compatibility for any
  future sibling-service shape change.
- **Courses list page returned zero hits on initial load.** The
  page sent `q: q || "*"` thinking `"*"` was a wildcard, but the
  service treats the query as a literal Tantivy term — the asterisk
  matched nothing and the grid loaded empty. The service falls
  back to `list` when `q` is empty / whitespace, which is the
  "show all" behaviour the page actually wants. Now sends
  `q: q.trim()` so the empty initial load hits the list path.
- **Phonetic-search checkbox was inert.** The service's
  `SearchQuery` accepts a `phonetic` parameter for API parity with
  sibling services but documents it as a no-op (search dispatches
  only on `fuzzy`). Removed the checkbox until the service grows a
  real Soundex search path; the matcher-level Soundex bonus
  (course-matcher T-6) continues to fire on `match` /
  `check-duplicates` independently.
- **Dashboard health badge never reported "down".** The check
  `h.status?.toLowerCase().includes("ok") || ... ? "ok" : "ok"` had
  identical branches, so the badge always showed healthy even when
  the service responded with a degraded status. The service also
  emits `"healthy"` (not `"ok"`/`"up"`), so the substring matcher
  fell through to the dead "ok" branch anyway. Now matches
  `healthy` / `ok` / `up` against an affirmative set and surfaces
  the reported status as a banner when the badge flips to "down".
- **Match-page threshold was inert.** `MatchRequest` carried
  `threshold` + `max_candidates` but the service's `/api/courses/match`
  handler accepts a `Course`-shaped body — those fields were
  silently dropped on the wire, so the threshold slider had no
  effect. Dropped both fields from `MatchRequest`, doc-commented the
  wire shape, and reapplied the threshold as a client-side
  `$derived` filter (`results = rawResults.filter(r => r.score >=
  threshold)`). Slider relabelled "Display threshold" so the UX is
  honest about where the cutoff is applied.
- **Match / dedup result rendering.** `MatchResult` was typed as
  `{ course: Course, score, confidence, breakdown }` but the service
  emits a flat `ScoredCandidate` with `course_id` + `name` +
  `course_code` at the top level. Pages backed by
  `/api/courses/match` and `/api/courses/check-duplicates` would
  have rendered blank names and broken detail links in production.
  Realigned `MatchResult` to the wire shape and updated
  `MatchResultsList.svelte` to read `r.name` / `r.course_code` /
  `r.course_id` directly. svelte-check 0/0, vitest 9/9.

## [0.1.0] — 2026-06-02

Initial scaffold for the Course Service front-end. SvelteKit 2 + Svelte 5 runes + SVAR Svelte DataGrid + Lily Design System Svelte Headless. Domain types follow [schema.org/Course](https://schema.org/Course).

> **Correction (Unreleased harmonization pass).** Several "Added"
> entries below were copied from a sibling (Person/Thing) project
> before the Course domain types were finalised, and describe the
> wrong shapes. The authoritative shapes in `src/lib/api/types.ts`
> are: **`IdentifierType`** = `LmsCourseId` / `CourseCode` /
> `PlatformSlug` / `Oer` / `Doi` / `Lom` / `Wikidata` / `Isced` /
> `Ror` / `Uri` / `Uuid` / `{ Custom: string }` (NOT
> Isbn/Issn/Gtin/Sku/Mpn/SerialNumber); **`DETERMINISTIC_TYPES`** =
> `Doi` / `Wikidata` / `Lom` / `Oer` / `Uri` / `Uuid`;
> **`MatchBreakdown`** components = `name_score` / `course_code_score`
> / `provider_score` / `educational_level_score` / `keywords_score` /
> `teaches_score` / `deterministic_match` (NOT
> identifier/description/url/same_as); the `Course` aggregate carries
> the schema.org/Course education fields (teaches, keywords,
> educational_level, course_code, credits, instances, …), not the
> generic `main_entity_of_page` / `owner` / `subject_of` /
> `potential_action` set; and the duplicate-check endpoint is
> **`POST /api/courses/check-duplicates`**, not `/duplicates`.

### Added

- **Routes (MVP).** Dashboard with service-health + recent-audit feed; courses list with name / identifier / additional-type search and SVAR DataGrid (columns: ID, Name, schema.org Type, Primary identifier, URL); create with real-time 409 duplicate detection inline; detail view (identity, additional-type as schema.org URL, identifiers with deep links, alternate names, same-as URLs, images); edit; soft-delete with confirm; per-record audit log; match check (name + description + URL + identifiers + same-as); merge with two-ID preview.
- **API layer.** `ApiClient` (envelope + error normalisation) + `ApiError`; `CourseRepository` binding the [Course Service REST surface](../course-service-with-axum/agents/restful.md). **Note:** Course Service uses `POST /api/courses/duplicates` (not `/check-duplicates`).
- **TypeScript types.** Snake-case domain types mirroring [`course-service-with-axum/agents/models.md`](../course-service-with-axum/agents/models.md): `Course` with all 13 schema.org/Course canonical properties (`name`, `alternate_names`, `description`, `disambiguating_description`, `additional_type`, `url`, `identifiers`, `images`, `main_entity_of_page`, `owner`, `same_as`, `subject_of`, `potential_action`); `CourseIdentifier` with schema.org [`PropertyValue`](https://schema.org/PropertyValue) shape (`property_id`, `value`, optional `name`/`url`); `IdentifierType` (Doi/Isbn/Issn/Gtin/Sku/Mpn/SerialNumber/Uri/Uuid/`{Custom: string}`); `DETERMINISTIC_TYPES` constant lists identifier types that short-circuit matching to score 1.0 (Doi/Isbn/Issn/Gtin/Mpn/SerialNumber/Uuid — Sku/Uri/Custom excluded); `MatchResult` + `MatchConfidence` + `MatchBreakdown` (per-component: name / identifier / description / url / same_as / phonetic flag / deterministic flag); `MergeRequest`/`Record`/`Response`; `BatchDeduplicationRequest`/`Response`; `AuditEntry`.
- **Form primitives.** `LabeledField`, `FieldError`, `FieldRow`, `createForm` Svelte 5 rune-based store.
- **Components.** `SearchBox`, `CourseGrid` (SVAR `Grid` with `select` + `init`/`select-row`), `CourseIdentifierInput` (dynamic add/remove, Custom-type label sub-field, optional per-identifier URL), `CourseForm` (name + additional_type URL + description + disambiguating description + URL + owner + multi-line alternate names + multi-line same_as URLs + identifier list; client-side validation of HTTP(S) URL fields), `MatchResultsList` with breakdown surfacing name / identifier / description / URL / same-as / phonetic / deterministic short-circuit.
- **Tests.** 5 Vitest unit tests for `ApiClient`, 3 unit tests for `CourseRepository` (pins `/duplicates` not `/check-duplicates`), 5 Playwright smoke tests covering every MVP route shell.
- **SDD doc set.** `spec.md` (§1–§18; live work queue in §13; open questions in §16), `README.md`, `AGENTS.md`, `CLAUDE.md`.

### Configuration

- `PUBLIC_API_BASE_URL` env var (default `http://localhost:8080`).
- SPA-only (`src/routes/+layout.ts` exports `ssr = false; prerender = false;`).

### Cross-references

- Service spec: [`../course-service-with-axum/spec.md`](../course-service-with-axum/spec/index.md).
- Service REST contract: [`../course-service-with-axum/agents/restful.md`](../course-service-with-axum/agents/restful.md).
- Service model types: [`../course-service-with-axum/agents/models.md`](../course-service-with-axum/agents/models.md).
- Service matching reference: [`../course-service-with-axum/agents/matching.md`](../course-service-with-axum/agents/matching.md).
