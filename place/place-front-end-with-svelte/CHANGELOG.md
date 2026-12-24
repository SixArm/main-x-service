# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec.md](./spec/index.md) — single source of truth (numbered §1–§18; live work queue in §13); [README.md](./README.md) — user-facing intro; [AGENTS.md](./AGENTS.md) — agent guide.

## [Unreleased]

### Removed

- `PlaceRepository.checkDuplicates()`: nothing called it, and it typed the
  service's `{ duplicates_found, candidates }` as a bare array. Creating
  a place still runs the check and shows the candidates (UPD-9).

### Fixed — hidden results and sign-out

- The match page applies the threshold itself, at once and without a new
  request. The service has no threshold and ignored the one we sent, so
  weaker candidates were shown.
- The review queue has **Load more**. It used to show the first page as if
  it were the whole queue.
- An older answer that arrives late no longer replaces the list of a newer
  filter, and **Load more** goes as soon as the list reloads (UPD-9).
- On `/places`, an answer that arrives after a newer search no longer joins or
  replaces its rows, and **Load more** no longer comes back for the old
  search. A place created between two pages no longer repeats a row (UPD-9).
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

### Fixed — no CSRF check in the proxy

- The proxy now refuses a mutating request without a matching
  `X-CSRF-Token` (or from another origin), and the API client sends it.
  A signed-out visitor can no longer make a mutating request.

### Changed

- The places list follows the service's cursor pages: `PlaceRepository`
  `search` and `list` return `{ items, next }`, where `next` is the
  `Link: rel="next"` path (same-origin paths only, `nextLink` in
  `client.ts`), in place of `total`; `offset` is no longer sent, and
  `nextPage(next)` fetches the page after. The BFF proxy now forwards
  the `Link` header. The list shows its count with "+" while more
  follow, and a "Load more" button (`list.more`, all eight locales)
  fetches the next page.

- The API client reads the service's new responses: a success is the bare
  body, and an error is an RFC 9457 problem, whose `detail` (else `title`)
  becomes `ApiError.message`, `code` becomes `ApiError.code`, and `errors`
  becomes `ApiError.details`. `ApiResponse` and `ApiErrorBody` are replaced
  by `Problem`.

### Changed — PickerBar now uses Lily's default themes and text sizes, not app-specific lists

