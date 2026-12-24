# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec/index.md](./spec/index.md), [README.md](./README.md), [AGENTS.md](./AGENTS.md).

## [Unreleased]

### Fixed — cases missing from the board (UPD-9)

- `/board` shows every case it loads. A case with a custom status, no
  status, or `Rejected` or `Withdrawn` was left out without a word; these
  now sit under **Other statuses**, with the status on the card. Cards cannot
  be dragged into or out of that column, and a notice says so.
- Dropping a card back on its own column no longer writes the case.

### Fixed — searches on the case lists (UPD-9)

- A search that finds nothing, on `/cases` or the home list, shows a count of
  0 rather than "No cases yet."
- On the home list, an older answer that arrives late no longer replaces the
  rows of a newer search, and a case created between two pages no longer
  repeats a row, which stopped the list with an error.

### Fixed — hidden results and sign-out

- The site-wide search finds every matching case. `/cases` used to filter
  the first 100 cases in the browser; it now asks the service, which also
  searches the agency, identifiers and subjects.
- `/cases` has **Load more** and a count that says "+" while more follow.
- `/board` says so when more cases exist than it shows.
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

- The cases dashboard follows the service's cursor pages: `getPage`
  returns `{ items, next }`, where `next` is the `Link: rel="next"` URL
  (same-origin paths only), in place of `total`/`limit`/`offset`. The list
  and search results show their count with "+" while more follow, and a
  "Load more" button (`list.more`, all eight locales) fetches the next
  page. `SearchParams.offset` is gone.

- Read an error's reason from the RFC 9457 problem the service now answers
  (axa 0.6): `detail`, else `title`.

### Fixed — site-wide search is honoured

The site-wide search (PickerBar) navigates to `/cases?<terms>`; the list now keeps rows whose name contains every term.

### Changed — PickerBar now uses Lily's default themes and text sizes, not app-specific lists

`spec/lily-design-system-svelte-with-picker-bar/index.md` calls for
"all Lily default themes (not any application-specific custom
themes)" and "all Lily default text sizes." Removed the hand-maintained
`THEMES`/`THEME_LABELS` (39 slugs — a subset of Lily's own 45, missing
`adobe-spectrum`, `mozilla-protocol`, and the UK/US government themes)
and `SIZES`/`SIZE_LABELS` (a custom 4-step `small`/`medium`/`large`/
`x-large` scale) arrays; `PickerBar` now gets no `themes`/`sizes` prop
at all, so it uses its own `DEFAULT_THEMES` (45, alphabetical, UK/US
government themes grouped at the end) and `DEFAULT_SIZES` (the
7-step `largest`…`smallest` scale) directly — a superset of what was
offered before, not a behavioural narrowing.

`src/app.css`'s `[data-text-size]` rules rewritten for the new 7-step
scale (was 3 rules for `small`/`large`/`x-large`; `medium` unscaled).

### Changed — chrome consolidated onto Lily `PickerBar`; locale picker restored

The top-of-page chrome (theme, text-size, share pickers) previously
wired `ThemePicker`/`TextSizePicker`/`SharePicker` individually in
`+layout.svelte`. Replaced with the single Lily
`lily-design-system-svelte-picker-bar` component, which composes all
four pickers — theme, locale, text-size, share — as one row.

This restores a locale picker to the chrome: `PickerBar` bundles all
four unconditionally with no way to omit one. Wired with
`applyDir={false}` and `onChange={(code) => i18n.set(code)}`, since
this app's own `i18n.svelte.ts` store already reflects `lang`/`dir`
onto `<html>`. The `chrome.language` label key already existed in the
catalog (in every locale) even though nothing rendered it before this
change — it is now used by the picker bar's `labels.locale`.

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
`en`, since only the primary subtag was ever checked). `<html lang>`
now reflects `i18n.locale.replace("_", "-")` so a region-subtag locale
still produces a valid BCP47 tag (`en-US`, not `en_US`).

`pnpm run check` 0 errors; `pnpm test` 78/78 (was 77 — one new
`normaliseLocale` unit test); `pnpm run build` clean.

### Added — e2e coverage for the search box and recent-activity page (T-11)

