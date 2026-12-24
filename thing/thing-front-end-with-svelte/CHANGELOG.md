# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec.md](./spec/index.md) — single source of truth (numbered §1–§18; live work queue in §13); [README.md](./README.md) — user-facing intro; [AGENTS.md](./AGENTS.md) — agent guide.

## [Unreleased]

### Removed

- `ThingRepository.checkDuplicates()`: nothing called it, and it typed the
  service's `{ duplicates_found, candidates }` as a bare array. Creating
  a thing still runs the check and shows the candidates (UPD-9).

### Fixed — hidden results and sign-out

- The match page applies the threshold itself, at once and without a new
  request. The service has no threshold and ignored the one we sent, so
  weaker candidates were shown.
- The review queue has **Load more**. It used to show the first page as if
  it were the whole queue.
- An older answer that arrives late no longer replaces the list of a newer
  filter, and **Load more** goes as soon as the list reloads (UPD-9).
- On `/things`, an answer that arrives after a newer search no longer joins or
  replaces its rows, and **Load more** no longer comes back for the old
  search. A thing created between two pages no longer repeats a row (UPD-9).
- Turning masking on keeps the search typed in the box, and an unmasked page
  still on its way is no longer added to the masked list (UPD-9).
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

- The things list follows the service's cursor paging. `ThingRepository`
  `list` and `search` return `{ items, next }`, where `next` is the
  same-origin path from `Link: rel="next"` (or `null` on the last page),
  in place of `{ items, total, limit, offset }` read from
  `X-Total-Count`/`X-Limit`/`X-Offset`, which the service no longer
  sends. `/things` shows a "Load more" button (`list.more`, translated
  in every locale) that appends the next page, and its count reads
  `N+` while more follow; the Previous/Next buttons and the "N of M"
  range are gone. Neither call sends `offset` any more.
- The API client reads the service's new responses: a success is the bare
  body, and an error is an RFC 9457 problem, whose `detail` (else `title`)
  becomes `ApiError.message`, `code` becomes `ApiError.code`, and `errors`
  becomes `ApiError.details`. `ApiResponse` and `ApiErrorBody` are replaced
  by `Problem`. `getWithHeaders` still returns `{ data, response }`, with
  `data` now the parsed body.

### Changed — PickerBar now uses Lily's default themes and text sizes, not app-specific lists

`spec/lily-design-system-svelte-with-picker-bar/index.md` calls for
"all Lily default themes (not any application-specific custom
themes)" and "all Lily default text sizes." Removed the hand-maintained
`THEMES`/`THEME_LABELS` (41 slugs — a subset of Lily's own 45, missing
`adobe-spectrum`, `mozilla-protocol`,
`united-kingdom-government-digital-service`, and
`united-states-web-design-system`) and `SIZES`/`SIZE_LABELS` (a custom
4-step `small`/`medium`/`large`/`x-large` scale) arrays; `PickerBar`
now gets no `themes`/`sizes` prop at all, so it uses its own
`DEFAULT_THEMES` (45, alphabetical, UK/US government themes grouped at
the end) and `DEFAULT_SIZES` (the 7-step `largest`…`smallest` scale)
directly — a superset of what was offered before, not a behavioural
narrowing.

`src/app.css`'s `[data-text-size]` rules rewritten for the new 7-step
scale (was 3 rules for `small`/`large`/`x-large`; `medium` unscaled —
now 6 rules for `smallest`/`smaller`/`small`/`large`/`larger`/`largest`;
`normal` unscaled).

### Changed — chrome consolidated onto Lily `PickerBar`; locale picker restored

The top-of-page chrome (theme, text-size, share pickers) previously
wired `ThemePicker`/`TextSizePicker`/`SharePicker` individually in
`+layout.svelte`. Replaced with the single Lily
`lily-design-system-svelte-picker-bar` component, which composes all
four pickers — theme, locale, text-size, share — as one row.

