# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec/index.md](./spec/index.md) — single source of truth;
> [README.md](./README.md) — user-facing intro; [AGENTS.md](./AGENTS.md) — agent guide.

## [Unreleased]

### Changed — form fields use Lily's `Field` (svelte-headless 0.19)

The app's own copy of `Field` is gone; every form uses
`@lilydesignsystem/svelte-headless/Field`. Its label is now linked to its
control (the copy rendered `<label for>` with an id no control carried), and
the control is described by the field's hint and error and marked
`aria-invalid` while an error shows. A required field says "(required)" in
the reader's language instead of a visual-only asterisk. An error starts with
a visually hidden "Error:" prefix, also translated. The error is no longer a
`role="alert"` live region, following Lily, so several failing fields do not
each interrupt a screen reader. New strings: `common.required` and
`common.errorPrefix`, in all eight locales.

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

### Added — a warning when move history is cut off

- Dashboard, move history, alerts, reports, folder, patient, worker, volume
  and place pages now say when older moves are not shown. The service already
  reported it; the client dropped the flag.

### Changed

- Read an error's reason from the RFC 9457 problem the service now answers
  (axa 0.6): `detail`, else `title`.

### Changed — PickerBar now uses Lily's default themes and text sizes, not app-specific lists

`spec/lily-design-system-svelte-with-picker-bar/index.md` calls for
"all Lily default themes (not any application-specific custom
themes)" and "all Lily default text sizes." Removed the hand-maintained
`themes`/`THEME_LABELS` (41 slugs — a subset of Lily's own 45, missing
`adobe-spectrum`, `mozilla-protocol`, and the UK/US government themes)
and `SIZES`/`SIZE_LABELS` (a custom 4-step `small`/`medium`/`large`/
`x-large` scale) from
`src/routes/+layout.svelte`; `PickerBar` now gets no `themes`/`sizes`
prop at all, so it uses its own `DEFAULT_THEMES` (45, alphabetical,
UK/US government themes grouped at the end) and `DEFAULT_SIZES` (the
7-step `largest`…`smallest` scale) directly — a superset of what was
offered before, not a behavioural narrowing. `themeProps.defaultValue`
(the NHS England practitioner theme) is kept, since it is still one of
Lily's default theme slugs; `textSizeProps.defaultValue: 'medium'` was
removed, since `'medium'` is not one of Lily's seven size steps.

`src/lib/css/app.css`'s `[data-text-size]` rules rewritten for the new
7-step scale (was 3 rules for `small`/`large`/`x-large`; `normal` is
now the unscaled default, replacing `medium`).

### Changed — chrome consolidated onto Lily `PickerBar`; locale picker restored

The utility row (theme, text-size, share pickers) previously wired
`ThemePicker`/`TextSizePicker`/`SharePicker` individually in
`src/routes/+layout.svelte`. Replaced with the single Lily
`lily-design-system-svelte-picker-bar` component, which composes all
four pickers — theme, locale, text-size, share — as one row. This
restores a locale picker to the chrome (there had been none), since
`PickerBar` bundles all four unconditionally with no way to omit one.
Wired with `applyDir={false}` and `onChange={(code) => i18n.set(code)}`,
since this app's own `src/lib/i18n.svelte.ts` store already reflects
`lang`/`dir` onto `<html>`. Each picker keeps this project's existing
`class: 'utility-row-picker'` styling hook (now passed via the
`themeProps`/`localeProps`/`textSizeProps`/`shareProps` bags), and the
new `.utility-row .picker-bar` CSS rule lays the four buttons out as a
row inside the utility row.

`SHARE_TARGETS` gained an `email` (`mailto:`) target and now orders
Email / LinkedIn / Reddit / Bluesky / Mastodon; the Mastodon target now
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
`en`). The `<html lang>` effect in `+layout.svelte` now converts the
underscore to a hyphen (`en-US`) so the attribute stays valid BCP 47,
agreeing with what `PickerBar`'s `LocalePicker` itself writes via its
own `bcp47LocaleTag`.

Test-support updates: `vitest.config.ts`'s Lily helper aliases now stub
`lily-design-system-svelte-picker-bar` (in place of the removed
`-theme-picker`/`-text-size-picker` aliases, whose direct imports are
gone); `src/lib/test-support/StubTextSizePicker.ts` was deleted as
dead code. New unit test in `src/lib/i18n.test.ts` pins the
`en_US`/`en-US` normalisation behaviour; the locale-count assertion
bumped from 13 to 14.

### Added — CI gate for generated API types drift (ST-19)

`src/lib/api/schema.d.ts` is a committed, generated file with no CI
step re-generating and diffing it — ST-16's "regenerating produces no
diff" claim was a one-off manual check, not an enforced invariant. New
`npm run verify:api` script (`npm run gen:api && git diff --exit-code
-- src/lib/api/schema.d.ts`), added to the AGENTS.md §9 CI gate list.
Landing it immediately found two real drifts: `gen:api`'s raw
`openapi-typescript` output used double-quoted strings against this
project's single-quote Prettier config (ST-17), so every regeneration
would fail `format:check` on quote style alone, masking any real diff
underneath — fixed by chaining `prettier --write` onto `gen:api`
itself. With that noise gone, a genuine drift surfaced: the sign-out
endpoint's `openapi.yaml` summary had gained "Idempotent — always
succeeds, even with no session." that was never regenerated into
`schema.d.ts`; regenerated and committed. `npm run check` /
`format:check` / `lint` / `test:unit` (50/50) all clean; `verify:api`
confirmed to fail against the pre-fix committed file and pass once
regenerated. See spec/tasks.md ST-19.