Removed the hand-maintained `THEMES`/`THEME_LABELS` consts from
`src/routes/+layout.svelte` — 39 slugs (the DaisyUI set plus the six
NHS England/Scotland/Wales patient/practitioner themes), a subset of
Lily's own built-in `DEFAULT_THEMES` (45 slugs, alphabetical, with the
UK/US government themes grouped last) — and the `SIZES`/`SIZE_LABELS`
consts, a custom 4-step `small`/`medium`/`large`/`x-large` scale,
narrower than Lily's built-in `DEFAULT_SIZES` 7-step scale
(`largest`/`larger`/`large`/`normal`/`small`/`smaller`/`smallest`).
`<PickerBar>` no longer passes `themes=`/`sizes=` props, and
`themeProps`/`textSizeProps` no longer pass `themeLabels`/`sizeLabels`
(`textSizeProps` also drops its `defaultValue: "medium"`, since
`"normal"` is now Lily's own unscaled default) — so both pickers fall
through to Lily's own defaults, which is a superset of what was
offered before, not a behavioural narrowing.

`src/app.css`'s `[data-text-size]` rules rewritten for the new 7-step
scale (was 3 rules for `small`/`large`/`x-large`; `normal` unscaled,
same as `medium` was before).

### Changed — chrome consolidated onto Lily `PickerBar`; locale picker restored

The top-of-page chrome (theme, text-size, share pickers) previously
wired `ThemePicker`/`TextSizePicker`/`SharePicker` individually in
`+layout.svelte`. Replaced with the single Lily
`lily-design-system-svelte-picker-bar` component, which composes all
four pickers — theme, locale, text-size, share — as one row.

This restores a locale picker to the chrome: it was previously absent
(see the stale comment formerly in `src/lib/i18n.svelte.ts`), and
`PickerBar` bundles all four unconditionally with no way to omit one.
Wired with `applyDir={false}` and `onChange={(code) => i18n.set(code)}`,
since this app's own `i18n.svelte.ts` store already reflects
`lang`/`dir` onto `<html>`. The locale label reuses the existing
`chrome.language` i18n key.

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

### Added — `/places` lists the real collection instead of faking it with `q="*"` (T-29)

The service gained a real `GET /api/places` collection-list endpoint
(own spec §13 T-17), closing the gap where `q="*"` never listed
anything (it tokenises to nothing server-side), so `/places` showed
nothing on load, always. Added `PlaceRepository.list()` (mirrors
`search()`'s response normalisation, hitting the new endpoint
directly) and made `runSearch` in `/places/+page.svelte` branch on
the trimmed query — empty ⇒ `list()`, non-empty ⇒ `search()` —
covering the initial mount and the mask-sensitive toggle. `pnpm run
check` (0/0), `pnpm test` (61/61, was 59), `pnpm run lint` clean,
`pnpm test:e2e` (19/19 — one route stub widened from `/places/search`
to `/places` since it never types a query term). See spec §13 T-29.

### Fixed — search response field-name mismatch (`items` vs `results`) (T-28)

`PlaceRepository.search()` read `data.items` from the service's search
response, but the real service names the field `results`
(`place-service-with-axum/src/api/rest/handlers.rs::SearchResponse`) —
`items` never matched anything a real `place-service` sends. Both
stubs in this crate's own test suite made the same wrong assumption.
Found live-verifying the identical bug found and fixed in
thing-front-end (its own spec §13 T-30): the same `results` field
name meant this crate's `search()` needed checking too, and did have
the bug, with the same crash surface — `PlaceGrid`'s `places.map(...)`
is unconditional, exactly like `ThingGrid`'s, so `places =
res.items` (`undefined`, pre-fix) would have thrown on every real
search the same way. Verified post-fix against a real `place-service`
+ Postgres: `/places` renders cleanly and a real search finds a
seeded record. Fixed `data.items` → `data.results` plus the two
stubs (`review-queue`'s own `items` field, confirmed correct, left
untouched). `pnpm run check` (0/0), `pnpm test` (59/59), `pnpm
test:e2e` (19/19), `pnpm run lint` clean. See spec §13 T-28.

### Added — `mask_sensitive` toggle on the list/search page (T-27)

`GET /api/places/search` accepts `mask_sensitive` and
`PlaceRepository.search` already threaded it through, but `/places`
never set it — no operator-facing toggle, unlike the detail page's
masked-view toggle (T-19). A new "Mask sensitive fields" checkbox
alongside fuzzy/phonetic sets `mask_sensitive` and re-fetches
immediately on toggle (unlike fuzzy/phonetic, which wait for the next
explicit search submit) — the same "flip and re-fetch now" behaviour
the detail page's toggle uses. New i18n key `places.maskSensitive`
across all 13 locales. Two new `tests/unit/places.test.ts` cases pin
the forwarded/omitted request param; a new `tests/e2e/places.spec.ts`
case stubs masked vs. unmasked search responses and asserts both the
request and the rendered count change with the toggle, verified to
fail without the fix. `npm test` 59/59 (was 57); `npx playwright test`
14/14 (was 13). See spec/13-tasks.md T-27.

### Added — page-visit guard on mutation-only pages (T-25)

`/places/new`, `/places/[id]/edit`, `/places/merge`, and `/review`
rendered their forms to an unauthenticated visitor and let the submit
fail server-side, rather than redirecting to `/signin` first. Ported
`thing-front-end-with-svelte`'s T-26 pattern: `requireSignedIn(locals)`
in `src/lib/server/session.ts`, called from a new `+page.server.ts` on
each of the four mutation-only routes; read/list/view pages stay
public. Also added the `SMOKE_STORAGE_STATE` stub session cookie to
`playwright.config.ts` (this project had none, unlike its siblings —
three existing smoke tests visited guarded routes anonymously and
would otherwise have started failing) and a new "page-visit guard"
Playwright describe block that drops the cookie to pin the redirect
itself. New `tests/unit/session.test.ts`. Verified to fail with the
guard files removed and pass with them restored. See spec §13 T-25.

### Fixed — unreachable authentication service crashed /verify with a raw 500 (T-26)

`/signin` and `/verify` had zero Playwright coverage. Adding it (a real
stub HTTP server standing in for the authentication service's
magic-link endpoints, since the outbound calls happen server-side and
`page.route` can't stub them) surfaced a real defect: `verifyMagicLink`'s
`fetch` call had no error handling, so a network-level failure (the
service unreachable, distinct from it reachably answering `401`) threw
uncaught out of `load` and SvelteKit rendered its generic `500 Internal
Error` page instead of this route's own UI. Now caught, yielding a new
`serviceUnavailable` error state with its own honest message, distinct
from "this link is invalid or has expired". New
`tests/e2e/auth.spec.ts` (5 tests) plus `tests/e2e/auth-stub-server.ts`
+ `global-setup.ts` wiring. See spec §13 T-26.

### Added — GDPR export download on the detail page (T-20)

A button on `/places/[id]` fetches `GET /api/places/{id}/export` through the
existing `PlaceRepository.exportGdpr(id)` and saves the payload as
`place-<id>-export.json` (Blob object URL + synthetic anchor; the button is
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

A toggle button on `/places/[id]` re-fetches through the existing
`PlaceRepository.masked(id)` (`GET /api/places/{id}/masked`) instead of
redacting fields client-side. Shows a status banner while the masked
view is active. New i18n keys across all 13 locales; a Playwright smoke
test exercises the toggle end to end with visibly different stubbed
`telephone` values. The repository method and its unit test already
existed — this closes the gap where it was never surfaced in any
route's UI. Mirrors person's and worker's identical T-19 delivery.

### Fixed — DOC-4 doc audit (2026-08-04)

- **`.env.example` was stale and wrong.** It documented `PUBLIC_API_BASE_URL`
  (a pre-BFF client-held var read by nothing in `src/`); the real,
  server-only vars `src/lib/server/config.ts` reads are `PLACE_API_URL`
  and `AUTH_API_URL` (both default `http://localhost:5150`). Fixed
  directly (config bug, not a behavioural claim).
- **`AGENTS.md` overclaimed auth was out of scope.** T-22 (BFF auth:
  `/signin`, `/verify`, `/api/proxy`, `src/lib/server/{session,auth,config}.ts`)
  shipped without this file being updated. Added a "BFF pattern" section
  and a `src/lib/server/` row to "what lives where"; removed the false
  "Authentication out of scope" bullet.
- **`spec/13-tasks.md`** T-18 (batch dedup review UI) and T-22 (BFF auth)
  were still unchecked despite being implemented (`/review`,
  `/signin`+`/verify`+`/api/proxy`). Marked done with landing notes.
- **`spec/14-implementation-status.md`** test counts were stale: it said
  8 unit / 6 e2e tests; the suite is actually 40 unit tests across 5
  files and 5 e2e tests (verified via `pnpm test` / grep this session).
  Added rows for the review board and BFF auth; verified `pnpm check`
  (0 errors/0 warnings), `pnpm install`, `pnpm test`, `pnpm build`.
- **`spec/09-api-consumption.md`** still listed `POST /api/places/deduplicate`
  as "not yet routed" — it drives the `/review` scan button. Added the
  two review-queue endpoints (`GET .../review-queue`,
  `POST .../review-queue/{id}/decision`) that were missing entirely, and
  a note that calls now go through `/api/proxy`.
- **`spec/08-architecture.md`** diagram showed the browser calling the
  Place Service directly; added the BFF proxy hop.
- **`spec/01-purpose-and-vision.md`, `spec/03-stakeholders-and-users.md`,
  `spec/12-compliance.md`, `spec/15-roadmap.md`** all still framed auth
  as future/deferred ("out of scope until the service ships it",
  "deferred until auth lands"); reworded now that T-22 has landed.
  `spec/15-roadmap.md`'s v0.4 line was also a leftover copy-paste
  artifact ("sibling scaffolds for Worker/Place/Thing/Event front-ends"
  — this project *is* one of those siblings, and all exist already);
  replaced with the actual remaining tasks (T-17, T-19, T-20, T-21).
  Fixed a stray "Placea" table-header typo (→ "Persona") in
  `spec/03-stakeholders-and-users.md` while there.
- **`README.md`** Stack/SVAR-DataGrid sections still named the removed
  `wx-svelte-grid`/`wx-svelte-core` deps; the 2026-07-19 migration to
  `@svar-ui/svelte-grid` (+ `svelte-filter`, `svelte-kanban`) was never
  reflected there. Updated to match `package.json`.
- **`index.md`** (June 18 vintage) predated the BFF: missing `/review`,
  `/signin`, `/verify` from the route map, and its Environment section
  had the same stale `PUBLIC_API_BASE_URL` as `.env.example`. Fixed both.
- Verified: no client-side `id`/UUID generation workaround exists in the
  create path (`PlaceRepository.create` posts the form's `Place` as-is;
  `id` is optional in `types.ts` and left unset) — nothing to undo for
  place-service's `QA-SERVER-FIELDS` fix (server-owned fields on
  `POST /api/places` are no longer required). i18n: the 13-locale parity
  test (`tests/unit/i18n.test.ts`, "every locale defines every English
  key") passes, and spot-checked recently-added `review.*` strings carry
  real per-locale translations, not English stubs.

### Added — drag-to-decide review board (2026-07-19)

- 2026-07-19 — `/review` now loads the **stored** review queue on mount
  (`GET /api/places/review-queue`, a safe read; the scan button still
  runs the destructive-classed batch scan explicitly) and dragging a
  pending card into Confirmed / Rejected records the decision through
  `POST /api/places/review-queue/{id}/decision`. Illegal drags are
  refused client-side and the reload restores the stored truth.
- Repository gains `listReviewQueue()` / `decideReview()`; types gain
  `ReviewDecision` + `ReviewQueueListResponse`.
- e2e: the dashboard smoke spec now opens the hamburger dropdown before
  asserting nav links (the nav is toggle-only at every viewport width;
  the old spec predated that layout).

### Fixed

- 2026-07-19 — dedup-report drift: `ReviewStatus` lowered to the wire tokens; `ReviewQueueItem`
  gains `detection_method` (the service now sends it) and the
  review board's cards show it again.

### Added

- 2026-07-19 — SVAR moderate fit: new **/review** route (nav-linked): the batch-deduplication
  scan's review queue as SVAR Kanban columns (Pending / Confirmed /
  Rejected / AutoMerged). The scan runs only on the button (POST
  /deduplicate is destructive-classed, never a page-load side
  effect). Read-only: the service exposes no review-decision
  endpoint yet — that endpoint is the seam that would make the
  columns drag targets. +nav.review/review.run x 13 locales.