This restores a locale picker to the chrome, which this project had
never carried: `PickerBar` bundles all four unconditionally with no
way to omit one. Wired with `applyDir={false}` and
`onChange={(code) => i18n.set(code)}`, since this app's own
`i18n.svelte.ts` store already reflects `lang`/`dir` onto `<html>`.
`chrome.language` — an existing i18n key across all locales that had
never been wired to a control — is now the `PickerBar` locale label.

`SHARE_TARGETS` gained an `email` (`mailto:`) target and now orders
Email / LinkedIn / Reddit / Bluesky / Mastodon (previously LinkedIn /
Mastodon / Bluesky / Reddit, with no Email); the Mastodon target now
points at `mastodonshare.com` instead of `mastodon.social/share` (a
generic sharer rather than one specific instance).

New dependencies: `lily-design-system-svelte-locale-picker`,
`lily-design-system-svelte-picker-bar` (both `file:` deps on the
sibling Lily checkout, same pattern as the existing four).

Also added `en_US` ("English (United States)") to
`src/lib/i18n.svelte.ts`'s `LOCALES`/`LOCALE_LABELS`/`STRINGS` (a
duplicate of `en`'s copy — `en`'s own strings were already
American-spelled, so this is a distinct locale-picker entry, not a
spelling fork) and taught `normaliseLocale` to match a region variant
like `en_US`/`en-US` exactly before falling back to stripping to its
primary subtag (previously `en_US` would have silently collapsed to
`en`, since only the primary subtag was ever checked).
`tests/unit/i18n.test.ts` updated: locale count bumped to fourteen,
plus a new test pinning `en_US`/`en-US` normalisation.

### Added — `/things` lists the real collection instead of faking it with `q="*"` (T-31)

The service's own T-15 landed a real `GET /api/things` collection-list
endpoint, closing the gap T-30's walkthrough had found: `q="*"` never
listed anything (it tokenises to nothing server-side), so `/things`
showed nothing on load, always. Added `ThingRepository.list()`
(mirrors `search()`'s response normalisation, hitting the new
endpoint directly) and made `runSearch` in `/things/+page.svelte`
branch on the trimmed query — empty ⇒ `list()`, non-empty ⇒
`search()` — covering the initial mount, the mask-sensitive toggle,
and pagination, all of which run with an empty query in the ordinary
case. `pnpm run check` (0/0), `pnpm test` (97/97, was 94), `pnpm run
lint` clean, `pnpm test:e2e` (20/20 — two route stubs widened from
`/things/search` to `/things` since they never type a query term).
See spec §13 T-31.

### Fixed — the Things list page crashed on every real search (T-30)

