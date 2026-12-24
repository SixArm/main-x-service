# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec/index.md](./spec/index.md), [README.md](./README.md), [AGENTS.md](./AGENTS.md).

## [Unreleased]

### Fixed — site search past the first page (UPD-9)

- The site-wide search finds every matching organization. `/organizations`
  used to filter the rows already loaded, so a match on a later page never
  showed; it now asks the service, which also searches legal and alternate
  names, identifiers, keywords, address and URL. The service matches whole
  words, so part of a word no longer matches; the filter bar still does that
  over the loaded rows.
- **Load more** no longer shows a row twice when an organization is created
  between two pages.

### Fixed — hidden results and sign-out

- The review queue has **Load more**. It used to show the first page as if
  it were the whole queue.
- An older answer that arrives late no longer replaces the list of a newer
  filter, and **Load more** goes as soon as the list reloads (UPD-9).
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

- The organizations list follows the service's cursor pages: `getPage`
  returns `{ items, next }`, where `next` is the `Link: rel="next"` URL
  (same-origin paths only), in place of `total`/`limit`/`offset`. The
  list shows its count with "+" while more follow, and a "Load more"
  button fetches the next page.

- Read an error's reason from the RFC 9457 problem the service now answers
  (axa 0.6): `detail`, else `title`.

### Fixed — site-wide search is honoured

The site-wide search (PickerBar) navigates to `/organizations?<terms>`; the list now keeps rows whose name contains every term.

### Changed — PickerBar now uses Lily's default themes and text sizes, not app-specific lists

`spec/lily-design-system-svelte-with-picker-bar/index.md` calls for
"all Lily default themes (not any application-specific custom
themes)" and "all Lily default text sizes." Removed the hand-maintained
`THEMES`/`THEME_LABELS` (39 slugs — a subset of Lily's own 45, missing
`adobe-spectrum`, `mozilla-protocol`, and the UK/US government themes)
and `SIZES`/`SIZE_LABELS` (a custom 4-step `small`/`medium`/`large`/
`x-large` scale) arrays from `+layout.svelte`; `PickerBar` now gets no
`themes`/`sizes` prop at all, so it uses its own `DEFAULT_THEMES` (45,
alphabetical, UK/US government themes grouped at the end) and
`DEFAULT_SIZES` (the 7-step `largest`…`smallest` scale) directly — a
superset of what was offered before, not a behavioural narrowing.

`src/app.css`'s `[data-text-size]` rules rewritten for the new 7-step
scale (was 3 rules for `small`/`large`/`x-large`; `medium` unscaled,
now `normal` unscaled).

### Changed — chrome consolidated onto Lily `PickerBar`; locale picker restored

The top-of-page chrome (theme, text-size, share pickers) previously
wired `ThemePicker`/`TextSizePicker`/`SharePicker` individually in
`+layout.svelte`. Replaced with the single Lily
`lily-design-system-svelte-picker-bar` component, which composes all
four pickers — theme, locale, text-size, share — as one row.

This restores a locale picker to the chrome (this project's own
`AGENTS.md` had described a `LocalePicker` in the layout even though
none was actually wired — that was stale, not a live feature); `Picker
Bar` bundles all four unconditionally with no way to omit one. Wired
with `applyDir={false}` and `onChange={(code) => i18n.set(code)}`,
since this app's own `i18n.svelte.ts` store already reflects
`lang`/`dir` onto `<html>`. The locale label reuses the existing
`chrome.language` i18n key (already present in all 14 locale tables)
rather than inventing a new one.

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
like `en_US`/`en-US` exactly before falling back to stripping the
primary subtag (which previously would have collapsed `en_US` to
`en`). `document.documentElement.lang` is now set from
`i18n.locale.replace("_", "-")` so `en_US` writes the valid BCP47
`lang="en-US"`. `tests/unit/i18n.test.ts` bumped to 14 locales and
gained a `normaliseLocale` regression test. `pnpm test` 97/97 (was
96); `pnpm run check` 0 errors; `pnpm run build` clean.

### Added — inline LEI/DUNS/GLN/VAT format hints on the create/edit form (ORGFE-T4)

The service validates LEI/GLN/DUNS/VAT check digits server-side
(SEC-M5), but the create/edit form gave no client-side hint before the
round-trip `422`. New pure `identifierFormatHint(scheme, value)`
mirrors the server's length/charset/prefix shape checks for exactly
those four schemes — never recomputing LEI's ISO 7064 or GLN's GS1
check digit, so a value that passes can still be rejected `422`
server-side. Wired into `OrganizationForm.svelte`'s identifiers
fieldset as an inline hint per row. New
`tests/unit/identifier-format.test.ts` (18 cases), verified to fail
with the module removed. `pnpm test` 96/96 (was 78). See
spec/index.md ORGFE-T4.