`../spec/13-tasks.md` T-11 ("search box + audit/event views") was
already fully implemented (`77413e2b`) but never had a smoke test
visiting either surface — the API-client layer was unit-tested, the
pages were not. Two new `tests/e2e/smoke.spec.ts` tests: submitting a
query on `/` swaps the rendered list for the search endpoint's hits
(and asserts the request's `q` param), and `/audit` renders both the
recent-audit and recent-events panels from their own stubbed
endpoints. No application code changed; `pnpm run check` / `pnpm
test` / `pnpm test:e2e` all green (10/10 e2e, was 8).

### Added — `Custom(label)` editing for case type / status / identifier scheme (FE-5)

`CaseForm` had no handling for the `case_matcher` wire shape's
`Custom(String)` variant on case type, status, or identifier scheme —
selecting a case seeded with one silently dropped it (identifiers) or
left the dropdown unselected. Each of the three dropdowns gained a
"Custom" option that reveals a label text input, reassembled on submit
into the `{ Custom: "<label>" }` wire shape; client-side validation
blocks submit rather than ever sending `{ Custom: "" }`. Identifier
rows changed shape internally to let the `<select>` bind the sentinel
while keeping a separate label field per row — incidentally fixing a
real prior bug where a seeded Custom-scheme identifier was silently
dropped on load. New i18n keys `form.customLabel` /
`form.customLabelRequired` across all 13 locales. `tests/unit/case-form.test.ts`
gained 4 new cases plus one rewritten from "drops" to "preserves" a
seeded Custom-scheme row, all verified to fail without the fix.
`pnpm test` 77/77 (was 73); `pnpm exec playwright test` 8/8 (unchanged).
See spec/index.md FE-5.

### Fixed — `/verify` crashed with a raw 500 when the authentication service was unreachable (T-7)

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
pass with it restored. See spec §13 T-7.

## [0.1.0] - 2026-08-04
### Fixed — Playwright stub matched the pre-BFF path (DOC-4, 2026-08-04)

- **All 8 e2e smoke tests were silently broken.** `stubApi()` in
  `tests/e2e/smoke.spec.ts` dispatched on `url.pathname` compared against
  bare service paths (`/api/cases`, `/api/cases/{pid}`, …). Since the
  BFF-proxy auth pivot, `ApiClient`'s base URL is the same-origin proxy
  (`location.origin + "/api/proxy"`, `src/lib/config.ts`), so the
  browser's actual request lands on `/api/proxy/api/cases` — the exact
  match never fired, every stubbed call fell through to the handler's
  final `404`, and 5 of 8 tests failed (`list`, `detail`, the links
  panel, `merge`, and check-duplicates self-exclusion; only the three
  tests asserting a static heading with no data dependency passed).
  Fixed by stripping the `/api/proxy` prefix from `url.pathname` before
  dispatch. Found and fixed while live-verifying this crate's quick-start
  commands for the DOC-4 documentation audit — `pnpm run check` and
  `pnpm test` stayed green throughout, so nothing short of actually
  running `pnpm test:e2e` surfaced it.

### Fixed — documentation audit (DOC-4, 2026-08-04)

- **`.env.example` documented the decommissioned client-held-token
  model's vars** (`PUBLIC_API_BASE_URL`, `VITE_AUTH_FRONTEND_URL`) —
  zero references in `src/`. The real BFF vars `CASE_API_URL` /
  `AUTH_API_URL` (read by `src/lib/server/config.ts`, already correctly
  documented in `README.md`) had no `.env.example` entry at all.
  Rewritten to match (the same bug TUT-1 found live and worked around
  without fixing this file).
- **`AGENTS.md` described a redirect-to-the-auth-front-end sign-in flow**
  that predates this app's own per-app `/signin`/`/verify` magic-link
  route (`href="/signin"`, local); fixed to match. Its `src/lib/config.ts`
  description (`PUBLIC_API_BASE_URL` + `AUTH_FRONTEND_URL` +
  `signInUrl()`) also predated the BFF pivot — the file now only exports
  `API_BASE_URL` (the same-origin proxy) — fixed, along with the missing
  `/cases` and `/board` routes in the layout tree, the missing
  merge/links rows in the API-consumption table, the stale
  `PUBLIC_API_BASE_URL`/`VITE_AUTH_FRONTEND_URL` configuration line, and
  the stale unit-test file list (`auth`/`config` no longer exist;
  `i18n`/`layout`/`link-validation`/`merge-validation` were missing).
- **`index.md`'s "Auth pivot in progress" warning was stale** — the BFF
  pivot landed (per `AGENTS.md` and `spec/index.md §13`); replaced with
  a statement of the landed state, and added the merge/links endpoints
  to the Flow diagram (previously only the four original CRUD routes).
- **`README.md`'s route table omitted `/merge`** (FE-1, landed
  2026-08-03) despite listing every other route including `/board` and
  `/cases`; added.