`ThingRepository.search()` read `data.items` from the service's search
response, but the real service names the field `results`
(`src/api/rest/handlers.rs::SearchResponse`) — `items` never matched
anything a real `thing-service` sends. Every stub in this crate's own
test suite made the same wrong assumption, so `pnpm test` and `pnpm
test:e2e` stayed green while `/things` hard-crashed
(`things.map is not a function` on `undefined`) against a real
backend, always. Found running this crate against a real service +
Postgres and clicking through every route (root `tasks.md` entity-level
T-5's live-walkthrough acceptance criterion) — the first time this
client had been exercised against anything but its own mocks. Fixed
`data.items` → `data.results` plus the two stubs that encoded the old
name. `pnpm run check` (0/0), `pnpm test` (94/94), `pnpm test:e2e`
(20/20). Also corrected: `AGENTS.md`'s "What does NOT live here" list
still said GDPR-export download UI was out of scope — it landed
already (WEB-5). See spec §13 T-30. A separate, still-open backend gap
the same walkthrough found — `q="*"` never lists anything against the
real service — is tracked in `thing-service-with-axum`'s own spec §13
T-15, not here.

### Fixed — unreachable authentication service crashed /verify with a raw 500, and new E2E coverage for /signin and /verify (T-23)

`tests/e2e/things.spec.ts` had no Playwright coverage for `/signin` or
`/verify` at all — the outbound magic-link calls happen server-side
(`src/lib/server/auth.ts`), so `page.route` cannot stub them. Ported
`place-front-end-with-svelte`'s T-26 test infrastructure verbatim: a
real in-process stub HTTP server (`tests/e2e/auth-stub-server.ts`)
standing in for the authentication service, wired via `AUTH_API_URL`
in `playwright.config.ts`. New `tests/e2e/auth.spec.ts` (5 tests).

Writing the "unreachable service" scenario surfaced a real bug this
crate shared with place-front-end's pre-fix state:
`src/routes/verify/+page.server.ts` called `await verifyMagicLink(fetch,
token)` with no `try`/`catch`. A network-level failure makes `fetch`
throw rather than resolve — uncaught, that propagated out of `load`
and SvelteKit rendered its generic 500 page instead of this route's
own friendly UI. Fixed with the identical pattern place-front-end
landed: a `try`/`catch` around the call and a new `"serviceUnavailable"`
error variant with its own message. Verified to fail with the
`try`/`catch` reverted and pass with it restored. See spec §13 T-23.

### Added — pagination on the list/search route (T-28)

`/things` called `search({ limit: 50 })` with no `offset` and no way
to page past the first 50 results, and `ApiClient` discarded response
headers entirely, so the family-wide `X-Total-Count`/`X-Limit`/
`X-Offset` pagination headers (`agents/share/restful.md`) were never
read. `ApiClient` gains `getWithHeaders` (its `request` core now
returns `{data, response}` internally; every other verb still sees
only `data`), and `ThingRepository.search` uses it to return `{ items,
total, limit, offset }`, preferring the headers over anything the body
carries — falling back exactly as before when a service predates them.
`/things` gained a fixed 50-row page size, Previous/Next buttons
(disabled at each end), and an "N of M" indicator; a new query or
toggle submit always starts back at offset 0, and only the pagination
buttons (and the mask-sensitive toggle, which stays on the current
page) pass an explicit offset. New `things.previousPage`/
`things.nextPage`/`things.pageRange` keys across all 13 locales. See
spec/13-tasks.md T-28.

### Added — `mask_sensitive` toggle on the list/search UI (T-27)

`ThingRepository.search()` already declared and forwarded
`mask_sensitive` to `GET /api/things/search`, but `/things` never
exposed it — the detail page had a masked-view toggle (T-19), the list
page did not. A new "Mask sensitive" checkbox sits alongside the
existing `fuzzy`/`phonetic` toggles; unlike those (which only take
effect on the next manual search submit), this one re-fetches
immediately on change, mirroring the detail page's masked-view toggle
so switching views doesn't require re-submitting the query. New
`things.maskSensitive` key across all 13 locales. New Playwright test
stubs masked vs. unmasked search responses and asserts the toggle
swaps the rendered value both ways. See spec/13-tasks.md T-27.

### Added — 401/403 handling in `ApiClient` (T-29)

`ApiError` had `isNotFound`/`isConflict`/`isValidation` but nothing for
`401`/`403`, so a session that expired mid-visit (or a
`THING_REQUIRE_AUTH`-gated `403`) surfaced as a raw, untranslated error
banner rather than reacting to it. `ApiError` gains `isUnauthorized`
(401) / `isForbidden` (403); a new `describeApiError(err)`
(`src/lib/api/errorHandling.ts`) redirects to `/signin` on 401 and
returns a translated access-denied message on 403, falling back to the
error's own message (byte-identical to every route's previous inline
`err instanceof Error ? err.message : String(err)`) for anything else.
All 8 routes with a catch block now call it; the merge page's second
catch block (which prefers the service's structured `CODE: message`
for other statuses) checks the two auth statuses first and falls
through to that existing behaviour otherwise. New
`auth.sessionExpired`/`auth.accessDenied` keys across all 13 locales.
New `tests/unit/errorHandling.test.ts` (5 tests) plus two new
`ApiError` getter tests in `tests/unit/client.test.ts`. See
spec/13-tasks.md T-29.

