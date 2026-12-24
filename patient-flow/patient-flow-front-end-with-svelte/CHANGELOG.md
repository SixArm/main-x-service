# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed — the audit page for a ward-scoped caller

- The service now refuses the all-ward feed to callers scoped to some wards.
  `/audits` says so and still offers each ward's handover trail.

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

### Security — widget fonts served by this app (AUD-M9)

- The SVAR widgets' icon font and Open Sans are served from `static/svar/`,
  every widget theme is given `fonts={false}`, and `cdn.svar.dev` is no
  longer in the content security policy.

### Security — the kiosk is always masked (AUD-G8)

- **Behaviour change:** `/wards/{pid}/kiosk` hides patient names without
  `?masked=1`. There is no unmasked kiosk; use the signed-in whiteboard.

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

- Read an error's reason from the RFC 9457 problem the service now answers
  (axa 0.6): `detail`, else `title`.

### Fixed — site-wide search is honoured

The site-wide search (PickerBar) now targets `/locate` (it pointed at `/stays`, which has no index page and would 404) and prefills the input from `?<terms>` without submitting, since a locate is an audited read.

### Changed — PickerBar now uses Lily's default themes and text sizes, not app-specific lists

Removed the hand-maintained `THEMES` array (39 slugs — DaisyUI-style
themes plus the UK/US government + NHS design-system themes, a subset
of Lily's own 45, missing `adobe-spectrum`, `mozilla-protocol`, and
several of the government/NHS themes) and `SIZES`/`SIZE_LABELS` (a
custom 4-step `small`/`medium`/`large`/`x-large` scale). `PickerBar`
now gets no `themes`/`sizes` prop at all, so it uses its own
`DEFAULT_THEMES` (45, alphabetical, UK/US government themes grouped
at the end) and `DEFAULT_SIZES` (the 7-step `largest`…`smallest`
scale) directly — a superset of what was offered before, not a
behavioural narrowing.

`src/app.css`'s `[data-text-size]` rules rewritten for the new 7-step
scale (was 3 rules for `small`/`large`/`x-large`; `normal` — formerly
`medium` — stays unscaled).

### Changed — chrome consolidated onto Lily `PickerBar`; locale picker restored

The top-of-page chrome (theme, text-size, share pickers) previously
wired `ThemePicker`/`TextSizePicker`/`SharePicker` individually in
`+layout.svelte`. Replaced with the single Lily
`lily-design-system-svelte-picker-bar` component, which composes all
four pickers — theme, locale, text-size, share — as one row.