### Added — audit-trail view on the detail page (ORGFE-T3)

The service exposes `GET /{pid}/audit`, but no route or repository
method called it. Added `OrganizationRepository.audit(pid)` + an
`AuditEntry` type, and a lazily-loaded "Show audit trail" toggle on the
detail page rendering entries newest-first — copy-adapted from
care-pathway-front-end-with-svelte's equivalent panel. New i18n keys
across all 13 locales. New unit test pins the repository method; three
new e2e tests cover the toggle's loading/empty/error states, verified
to fail without the fix. `pnpm test` 78/78 (was 77); `pnpm exec
playwright test` 15/15 (was 12). See spec/index.md ORGFE-T3.

### Added — masked view + GDPR export UI on the detail page (ORGFE-T2)

The service exposes `GET /{pid}/masked` and `GET /{pid}/export`, but
nothing in this front-end called either. Added
`OrganizationRepository.masked(pid)` / `.exportGdpr(pid)`, a
detail-page "Show masked"/"Show full" toggle that re-fetches through
the masked endpoint on click rather than redacting client-side
(copy-adapted from place/event-front-end's equivalent), and an "Export
data (GDPR)" button that downloads the export envelope as
`organization-<pid>-export.json`. New i18n keys `detail.showMasked` /
`detail.showFull` / `detail.maskedNotice` / `detail.exportGdpr` /
`detail.exportingGdpr` across all 13 locales. New unit + e2e tests,
verified to fail without the fix. `pnpm test` 77/77 (was 75); `pnpm
exec playwright test` 12/12 (was 10). See spec/index.md ORGFE-T2.

### Fixed — `/verify` crashed with a raw 500 when the authentication service was unreachable (ORGFE-T6)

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
pass with it restored. See spec §13 ORGFE-T6.

## [0.1.0] - 2026-08-04
### Added — `/review` upgraded to the person T-25 standard (2026-08-04, FE-4)

- `?status=`/`?limit=` filters on `GET /api/organizations/review-queue`
  (there is no `offset`; `"all"` is the *absence* of `status` — a
  literal `"all"` gets the service's own `422`, confirmed against
  `controllers/organizations.rs::get_review_queue` rather than assumed).
- A keyboard-reachable `<table>` of the same queue items, each with a
  real `Compare` button, alongside the existing SVAR Kanban
  drag-to-decide board (mouse-only drag is not a keyboard path).
  `provenance` is now surfaced on both the Kanban card description and
  the table.
- An inline (non-modal) side-by-side comparison panel: two parallel
  `GET /api/organizations/{pid}` calls, plus a **live** per-component
  score breakdown from `POST /api/organizations/match` — this crate's
  stored `ReviewQueueItem` never carries `score_breakdown` on the wire
  (the DB column exists; the controller's response struct omits it), so
  the panel recomputes one against the loaded pair rather than reading a
  value that never arrives. Real `Confirm`/`Reject` buttons, disabled
  once an item is no longer `pending` (mirrors the service's
  first-writer-wins guard).
- Confirming does **not** merge (the decision endpoint is a pure status
  change). A confirmed item now shows a deep link to `/merge` with both
  ids pre-filled, in either survivor order — and `/merge` itself gained
  the `?main=&duplicate=` prefill (`$app/state`'s `page.url`) that link
  relies on.
- New `src/lib/review.ts`: pure helpers (`REVIEW_STATUSES`,
  `REVIEW_LIMITS`, `isReviewStatus`, `canDecide`, `MATCH_COMPONENTS` —
  this matcher's six weighted components summing to 1.00 —
  `breakdownRows`, `mergeHref`).
- `ReviewQueueItem` gained the `provenance` field it was missing in
  TypeScript (the server has carried it since BLK-5); `OrganizationRepository`
  gained `matchAgainst()` and a `listReviewQueue(options)` overload;
  `types.ts` gained `MatchBreakdown`/`MatchResult`/`MatchRankResult`.
- 57 new i18n keys (`review.*`) across all 13 locales, coverage-tested.
- Tests: `tests/unit/review.test.ts` (15, new), extended
  `tests/unit/organizations.test.ts` (`listReviewQueue` query-string
  pins + `matchAgainst`), three new Playwright cases (the keyboard
  table, the live-breakdown comparison, the merge query-string
  prefill). Suite is now 72 vitest + 10 Playwright.

### Added — `/merge` record-merge UI (2026-08-03, FE-1)

- `/merge` — fold a duplicate into a surviving main record: main pid +
  duplicate pid + optional reason, an optional side-by-side preview
  (`GET /{pid}` × 2), a `confirm()`-gated `POST /api/organizations/merge`,
  and a merge-history table from `GET /api/organizations/merges/recent`
  (loads on mount, refreshes after a merge).
- This service's merge wire shape has **no** `merge_record` wrapper —
  the response is `{main_pid, duplicate_pid, main}` — so the completion
  panel links straight to the survivor rather than quoting a
  merge-record id, unlike the six sibling front-ends (person, worker,
  place, thing, event, course) that do carry that wrapper.
- Validation (`src/lib/components/merge-validation.ts`) is a pure,
  unit-tested guard (both ids present, must differ) returning an i18n
  **key**, not a hardcoded English string.
- Repository gains `merge()` / `recentMerges()`; types gain
  `MergeRequest`, `MergeResponse`, `MergeRecordRow`; nav gains Merge;
  i18n gains 27 keys (`nav.merge` + 26 `merge.*`) across all 13
  locales.
- Tests: `tests/unit/merge-validation.test.ts` (4), extended
  `tests/unit/organizations.test.ts` (`merge`/`recentMerges` path
  pins), and three new Playwright smoke cases in `tests/e2e/smoke.spec.ts`
  covering the merge page and its nav entry. Suite is now 54 vitest +
  7 Playwright.

### Added — paged collection reads (2026-08-01)

- **`ApiClient.getPage()`** returns `{ items, total, limit, offset }`,
  reading the service's `X-Total-Count` / `X-Limit` / `X-Offset` headers.
  The plain `get()` throws response headers away, which is fine for one
  record and useless for a collection. A service that predates the
  headers still works: the page length is the fallback.
- **`OrganizationRepository.listPage()`** wraps it; `list()` is unchanged
  for callers that just want the default page.
- The organizations list route shows the row count — `shown / total` when
  the page is not the whole collection, so a first page of a long list
  cannot be mistaken for a short list.


### Added — drag-to-decide review board (2026-07-19)

- `/review` — the stored review queue as a SVAR Kanban board
  (Pending / Confirmed / Rejected / AutoMerged), mirroring the
  person/worker/place/thing boards: the queue loads on mount (safe
  GET), the destructive-classed batch scan runs only on the button,
  and dragging a pending card into Confirmed / Rejected records the
  decision through the decision endpoint.
- Repository gains `deduplicate()` / `listReviewQueue()` /
  `decideReview()`; types gain `ReviewStatus`, `ReviewDecision`,
  `ReviewQueueItem`, `ReviewQueueListResponse`,
  `BatchDeduplicationResponse`; nav gains Review; i18n gains
  `nav.review` / `review.run` in all 13 locales.
- e2e: a stubbed review-board smoke pins that loading the page renders
  the stored queue and never fires the destructive scan.

### Added

- 2026-07-19 — SVAR component seams: **@svar-ui/svelte-calendar**,
  **@svar-ui/svelte-kanban**, **@svar-ui/svelte-gantt**, and
  **@svar-ui/svelte-filemanager** are installed (no routes yet —
  candidate features are catalogued per project; see the roadmap).

- 2026-07-19 — SVAR DataGrid + Filter: new **/organizations** index route: the organization list in the
  SVAR DataGrid (**@svar-ui/svelte-grid**) with a
  **@svar-ui/svelte-filter** FilterBar (client-side name filter);
  row selection opens the detail route.

- 2026-07-19 — Lily Design System: the hand-rolled locale `<select>` is replaced by the Lily
  **LocaleSelect** (wired to the i18n store; `applyDir` off), and
  the **Lily headless** component library is now a dependency
  alongside the existing ThemeSelect.

### Changed

- **Auth pivot — BFF + cookie session + PASETO (spec-level; code
  follow-up pending).** The family is moving off the browser-held RS256
  JWT (cross-origin `#access_token` fragment handoff,
  `localStorage["mxi_access_token"]`) to a **Backend-For-Frontend**: the
  browser holds only an httpOnly `__Host-mxi_session` cookie, the
  front-end's own SvelteKit server exchanges the session for a
  short-lived **PASETO v4.public** token and calls the organization
  service server-side, and mutating requests are CSRF-protected. RS256
  JWT + JWKS are decommissioned. Human-facing docs (README/agents/index)
  updated to describe the target model; the current runtime still uses
  the older client-held-token flow and the code follow-up is tracked in
  spec §13. Source of truth:
  [`agents/share/authentication-sessions.md`](../../agents/share/authentication-sessions.md).

- **Docs/tests harmonization pass.** Brought the doc set back in line
  with the implemented bearer-token + SSO handoff increments: spec §2
  now scopes in the opt-in session/SSO (was "auth out of scope"), §8
  enumerates the payload incl. `telephone`/`email` and points at the new
  `build.ts`, and §11/§13 record the suite at 49 tests across 5 files.
  AGENTS.md gained `auth.svelte.ts`, `build.ts`, `VITE_AUTH_FRONTEND_URL`/
  `signInUrl`, the `tests/` tree, a Session/SSO section, and
  `pnpm test`/`pnpm test:e2e`. README documents `telephone`/`email` and
  the test commands. index.md adds a worked SSO-handoff diagram and an
  Organization payload JSON example (incl. the `{Custom: label}`
  identifier variant).

### Added

- **Form/payload core extracted + tested.** `OrganizationForm.build()`
  and its helpers moved into a pure `src/lib/api/build.ts`
  (`buildOrganization` + `splitList`/`blankToUndef`) so the spec §8 core
  is unit-testable without mounting the component; the §6.6 self-match
  filter is now `excludeSelf` in the same module (used by the detail
  route). New `tests/unit/build.test.ts` (14) covers comma-list
  splitting, blank→null clearing, contact fields, all-or-nothing
  address, dropping empty identifier rows, and self-match exclusion.
  `tests/unit/auth.test.ts` gained `captureFromLocation` coverage
  (store-write + fragment-strip / no-op). Suite is now 49 unit tests.
- **Cross-origin SSO token handoff (consumer side).** The operator now
  obtains a token from the central authentication front-end instead of
  pasting it. `signInUrl()` (`src/lib/config.ts`, new
  `VITE_AUTH_FRONTEND_URL`) builds
  `${VITE_AUTH_FRONTEND_URL}/signin?return_to=<encoded origin+base>`; the
  layout shows a primary **Sign in** button when signed out. On app load
  the layout's `onMount` runs `captureFromLocation()` (new in
  `auth.svelte.ts`) before any API call: `captureTokenFromHash` parses
  `…#access_token=<jwt>` out of the URL fragment (URL-decoded), `setToken`
  stores it, and `history.replaceState` strips the fragment. The manual
  paste field is kept (behind a "Paste a token" disclosure) as a dev
  fallback. vitest covers `captureTokenFromHash` (extract / decode /
  null cases) and `signInUrl` (encoded `return_to`, trailing-slash
  safe). Implements the "Token acquisition handoff" section of
  `agents/share/jwt-enforcement.md`.
- **Bearer-token session.** New reactive token store
  `src/lib/auth.svelte.ts` (`setToken`/`clearToken`/`token`), hydrated
  from the family-shared `localStorage["mxi_access_token"]` key and
  guarded for SSR/preview. `ApiClient` now attaches `Authorization:
  Bearer <token>` from the store on every request when signed in and
  omits it otherwise (an explicit per-request `token` still overrides;
  pass `null` to suppress). A minimal session affordance in the layout
  sidebar lets an operator paste/clear the token ("Use token" /
  "Sign out"). The token is obtained out-of-band from the central
  authentication-service; full magic-link redirect is a follow-up.
  vitest covers store round-trip + store-driven / override / cleared
  header attachment. Implements `agents/share/jwt-enforcement.md`
  (service enforcement stays off by default).
- **Test suites (T-11).** vitest unit tests (`tests/unit/`) for the
  `ApiClient` and `OrganizationRepository` — verb/path/body/bearer-token,
  error classification, and a regression pinning the `check-duplicates`
  path. Playwright smoke tests (`tests/e2e/`, 4) load the four routes
  with the API stubbed via `page.route`; they run against the
  production build (`vite preview`) to dodge the `vite dev` cold-start
  module-load race. `playwright.config.ts` added.

### Fixed

- Prettier formatting drift across `src/` (left behind by recent
  BFF/auth-era edits) broke the `pnpm lint` (`prettier --check src`)
  gate. Reformatted with `pnpm format`; no behavioural change —
  `svelte-check` and the vitest suite are unchanged and green.
- Copy-paste artifacts from the scaffold source: `client.ts` header
  said "Authentication Service"; `app.html` description said "Course
  Service" — both now read "Organization Service".

### Added (scaffold)

- **Inaugural scaffold (v0.1.0).** SvelteKit 2 / Svelte 5 (runes) SPA
  for the Organization Service, copy-adapted from
  authentication-front-end-with-svelte (same loco raw-JSON client).
  - Routes: `/` (list), `/new` (create), `/[pid]` (detail + delete +
    check-duplicates), `/[pid]/edit` (edit).
  - Lean API client extended with `put`/`delete`; `OrganizationRepository`
    (list/get/create/update/remove/checkDuplicates).
  - `types.ts` mirrors `organization_matcher::Organization` (the service
    DTO), including `IdentifierScheme` and `PostalAddress`.
  - `OrganizationForm` editing scalars, comma-list fields, a postal
    address, and a simple identifiers editor (unit-variant schemes).
  - SPA mode (`+layout.ts`); dependency-light (no SVAR/Lily). `pnpm run
    check` clean (0/0); production build succeeds.

### Configuration

- `PUBLIC_API_BASE_URL` (default `http://localhost:5150`).
- `VITE_AUTH_FRONTEND_URL` (default `http://localhost:5173`) — base URL of
  the central authentication front-end for the SSO sign-in handoff.