### Added — Prettier, and a first-time `src` reformat (ST-17)

`package.json` had no `prettier`/`prettier-plugin-svelte` devDependency,
no `format`/`format:check` script, and no `.prettierrc` — this app's
`npm run lint` (ESLint only) was the one place in the family relying on
ESLint alone for style. Added both as devDependencies, `format`
(`prettier --write src`) / `format:check` (`prettier --check src`)
scripts scoped to `src` (not `.` — that also touches `spec/*.md`,
`pnpm-lock.yaml`, and config files, discovered by trying it and
reverting), and a `.prettierrc` (`tabWidth: 4`, `singleQuote: true`,
`prettier-plugin-svelte`) matching this project's existing style. The
accompanying first-time reformat (85 files under `src` had never been
Prettier-formatted) is mechanical only — trailing commas, line wraps,
quote normalisation, no logic changes — verified by hand-diffing
several files and by `npm run check` / `npm run test:unit` / `npm run
lint` all staying green (50/50, 0 errors, 0 issues). `AGENTS.md`
§"CI gate" now lists `npm run format:check`. See spec/tasks.md ST-17.

### Added — test coverage for the signed-in role suffix (ST-18)

`UserView.role` is rendered next to the signed-in user's name in the
nav utility row (`+layout.svelte`, plus `move/+page.svelte` and
`workers/+page.svelte`), but no test asserted it renders correctly
either way. Two new `vitest` cases in `src/routes/layout.test.ts`:
a stub user carrying a role renders `Test Operator(clerk)`, and one
with no role renders the name with no parenthetical at all. Verified
to fail with the template's `{#if user.role}` branch stripped and
pass with it restored. `npm run test:unit` 50/50 (was 47). See
spec/tasks.md ST-18.

### Fixed — DOC-7 doc + e2e audit (2026-08-04)

- **Real e2e regression, not a doc bug**: `tests/e2e/smoke.spec.ts`'s
  "navigation menu links every primary route" and "aria-current marks
  the active nav link" asserted nav-link visibility without first
  opening the hamburger toggle. Commit `f66ff50f` (the cookie-session
  auth migration) changed `.navigation-menu` to always render
  `display: none` until the toggle adds `.open` — "collapsed behind the
  hamburger at every width", not just narrow ones (`src/lib/css/app.css`,
  confirmed by `git show f66ff50f -- .../app.css`) — but didn't update
  these two pre-existing tests, and nobody had run `npm run test:e2e`
  since (it needs the live Rust backend; see below). Fixed both tests to
  click `getByRole('button', { name: 'Toggle navigation' })` before
  asserting, matching the same interaction the unit test
  `routes/layout.test.ts` ("hamburger toggles nav visibility") already
  covers at the component level. Verified live against the sibling
  service in `USE_UPSTREAM_STUBS=1` mode: was 70/73 passing (this + one
  `auth.spec.ts` failure that turned out to be a local `FRONTEND_URL`
  port mismatch in my own test setup, not a real bug), now 73/73.
- **Stale test counts**: `spec/testing.md` said the e2e suite was
  "~65 `test()` cases" (its own per-file table already summed to the
  real 73 — only the prose was stale) and the vitest section said "43
  cases across 7 files", omitting `i18n.test.ts` (4 tests) and
  `routes/layout.test.ts` (1 test) entirely — live count is 48 across 9
  files. Fixed `spec/testing.md` (both counts + two new coverage
  bullets), `spec/tasks.md` (ST-12), and `AGENTS.md` (CI gate section).
  No `.env.example` bug of the TUT-1/TUT-2/DOC-4 class here: this app
  has no `.env.example` and no BFF — it's a CSR-only SPA that talks to
  `/api/*` through the Vite dev-server proxy (`LOCO_API_PROXY`,
  `VITE_API_BASE_URL`), both correctly documented in `README.md`.

### Added

- 2026-07-19 — SVAR component seams: **@svar-ui/svelte-calendar**,
  **@svar-ui/svelte-kanban**, **@svar-ui/svelte-gantt**, and
  **@svar-ui/svelte-filemanager** are installed (no routes yet —
  candidate features are catalogued per project; see the roadmap).

- 2026-07-19 — SVAR DataGrid + Filter: the folder dashboard grid migrates from `wx-svelte-grid` to
  **@svar-ui/svelte-grid**, with a **@svar-ui/svelte-filter**
  FilterBar above it filtering every column (NHS number, patient,
  folder, cabinet, status, last-moved). Legacy `wx-svelte-*` deps
  removed.

