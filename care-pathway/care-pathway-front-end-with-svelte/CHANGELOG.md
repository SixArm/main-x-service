# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> See also: [spec/index.md](./spec/index.md), [README.md](./README.md), [AGENTS.md](./AGENTS.md).

## [Unreleased]

### Fixed — site search past the first page (UPD-9)

- The site-wide search finds every matching pathway. The registry used to
  filter the rows already loaded, so a match on a later page never showed;
  it now asks the service, which also searches condition codes and
  interventions. The service matches whole words, so part of a word no
  longer matches; the filter bar still does that over the loaded rows.
- **Load more** no longer shows a row twice when a pathway is created between
  two pages.

### Fixed — hidden results and sign-out

- The review queue has **Load more**. It used to show the first page as if
  it were the whole queue. Deciding a row
  while more pages exist reloads the queue, so none is skipped.
- An older answer that arrives late no longer replaces the queue of a newer
  filter, **Load more** does not outlive a failed reload, and a pair decided
  during a reload no longer comes back as pending (UPD-9).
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

### Added — instrument picker on measures and `/screening` run chart (TI-5)

- `/board` now loads `GET /api/instances/instruments` and adds a "Record a measure" panel (`POST /api/instances/{pid}/measures`) with a catalogued instrument picker showing valid score bounds, thresholds, citations, and licence notes, client-side range checking (`src/lib/screening.ts`), and verbatim display of server `422` errors and derived `screen_positive` flags.
- Added `/screening` (`src/routes/screening/+page.svelte` and `src/lib/components/ScreeningRunChart.svelte`) displaying screening reach (`screened` vs `unscreened`), positive share, small-cell suppression notes, CONSORT attrition, and the T-15d Shewhart p-chart run chart with `uncontrolled_before_after` always labelled and attrition-bias alerts surfaced; added `nav.screening` and `screening.*` i18n keys across all 8 locales.

### Changed

- The dashboard list follows the service's cursor pages: `getPage`
  returns `{ items, next }`, where `next` is the `Link: rel="next"` URL
  (same-origin paths only), in place of `total`/`limit`/`offset`. The
  dashboard now loads through `listPage`, shows its count with "+" while
  more follow, and a "Load more" button fetches the next page.

- Read an error's reason from the RFC 9457 problem the service now answers
  (axa 0.6): `detail`, else `title`.

### Fixed — site-wide search is honoured

The site-wide search (PickerBar) navigates to `/?<terms>`; the dashboard list now keeps rows whose name contains every term.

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

This restores a locale picker to the chrome: this project never had
one (`chrome.language`/`nav.language` keys existed in `i18n.svelte.ts`
but no control read them), and `PickerBar` bundles all four
unconditionally with no way to omit one. Wired with `applyDir={false}`
and `onChange={(code) => i18n.set(code)}`, since this app's own
`i18n.svelte.ts` store already reflects `lang`/`dir` onto `<html>`.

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

### Added — duplicate review-queue UI (CPFE-T8 / service spec `13-tasks.md` T-10)

New `/review-queue` route: lists the stored candidate pairs a keyless
bulk-import row queued (`provenance = "import"`), filterable
server-side by status. Each side of a pending pair links to its own
`/[pid]` detail page; pending rows offer **Confirm duplicate** /
**Reject**, with a per-row submitting state and inline error (a `422`
first-writer-wins conflict, or a `404` if the row was swept), never a
page-level banner for one stale row.

Confirming a pair does **not** trigger a merge — that stays a manual
step from either pathway's own detail page (the existing
"Merge into this record" action), because that page is where the
operator picks which side survives.

- `src/lib/api/types.ts`: `ReviewQueueStatus`, `ReviewQueueItem`,
  `ReviewQueueListResponse`.
- `src/lib/api/care-pathways.ts`: `listReviewQueue` (status/limit query
  params, server-side filtered) and `decideReview` (JSON POST to the
  item-scoped decision path).
- `src/routes/review-queue/{+page.ts,+page.svelte}` (new) + a
  `nav.reviewQueue` layout link.
- i18n: 21 new keys (`nav.reviewQueue` + 20 `reviewQueue.*`) across all
  13 locales; reuses three existing `bulk.jobs.*` keys
  (`all`/`refresh`/`loading`) rather than duplicating them.