This restores a locale picker to the chrome, since `PickerBar` bundles
all four unconditionally with no way to omit one. Unlike the sibling
front-ends, this project has no i18n store — its UI text is plain
English literals — so the locale picker is wired fully self-contained:
`locales`/`localeProps={{ localeLabels }}` only, no `value`, `onChange`,
or `applyDir` override, letting the component set `lang`/`dir` on
`<html>` itself. `LOCALES`/`LOCALE_LABELS` are defined as local consts
directly in `+layout.svelte` (the family's standard 14-locale set)
rather than added to an i18n store, since none exists here.

`SHARE_TARGETS` gained an `email` (`mailto:`) target and now orders
Email / LinkedIn / Reddit / Bluesky / Mastodon; the Mastodon target
now points at `mastodonshare.com` instead of `mastodon.social/share`
(a generic sharer rather than one specific instance).

New dependencies: `lily-design-system-svelte-locale-picker`,
`lily-design-system-svelte-picker-bar` (both `file:` deps on the
sibling Lily checkout, same pattern as the existing four).

### Added — vitest coverage for the BFF session/token-exchange code (PF-T23)

`src/lib/server/{session,auth}.ts` — the httpOnly-cookie helpers,
magic-link request/verify, and the session→PASETO `exchangeToken`
call — had no direct unit tests; only `bed-card.test.ts` and (since
PF-T19) `verify.test.ts` existed, and the latter only exercises them
indirectly through `/verify`'s `load` function. Three new suites:
`tests/unit/session.test.ts` (9 cases: `parseSessionId`,
`sessionIdFromResponse` including its `getSetCookie`-unavailable
fallback, and the cookie-attribute pins), `tests/unit/auth.test.ts`
(10 cases: `verifyMagicLink`, `requestMagicLink`, `exchangeToken`,
`signout`, all against a mocked `fetch`), and
`tests/unit/proxy.test.ts` (8 cases: the actual
`src/routes/api/proxy/[...path]/+server.ts` `GET`/`POST` handlers
invoked directly — header stripping/stamping, the session→Bearer
exchange, body forwarding, response header allow-listing — with only
`exchangeToken` mocked, rather than `page.route`-intercepting the
whole proxy the way `board.spec.ts` does). `npm test` 52/52 (was 22).
See spec/tasks.md PF-T23.

### Fixed — `/verify` crashed with a raw 500 when the authentication service was unreachable (PF-T19)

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
pass with it restored. See spec §13 PF-T19.

### Fixed — the EDD calendar never showed an expected-discharge event (PF-T24)

`@svar-ui/calendar-store` requires an all-day event's `end` to be
strictly after `start`, but `/edd`'s `+page.svelte` passed `end: day`
— the same `Date` object as `start` — so the SVAR Calendar widget
silently dropped every expected-discharge event it was ever asked to
show, and the route had zero test coverage to catch it. The identical
bug was already found and fixed in worker-front-end's and
person-front-end's `/expiry` calendars. Fixed by computing the
following calendar day as `end`. New Playwright test
(`tests/e2e/board.spec.ts`) stubs one occupied bed with an EDD on the
current month, asserts the event renders, and asserts selecting it
navigates to `/stays/{pid}`. See `spec/tasks.md` PF-T24.

### Security — root sign-in gate (PF-T22)

`src/hooks.server.ts` stashed `locals.sessionId` from the cookie but
nothing redirected an anonymous visitor away from a clinical/PII route
— the whiteboard, stay detail, bed-request board, and locate were all
reachable with no session, with `PATIENT_FLOW_REQUIRE_AUTH` (default
off) the only real gate. New root `src/routes/+layout.server.ts`
redirects to `/signin` when `locals.sessionId === null`, exempting
`/signin`, `/verify`, and any path ending `/kiosk` — the whiteboard's
wall-touchscreen display has no interactive session, so it stays
reachable (with or without `?masked=1`) exactly as before.
`tests/e2e/board.spec.ts` gained a `sign-in gate` describe (anonymous
redirect + kiosk-stays-reachable coverage) alongside the existing
suite, now wrapped in a `signed-in smoke coverage` describe that
injects a fake session cookie. See spec `tasks.md` PF-T22 (repo
`tasks.md` WEB-1).

### Added

- 2026-07-19 — SVAR strong fit: new **/edd** route (nav-linked): every occupied bed's expected
  discharge date across the estate as all-day events in the SVAR
  Calendar (month view, read-only, `as_of`-stamped); selecting an
  entry opens the stay detail.

- 2026-07-19 — SVAR component seams: **@svar-ui/svelte-calendar**,
  **@svar-ui/svelte-kanban**, **@svar-ui/svelte-gantt**, and
  **@svar-ui/svelte-filemanager** are installed (no routes yet —
  candidate features are catalogued per project; see the roadmap).

- 2026-07-19 — SVAR DataGrid + Filter: new **/wards** index route (linked in the nav): the ward estate in
  the SVAR DataGrid (**@svar-ui/svelte-grid**) with a
  **@svar-ui/svelte-filter** FilterBar (code / ward / kind /
  specialty); row selection opens the ward's whiteboard.

- 2026-07-19 — Lily Design System: the Lily Design System lands in the chrome (non-kiosk nav only):
  a **ThemeSelect** with the full 45-theme catalogue incl. the NHS
  design-system themes (stylesheets via the `static/assets/themes`
  symlink; persisted to `mxi.patient-flow.theme`), a standalone
  **LocaleSelect** owning `lang`/`dir` (RTL for ar/ur; persisted to
  `mxi.patient-flow.locale`; the i18n-ready seam — no translation
  catalogue yet), and the **Lily headless** component library as a
  dependency.

- 2026-07-18 — PF-T17/PF-T18 follow-through: the whiteboard poll is
  now an **ETag conditional GET** (`If-None-Match`; a `304` keeps the
  current render — an idle wall screen costs no body bandwidth; the
  proxy forwards `etag` both ways), and the **BFF session flow**
  landed (copy-adapted from the case front-end): `/signin` magic-link
  request, `/verify` server-side token exchange → httpOnly
  `__Host-mxi_session` cookie, `/signout`, and the proxy exchanges
  the session for a short-lived PASETO bearer. Inert until
  `PATIENT_FLOW_REQUIRE_AUTH` + the auth service are deployed; no
  token ever reaches browser JS.
- 2026-07-18 — PF-T15/T16 implementation round: SvelteKit 2 + Svelte
  5 runes SPA (drift-accepted, copy-adapted from the case front-end)
  with a same-origin BFF proxy (`/api/proxy/*`, `Accepts-version`
  stamped, PF-T18 seam for the PASETO exchange). Routes: home ward
  list, ward whiteboard with polled bed cards (state colours, EDD /
  CCD / pathway / Red2Green / DTOC / infection / alert chips,
  clean-cycle actions), chrome-less kiosk mode (`?masked=1` corridor
  rendering), stay detail (SAFER fields, Red2Green recording,
  infection flags, transfer, discharge-ready, discharge), hospital
  at-a-glance tiles + ward table, bed-request board (queue, ranked
  eligible beds, allocate, cancel, new-request form), patient
  locate, audits + ward handover filter. Tests: 22 vitest `BedCard`
  state × flags cases + 7 Playwright e2e specs over a
  `page.route`-stubbed API; `svelte-check` 0 errors.
- 2026-07-17 — PF-T0 specification round: edition doc scaffold;
  target routes and the bed-card contract fixed in the cross-cutting
  spec ([../spec/whiteboard.md](../spec/whiteboard.md)). No code yet
  — implementation is PF-T15/T16 after the service phases.