### Added — GDPR export download on the detail page (T-20)

A button on `/things/[id]` fetches `GET /api/things/{id}/export` through the
existing `ThingRepository.exportGdpr(id)` and saves the payload as
`thing-<id>-export.json` (Blob object URL + synthetic anchor; the button is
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

### Added — masked-view toggle on the detail page (T-19)

A toggle button on `/things/[id]` re-fetches through the existing
`ThingRepository.masked(id)` (`GET /api/things/{id}/masked`) instead of
redacting fields client-side. Shows a status banner while the masked
view is active. New i18n keys across all 13 locales; a Playwright smoke
test exercises the toggle end to end with visibly different stubbed
`owner` values. The repository method and its unit test already
existed — this closes the gap where it was never surfaced in any
route's UI. Mirrors person's, worker's, and place's identical T-19
delivery.

### Added — review-queue screen upgrade (2026-08-04, T-24 / repo FE-4)

- `/review` gained a **status + page-size filter** (`?status=`/`?limit=`
  on `GET /api/things/review-queue`; "all" is the *absence* of `status`
  since the endpoint answers `422 INVALID_STATUS` for a token it does
  not know, and there is no `offset`), a **keyboard-reachable queue
  table** (a `Compare` button per row, real `Confirm`/`Reject` buttons
  in the panel) alongside the existing mouse-only drag-to-decide board,
  and an **inline side-by-side comparison panel** loading both things
  with two parallel `GET /api/things/{id}` calls and rendering id /
  name / additional type / description / url / owner / primary
  identifier / primary same-as, plus the matcher's `score_breakdown`
  as a component/weight/score table and its two boolean flags.
- Confirming a pair does **not** merge it (the decision endpoint is a
  pure status change); the panel now deep-links to
  `/things/merge?main=…&duplicate=…` in either survivor order, and
  `/things/merge` gained the matching `?main=`/`?duplicate=` seed.
- New pure module `src/lib/review.ts` (status vocabulary, `canDecide`,
  the five weighted `MATCH_COMPONENTS`, `breakdownRows`,
  `breakdownFlags`, `mergeHref`), unit-tested in
  `tests/unit/review.test.ts` (19 tests).
- i18n: 44 new keys across all 13 locales (real per-locale
  translations, reusing the existing `results.*` component labels
  rather than duplicating them).
- **Two documented, verified gaps versus person's own review screen**
  (checked against this service's actual `src/api/rest/handlers.rs` /
  `src/db/review_queue.rs`, not assumed byte-identical): this
  service's `review_queue` has **no `provenance` column at all**, so
  the queue surfaces `detection_method` in its place instead of
  fabricating a field the service does not have; and the wire
  `ReviewQueueItem` **never serializes `score_breakdown`** (the stored
  row has the column, but its one writer always writes `None`), so the
  breakdown table renders its documented empty state for every live
  item today — a backend follow-up, not a front-end shortfall. See
  `spec/06-functional-requirements.md` FR-12–FR-18 and
  `spec/13-tasks.md` T-24.

### Doc pass (2026-08-04, DOC-4)

- `.env.example` documented a decommissioned client-held-token model
  (`PUBLIC_API_BASE_URL=http://localhost:8080`, and — copy-pasted from
  another project — labelled "Person Service") with zero references in
  `src/`. The BFF actually reads `THING_API_URL`/`AUTH_API_URL`
  server-side (`src/lib/server/config.ts`, already correctly documented
  in `README.md`); rewrote `.env.example` to match. `index.md`'s
  Environment table had the same stale variable.
- Retroactively documented the BFF auth landing below (2026-07-04,
  `f66ff50f`) — it shipped with no `CHANGELOG.md` entry of its own; the
  only trace here was a later "left behind by recent BFF/auth-era
  edits" aside in a Fixed entry.
- `spec/13-tasks.md` T-18 (batch dedup UI) and T-22 (BFF auth) were
  still unchecked despite both being implemented and covered by the
  entries below; checked them off, and noted the real gaps T-22 leaves
  open (no CSRF) as a new T-23 (no e2e coverage for `/review`,
  `/signin`, `/verify`).
- `spec/08-architecture.md`'s diagram showed the browser calling the
  Thing Service directly; redrawn with the BFF proxy hop.
- `spec/09-api-consumption.md` was missing the review-queue endpoints
  (`GET /api/things/review-queue`, `POST
  /api/things/review-queue/{id}/decision`) and still called
  `POST /api/things/deduplicate` "not yet routed" though `/review`'s
  scan button calls it.
- `spec/15-roadmap.md` v0.3 still read "Auth integration (once Thing
  Service ships auth)" — false; the family-wide auth-service migration
  landed independently of any per-service auth work. Marked done.