- Tests: `tests/unit/review-queue.test.ts` (3, new) + `tests/e2e/
  review-queue.spec.ts` (2, new). `pnpm run check` (0/0), `pnpm test`
  (100 passed), `pnpm run test:e2e` (20 passed), `pnpm run build` all
  clean; `pnpm run lint` clean on every file this change touched (the
  one pre-existing, unrelated drift in `svar-filter-augment.d.ts`
  remains untouched).

### Added — native bulk import/export UI (CPFE-T7 / service spec `13-tasks.md` T-10)

New `/bulk` route: submit a JSONL/CSV/TSV import (multipart file
upload + format + a dry-run checkbox) or a filtered export (format +
query + limit + a masked/full masking-profile picker), each returning
`202 {job_id}`; the page polls the job's status endpoint (1.5 s) until
it reaches a terminal state, showing the row-count breakdown as it
fills in. A recent-jobs table lists both kinds, filterable **server-side**
by `kind`/`status` (this service's `bulk-jobs` endpoint supports that
directly, unlike person's own client-side-only equivalent). Every
submit carries a fresh `Idempotency-Key` (SEC-B9).

Ported and adapted from person-front-end-with-svelte's own bulk page
(the only sibling front-end with one — organization's and case's own
backends have carried a bulk API since BLK-5, 2026-08-03, but neither
front-end has a UI for it yet).

- `src/lib/api/client.ts`: `isFormDataBody` + multipart support in
  `ApiClient`'s request pipeline (a `FormData` body bypasses JSON
  serialization and the client strips any `content-type` it set, so
  `fetch` can supply the multipart boundary itself); a new
  `ApiError.isNotFound` getter.
- `src/lib/bulk.ts` (new) — pure client-side rules: `BULK_FORMATS`/
  `BULK_IMPORT_FORMATS` (the same three-format list for both — this
  service's native formats are symmetric, unlike person's
  Parquet-is-export-only split), `MASKING_PROFILES`,
  `BULK_JOB_STATUSES`/`isTerminalStatus`, `dryRunFormValue`,
  `progressPercent`, `POLL_INTERVAL_MS`.
- `src/lib/api/types.ts`: `BulkJobView`, `BulkJobAccepted`,
  `BulkExportRequest`.
- `src/lib/api/care-pathways.ts`: `importPathways`, `exportPathways`,
  `getImportJob`, `getExportJob`, `listBulkJobs` (the last passes
  `kind`/`status` as query params, unlike person's limit-only
  equivalent).
- `src/routes/bulk/{+page.ts,+page.svelte}` (new) + a `nav.bulk` layout
  link.