- 2026-07-19 — SVAR component seams: **@svar-ui/svelte-calendar**,
  **@svar-ui/svelte-kanban**, **@svar-ui/svelte-gantt**, and
  **@svar-ui/svelte-filemanager** are installed (no routes yet —
  candidate features are catalogued per project; see the roadmap).

- 2026-07-19 — SVAR DataGrid + Filter: the places index grid migrates from `wx-svelte-grid` to
  **@svar-ui/svelte-grid**, with a **@svar-ui/svelte-filter**
  FilterBar above it (client-side filtering). Legacy `wx-svelte-*`
  deps removed.

### Fixed

- Prettier formatting drift across `src/` (left behind by recent
  BFF/auth-era edits) broke the `pnpm lint` (`prettier --check src`)
  gate. Reformatted with `pnpm format`; no behavioural change —
  `svelte-check` and the vitest suite are unchanged and green.
- **Docs harmonization.** Removed stale `/api/places/duplicates` copy
  artifacts from `CHANGELOG.md` and `agents/testing.md`; the client,
  unit test, and service contract have always used the hyphenated
  `/api/places/check-duplicates` (entity task E-1, fixed 2026-06-13).
- **Spec consistency.** Corrected `spec/14-implementation-status.md`
  E2E count to 5 tests (was 6); pointed the SSR follow-up cross-refs in
  `spec/07-non-functional-requirements.md` and `spec/10-persistence.md`
  at T-13 (was T-7); fixed the `agents/index.md` shared-docs link labels
  to match their hrefs.