- `spec/16-open-questions.md` OQ-3 asked how the UI should redirect on
  401/403 as if the BFF model itself were still hypothetical; it is
  implemented — narrowed the open question to the two things that are
  genuinely still missing (401/403 redirect, CSRF).
- `AGENTS.md` still said "Authentication. Out of scope until the
  service ships auth" under "What does NOT live here" — removed, and
  added a BFF section describing what's actually implemented.
- `README.md`: Prerequisites cited the Thing Service's old
  `http://localhost:8080` default (the Configuration section two
  sections down already correctly says 5150); Stack section still
  named the removed `wx-svelte-grid`/`wx-svelte-core` packages; Project
  layout tree predated `src/lib/server/`, `hooks.server.ts`, and the
  `/review`/`/signin`/`/verify`/`/api/proxy` routes, and mislabelled
  `+layout.svelte` "sidebar nav" though the family-wide rule (and this
  project's own `spec/§5`) is a top nav bar with a hamburger toggle.
  Fixed all four.
- Verified (not merely inferred): `pnpm install`, `pnpm check` (0/0),
  `pnpm test` (44/44), `pnpm build` all pass; the i18n key-parity test
  covers `review.*`/`signin.*`/`verify.*` with real (non-English-stub)
  translations across all 13 locales.
- Not fixed here (flagged, not silently patched): `pnpm lint`
  (`prettier --check src`) currently fails on `src/lib/api/types.ts`
  and `src/lib/svar-filter-augment.d.ts` — pre-existing formatting
  drift, out of this doc-only pass's scope.

### Added — BFF authentication (2026-07-04, `f66ff50f`)

- Adopted the family-wide cookie-session + PASETO v4.public model
  (`agents/share/authentication-sessions.md`): `src/hooks.server.ts`
  resolves the httpOnly `__Host-mxi_session` cookie into
  `locals.sessionId`; `/signin` requests a magic link, `/verify`
  consumes it and establishes the session; `/api/proxy/[...path]` is
  the same-origin reverse proxy that exchanges the session for a
  short-lived PASETO and forwards to the Thing Service with
  `Authorization: Bearer <paseto>`. The browser never holds a token.
  `src/lib/server/{config,session,auth}.ts` hold the server-only
  implementation. CSRF protection is not yet implemented (see T-22).

### Added — drag-to-decide review board (2026-07-19)

- 2026-07-19 — `/review` now loads the **stored** review queue on mount
  (`GET /api/things/review-queue`, a safe read; the scan button still
  runs the destructive-classed batch scan explicitly) and dragging a
  pending card into Confirmed / Rejected records the decision through
  `POST /api/things/review-queue/{id}/decision`. Illegal drags are
  refused client-side and the reload restores the stored truth.
- Repository gains `listReviewQueue()` / `decideReview()`; types gain
  `ReviewDecision` + `ReviewQueueListResponse`.
- e2e: the dashboard smoke spec now opens the hamburger dropdown before
  asserting nav links (the nav is toggle-only at every viewport width;
  the old spec predated that layout).

### Fixed

- 2026-07-19 — dedup-report drift: `ReviewStatus` lowered to the wire tokens; `ReviewQueueItem`
  gains `detection_method` and the review board's cards show it.

### Added

- 2026-07-19 — SVAR moderate fit: new **/review** route (nav-linked): the batch-deduplication
  scan's review queue as SVAR Kanban columns (Pending / Confirmed /
  Rejected / AutoMerged). The scan runs only on the button (POST
  /deduplicate is destructive-classed, never a page-load side
  effect). Read-only: the service exposes no review-decision
  endpoint yet — that endpoint is the seam that would make the
  columns drag targets. +nav.review/review.run x 13 locales.
