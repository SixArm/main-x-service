# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec.md](./spec/index.md) — single source of truth (numbered §1–§18; live work queue in §13); [README.md](./README.md) — user-facing intro; [AGENTS.md](./AGENTS.md) — agent guide.

## [Unreleased]

### Fixed — Load more on the event list (UPD-9)

- An answer that arrives after a newer search no longer joins or replaces its
  rows, and no longer brings back **Load more** for the old one.
- **Load more** no longer shows a row twice when an event is created between
  two pages.
- On `/events`, changing the toggle or a filter no longer replaces a typed
  search with the one in the URL (UPD-9).

### Removed

- `EventRepository.checkDuplicates()`: nothing called it, and it typed the
  service's `{ has_duplicates, potential_matches }` as a bare array. Creating
  an event still runs the check and shows the candidates (UPD-9).

### Fixed — hidden results and sign-out

- The match page shows its matches. It read the service's
  `{ matches, total }` as a bare array, so it never showed one. The form also
  requires the start, as the service does.
- Match results show the component scores. The list read `breakdown`, but
  the service sends `score_breakdown`, so it never showed any.
- `/calendar` says so when more events exist than it shows.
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

- `/events` follows the service's `Link: rel="next"` with a "Load more"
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

### Fixed

- The new-event page lists the duplicate candidates a `409` carries. The
  service sends them as `{ has_duplicates, potential_matches }`, and the
  page read only a bare array, so it showed the count's message but never
  the candidates.

### Changed

- The API client reads the service's new responses: a success is the bare
  body, and an error is an RFC 9457 problem, whose `detail` (else `title`)
  becomes `ApiError.message`, `code` becomes `ApiError.code`, and `errors`
  becomes `ApiError.details`. `ApiResponse` and `ApiErrorBody` are replaced
  by `Problem`.

### Changed — PickerBar now uses Lily's default themes and text sizes, not app-specific lists

`spec/lily-design-system-svelte-with-picker-bar/index.md` (repo root)
calls for "all Lily default themes (not any application-specific
custom themes)" and "all Lily default text sizes." Removed the
hand-maintained `THEMES`/`THEME_LABELS` (41 slugs — a subset of
Lily's own 45, missing `adobe-spectrum`, `mozilla-protocol`, and the
UK/US government themes) and `SIZES`/`SIZE_LABELS` (a custom 4-step
`small`/`medium`/`large`/`x-large` scale) arrays from `+layout.svelte`;
`PickerBar` now gets no `themes`/`sizes` prop at all, so it uses its
own `DEFAULT_THEMES` (45, alphabetical, UK/US government themes
grouped at the end) and `DEFAULT_SIZES` (the 7-step `largest`…
`smallest` scale) directly — a superset of what was offered before,
not a behavioural narrowing.

`src/app.css`'s `[data-text-size]` rules rewritten for the new 7-step
scale (was 3 rules for `small`/`large`/`x-large`; `medium` unscaled,
now `normal` unscaled).

### Changed — chrome consolidated onto Lily `PickerBar`; locale picker restored

The top-of-page chrome (theme, text-size, share pickers) previously
wired `ThemePicker`/`TextSizePicker`/`SharePicker` individually in
`+layout.svelte`. Replaced with the single Lily
`lily-design-system-svelte-picker-bar` component, which composes all
four pickers — theme, locale, text-size, share — as one row.

This restores a locale picker to the chrome: the layout previously had
none at all (the i18n store `$lib/i18n.svelte.ts` was the only way to
change locale, e.g. programmatically), and `PickerBar` bundles all
four unconditionally with no way to omit one. Wired with
`applyDir={false}` and `onChange={(code) => i18n.set(code)}`, since
this app's own `i18n.svelte.ts` store already reflects `lang`/`dir`
onto `<html>`. The chrome's `labels.locale` reuses the existing
`chrome.language` i18n key, already translated across all 13 locales.