- **`spec/index.md`** — §5's information architecture omitted `/cases`
  and `/board` (present in §2's own scope line and in `AGENTS.md`); added.
  §7 flatly claimed "dependency-light (no data grid / design system)",
  contradicted by the SVAR DataGrid/Kanban/Filter + Lily picker
  dependencies added 2026-07-19 (see below) — corrected. §11's testing
  narrative and §13's task counts still described the pre-merge/pre-links
  suite (`auth.test.ts`/`config.test.ts`, "40 tests across 5 files" /
  "5 tests"); corrected to the live counts (61 vitest / 8 Playwright
  across 7 + 1 files) and to the e2e stub-path fix above. §14/§15 still
  read like the v0.1 four-route MVP with auth as a roadmap item, despite
  §13 marking BFF auth, merge, and links **done**; rewritten against the
  real eight-route, BFF-complete surface.
- Verified live: `pnpm run check` (0 errors / 0 warnings), `pnpm test`
  (61/61), `pnpm test:e2e` (8/8, after the stub fix above), `pnpm run
  build` all green.

### Added — cross-service links panel (FE-2, 2026-08-03)

- **"Subject of this case" panel** on the detail route (`/[pid]`):
  lists, asserts, and withdraws the `subject_of` (case → person) edges
  this case originates, via `GET`/`POST`/`DELETE
  /api/cases/{pid}/links`. Case originates exactly one edge kind, so
  there is **no kind picker** — `kind` is fixed to `subject_of`.
- **Sensitivity-aware presentation.** The edge asserts that a named
  person is the subject of a governmental case
  (`agents/share/cross-service-linking.md` §10): a plainly-labelled
  section with an explanatory note, and a `confirm()` that names the
  person reference being retracted before a withdrawal.
- **`CaseRepository.listLinks()` / `createLink()` / `deleteLink()`**,
  with `EntityLink` / `CreateLinkRequest` types and the `SUBJECT_OF`
  constant.
- **Pure `validateLink` guard** (`src/lib/components/link-validation.ts`)
  mirroring the service's `validate_edge`: a person `EntityRef` URN
  (`person:<uuid>`) and a confidence in `[0,1]`. Returns an i18n key, so
  the message renders in the operator's locale.
- **Server errors surfaced from `description`, not `error`.** Loco's
  `ErrorDetail` puts the machine code (`validation`) in `error` and the
  reason in `description`; the shared client's generic extractor prefers
  `error`, so the panel reaches past it — an operator sees why the edge
  was refused rather than the word "validation".
- **24 new i18n keys across all 13 locales**, plus unit tests
  (`link-validation`, repository URL pins, links-block catalog coverage
  including the `{ref}` placeholder) and a Playwright smoke assertion.

### Added — record-merge UI (2026-08-03)

- **`/merge` route** (nav-linked): merge a confirmed duplicate case into a
  survivor. Optional side-by-side preview of both records, a native
  `confirm()` before the destructive call, and a **recent merges** table
  (merged-at / main / duplicate / reason / actor) loaded on mount and
  refreshed after a successful merge.
- **`CaseRepository.merge()`** → `POST /api/cases/merge` and
  **`recentMerges()`** → `GET /api/cases/merges/recent`, with
  `MergeRequest` / `MergeResponse` / `MergeRecordRow` types.
- The wire shape is this service's own, not a sibling's: the request is
  `{main_pid, duplicate_pid, reason?}` and the response is
  `{main_pid, duplicate_pid, main}` — there is **no `merge_record`
  wrapper**, so the merge row's id and timestamp are not in the response.
  The page links to the survivor and reads timestamps from the history
  endpoint instead.
- **`validateMerge`** (`src/lib/components/merge-validation.ts`) is a pure
  helper returning an **i18n key** (not English prose), so the guard is
  unit-testable and the message follows the selected locale. It rejects a
  self-merge locally, which the service would answer `422`.
- 25 new strings across all 13 locales; the parity test additionally pins
  that every locale's `merge.confirm` keeps both `{dup}` / `{main}`
  placeholders, since a translation that drops one would silently render
  a prompt naming no case.

### Added — paged collection reads (2026-08-01)

- **`ApiClient.getPage()`** returns `{ items, total, limit, offset }`,
  reading the service's `X-Total-Count` / `X-Limit` / `X-Offset` headers.
  The plain `get()` throws response headers away, which is fine for one
  record and useless for a collection. A service that predates the
  headers still works: the page length is the fallback.
- **`CaseRepository.listPage()`** wraps it; `list()` is unchanged for callers
  that just want the default page.
- Note the service reports the **collection's** total, taken before
  the per-record concealment it applies, so a caller may legitimately
  receive fewer rows than `total` suggests. That is deliberate: a
  caller-specific total would leak how many records concealment is
  hiding.


### Added

- 2026-07-19 — SVAR strong fit: new **/board** route (nav-linked): cases as SVAR Kanban cards,
  one column per unit lifecycle status; dragging a card writes the
  status change via the normal full-record PUT and reloads. The
  refs-only list endpoint means the board loads the full records
  behind the refs (capped at 100) — a status-bearing list endpoint
  is the optimisation seam. One new i18n key (`nav.board`) x 13.

- 2026-07-19 — SVAR component seams: **@svar-ui/svelte-calendar**,
  **@svar-ui/svelte-kanban**, **@svar-ui/svelte-gantt**, and
  **@svar-ui/svelte-filemanager** are installed (no routes yet —
  candidate features are catalogued per project; see the roadmap).

- 2026-07-19 — SVAR DataGrid + Filter: new **/cases** index route: the case list in the SVAR DataGrid
  with a FilterBar (client-side title filter); row selection opens
  the detail route.

- 2026-07-19 — Lily Design System: the hand-rolled locale `<select>` is replaced by the Lily
  **LocaleSelect** (wired to the i18n store; `applyDir` off), and
  the **Lily headless** component library is now a dependency
  alongside the existing ThemeSelect.

### Fixed

- Prettier formatting drift across `src/` (left behind by recent
  BFF/auth-era edits) broke the `pnpm lint` (`prettier --check src`)
  gate. Reformatted with `pnpm format`; no behavioural change —
  `svelte-check` and the vitest suite are unchanged and green.

### Changed

- **Auth pivot.** The family
  authentication model moved from **client-held RS256 JWT bearer tokens**
  (fragment handoff + `localStorage["mxi_access_token"]`) to a
  **Backend-For-Frontend (BFF) + httpOnly cookie session + CSRF**, with
  the BFF exchanging the session for a short-lived **PASETO v4.public**
  token for server-side service calls — see
  [`agents/share/authentication-sessions.md`](../../agents/share/authentication-sessions.md)
  as the source of truth; RS256/JWKS are decommissioned. Human-facing
  docs (README / index / AGENTS) describe the BFF + cookie model;
  the browser holds no token. The runtime implements the BFF
  (`src/hooks.server.ts`, `src/lib/server/*`, the `/api/proxy/[...path]`
  server route); the old client-held bearer flow (`auth.svelte.ts`,
  fragment capture) is removed.
- **Doc harmonization pass.** Refreshed `AGENTS.md` to match the spec's
  auth/SSO layer: added `src/lib/auth.svelte.ts` and the `tests/` tree to
  the layout, noted `config.ts` now also exports `AUTH_FRONTEND_URL` /
  `signInUrl()`, added a bearer-token / SSO ground rule, and documented
  `VITE_AUTH_FRONTEND_URL` alongside `PUBLIC_API_BASE_URL`. Added an
  SSO token-handoff worked example to `index.md` so the navigation aid
  reflects the implemented sign-in flow (spec §6.7-6.8, §8). No code
  change; vitest 40 green, `pnpm run check` 0/0.

### Added

- **Cross-origin SSO token handoff (consumer side)** (family contract
  [`agents/share/jwt-enforcement.md`](../../agents/share/jwt-enforcement.md),
  "Token acquisition handoff").
  - `src/lib/auth.svelte.ts` gains `captureTokenFromHash(hash)` — a pure
    parser pulling `access_token` out of a `#…access_token=<jwt>…` URL
    fragment (with/without leading `#`, URL-decoded, `null` otherwise) —
    and a browser-only `captureFromLocation()` that reads
    `window.location.hash`, stores any token, then strips the fragment
    via `history.replaceState` so the bearer credential never lingers in
    the address bar / history.
  - The layout runs `captureFromLocation()` once in `onMount` before any
    route makes an API call.
  - `src/lib/config.ts` gains `AUTH_FRONTEND_URL` (from
    `VITE_AUTH_FRONTEND_URL`, default `http://localhost:5173`) and
    `signInUrl(origin?, basePath?)`, building
    `${AUTH_FRONTEND_URL}/signin?return_to=<encoded origin + base>`
    (trailing slash trimmed; origin / base injectable for tests).
  - Layout sidebar now shows a primary **Sign in** link (redirects to the
    auth front-end) when signed out; the manual paste field is demoted to
    a dev-only `<details>`. **Sign out** unchanged.
  - Tests: `auth.test.ts` adds the `captureTokenFromHash` cases
    (well-formed, multi-param, no leading `#`, URL-decode, empty/`#`,
    no-token, garbage → `null`); new `config.test.ts` covers `signInUrl`
    (encoded `return_to`, base path, trailing-slash safety). vitest 31
    green; Playwright smoke suite stays green.

- **Session bearer-token attachment** (family contract
  [`agents/share/jwt-enforcement.md`](../../agents/share/jwt-enforcement.md)).
  - New reactive session store `src/lib/auth.svelte.ts` (`token` /
    `setToken` / `clearToken`), hydrated from the family-shared
    `localStorage["mxi_access_token"]` and guarded for SSR / `vite
    preview` / vitest where `localStorage` is absent.
  - `ApiClient` now reads the session token by default and attaches
    `Authorization: Bearer <token>` on every request when present; a
    per-call `token` (string or `null`) still overrides, and a
    `tokenSource` seam keeps it unit-testable.
  - Minimal session affordance in the layout sidebar: paste / clear the
    token (issued by the central authentication-service magic-link flow),
    so operator traffic passes the service's blanket JWT enforcement
    (`CASE_REQUIRE_AUTH`) once activated.
  - Tests: vitest `auth.test.ts` (no-token default, round-trip, guarded
    write-through under the shared key) + new `ApiClient` cases
    (store-default header, per-call `null` override). Playwright smoke
    suite stays green.

### Added (scaffold)

- **Inaugural scaffold (v0.1.0).** SvelteKit 2 / Svelte 5 (runes) SPA
  for the Case Service (governmental case management), copy-adapted from
  care-pathway-front-end-with-svelte (same loco raw-JSON client).
  - Routes: `/` (list), `/new` (create), `/[pid]` (detail + delete +
    check-duplicates), `/[pid]/edit` (edit).
  - Lean API client (get/post/put/delete); `CaseRepository`.
  - `types.ts` mirrors `case_matcher::Case` (the service DTO),
    including `CaseType`, `CaseStatus`, `Priority`, and
    `IdentifierScheme`, plus the `ALL_*` dropdown arrays.
  - `CaseForm` editing title (required), case number, agency id/name,
    case type / status / priority dropdowns, opened date, comma-list
    inputs (alternate titles / subjects / keywords / same-as /
    languages), and identifier rows (scheme + value).
  - SPA mode; dependency-light (no SVAR/Lily). `pnpm run check` clean
    (0/0); production build succeeds.
  - **Test suites.** vitest unit tests (`tests/unit/`, 16) for the
    `ApiClient` and `CaseRepository` — verb/path/body/bearer-token,
    error classification, and a regression pinning the
    `check-duplicates` path. Playwright smoke tests (`tests/e2e/`, 4)
    load the four routes with the API stubbed via `page.route`; they
    run against the production build (`vite preview`) to dodge the
    `vite dev` cold-start module-load race. `playwright.config.ts`
    included.

### Configuration

- `PUBLIC_API_BASE_URL` (default `http://localhost:5150`).