- 2026-07-19 — SVAR moderate fit *not* taken: the suggested
  warranty/maintenance expiry calendar is data-gated — the Thing
  model carries no date-bearing domain fields; adding them is the
  service-side seam.

- 2026-07-19 — SVAR component seams: **@svar-ui/svelte-calendar**,
  **@svar-ui/svelte-kanban**, **@svar-ui/svelte-gantt**, and
  **@svar-ui/svelte-filemanager** are installed (no routes yet —
  candidate features are catalogued per project; see the roadmap).

- 2026-07-19 — SVAR DataGrid + Filter: the things index grid migrates from `wx-svelte-grid` to
  **@svar-ui/svelte-grid**, with a **@svar-ui/svelte-filter**
  FilterBar above it (client-side filtering). Legacy `wx-svelte-*`
  deps removed.

### Fixed

- Prettier formatting drift across `src/` (left behind by recent
  BFF/auth-era edits) broke the `pnpm lint` (`prettier --check src`)
  gate. Reformatted with `pnpm format`; no behavioural change —
  `svelte-check` and the vitest suite are unchanged and green.
- **`checkDuplicates()` endpoint path.** `ThingRepository.checkDuplicates()` now POSTs to `/api/things/check-duplicates` (the path the Thing Service actually serves, per the service spec §6 / `agents/restful.md` and this project's spec §9). It previously POSTed to `/api/things/duplicates`, which 404s against the real service. Removed the contradicting `/duplicates` claims from `agents/testing.md` and this changelog, and updated the unit test to pin `check-duplicates`.
- **Doc fixes.** `agents/testing.md` "Running" now says `pnpm check` (the actual type-check script; `pnpm svelte-check` was undefined). Corrected the `ApiClient` unit-test example to the real `new ApiClient({ baseUrl, fetch })` object constructor, and the Playwright example to the shipped no-service smoke approach (assert headings/nav, not API-driven health text). Spec §14 corrected to "5 E2E tests" (matches the suite). Stale `T-7` SSR cross-references in spec §7 and §10 corrected to `T-13`. FR-9 reconciled to match the implementation (preview is available but optional; merge is guarded by both-IDs-present-and-distinct + `confirm()`).

### Added

- **Tests.** Expanded `ThingRepository` unit coverage to every method (get/update/softDelete/match/merge/deduplicate/masked/exportGdpr/audit/recentAudit/health) plus the enveloped `{items,total}` search branch. Added `thing-form.test.ts` (FR-4 URL/name validation) and `merge-validation.test.ts` (FR-9 guard). Unit suite is now 32 tests across four files.

### Changed

- **Refactor (no behaviour change).** Extracted the Thing form validator into `src/lib/components/thing-validation.ts` (`validateThing`) and the merge-page guard into `src/lib/components/merge-validation.ts` (`validateMerge`), so FR-4 and FR-9 logic is unit-testable without mounting Svelte components. `ThingForm.svelte` and the merge route import these helpers.

## [0.1.0] — 2026-06-02

Initial scaffold for the Thing Service front-end. SvelteKit 2 + Svelte 5 runes + SVAR Svelte DataGrid + Lily Design System Svelte Headless. Domain types follow [schema.org/Thing](https://schema.org/Thing).

### Added

- **Routes (MVP).** Dashboard with service-health + recent-audit feed; things list with name / identifier / additional-type search and SVAR DataGrid (columns: ID, Name, schema.org Type, Primary identifier, URL); create with real-time 409 duplicate detection inline; detail view (identity, additional-type as schema.org URL, identifiers with deep links, alternate names, same-as URLs, images); edit; soft-delete with confirm; per-record audit log; match check (name + description + URL + identifiers + same-as); merge with two-ID preview.
- **API layer.** `ApiClient` (envelope + error normalisation) + `ApiError`; `ThingRepository` binding the [Thing Service REST surface](../thing-service-with-axum/agents/restful.md).
- **TypeScript types.** Snake-case domain types mirroring [`thing-service-with-axum/agents/models.md`](../thing-service-with-axum/agents/models.md): `Thing` with all 13 schema.org/Thing canonical properties (`name`, `alternate_names`, `description`, `disambiguating_description`, `additional_type`, `url`, `identifiers`, `images`, `main_entity_of_page`, `owner`, `same_as`, `subject_of`, `potential_action`); `ThingIdentifier` with schema.org [`PropertyValue`](https://schema.org/PropertyValue) shape (`property_id`, `value`, optional `name`/`url`); `IdentifierType` (Doi/Isbn/Issn/Gtin/Sku/Mpn/SerialNumber/Uri/Uuid/`{Custom: string}`); `DETERMINISTIC_TYPES` constant lists identifier types that short-circuit matching to score 1.0 (Doi/Isbn/Issn/Gtin/Mpn/SerialNumber/Uuid — Sku/Uri/Custom excluded); `MatchResult` + `MatchConfidence` + `MatchBreakdown` (per-component: name / identifier / description / url / same_as / phonetic flag / deterministic flag); `MergeRequest`/`Record`/`Response`; `BatchDeduplicationRequest`/`Response`; `AuditEntry`.
- **Form primitives.** `LabeledField`, `FieldError`, `FieldRow`, `createForm` Svelte 5 rune-based store.
- **Components.** `SearchBox`, `ThingGrid` (SVAR `Grid` with `select` + `init`/`select-row`), `ThingIdentifierInput` (dynamic add/remove, Custom-type label sub-field, optional per-identifier URL), `ThingForm` (name + additional_type URL + description + disambiguating description + URL + owner + multi-line alternate names + multi-line same_as URLs + identifier list; client-side validation of HTTP(S) URL fields), `MatchResultsList` with breakdown surfacing name / identifier / description / URL / same-as / phonetic / deterministic short-circuit.
- **Tests.** 5 Vitest unit tests for `ApiClient`, 3 unit tests for `ThingRepository`, 5 Playwright smoke tests covering every MVP route shell.
- **SDD doc set.** `spec.md` (§1–§18; live work queue in §13; open questions in §16), `README.md`, `AGENTS.md`, `CLAUDE.md`.

### Configuration

- `PUBLIC_API_BASE_URL` env var (default `http://localhost:8080`).
- SPA-only (`src/routes/+layout.ts` exports `ssr = false; prerender = false;`).

### Cross-references

- Service spec: [`../thing-service-with-axum/spec.md`](../thing-service-with-axum/spec/index.md).
- Service REST contract: [`../thing-service-with-axum/agents/restful.md`](../thing-service-with-axum/agents/restful.md).
- Service model types: [`../thing-service-with-axum/agents/models.md`](../thing-service-with-axum/agents/models.md).
- Service matching reference: [`../thing-service-with-axum/agents/matching.md`](../thing-service-with-axum/agents/matching.md).