`SHARE_TARGETS` gained an `email` (`mailto:`) target and now orders
Email / LinkedIn / Reddit / Bluesky / Mastodon; the Mastodon target
now points at `mastodonshare.com` instead of `mastodon.social/share`
(a generic sharer rather than one specific instance).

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

### Fixed — the Events list page crashed against a real service (T-30)

`EventRepository.search()` read `data.items` from the service's search
response, but the real service names the field `events`
(`event-service-with-axum/src/api/rest/handlers.rs::SearchResponse`)
— `items` never matched anything a real `event-service` sends. Found
cross-checking every sibling front-end after thing-front-end's
identical bug surfaced (its own spec §13 T-30). Verified live,
including reproducing the crash: with the bug present, `/events`
threw `Cannot read properties of undefined (reading 'map')` on load
against a real (empty) service; with the fix, it renders cleanly.
Fixed `data.items` → `data.events`; no test stub needed correcting
(this crate's one search test uses the bare-array shape). Also
corrected: `AGENTS.md`'s stale "GDPR-export download UI out of scope"
line — it landed already (WEB-5). `npm run check` (0/0), `npm test`
(61/61). See spec §13 T-30.

### Added — masked-view toggle on the event detail page (T-19)

`EventRepository.masked()` (`GET /api/events/{id}/masked`) already
existed but was never wired into `/events/[id]/+page.svelte`. A button
in the header ("Show masked"/"Show full") re-fetches through the masked
endpoint on toggle rather than redacting client-side — copy-adapted
from place-front-end's equivalent T-19 — plus a banner while the masked
view is shown. New i18n keys `detail.showMasked` / `detail.showFull` /
`detail.maskedNotice` across all 13 locales. New unit test pins
`masked()` GETs the dedicated endpoint; new e2e test stubs plain vs.
masked responses and toggles both ways, verified to fail without the
fix. `npm test` 61/61 (was 60); `npx playwright test` 14/14 (was 13).
See spec/13-tasks.md T-19.

### Fixed — `/verify` crashed with a raw 500 when the authentication service was unreachable (T-29)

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
pass with it restored. See spec §13 T-29.

### Fixed — the calendar never showed a same-day all-day event (T-27)

`/calendar` had zero test coverage, and writing the required "an event
actually renders" Playwright assertion surfaced a genuine, previously
shipped bug: `@svar-ui/calendar-store` requires an all-day event's
`end` to be strictly *after* `start`, but `+page.svelte` passed a
same-day all-day event's `end_date` straight through unchanged
(equal to `start_date`, or absent) — the widget silently dropped every
such event. This is the same root cause worker-front-end's `/expiry`
calendar had. Fixed by computing an exclusive end one calendar day past
the later of the event's start/end day for all-day events only; timed
events are unchanged. New Playwright test in `tests/e2e/events.spec.ts`
stubs a timed and a same-day-all-day event, asserts both render, and
asserts selecting the all-day one navigates to its detail page. See
spec §13 T-27, including the residual (no coverage yet for the
drag-driven `PUT` on reschedule — SVAR exposes no headless hook for its
drag gesture).

### Added — GDPR export download on the detail page (T-20)

A button on `/events/[id]` fetches `GET /api/events/{id}/export` through the
existing `EventRepository.exportGdpr(id)` and saves the payload as
`event-<id>-export.json` (Blob object URL + synthetic anchor; the button is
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

- 2026-08-04 — **DOC-4 doc audit.** `.env.example` was a stale copy of person-service's template (`PUBLIC_API_BASE_URL=http://localhost:8080`) — this app's real BFF server reads `EVENT_API_URL`/`AUTH_API_URL` (both defaulting to `:5150`); fixed to match `src/lib/server/config.ts`. `AGENTS.md`, `spec/02-scope.md`, `spec/13-tasks.md`, `spec/15-roadmap.md`, `spec/16-open-questions.md`, `spec/08-architecture.md`, and `index.md` still described auth/i18n/the calendar route as unimplemented or future work; the BFF (magic-link `/signin` + `/verify`, httpOnly session cookie, server-side PASETO exchange, `/api/proxy` reverse proxy) and 13-locale i18n are both landed — updated docs to match, split T-23 into T-23a (done) / T-23b (CSRF, still open), and added T-24 for the still-English-only `/signin`/`/verify` copy. Fixed `README.md`'s stale `wx-svelte-grid`/`wx-svelte-core` references (migrated to `@svar-ui/svelte-grid`/`svelte-filter` 2026-07-19) and its internally-contradictory `:8080` default (the Configuration table two sections down already said `:5150`). Fixed `index.md`'s route map (missing `/calendar`, `/signin`, `/verify`) and a factual error carried over from the matcher docs — the match-check worked-flow claimed "window-overlap" scoring, which `event-matcher` does not implement (Gaussian endpoint-decay instead; window-overlap is its OQ-C, still open).

### Added

- 2026-07-19 — SVAR strong fit: new **/calendar** route (nav-linked): Event time windows in the
  SVAR Calendar (month view); dragging an event writes the new
  window back through the normal update endpoint and reloads the
  truth; selecting an event opens its detail page. One new i18n key
  (`nav.calendar`) across all 13 locales.

- 2026-07-19 — SVAR component seams: **@svar-ui/svelte-calendar**,
  **@svar-ui/svelte-kanban**, **@svar-ui/svelte-gantt**, and
  **@svar-ui/svelte-filemanager** are installed (no routes yet —
  candidate features are catalogued per project; see the roadmap).

- 2026-07-19 — SVAR DataGrid + Filter: the events index grid migrates from `wx-svelte-grid` to
  **@svar-ui/svelte-grid**, with a **@svar-ui/svelte-filter**
  FilterBar above it (client-side filtering). Legacy `wx-svelte-*`
  deps removed.

### Changed

- **De-versioned API URLs.** Dropped the `/api/v1` segment from every client/proxy/test path (now `/api/…`); the BFF proxy negotiates the API version via the `Accepts-version: 1.0` request header instead (see `agents/share/api-versioning.md`).

### Added

- **Fuzzy search toggle (FR-2).** The events list page now exposes a **Fuzzy** checkbox wired into `SearchOptions.fuzzy` and the `GET /api/events/search?fuzzy=…` query. Phonetic search is **not** offered: it is not a service search parameter (Soundex is internal to the matcher's name scoring), so it is deferred as spec §13 T-22.
- **Tests.** New `tests/unit/form.test.ts` covering the `createForm` rune store and the Event time-window validation rules (FR-4: name + start required, end ≥ start, door ≤ start). New `EventRepository` unit tests for the `fuzzy` query param, the merge request body shape, and the per-ID merge-preview GET (FR-9). New Playwright smoke tests for the detail (FR-5), edit (FR-6), and audit route shells.

### Fixed

- Prettier formatting drift across `src/` (left behind by recent
  BFF/auth-era edits) broke the `pnpm lint` (`prettier --check src`)
  gate. Reformatted with `pnpm format`; no behavioural change —
  `svelte-check` and the vitest suite are unchanged and green.
- **Doc/spec harmonisation.** Dropped the unimplemented "phonetic" search claim from spec §02 / §06 FR-2, `README.md`, and `index.md`; FR-2 now matches the implemented fuzzy toggle. Corrected the spec §14 test-count line and the §08 architecture diagram path (`lib/api/events.ts`, not `lib/api/v1/events.ts`). Fixed `agents/testing.md`: the `ApiClient` example now uses the `{ baseUrl, fetch }` options object, and the type-check command is `pnpm check` (not `pnpm svelte-check`).

## [0.1.0] — 2026-06-02

Initial scaffold for the Event Service front-end. SvelteKit 2 + Svelte 5 runes + SVAR Svelte DataGrid + Lily Design System Svelte Headless. Domain types follow [schema.org/Event](https://schema.org/Event).

### Added

- **Routes (MVP).** Dashboard with service-health + recent-audit feed; events list with name / organizer / identifier full-text search **plus date-range and status / type / mode dropdown filters** and SVAR DataGrid (columns: ID, Name, Start, Type, Status, Mode); create with real-time 409 duplicate detection inline; detail view (identity, location entries with kind dispatch, organizers/performers as `Party` records, identifiers, offers); edit; soft-delete with confirm; per-record audit log; match check (name + start_date + optional end_date + optional organizer); merge with two-ID preview.
- **API layer.** `ApiClient` (envelope + error normalisation) + `ApiError`; `EventRepository` binding the [Event Service REST surface](../event-service-with-axum/agents/restful.md). **Note:** Event Service mounts REST under **`/api/v1/`** (not `/api/`), so all routes are versioned: `/api/v1/events`, `/api/v1/events/search`, `/api/v1/events/match`, `/api/v1/events/check-duplicates`, `/api/v1/events/merge`, `/api/v1/events/{id}/audit`, `/api/v1/audit/recent`, `/api/v1/health`.
- **TypeScript types.** Snake-case domain types mirroring [`event-service-with-axum/agents/models.md`](../event-service-with-axum/agents/models.md): `Event` with the schema.org/Thing inheritance (name, alternate_names, description, url, image, same_as, keywords) plus the time window (`start_date` **required**, `end_date`, `door_time`, `duration` ISO 8601, `previous_start_date`, `time_zone`, `all_day`); `EventStatus` (scheduled/cancelled/moved_online/postponed/rescheduled/completed); `EventAttendanceMode` (offline/online/mixed); `EventType` enumerating 29 schema.org/Event subtypes plus operational subtypes (`appointment` / `encounter` / `shift` / `incident` / …); discriminated `Location` union (`{kind: "place"}` / `"postal_address"` / `"virtual"` / `"text"`) mirroring schema.org's `Place | PostalAddress | VirtualLocation | Text`; `Party` with `kind: "person" | "organization"` and optional external service ID; `Reference` for `about` / `works`; `Offer` with availability enum; `Identifier` + `IdentifierType` (BookingNumber/ConfirmationCode/TicketNumber/EncounterId/TransactionId/ExternalRef/Tax/Other); `STRONG_IDENTIFIER_TYPES` constant listing the five identifier types that short-circuit matching to score 1.0; `EventLink`; `MatchResult` + `MatchQuality` + `MatchBreakdown`; `MergeRequest`/`Record`/`Response`; `AuditEntry`.
- **Form primitives.** `LabeledField`, `FieldError`, `FieldRow`, `createForm` Svelte 5 rune-based store.
- **Components.** `SearchBox`, `EventGrid` (SVAR `Grid` with `select` + `init`/`select-row`), `EventForm` with `datetime-local` inputs for start / end / door_time, full-validation (start required, `end >= start`, `door <= start`), status/type/mode dropdowns, capacity-breakdown fields (total/physical/virtual), comma-separated keywords, ISO 639-1 language list, `MatchResultsList`.
- **Tests.** 5 Vitest unit tests for `ApiClient`; 4 unit tests for `EventRepository` (pins `/api/v1/events` route, `date_from` / `date_to` query params, `/api/v1/health` endpoint); 5 Playwright smoke tests covering every MVP route shell.
- **SDD doc set.** `spec.md` (§1–§18; live work queue in §13; open questions in §16), `README.md`, `AGENTS.md`, `CLAUDE.md`.

### Configuration

- `PUBLIC_API_BASE_URL` env var (default `http://localhost:8080`).
- SPA-only (`src/routes/+layout.ts` exports `ssr = false; prerender = false;`).

### Cross-references

- Service spec: [`../event-service-with-axum/spec.md`](../event-service-with-axum/spec/index.md).
- Service REST contract: [`../event-service-with-axum/agents/restful.md`](../event-service-with-axum/agents/restful.md).
- Service model types: [`../event-service-with-axum/agents/models.md`](../event-service-with-axum/agents/models.md).
- Service matching reference: [`../event-service-with-axum/agents/matching.md`](../event-service-with-axum/agents/matching.md).