- **Testing docs.** `agents/testing.md` unit-test example now uses the
  options-object `ApiClient` constructor and the `{success, data, error}`
  envelope so it compiles as written.

### Added

- **Unit tests.** Path-pinning tests for the remaining `PlaceRepository`
  methods (`get`, `update`, `softDelete`, `match`, `merge`, `deduplicate`,
  `masked`, `exportGdpr`, `audit`, `recentAudit`, `health`) plus the
  enveloped search-total case; new `form.svelte.test.ts` covering the
  rune-based `createForm` store. Unit suite grows from 8 to 27 tests.

## [0.1.0] — 2026-06-02

Initial scaffold for the Place Service front-end. SvelteKit 2 + Svelte 5 runes + SVAR Svelte DataGrid + Lily Design System Svelte Headless. Domain types follow [schema.org/Place](https://schema.org/Place).

### Added

- **Routes (MVP).** Dashboard with service-health + recent-audit feed; places list with name / locality / identifier search and SVAR DataGrid (columns: ID, Name, Type, City, Country, Lat/Lon); create with real-time 409 duplicate detection inline; detail view (identity, address, geo, identifiers, opening hours, amenities); edit; soft-delete with confirm; per-record audit log; match check (name + address + optional geo); merge with two-ID preview.
- **API layer.** `ApiClient` (envelope + error normalisation) + `ApiError`; `PlaceRepository` binding the [Place Service REST surface](../place-service-with-axum/agents/restful.md). **Note:** Place Service uses `POST /api/places/check-duplicates` (hyphenated) for the duplicate-check, distinct from `/match`.
- **TypeScript types.** Snake-case domain types mirroring [`place-service-with-axum/agents/models.md`](../place-service-with-axum/agents/models.md): `Place`, `PostalAddress` (street_address, address_locality, address_region, address_country, postal_code), `GeoCoordinates` (latitude, longitude, optional elevation), `PlaceType` enum (LocalBusiness, CivicStructure, Park, Hospital, … plus `{Other: string}`), `PlaceIdentifier` with `IdentifierType` (GlobalLocationNumber/BranchCode/Fips/Gnis/OpenStreetMap/`{Custom}`), `AmenityFeature`, `OpeningHoursSpecification` + `DayOfWeek`, `MatchResult` + `MatchConfidence` + `MatchBreakdown` (deterministic-match flag for GLN short-circuit), `MergeRequest`/`Record`/`Response`, `BatchDeduplicationRequest`/`Response`, `AuditEntry`.
- **Form primitives.** `LabeledField`, `FieldError`, `FieldRow`, `createForm` Svelte 5 rune-based store.
- **Components.** `SearchBox`, `PlaceGrid` (SVAR `Grid` with `select` + `init`/`select-row`), `PostalAddressInput`, `GeoCoordinatesInput` (with lat/lon range validation), `PlaceForm` (name + alternate name + place type + telephone + URL + 13-digit GLN with client-side check + optional address + optional geo), `MatchResultsList` with breakdown surfacing geo / address / identifier / deterministic-GLN.
- **Tests.** 5 Vitest unit tests for `ApiClient`, 3 unit tests for `PlaceRepository` (pins `/check-duplicates`), 5 Playwright smoke tests covering every MVP route shell.
- **SDD doc set.** `spec.md` (§1–§18; live work queue in §13; open questions in §16), `README.md`, `AGENTS.md`, `CLAUDE.md`.

### Configuration

- `PUBLIC_API_BASE_URL` env var (default `http://localhost:8080`).
- SPA-only (`src/routes/+layout.ts` exports `ssr = false; prerender = false;`).

### Cross-references

- Service spec: [`../place-service-with-axum/spec.md`](../place-service-with-axum/spec/index.md).
- Service REST contract: [`../place-service-with-axum/agents/restful.md`](../place-service-with-axum/agents/restful.md).
- Service model types: [`../place-service-with-axum/agents/models.md`](../place-service-with-axum/agents/models.md).
- Service matching reference: [`../place-service-with-axum/agents/matching.md`](../place-service-with-axum/agents/matching.md).