- Three disclosed scope decisions (mirroring person's own bulk page):
  `download_url`/`errors_url` render as plain `<code>` text, never a
  link (opaque artifact-store references the service exposes no
  endpoint to fetch); `include_soft_deleted` is not offered at all (the
  endpoint accepts it but the worker rejects it); the duplicate review
  queue a keyless import row feeds has no UI here — this page only
  submits and monitors bulk jobs.
- i18n: 66 new keys (`nav.bulk` + 65 `bulk.*`) across all 13 locales;
  `JSONL`/`CSV`/`TSV` kept untranslated (technical abbreviations,
  matching this file's own precedent for `Sunburst`/`Sankey`).
- Tests: `tests/unit/bulk.test.ts` (14, ported/adapted from person's)
  + `tests/e2e/bulk.spec.ts` (3, new). `pnpm run check` (0/0), `pnpm
  test` (97 passed), `pnpm run test:e2e` (18 passed), `pnpm run build`
  all clean; `pnpm run lint` clean on every file this change touched
  (one pre-existing, unrelated drift in `svar-filter-augment.d.ts` is
  untouched by this change).

### Added — front-end analytics views (CPFE-T6 / spec `13-tasks.md` T-14l)

`/time` gains the directly-follows **process map**, journey-variant
**sunburst** and **Sankey** diagrams (both terminated by a synthetic
`Stopped` node), a process-mining **dotted chart**, the CONSORT
**attrition flowchart**, a `contains=`/`excludes=`/`compare=` **filter**
and its two-column **compare** view, and the **stalled-journeys** list.
A withheld cell (a suppressed process-map node/edge, a suppressed
compare side) is always visibly labelled, never blank.

- New pure module `src/lib/analytics-transforms.ts` (no DOM, no
  fetch): `layoutProcessMap` (BFS-ranked layered layout off the `start`
  pseudo-node; self-loops/back-edges flagged for a curved render
  rather than re-lowering a rank), `sunburstFromVariants`/`sunburstArcs`
  and `sankeyFromVariants` (both terminating every path at a synthetic
  `Stopped` node), `layoutAttrition`, `dottedChartPoints`,
  `withheldLabel`. 16 new vitest tests.
- New components (all plain SVG — no new graph/charting dependency):
  `ProcessMapView`, `VariantsSunburst`, `VariantsSankey`,
  `AttritionFlowchart`, `CompareView`, `StalledList`, `DottedChart`.
- `src/lib/api/tba.ts`: `ProcessMapResponse`/`VariantsReport`/`Stalled`/
  `EventLogRow`/`AttritionStep`/`Split`/`SplitFindings` types;
  `processMap()`/`variants()`/`stalled()`/`eventLog()` methods;
  `cohort()`/`constraints()` extended with `SplitOptions`. 3 new
  vitest tests. `src/lib/api/client.ts` gained `ApiClient.getText()` —
  a raw, unparsed-body `GET`, since the JSONL event-log export is not
  JSON.
- **Scope decision:** the dotted chart is built from the bulk
  `event_log` export, which the service gates `Destructive` and audits
  as a disclosure on every call — so it loads only behind an explicit
  "Load dotted chart" button, never on page mount.
- **Scope decision:** new `time.*` i18n keys were added across all 13
  locales for this task's own new UI text — a deliberate departure
  from CPFE-T3's stated "literal English … matching `/time`'s existing
  precedent" call, because this task's acceptance text explicitly asks
  for i18n coverage. The pre-existing `/time` content is not
  retrofitted with `t()` calls.
- New Playwright cases in `tests/e2e/time.spec.ts` (5 tests): a
  suppressed process-map node renders "withheld: fewer than the
  minimum cell count", never blank; the sunburst/Sankey/duration lines
  render; the dotted chart is proven **not** requested until the load
  button is clicked; the attrition flowchart renders every CONSORT
  step label; the stalled list shows idle days + last-activity source.
  Found and fixed a real bug while writing the dotted-chart test:
  `route.fallback()`, not `route.continue()`, is required when a route
  handler registered after the stub's own handler wants to fall
  through to it rather than hit the real network.
- Verified: `pnpm run check` (0 errors), `pnpm test` (83 passed),
  `pnpm test:e2e` (15 passed), `pnpm run lint` (no new violations).

### Added — wired the segment/clock recording UI on `/board` (CPFE-T3)

`TbaRepository.recordSegment`/`.setClock` already existed, but no page
called them — a journey could never actually be mapped by hand from the
UI. Added a "Record a segment" panel below the Kanban board: an
instance picker, start/stop clock buttons, and a segment form (label,
stage, category, waste, started/ended-at, actor, location, note). The
waste/category pairing is guarded client-side (waste disabled and
forced `null` on a `value_adding` segment; required on
`unnecessary_non_value_adding`), mirroring the service's
`tba.rs::validate_segment_fields` rule. New `tests/unit/board.test.ts`
(4 tests) plus a new Playwright case in `tests/e2e/smoke.spec.ts`.

### Fixed — `/verify` crashed with a raw 500 when the authentication service was unreachable (CPFE-T5)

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
pass with it restored. See spec §13 CPFE-T5.

### Added — the time-based-analysis view (TBA-8)

`/time`, in the main nav: a pathway's cohort measured against elapsed
calendar time, and one patient journey drawn to scale.

- **The cohort half** — the value-adding ratio, coverage, lead time by
  percentile, and a score against a **named NHS access standard**
  chosen from the service's catalogue (RTT 18 weeks, the cancer
  standards, DM01, A&E). The tile carries the target verdict *and the
  date the threshold was last checked*, because targets move and a
  stale one silently mis-scores a cohort.
- **The journey half** — `JourneyTimeline.svelte`, the timeline wall:
  one row, every band sized in proportion to its duration and coloured
  by whether it added value. Inline SVG-free flex layout, no charting
  dependency. Below it, the longest queues, each named by what it sits
  between.

Three things the view is careful about:

1. **Unrecorded time is a band, never a gap in the picture.** On a real
   journey it is usually the widest one. Dropping it is precisely how a
   journey nobody mapped comes to look efficient. It is drawn in a
   neutral rather than a hue, because it means "nobody recorded this",
   not "a fourth kind of activity".
2. **An unmapped journey is never banded.** A journey with no segments
   reports a ratio near zero that looks identical to a catastrophically
   wasteful one. `valueAddingBand` returns `unknown` whenever coverage
   says `unmapped`, whatever the number is, and the coverage tile spells
   out what the figure can and cannot support. Pinned by a unit test.
3. **A single-digit ratio is captioned as the norm.** Tracked NHS
   journeys measure 8–14%, so "14.0%" with no context invites the wrong
   reaction — and an implausibly *high* figure is called out as a
   probably-unmapped journey rather than as excellence.

The three hues are the validated categorical palette's first three
slots, run through the validator in both modes on the **all-pairs**
list, not merely adjacent pairs. Aqua sits below 3:1 on the light
surface, so the wall ships a table view — the palette's relief rule,
pinned by an e2e test. Every band is a `<button>`, so a keyboard reaches
exactly what a pointer does; that too is pinned rather than assumed.

`nav.time` was added to all 13 locale catalogues (the `StringKey` union
makes a missing translation a type error, so there was no half-way
option).

Note for `/sequence`, whose comment says per-step durations are "the
seam that would make this a real timeline": this does **not** close
that. The pathway *template* still carries no durations. What TBA adds
is a real timeline for an *instance*, which is a different object.

### Fixed — Playwright smoke suite broken by the 2026-08-03 BFF-proxy fix (2026-08-04)

- `tests/e2e/smoke.spec.ts`'s API stub matched requests against the bare
  service path (`/api/care-pathways/...`), which is what the client sent
  **before** commit `ad95088e` (2026-08-03, "Fix ApiClient dropping the
  BFF proxy prefix from every request", tasks.md FE-2) corrected
  `ApiClient` to route through the same-origin BFF proxy
  (`/api/proxy/api/care-pathways/...`). That fix landed with a
  regression test in five other front-ends but not here, and this
  suite's stub was never updated to match — **all 6 Playwright tests
  were failing** (`unhandled in stub`) before this fix. The stub now
  strips the `/api/proxy` prefix before matching; verified green
  (6/6) against `vite preview`.

### Doc sync (2026-08-04, DOC-4 audit)

- **`.env.example` documented the decommissioned client-held-token
  model's vars** (`PUBLIC_API_BASE_URL`, `VITE_AUTH_FRONTEND_URL`, zero
  references in `src/`) instead of the real BFF vars
  `CARE_PATHWAY_API_URL`/`AUTH_API_URL` that `src/lib/server/config.ts`
  actually reads (already correctly documented in `README.md`/
  `AGENTS.md`) — rewritten to match.
- **`spec/index.md` had not been updated for the 2026-07-19 –
  2026-08-01 SVAR rebuild**: §2/§5/§6/§9 still described the v0.1–v0.3
  dependency-light app (`/care-pathways` as a route that no longer
  exists; no mention of `/insights`, `/board`, `/gantt`, or the
  instances layer at all), and §7 flatly claimed "dependency-light (no
  data grid / design system)" while the app has used the full SVAR
  suite (DataGrid, FilterBar, Kanban, Gantt) plus Lily since 2026-07-19.
  Rewrote §2/§5/§6/§7/§9/§11/§13/§14/§15 against the actual routes,
  API surface, and test suite. Also surfaced (not silently fixed): the
  list page's v0.2 search-on-submit box and v0.3 recent-activity toggle
  were dropped in the SVAR rebuild without replacement —
  `CarePathwayRepository.search()`/`.recentEvents()` are unit-tested but
  wired to no route — and merge/audit-trail lost their Playwright
  coverage in the same rebuild (vitest-only today). Both flagged as
  open follow-ups in spec §13 rather than resolved unilaterally.
- **Stale test counts**: spec §11/§13 said "46 tests across 5 files"
  and described `tests/unit/auth.test.ts`/`config.test.ts` (removed
  when the BFF migration replaced the client-held-token auth store);
  the live suite is 48 vitest tests across `client.test.ts`,
  `care-pathways.test.ts`, `i18n.test.ts`, `care-pathway-form.test.ts`,
  and `layout.test.ts`. Playwright was "8 tests" in spec, actually 6
  (rewritten for the SVAR routes, see the Fixed section above).
  `pnpm run check` (0/0), `pnpm test` (48/48), `pnpm test:e2e` (6/6),
  and `pnpm build` all verified green.
- `README.md`'s route table still listed `/care-pathways` and omitted
  `/insights`/`/board`/`/gantt`; fixed, and its "How it works" section's
  search/recent-activity mention (unwired, see above) replaced with the
  insights/instances description. `AGENTS.md`'s BFF description and API
  table were already accurate; added a note that search/recent-activity
  are unwired repository methods, for consistency with the spec.

### Added — paged collection reads (2026-08-01)

- **`ApiClient.getPage()`** returns `{ items, total, limit, offset }`,
  reading the service's `X-Total-Count` / `X-Limit` / `X-Offset` headers.
  The plain `get()` throws response headers away, which is fine for one
  record and useless for a collection. A service that predates the
  headers still works: the page length is the fallback.
- **`CarePathwayRepository.listPage()`** wraps it; `list()` is unchanged for callers
  that just want the default page.


### Added
- 2026-07-20 — Reshaped to the four-SVAR-component brief plus the
  instance layer: `/` registry SVAR DataGrid + FilterBar, `/board`
  instance SVAR Kanban (drag → `POST /api/instances/{pid}/status`),
  `/gantt` instance-timeline SVAR Gantt, `/insights` the five registry
  lenses (directory / coverage / variants / providers / languages),
  and the detail page's instances section. The intervention-sequence
  Gantt (`/sequence`) is retained. API client + types extended for the
  instance and insight endpoints; nav + `nav.{insights,board,gantt}`
  keys in 13 locales. svelte-check 0, vitest 46, Playwright 6.

- 2026-07-19 — SVAR moderate fit: new **/sequence** route (nav-linked): the selected pathway's
  interventions as ordered bars in the SVAR Gantt — explicitly a
  **sequence view, not a schedule** (the model carries only
  intervention order; the ordinal axis is unlabelled and each step
  is one nominal unit; per-step durations on the service model are
  the seam for a real timeline). The suggested status Kanban is
  data-gated: CarePathway has no lifecycle status field.
  +nav.sequence x 13 locales.

- 2026-07-19 — SVAR component seams: **@svar-ui/svelte-calendar**,
  **@svar-ui/svelte-kanban**, **@svar-ui/svelte-gantt**, and
  **@svar-ui/svelte-filemanager** are installed (no routes yet —
  candidate features are catalogued per project; see the roadmap).

- 2026-07-19 — SVAR DataGrid + Filter: new **/care-pathways** index route: the pathway list in the SVAR
  DataGrid with a FilterBar (client-side name filter); row selection
  opens the detail route.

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

- **Auth pivot — BFF + cookie session + PASETO (spec-level; code
  follow-up pending).** The family is moving off the browser-held RS256
  JWT (cross-origin `#access_token` fragment handoff,
  `localStorage["mxi_access_token"]`) to a **Backend-For-Frontend**: the
  browser holds only an httpOnly `__Host-mxi_session` cookie, the
  front-end's own SvelteKit server exchanges the session for a
  short-lived **PASETO v4.public** token and calls the care pathway
  service server-side, and mutating requests are CSRF-protected. RS256
  JWT + JWKS are decommissioned. Human-facing docs (README/agents/index)
  updated to describe the target model; the current runtime still uses
  the older client-held-token flow and the code follow-up is tracked in
  spec §13. Source of truth:
  [`agents/share/authentication-sessions.md`](../../agents/share/authentication-sessions.md).

- **Docs ↔ spec harmonization pass.** Refreshed `AGENTS.md`, `README.md`,
  and `index.md` from "CRUD + matching" to the shipped surface (name
  search, merge, audit trail, recent activity, bearer-token / SSO auth):
  added the search / recent-events / audit rows to the AGENTS API table,
  the full `types.ts` export set and `care-pathways.ts` method list, an
  Auth section, and `pnpm test` / `pnpm test:e2e` to the command blocks;
  added the search / merge / audit / recent-activity endpoints and the
  bearer/SSO note to the `index.md` Flow block. Populated the previously
  empty `.env.example` with `PUBLIC_API_BASE_URL` and
  `VITE_AUTH_FRONTEND_URL`. Corrected the stale "29 tests" count in
  spec §13, and the stale "4 tests" Playwright count there to 8 (the four
  routes plus search / merge / audit / recent-activity smoke tests).

### Added

- **`in_language` (BCP-47 languages) form + detail wiring.** The
  `CarePathway.in_language` field (a real, BCP-47-validated service field)
  was carried in `types.ts` but neither editable nor displayed. Added a
  comma-separated **Languages** input to `CarePathwayForm` (round-tripping
  through `build()` like the other list fields) and a "Languages" row to
  the detail page. Spec §8 now lists it among the editable fields.
- **`CarePathwayForm` component tests.** New
  `tests/unit/care-pathway-form.test.ts` (5 tests, via
  `@testing-library/svelte` mounted client-side by the `svelteTesting()`
  vite plugin): the required-name guard blocks `onsubmit` on a
  blank/whitespace name and shows the banner; `build()` normalization
  (trim scalars, blank→null, comma-list split incl. `in_language`, drop
  empty condition-code / identifier rows, collapse a `Custom`
  care-setting / identifier-scheme seed).
- **Merge error-path tests.** Two repository tests pin that `merge()`
  propagates a `404` (unknown pid) and `422` (equal-pid) as a classified
  `ApiError` for the detail-page error banner (spec §6.7).

## [0.3.0] — 2026-06-15

### Added

- **Cross-origin SSO token handoff (consumer side).** The session
  affordance now leads with **Sign in**, which redirects to the central
  authentication front-end
  (`${VITE_AUTH_FRONTEND_URL}/signin?return_to=<origin + base>`); after
  the magic-link, the auth front-end hands the access token back via the
  URL fragment (`…#access_token=<jwt>`, allowlist-gated). `auth.svelte.ts`
  gains a pure `captureTokenFromHash(hash)` (URL-decoded `access_token`,
  else `null`) and a browser-only `captureFromLocation()` that stores the
  token and strips the fragment with `history.replaceState`; the layout
  `onMount` runs it before any API call. The manual paste field is kept
  behind a disclosure as a dev convenience. New config:
  `VITE_AUTH_FRONTEND_URL` (default `http://localhost:5173`) + a
  `signInUrl(origin?, basePath?)` builder (encoded `return_to`, base-path
  aware, trailing-slash safe). vitest adds 10 tests (`auth.test.ts`: 7 ×
  `captureTokenFromHash`; new `config.test.ts`: 3 × `signInUrl`);
  `pnpm run check` 0/0 and Playwright smoke stay green. Family contract:
  `agents/share/jwt-enforcement.md`.

- **Bearer-token auth (front-end half of blanket JWT enforcement).** A
  new reactive token store `src/lib/auth.svelte.ts` holds the access
  token, hydrated from the family-shared `localStorage` key
  `mxi_access_token` (guarded for SSR / `vite preview`), exposing
  `setToken` / `clearToken` / `token`. `ApiClient` now reads this store on
  every request and attaches `Authorization: Bearer <token>` when present
  (a per-call `token` — string or `null` — still overrides). The layout
  sidebar gains a minimal session affordance to paste/clear the token; the
  token is obtained out-of-band from the central authentication-service
  (passwordless magic-link). This lets operator traffic through once the
  service turns on blanket enforcement (`CARE_PATHWAY_REQUIRE_AUTH`, off
  by default). vitest adds 6 tests (`tests/unit/auth.test.ts`: store
  round-trip + client attachment/omission/override); Playwright smoke
  stays green. Family contract: `agents/share/jwt-enforcement.md`. Full
  magic-link redirect wiring is a follow-up.

- **Recent-activity view.** The list page (`/`) gains a "Show recent
  activity" toggle that lazy-loads `GET /api/care-pathways/events/recent`
  on first open (it does not auto-load on mount) via a new
  `CarePathwayRepository.recentEvents()` → returning a `PathwayEvent[]`
  (`{kind, pid, name, seq}`, mirroring the service's
  `streaming::PathwayEvent`; `kind` is created/updated/deleted/merged).
  Events render newest-first (highest `seq` first) with the kind, the
  name (linked to the pathway by pid), and the `seq`; loading, empty, and
  error states are handled. vitest adds 1 unit test (path); Playwright
  adds 1 smoke test (toggle → events render newest-first with kind +
  seq).
- **Audit-trail view.** The detail page (`/[pid]`) gains a "Show audit
  trail" toggle that lazy-loads `GET /api/care-pathways/{pid}/audit` on
  first open (it does not auto-load on mount) via a new
  `CarePathwayRepository.audit(pid)` → returning an `AuditEntry[]`
  (`{action, actor, snapshot?, created_at?}`, mirroring the service's
  `audit_logs` model). Rows render newest-first with the action, the
  actor (or "—" when `null`), and the timestamp; loading, empty, and
  error states are handled. vitest adds 2 unit tests (path + pid
  URL-encoding); Playwright adds 1 smoke test (toggle → rows render with
  action + "—" actor).
- **Merge-duplicate action.** The detail page (`/[pid]`) now offers a
  "Merge into this record" action on each potential-duplicate row (the
  detail record is the survivor/main; the row's pid is the duplicate).
  A two-step inline confirm calls a new
  `CarePathwayRepository.merge(mainPid, duplicatePid, reason?)` →
  `POST /api/care-pathways/merge` with body `{main_pid, duplicate_pid,
  reason?}` (pids in the body, not the URL), returning the new
  `MergeResult` (`{main_pid, duplicate_pid, main}`). On success the page
  adopts the returned survivor record, re-runs check-duplicates, and
  shows a success message; equal pids are guarded client-side and
  `404`/other errors surface via the existing error banner. vitest adds
  2 unit tests (body shape + reason-omitted); Playwright adds 1 smoke
  test (check-duplicates → confirm merge → success state, asserting the
  merge endpoint fired).
## [0.2.0] — 2026-06-13

### Added

- **List search box.** The list page (`/`) gains a name-search box
  (search-on-submit + **Clear**). A non-blank query calls
  `GET /api/care-pathways/search?q=` (URL-encoded) via a new
  `CarePathwayRepository.search(q)`; an empty query or **Clear**
  restores the full `list()`. Loading and empty-result states handled.
  vitest adds 2 unit tests (path + URL-encoding); Playwright adds 1
  smoke test (matching keeps the row, non-matching shows the empty
  message). Closes the spec §13 "search box" task.
- **Test suites (T-5).** vitest unit tests (`tests/unit/`, 16) for the
  `ApiClient` and `CarePathwayRepository` — verb/path/body/bearer-token,
  error classification, and a regression pinning the `check-duplicates`
  path. Playwright smoke tests (`tests/e2e/`, 4) load the four routes
  with the API stubbed via `page.route`; they run against the
  production build (`vite preview`) to dodge the `vite dev` cold-start
  module-load race. `playwright.config.ts` added.

### Fixed

- Copy-paste artifacts from the scaffold source: `client.ts` header
  said "Authentication Service"; `app.html` description said "Course
  Service" — both now read "Care Pathway Service".

## [0.1.0] — 2026-06-12

### Added

- **Inaugural scaffold (v0.1.0).** SvelteKit 2 / Svelte 5 (runes) SPA
  for the Care Pathway Service, copy-adapted from
  organization-front-end-with-svelte (same loco raw-JSON client).
  - Routes: `/` (list), `/new` (create), `/[pid]` (detail + delete +
    check-duplicates), `/[pid]/edit` (edit).
  - Lean API client (get/post/put/delete); `CarePathwayRepository`.
  - `types.ts` mirrors `care_pathway_matcher::CarePathway` (the service
    DTO), including `CodeSystem`, `CareSetting`, and `IdentifierScheme`.
  - `CarePathwayForm` editing scalars, care setting, target condition
    codes (system + code rows), interventions/keywords, and identifiers.
  - SPA mode; dependency-light (no SVAR/Lily). `pnpm run check` clean
    (0/0); production build succeeds.

### Configuration

- `PUBLIC_API_BASE_URL` (default `http://localhost:5150`).