- 2026-07-19 — Lily Design System: the **Lily headless** component library is now a dependency,
  completing the Lily trio (ThemeSelect and LocaleSelect were
  already wired in the chrome).

### Fixed

- `pnpm lint` (`eslint .`) failed on two intentionally-unused
  underscore-prefixed bindings in the unit-test stubs
  (`src/lib/test-support/`). `@typescript-eslint/no-unused-vars` is now
  configured with the conventional `^_` ignore patterns (args, vars,
  caught errors, rest siblings) in `eslint.config.js`; no source change.

### Changed

- **ST-13c — cache store unit coverage.** New `cache.svelte.test.ts`
  exercises the rune cache singleton with no backend: setters / `clearUser` /
  `upsertFolder` (insert vs replace), the synchronous lookups, and
  `cabinetLocation`'s three-step resolution (`containerPath` → derived
  `Building — Room` → `? — ?` fallback). With `$lib/api/client` mocked it also
  asserts the cache side effects of `recordMove` (prepend + in-place folder
  relocation, plus the in-transit and folder-not-cached branches), `addFolder`,
  and `addBuilding/Room/Cabinet`. Fixed a `cache-api.md` drift:
  `cabinetLocation` returns "In transit" for an unknown id, not only `null`.
  vitest unit count is now 43 (was 26).
- **T-15 — Modulus-11 hardening.** `nhs.test.ts` now covers the genuine
  `check === 10 → invalid` branch (`999 000 0140`, asserted across all ten
  trailing digits), the documented invalid number `614 309 0431`, leading-zero
  normalisation, the empty-input case, and grouped/bare-form parity. Fixed a
  wrong comment that mis-described why `013 628 2963` is invalid (it fails on
  a check-digit mismatch, not because the check computes to 10). Reordered the
  `check === 10` guard in `nhs.ts` ahead of the check-digit computation to
  mirror the Rust edition; behaviour is unchanged. vitest unit count is now 26
  (was 24).
- **ST-13 complete — mapper unit coverage.** `client.test.ts` now exercises
  every exported snake→camel mapper (`toPatient`, `toFolder`, `toMove`,
  `toBuilding`, `toRoom`, `toCabinet`, `toWorker`, `toStats`) plus `ApiError`;
  vitest unit count is now 24 (was 18).
- **A11y fix.** Removed the redundant `role="separator"` from
  `Separator.svelte` — an `<hr>` already carries the implicit `separator`
  role. `npm run check` is now 0 errors / 0 warnings.

### Added

- **Inaugural scaffold (v0.1.0).** SvelteKit 2 / Svelte 5 (runes)
  client-only SPA for Case Tracking, consuming the
  [Loco JSON API sibling](../case-folder-service-with-rust) over `/api/*`.
  - **Routes**: dashboard (`/`), patients (`/patients`, `/patients/{nhs}`),
    folders (`/folders`, `/folders/new`, `/folders/{id}`), buildings,
    rooms, cabinets, volumes (`/volumes`, `/volumes/new`, `/volumes/{id}`),
    workers, move folder (`/move`), scan, reports, alerts, audit history,
    and magic-link auth (`/login`, `/auth/callback`).
  - **Hybrid load + cache** wiring: `+page.ts` loaders call the typed
    `api.*` client (`src/lib/api/client.ts`, snake→camel mapping) and push
    results into a rune-reactive cache (`src/lib/store/cache.svelte.ts`);
    components read via reactive getters; mutations round-trip and update
    the cache in place.
  - **Same-origin auth**: the dev server proxies `/api` to the Loco app so
    the session is a first-party HttpOnly cookie.
  - **NHS Number** Modulus 11 client-side pre-flight (`src/lib/store/nhs.ts`).
  - **UI**: Lily Design System (Svelte headless) primitives styled with NHS
    UK tokens; SVAR `wx-svelte-grid` (Willow theme) dashboard grid;
    addressograph box, labels print dialog, button bar.
  - **Theming & locale**: `nhs` / `nhs-high-contrast` themes and `en` / `cy`
    / `gd` locales via the Lily theme/locale pickers, persisted to
    `localStorage`.
  - **Tests**: Vitest unit tests + a 14-file Playwright e2e suite
    (smoke, dashboard, folders, patients, places, move, history, errors,
    volumes, clickthrough, auth, a11y, ifit, wiring) — boots the dev
    server and runs against the API in stub mode.

### Configuration

- `LOCO_API_PROXY` (dev-proxy target; default `http://localhost:5150`,
  read in `vite.config.ts`) keeps `/api` same-origin so the session
  cookie stays first-party. `VITE_API_BASE_URL` points the client at a
  different origin instead (bypasses the proxy; affects cookies).
- The Lily Svelte helpers are consumed in-source via SvelteKit `kit.alias`
  from a sibling clone at `~/git/lilydesignsystem/...`; that repo must be
  cloned for `npm run dev` / `npm run build` to resolve `@lily/locale-picker`
  and `@lily/theme-picker`.

### Notes

- **Demo application.** Not a regulated medical record — do not use with
  real patient data. See [spec/regulatory.md](./spec/regulatory.md).
