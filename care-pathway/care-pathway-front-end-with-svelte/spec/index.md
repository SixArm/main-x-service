# Care Pathway Front-End — Specification

> **Single source of truth.** Code conforms to this spec. Behavioural
> change = spec + code + test. Live work queue is §13.
>
> Sibling service: [care-pathway-service](../../care-pathway-service-with-axum/spec/index.md).

## 1. Purpose and vision

A small SvelteKit SPA for clinical informaticians to create, browse,
edit, and duplicate-check care-pathway records via the care-pathway
service.

## 2. Scope

In scope: the routes (`/`, `/new`, `/[pid]`, `/[pid]/edit`, `/insights`,
`/board`, `/gantt`, `/sequence`, `/time`, `/screening`, `/signin`, `/verify`), the API client,
the care-pathway form, the SVAR **DataGrid + FilterBar** registry (`/`),
the five read-only **insights** lenses, the **instances** layer (the
detail page's instances section, the SVAR **Kanban** board, and the SVAR
**Gantt** instance timeline), the intervention-**sequence** Gantt, a
merge-duplicate action on the detail page, a per-pathway audit-trail
view on the detail page, and a BFF + httpOnly-cookie session (§6.9, per
[`../../../agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md)).
Out of scope: fuzzy/full-text search UI, system-wide audit feed. The
repository still carries `search()` and `recentEvents()` methods
(unit-tested) from the pre-SVAR list page; neither is wired to any route
today — see §13.

## 3. Stakeholders and users

Clinical informaticians and pathway authors.

## 4. Glossary

- **pid** — the pathway's public id (route param).
- **CarePathway** — the `care_pathway_matcher::CarePathway` payload.
- **check-duplicates** — POST the current record to find stored matches.

## 5. Information architecture

```
/            registry (SVAR DataGrid + FilterBar)
/new         create form
/[pid]       detail + instances + delete + check-duplicates + merge + audit trail
/[pid]/edit  edit form
/insights    five read-only registry lenses
/board       instance Kanban (one pathway; drag = status move)
/gantt       instance timeline Gantt (one pathway)
/sequence    intervention-sequence Gantt (one pathway template)
/time        time-based analysis (cohort + journey + T-14 analytics views)
/screening   screening reach, positive share, and T-15d run chart (TI-5)
/bulk        native bulk import/export (CPFE-T7)
/review-queue duplicate review queue: list + confirm/reject (CPFE-T8)
```

### Layout shell & navigation

Cross-cutting UI rule for every `*-front-end-with-svelte` app:

- Global navigation MUST be a **top navigation bar** (header) spanning the full viewport width. There MUST NOT be a left-hand navigation sidebar / rail.
- On narrow viewports the top-bar navigation MUST collapse behind a **hamburger menu** toggle.
- The main content area MUST be **full-width** — never inset by a persistent side-navigation column.

## 6. Functional requirements

1. Registry (`/`, `GET /api/care-pathways`): pathways render in an SVAR
   **DataGrid** (name / pid columns; row selection navigates to the
   detail route) with an SVAR **FilterBar** doing a client-side
   contains-match filter on name over the loaded rows. Loading, empty,
   and error states are shown.
   - With terms from the site-wide search (`/?<terms>`) the registry MUST
     ask the service (`GET /api/care-pathways/search?q=`), and again when
     the terms change. It MUST NOT answer a search by filtering the rows
     loaded so far. Either way the count reads `{shown}+` while a next page
     exists, and **Load more** follows `Link: rel="next"`.
   - *Superseded, not wired to any route today*: a "Show recent activity"
     toggle (`GET /api/care-pathways/events/recent`) shipped in v0.3
     (§15) and was not carried forward when the list page was rebuilt
     onto the SVAR grid (2026-08-01). `CarePathwayRepository.recentEvents()`
     still exists and is still unit-tested (§11) but no UI calls it —
     flagged as a possible unintentional regression rather than a
     deliberate removal; see §13.
2. Create (`POST`), redirect to the new detail page.
3. Detail: render the stored `CarePathway`; offer edit, delete, and
   check-duplicates.
4. Edit (`PUT`), redirect back to detail.
5. Delete (`DELETE`, soft), redirect to the list.
6. Check-duplicates posts the current record and lists matches (name,
   score, confidence), excluding the record itself.
7. Merge: each duplicate row offers "Merge into this record" (the detail
   record is the survivor/main; the row's pid is the duplicate). A
   two-step inline confirm calls `POST /api/care-pathways/merge` with
   `{main_pid, duplicate_pid}`. On success it adopts the returned
   survivor record, re-runs check-duplicates, and shows a success
   message. Equal pids are guarded client-side (the service `422`s);
   `404`/other errors surface via the error banner.
8. Audit trail: the detail page offers a "Show audit trail" toggle that
   lazy-loads `GET /api/care-pathways/{pid}/audit` on first open and
   renders the rows newest-first (action, actor or "—" when null,
   timestamp). Loading, empty, and error states are shown; the panel
   does not auto-load on mount.
9. Session / auth (BFF + httpOnly cookie): the top navigation bar
   carries a session affordance. The primary path is **Sign in**, routed
   through the BFF to the central authentication front-end for the
   passwordless magic-link; on success the authentication-service sets the
   `__Host-mxi_session` httpOnly cookie. The browser holds only that
   cookie — **no token in JS, no `localStorage`, no URL-fragment handoff**.
   The SvelteKit **server** (BFF) holds the session and attaches a
   short-lived PASETO server-side when calling the care-pathway service;
   the browser never calls the service directly. Mutating browser→BFF
   calls carry a CSRF token; **Sign out** revokes the session. This lets
   operator traffic through once the service turns on blanket enforcement
   (`CARE_PATHWAY_REQUIRE_AUTH`, off by default). Per
   [`../../../agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md).
10. Layout shell: global navigation is a full-width **top bar** (header)
    with a **hamburger** toggle on narrow viewports — NOT a left sidebar —
    and the main content area is **full-width**.
11. Registry insights (`/insights`, read-only): the five lenses —
    directory (by care setting / specialty), coverage (condition codes ×
    care setting, plus gaps), variants (cross-provider name variants),
    providers (provider directory), languages (per-`in_language`
    counts) — each rendered as a table from its own
    `GET /api/care-pathways/insights/{directory,coverage,variants,providers,languages}`
    call. Each lens's `note` string is shown verbatim; the UI does not
    recompute the numbers.
12. Pathway instances: the detail page (`/[pid]`) renders the template's
    enrolled instances (`GET /api/care-pathways/{pid}/instances`,
    best-effort — a fetch failure degrades to an empty list rather than
    failing the page). The SVAR **Kanban** board (`/board`) shows one
    selected pathway's instances as status columns (Active / On hold /
    Completed / Discontinued); dragging a card calls
    `POST /api/instances/{pid}/status`, and an illegal transition
    (service `422`) is rolled back by reload. The SVAR **Gantt**
    (`/gantt`) renders the same instances as bars from `enrolled_on` to
    `next_review_on ?? closed_on ?? today`, labelled by `subject_ref`;
    instances without an `enrolled_on` list below the chart instead of
    being invented onto the timeline.
13. Intervention-sequence Gantt (`/sequence`): a selected pathway
    template's own `interventions` as ordered bars on an **ordinal**
    axis — explicitly a sequence view, not a schedule (the model carries
    order only, no per-step duration or date).
14. Time-based analysis (`/time`, landed 2026-08-23 as TBA-8, never
    previously given its own numbered item here — backfilled now
    alongside item 15 below): a selected pathway's cohort measured
    against elapsed calendar time (value-adding ratio, lead-time
    percentiles, NHS access-standard compliance, ranked constraint
    findings, Little's Law flow) plus one enrolled journey drawn to
    scale on the timeline wall (`JourneyTimeline.svelte`). A cohort
    below the service's minimum cell count has its percentile detail
    withheld, shown as a stated suppression, never as missing data.
15. Time-based analysis, T-14 extensions (spec `13-tasks.md` T-14l,
    landed 2026-09-11): `/time` gains the directly-follows **process
    map** (an in-house layered SVG layout — node size proportional to
    `instance_count`, edge label the median gap in days — rather than a
    new graph dependency), journey-variant **sunburst** and **Sankey**
    diagrams (both terminated by a synthetic `Stopped` node — a diagram
    convention, not a value the service sends), a process-mining
    **dotted chart** (one row per case, one dot per activity, coloured
    by stage), the CONSORT **attrition flowchart**, the `contains=`/
    `excludes=`/`compare=` **filter** and its two-column **compare**
    view, and the **stalled-journeys** list. A withheld cell (process-
    map node/edge, a suppressed compare side) is always visibly
    labelled, never blank. **Scope decision:** the dotted chart is
    built from the bulk `event_log` export
    (`GET .../export/event-log?format=jsonl`), which the service gates
    as `Destructive` and audits as a disclosure on every call — an
    appropriate control for a genuine bulk pull, not something a
    passive dashboard view should trigger silently. It is therefore
    loaded only behind an explicit "Load dotted chart" button, never on
    page mount alongside the page's other, lighter aggregate reads.
    **Scope decision:** new i18n keys (`time.*`) were added for this
    item's own new UI text, across all 13 locales — a deliberate
    departure from CPFE-T3's own stated precedent ("literal English
    labels … matching `/time`'s existing precedent for this data-heavy
    TBA area"), because this task's own acceptance text explicitly
    requires "i18n keys in every locale file". The pre-existing `/time`
    content (item 14) is not retrofitted with `t()` calls — that
    remains the documented, disclosed gap CPFE-T3 already named, not
    something this item silently expands scope to fix.
16. Native bulk import/export (`/bulk`, CPFE-T7, landed 2026-09-12,
    mirroring the service's own §13 T-10): submit a **JSONL/CSV/TSV**
    import (`multipart/form-data` file upload + format + a `dry_run`
    checkbox) or an **export** (format + optional full-text query/limit
    + a `masked`/`full` masking-profile picker), each returning `202
    {job_id}`; the page then polls the job status endpoint (1.5 s) until
    it reaches a terminal state (`completed` / `completed_with_errors` /
    `failed`), showing the row-count breakdown as it fills in. A
    **recent-jobs** table lists both kinds, filterable server-side by
    `kind`/`status` — this service's `bulk-jobs` endpoint supports that
    directly, unlike person's own (client-side-only) equivalent. Every
    submit carries a fresh `Idempotency-Key` (SEC-B9), so a retry never
    double-submits. **Scope decisions**, mirroring person's own bulk
    page (the reference implementation copied for this): `download_url`/
    `errors_url` are rendered as plain `<code>` text, never a clickable
    link — they are opaque artifact-store references (`file://…`/
    `s3://…`) the service exposes no endpoint to fetch the bytes of;
    `include_soft_deleted` is not offered at all (the endpoint accepts
    it but the worker rejects it, so offering it would accept a job
    doomed to fail); and the duplicate **review queue** a keyless import
    row feeds (`GET`/`POST .../review-queue`) has no UI here — this page
    only submits and monitors bulk jobs, a narrower scope than the full
    T-10 backend surface, left as a documented follow-up rather than an
    oversight. Unlike person's picker (Parquet is export-only there),
    care-pathway's native formats are symmetric, so the same three-format
    list (`jsonl`/`csv`/`tsv`) is offered for both import and export.
17. Duplicate review queue (`/review-queue`, CPFE-T8, landed
    2026-09-13, service spec §13 T-10): lists the stored candidate pairs
    a keyless bulk-import row queued (`provenance = "import"` — the only
    writer today; there is no batch `deduplicate` scan of its own),
    filterable server-side by status (pending/confirmed/rejected/
    automerged — the last never actually occurs, this service has no
    auto-merge path). Each pathway in a pending pair is a link to its own
    `/[pid]` detail page (so an operator can actually see what is being
    compared, not just its opaque id); pending rows offer **Confirm
    duplicate** / **Reject** actions, first-writer-wins (a `422` from a
    concurrent decision surfaces as an inline per-row message, not a
    page-level error). **Scope decision:** confirming a pair does
    **not** trigger a merge — it only marks the pair decided, matching
    the service's own scope (`POST .../decision` never calls `/merge`).
    Performing the actual merge stays a manual follow-up from either
    pathway's own detail page (the existing "Merge into this record"
    action, §6 item 7), because that is where the operator picks which
    side survives — a choice this list has no basis to make on their
    behalf. The queue is paged: **Load more** follows `Link: rel="next"`
    while the service sends one, and deciding a row while more pages
    exist reloads the queue, because the row leaving it would make the
    cursor in hand skip one. **Load more** MUST go as soon as the queue
    reloads, an answer to a filter since replaced MUST be discarded, and a
    decision that lands during a reload loads the queue again.
18. Screening & measure instrument picker (`/board` measure form and
    `/screening`, TI-5, landed 2026-12-03, service spec §13 T-15b/c/d):
    `/board` adds a "Record a measure" panel backed by
    `GET /api/instances/instruments` and
    `POST /api/instances/{pid}/measures` with an instrument `<select>`
    showing valid min–max range, threshold, administration, licence
    status/note, and citation; client-side validation checks range and
    required fields immediately (`src/lib/screening.ts`), while the
    service stays authoritative and any `422` refusal surfaces verbatim.
    The `/screening` route displays screening reach (`screened` vs
    `unscreened` over the enrolled denominator), positive share,
    time-to-first-screen percentiles, CONSORT attrition, and the T-15d
    enrolment-period Shewhart p-chart run chart
    (`GET /api/care-pathways/{pid}/screening` and
    `.../screening/run-chart`), supporting `status`, `within_days`,
    `period` (`month`/`quarter`), `timepoint`, `split_on`, and T-14f
    `contains`/`excludes` splits. The study-design label
    (`uncontrolled_before_after`) stays visible even when a cohort is
    withheld or an instrument has no `screen_at` threshold, suppressed
    cells never plot as `0%`, and co-occurring drops in response rate and
    positive share render the attrition-bias alert.

## 7. Non-functional requirements

Svelte 5 runes only; TS strict (`noUncheckedIndexedAccess`); SPA. Uses
the SVAR component suite (DataGrid + FilterBar, Kanban, Gantt) and the
Lily Design System headless `ThemePicker`/`LocalePicker` — see
`AGENTS.md` ground rule 4. This stopped being a dependency-light app on
2026-07-19 (§15); forms remain plain inputs, not a form-builder library.

### Security headers

Every server response MUST carry a content security policy,
`x-frame-options: DENY`, `x-content-type-options: nosniff` and
`referrer-policy: same-origin`. The policy allows scripts only from this
origin (SvelteKit's inline script by nonce), forbids framing, plugins and a
foreign `<base>`, and lets the browser connect only to this origin.
Styles may be inline, and pictures may come from any `https:` address.
Styles and fonts come from this origin only: the data widgets' icon and
text fonts are served from `static/svar/`, and every widget theme is given
`fonts={false}` so it fetches nothing from its vendor.
Both live in `src/lib/security-headers.ts`.

## 8. Architecture

`ApiClient` (lean, raw-JSON, get/post/put/delete) → `CarePathwayRepository`
→ routes. Under the BFF model (§6.9) the browser carries only the
`__Host-mxi_session` cookie and the SvelteKit server attaches the
short-lived PASETO server-side when calling the service; no token is read
or attached in browser JS. `CarePathwayForm` builds a `CarePathway`
from the inputs (comma lists split, blanks nulled, condition codes and
identifiers as editable rows). The editable fields are: `name`
(required), `care_setting` (unit-variant `<select>`; a seeded `Custom`
collapses to "—"), `pathway_code`, `provider_id`, `provider_name`, the
comma-separated list fields `alternate_names` / `interventions` /
`keywords` / `same_as` / `in_language` (BCP-47 tags), and the repeatable
`condition_codes` / `identifiers` rows (empty rows dropped on submit; a
seeded `Custom`-scheme identifier is dropped because the scheme
`<select>` offers only unit variants). The detail page renders the same
fields (incl. `in_language` as "Languages").

## 9. API consumption

| Route / action | Endpoint |
|---|---|
| `/` registry grid | `GET /api/care-pathways`, or `GET /api/care-pathways/search?q=` with search terms (then the `Link: rel="next"` URL) |
| `/new` | `POST /api/care-pathways` |
| `/[pid]` load | `GET /api/care-pathways/{pid}` |
| `/[pid]` instances | `GET /api/care-pathways/{pid}/instances` (→ `PathwayInstance[]`) |
| `/[pid]` delete | `DELETE /api/care-pathways/{pid}` |
| `/[pid]` duplicates | `POST /api/care-pathways/check-duplicates` |
| `/[pid]` merge | `POST /api/care-pathways/merge` (`{main_pid, duplicate_pid, reason?}`) |
| `/[pid]` audit | `GET /api/care-pathways/{pid}/audit` (→ `AuditEntry[]`) |
| `/[pid]/edit` | `PUT /api/care-pathways/{pid}` |
| `/insights` (5 lenses) | `GET /api/care-pathways/insights/{directory,coverage,variants,providers,languages}` |
| `/board` instance move | `POST /api/instances/{pid}/status` (`{to}`) |
| `/board` measures (item 18, TI-5) | `GET /api/instances/instruments`, `POST /api/instances/{pid}/measures` |
| `/screening` (item 18, TI-5) | `GET /api/care-pathways/{pid}/screening`, `GET /api/care-pathways/{pid}/screening/run-chart` |
| `/gantt` | `GET /api/care-pathways/{pid}/instances` |
| `/time` cohort + journey (item 14, TBA-8) | `GET /api/care-pathways/{pid}/time-analysis?standard=`, `.../constraints`, `GET /api/instances/time-standards`, `GET /api/instances/flow?window_days=&pathway=`, `GET /api/instances/{pid}/timeline`, `.../time-analysis` |
| `/time` T-14 extensions (item 15, T-14l) | `GET /api/care-pathways/{pid}/process-map`, `.../variants`, `GET /api/instances/stalled?idle_days=`; `?contains=&excludes=&compare=` added to the cohort/journey row's `time-analysis`/`constraints` calls; `GET .../export/event-log?format=jsonl` (dotted chart, opt-in only — see item 15's own scope decision) |
| `/bulk` (item 16, CPFE-T7) | `POST /api/care-pathways/import` (multipart), `GET .../import/{id}`, `POST /api/care-pathways/export`, `GET .../export/{id}`, `GET /api/care-pathways/bulk-jobs?kind=&status=` |
| `/review-queue` (item 17, CPFE-T8) | `GET /api/care-pathways/review-queue?status=` (then the `Link: rel="next"` URL) · `POST /api/care-pathways/review-queue/{id}/decision` (`{status: confirmed\|rejected}`) |
| — (unwired, §6.1/§13) | `GET /api/care-pathways/events/recent` |
| — (repository only, not wired to a route) | `GET /api/instances/{pid}` (`InstanceDetail`), `GET /api/instances/caseload` |

### Session and CSRF

- At sign-in (`/verify`) the BFF keeps the session's CSRF token from the
  authentication service's `__Host-mxi_csrf` `Set-Cookie`, in a cookie of
  the same name on this origin, readable by the browser.
- Every token exchange, including the one sign-out makes, sends it as
  `X-CSRF-Token`; without it the authentication service answers `403`.
  Sign-out clears it with the session cookie, and MUST do so even when
  the authentication service cannot be reached: it logs that the session
  was not revoked (the error's name only, never a credential), redirects
  as usual, and leaves that session to its own expiry.
- The proxy forwards a `POST`, `PUT`, `PATCH` or `DELETE` only when the
  request's `X-CSRF-Token` equals the cookie and any `Origin`/`Referer`
  is this app's own; otherwise it answers `403`. So a signed-out visitor
  cannot make a mutating request.
- A session signed in before this was kept has no token: sign in again.

## 10. Persistence

None client-side beyond in-memory route state.

## 11. Testing strategy

`pnpm run check` (svelte-check strict, 0/0). **vitest** unit tests
(`tests/unit/`, 48 tests across 5 files) cover: `client.test.ts` (11 —
the `ApiClient` verb/body/headers/error-classification/empty-body;
no bearer-token tests remain, since the browser holds no token under the
BFF model, §6.9); `care-pathways.test.ts` (25 — every
`CarePathwayRepository` method's path + verb, incl. a regression pinning
`check-duplicates`, `search()` and `recentEvents()` (still pinned though
unwired to any route, §6.1), `merge()` pinning `POST /merge` with the
`{main_pid, duplicate_pid, reason?}` body plus its `404`/`422`
`ApiError` propagation, `audit()`, and the insights/instances/caseload
methods); `i18n.test.ts` (6 — the 13-locale catalog: exact locale list,
full key coverage every locale, RTL flags, English fallback); `layout.test.ts`
(1); and `care-pathway-form.test.ts` (5, via `@testing-library/svelte`
mounted client-side by the `svelteTesting()` vite plugin: the
required-name guard blocks `onsubmit` on a blank/whitespace name and
shows the banner; `build()` trims scalars + nulls blanks, splits the
comma list fields incl. `in_language`, drops empty condition-code /
identifier rows, and collapses a `Custom` care-setting / identifier-scheme
seed). **Playwright** smoke tests (`tests/e2e/smoke.spec.ts`, 6 tests,
API stubbed via `page.route`) cover: the registry grid renders a seeded
pathway; the detail page renders the pathway plus its instances; the
insights page renders all five lens tables; the board renders instances
as Kanban cards; the gantt renders the instance timeline; the sequence
route renders the intervention-sequence gantt. The v0.2/v0.3-era smoke
tests for `/new`, `/[pid]/edit`, list search, detail merge, and
detail/list audit/recent-activity were replaced by this suite in the
2026-08-01 SVAR rebuild rather than kept alongside it — merge and audit
trail are exercised only at the vitest/repository level today (§13).
They run against the production build (`vite preview`) to avoid the
`vite dev` cold-start module race. Run: `pnpm test` (vitest) and
`pnpm test:e2e` (Playwright).

## 12. Compliance

Care pathways are clinical artefacts; defer to the service's controls
for any access/audit requirements.

## 13. Tasks (live work queue)

- [x] vitest unit tests for `ApiClient` + `CarePathwayRepository`
  (incl. merge 404/422 `ApiError` propagation) + `CarePathwayForm`
  (required-name guard + `build()` normalization, incl. `in_language`) +
  the i18n catalog (`tests/unit/`, 48 tests across 5 files — see §11).
- [x] Playwright smoke, rewritten 2026-08-01 for the SVAR surface
  (`tests/e2e/smoke.spec.ts`, 6 tests — registry / detail+instances /
  insights / board / gantt / sequence, API stubbed, runs against
  `vite preview`). Superseded the earlier 8-test suite covering the four
  CRUD routes plus search/merge/audit/recent-activity; see §11 for what
  is no longer exercised at the e2e level.
- [x] Merge-duplicate action on the detail page — each duplicate row
  offers "Merge into this record" (two-step inline confirm) calling
  `POST /api/care-pathways/merge`; adopts the returned survivor and
  re-checks. `repository.merge()` added; vitest covers it (no e2e
  coverage since the 2026-08-01 Playwright rewrite, §11).
- [x] Audit-trail view on the detail page — a "Show audit trail" toggle
  lazy-loads `GET /api/care-pathways/{pid}/audit` and renders the rows
  newest-first (action, actor or "—", timestamp) with loading/empty/error
  states. `repository.audit()` + `AuditEntry` type added; vitest covers
  it (no e2e coverage since the 2026-08-01 Playwright rewrite, §11).
- [x] SVAR component suite (2026-07-19 – 2026-08-01): DataGrid +
  FilterBar registry (`/`), Kanban instance board (`/board`), Gantt
  instance timeline (`/gantt`) and intervention-sequence Gantt
  (`/sequence`), the five `/insights` lenses, and the `/[pid]` instances
  section — see §6.1/§6.11–13. This retired the §7 "dependency-light
  (no data grid / design system)" claim; fixed 2026-08-04.
- [ ] **Follow-up (flagged 2026-08-04, not yet triaged):** decide
  whether the "Show recent activity" toggle (v0.3, dropped in the
  2026-08-01 SVAR rebuild) should be restored, or whether
  `CarePathwayRepository.recentEvents()` and its unit tests should be
  retired as intentionally superseded. (The other half, full-text search,
  is back: the site-wide search asks the service, §6.1, 2026-12-24.)
  Either way,
  restore Playwright coverage for merge and audit trail, which currently
  have no e2e assertions (§11).
- [ ] `Custom(label)` editing for code systems / settings / schemes.
- [x] ~~Bearer token wiring — reactive token store `$lib/auth.svelte`
  (`localStorage["mxi_access_token"]`) + `ApiClient` bearer attach +
  layout paste/clear affordance~~ — **superseded** (see auth-migration task below).
- [x] ~~Cross-origin SSO token handoff — `captureTokenFromHash` +
  `captureFromLocation()` fragment capture + `signInUrl()` redirect~~ —
  **superseded** (see auth-migration task below).
- [x] Auth — adopt BFF + httpOnly cookie + CSRF; remove
  `mxi_access_token`/`localStorage` bearer + fragment handoff (per
  [`../../../agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md)).
  **Done:** `src/lib/server/` (session cookie + magic-link +
  session→PASETO exchange), `/signin` + `/verify` routes, and the
  same-origin `/api/proxy` BFF route that injects the PASETO bearer
  server-side; the browser holds no token.

- [ ] **CPFE-T1 (M) Page-visit auth guard (`requireSignedIn`).** No
  route redirects an unauthenticated visitor — every record-bearing
  route (`/`, `/new`, `/[pid]`, `/[pid]/edit`, `/board`, `/gantt`,
  `/sequence`, `/insights`, `/time`) loads and calls the BFF proxy
  regardless of session state; only the layout chrome reflects
  `locals.sessionId`. *(Verified: `grep -rn requireSignedIn src/`
  returns no hits — matches the repo `tasks.md` WEB-1 finding that only
  5 of 16 front-ends carry this guard.)* Add a shared `requireSignedIn`
  helper (or per-route load guard) redirecting to `/signin` when
  `locals.sessionId` is null. **Acceptance:** a test hits a protected
  route with no session cookie and asserts a redirect to `/signin`; the
  signed-out layout affordance is unchanged.

- [ ] **CPFE-T2 (M) Masked view + GDPR export UI.** The service exposes
  `GET /{pid}/masked` and `GET /{pid}/export`, but nothing in this
  front-end calls either. *(Verified: `grep -rn "masked\|/export"
  src/lib/api/care-pathways.ts src/routes/` returns no hits.)* Add
  `CarePathwayRepository.masked(pid)`/`.export(pid)` plus a detail-page
  affordance (e.g. a "View masked" toggle alongside the existing
  audit-trail toggle, and a "Download GDPR export" action).
  **Acceptance:** vitest pins for the two new repository methods; a
  Playwright smoke test (API stubbed) exercises the toggle and export
  action.

- [x] **CPFE-T3 (S) Wire the segment/clock recording UI.** This crate's
  own `AGENTS.md` already documents `POST /api/instances/{pid}/segments`
  and `POST /api/instances/{pid}/clock` as "client methods; not yet
  wired to a route" — the repository has the calls, no page uses them.
  *(Verified: `grep -rn "segments\|clock" src/routes/` shows only
  `/time/+page.svelte` *reading* `timeline.clock`/gap data, never a
  `postSegment`/`postClock` call site.)* Add the recording affordance to
  `/[pid]` or `/board` (start/close a segment, set the clock), reusing
  the existing TBA repository methods. **Acceptance:** vitest pins for
  the new call sites; a Playwright smoke test covers the happy path
  (API stubbed).
  **Resolved.** Added a "Record a segment" panel to `/board` below the
  Kanban (independent of which card, if any, is selected there): an
  instance picker, start/stop clock buttons, and a segment form (label,
  stage, category, waste, started/ended-at, actor, location, note)
  calling the existing `TbaRepository.recordSegment`/`.setClock`. The
  waste/category pairing is guarded client-side (waste disabled and
  forced `null` on `value_adding`; required on
  `unnecessary_non_value_adding`), mirroring the service's
  `tba.rs::validate_segment_fields` rule so a bad combination is caught
  before the round trip rather than only via a `422`. Literal English
  labels (not `t()`), matching `/time`'s existing precedent for this
  data-heavy TBA area. **Acceptance met:** `tests/unit/board.test.ts`
  (4 new vitest tests: blocked submit with no instance, blocked submit
  with a required-but-missing waste, a successful segment POST with the
  right payload shape, and the start-clock button/disabled-state
  contract) plus a new Playwright case in `tests/e2e/smoke.spec.ts`
  ("board: records a segment and starts the clock") stubbing both new
  endpoints end-to-end. Both were confirmed to fail against the
  pre-fix page (reverted via `git stash`) before the fix landed.

- [ ] **CPFE-T4 (S) Real-time duplicate warning on the create form.**
  Open question in §16 since v0.1, still unaddressed. *(Verified:
  `src/routes/new/+page.svelte` calls only `repository.create()`; no
  debounced `checkDuplicates()` call exists on the form.)* Add a
  debounced `checkDuplicates()` call as the operator fills in
  name/condition codes, surfacing candidate matches inline before
  submit. **Acceptance:** a vitest test on the debounce/candidate logic;
  a Playwright smoke test (API stubbed) shows the warning for a stubbed
  duplicate response.

- [x] **CPFE-T5: `/verify` crashed with a raw 500 when the authentication service was unreachable.** *(resolved 2026-09-06.)* `src/routes/verify/+page.server.ts` called `await verifyMagicLink(fetch, token)` with no `try`/`catch`. A network-level failure (the authentication service unreachable, timed out, connection reset) makes `fetch` throw rather than resolve — uncaught, that propagated out of `load` and SvelteKit rendered its generic 500 error page instead of this route's own friendly UI. The same bug class was found and fixed first in `place-front-end-with-svelte` (T-26) and `thing-front-end-with-svelte` (T-23); ported here.
  - **Resolved.** A `try`/`catch` around the call, a new `"serviceUnavailable"` error variant, and its message in `+page.svelte`.
  - **Acceptance:** `tests/unit/verify.test.ts` (new) unit-tests the `load` function directly — pinning `missingToken`, the new `serviceUnavailable` (fetch rejects), and `invalidToken` (non-ok response) branches — verified to fail with the `try`/`catch` reverted and pass with it restored. Three-part change: spec (here) + code + test.

- [x] **CPFE-T9 (TI-5): measure instrument picker (`/board`) and screening
  reach + T-15d run-chart view (`/screening`), landed 2026-12-03.** See
  §6 item 18 and service spec `13-tasks.md` T-15b/c/d.
  - `src/lib/api/tba.ts`: `Instrument`, `InstrumentCatalogue`,
    `MeasurePayload`, `MeasureView`, `ScreeningReachResponse`,
    `ScreeningRunChartResponse` + `TbaRepository.{instruments,
    recordMeasure, screeningReach, screeningRunChart}`.
  - `src/lib/screening.ts`: pure `validateMeasureDraft`,
    `designLabelText`, and `runChartGeometry`.
  - `src/routes/board/+page.svelte`: "Record a measure" panel with
    instrument `<select>`, metadata banner, client-side range check,
    server `screen_positive` & `422` display.
  - `src/lib/components/ScreeningRunChart.svelte` +
    `src/routes/screening/{+page.ts,+page.svelte}` + `nav.screening` and
    `screening.*` i18n keys across all 8 locales.
  - Tests: `tests/unit/{tba,screening,board}.test.ts` and
    `tests/e2e/{smoke,screening}.spec.ts`.

- [x] **CPFE-T8: duplicate review-queue UI (`/review-queue`), mirroring
  service spec `13-tasks.md` T-10, landed 2026-09-13.** See §6 item 17
  for the full description and its own scope decision (no merge
  trigger).
  - `src/lib/api/types.ts`: `ReviewQueueStatus`, `ReviewQueueItem`,
    `ReviewQueueListResponse`.
  - `src/lib/api/care-pathways.ts`: `listReviewQueue` (status/limit
    query params, server-side filtered) and `decideReview` (JSON POST
    to the item-scoped decision path).
  - `src/routes/review-queue/{+page.ts,+page.svelte}` (new) + a
    `nav.reviewQueue` layout link. Each side of a pending pair is a
    real link to its own `/[pid]` detail page; a decision's per-row
    submitting state and any `422` (first-writer-wins conflict) or
    `404` (swept) error stay scoped to that one row, never a
    page-level banner.
  - Tests: `tests/unit/review-queue.test.ts` (3, new — list query
    params, decision POST body/path, 422 conflict surfaces as an
    `ApiError`) + `tests/e2e/review-queue.spec.ts` (2, new — a pending
    pair links to both pathways, and confirming one records the
    reviewer and drops it out of the default "Pending" filter).
  - i18n: 21 new keys (`nav.reviewQueue` + 20 `reviewQueue.*`) across
    all 13 locales; reuses three existing `bulk.jobs.*` keys
    (`all`/`refresh`/`loading`) rather than duplicating them.
- [x] **CPFE-T7: native bulk import/export UI (`/bulk`), mirroring
  service spec `13-tasks.md` T-10, landed 2026-09-12.** See §6 item 16
  for the full description, endpoints, and scope decisions.
  - `src/lib/bulk.ts` (new, no DOM/fetch — pure, ported from person's
    own file of the same name and adapted): `BULK_FORMATS`/
    `BULK_IMPORT_FORMATS` (`jsonl`/`csv`/`tsv`, symmetric — unlike
    person's Parquet-is-export-only split), `MASKING_PROFILES`,
    `BULK_JOB_STATUSES`/`TERMINAL_BULK_JOB_STATUSES`/`isTerminalStatus`,
    `dryRunFormValue`, `progressPercent`, `POLL_INTERVAL_MS`.
  - `src/lib/api/client.ts`: `isFormDataBody` + multipart handling in
    `ApiClient`'s request pipeline (a `FormData` body bypasses JSON
    serialization and the client strips any `content-type` it set so
    `fetch` can supply the multipart boundary itself); a new
    `ApiError.isNotFound` getter (`status === 404`), for parity with the
    existing `isUnauthorized`/`isBadRequest`.
  - `src/lib/api/types.ts`: `BulkJobView`, `BulkJobAccepted`,
    `BulkExportRequest`.
  - `src/lib/api/care-pathways.ts`: `importPathways` (multipart POST),
    `exportPathways` (JSON POST), `getImportJob`/`getExportJob`,
    `listBulkJobs` — the last passes `kind`/`status` as query params
    (this service supports server-side filtering; person's own
    equivalent does not, so its front-end filters client-side instead).
  - `src/routes/bulk/{+page.ts,+page.svelte}` (new) + a `nav.bulk` link
    in `+layout.svelte`. No page-visit auth guard (`+page.server.ts`) —
    this crate carries none of person's PRO-H10 guard pattern on any
    route yet (CPFE-T1 tracks adding it generally), so this page follows
    the existing local convention rather than introducing a new one
    unilaterally.
  - Tests: `tests/unit/bulk.test.ts` (14, ported/adapted from person's)
    + `tests/e2e/bulk.spec.ts` (3, new — submit-import/dry-run-guard,
    submit-export/opaque-reference-not-a-link, and the server-side
    kind-filter contract). i18n: 66 new keys (`nav.bulk` + 65 `bulk.*`)
    across all 13 locales — `JSONL`/`CSV`/`TSV` kept untranslated
    (technical abbreviations, matching this file's own precedent for
    `Sunburst`/`Sankey`).
- [x] **CPFE-T6: T-14l — front-end analytics views (spec `13-tasks.md`
  T-14l), landed 2026-09-11.** `/time` gains the process map, the
  variants sunburst/Sankey, the dotted chart, the attrition flowchart,
  the `contains=`/`excludes=`/`compare=` filter and its compare view,
  and the stalled-journeys list — see §6 items 14 (backfilled) and 15
  for the full description and this task's own scope decisions
  (dotted-chart opt-in loading; new `time.*` i18n keys as a deliberate
  departure from CPFE-T3's literal-English precedent).
  - New pure module, `src/lib/analytics-transforms.ts` (no DOM, no
    fetch): `layoutProcessMap` (BFS-ranked layered layout off the
    `start` pseudo-node; self-loops and back-edges flagged for a
    curved render rather than re-lowering a rank), `sunburstFromVariants`
    / `sunburstArcs` and `sankeyFromVariants` (both terminating every
    path at a synthetic `Stopped` node), `layoutAttrition` (a
    `parent`-indexed tree layout), `dottedChartPoints` (first-occurrence
    case rows, `stage:`-prefixed activities coloured, others neutral),
    `withheldLabel`.
  - New components: `ProcessMapView`, `VariantsSunburst`,
    `VariantsSankey`, `AttritionFlowchart`, `CompareView`,
    `StalledList`, `DottedChart.svelte` (all `src/lib/components/`).
  - `src/lib/api/tba.ts`: `ProcessMapResponse`/`VariantsReport`/
    `Stalled`/`EventLogRow`/`AttritionStep`/`Split`/`SplitFindings`
    types; `processMap()`/`variants()`/`stalled()`/`eventLog()` methods;
    `cohort()`/`constraints()` extended with `SplitOptions`
    (`contains`/`excludes`/`compare`). `src/lib/api/client.ts` gained
    `ApiClient.getText()` (a raw, unparsed-body `GET`, for the JSONL
    export `eventLog()` needs — every other method assumes a JSON
    body).
  - **Acceptance:** vitest units for the sunburst/Sankey transforms
    (aggregation across shared prefixes, the angular-partition
    invariant, position-qualified nodes) and the DFG layout (BFS
    ranking, self-loop/back-edge flagging, an unreachable node placed
    rather than dropped) — `tests/unit/analytics-transforms.test.ts`
    (16 tests) — plus path-mapping/split-parameter/JSONL-parsing tests
    in `tests/unit/tba.test.ts` (3 new). Playwright smoke
    (`tests/e2e/time.spec.ts`, API stubbed, 5 new tests): the process
    map renders with a suppressed node's count visibly reading
    "withheld: fewer than the minimum cell count" (never blank); the
    sunburst/Sankey/duration-lines render from a variants stub; the
    dotted chart is provably **not** requested until the "Load dotted
    chart" button is clicked (`route.fallback()`, not `route.continue()`
    — a real bug this task's own test run found and fixed, since
    `continue()` on a route registered after the stub's own handler
    bypasses that handler and hits the real network); the attrition
    flowchart renders every CONSORT step label; the stalled list shows
    the idle-days count and last-activity source. All 15 e2e tests
    (10 pre-existing — 3 in `time.spec.ts`, 7 in `smoke.spec.ts` — plus
    this task's 5 new in `time.spec.ts`) pass together, confirming no
    regression from the new mount-time fetches (`stubTime`'s route
    table extended with `process-map`/`variants`/`stalled`/`event-log`
    entries).

## 14. Implementation status

Done: all thirteen routes (`/`, `/new`, `/[pid]`, `/[pid]/edit`,
`/insights`, `/board`, `/gantt`, `/sequence`, `/time`, `/screening`,
`/bulk`, `/review-queue`, `/signin`+`/verify`); lean client; repository (CRUD +
`checkDuplicates` + `merge` + `audit` + the five `insights*` lenses +
`listInstances`/`getInstance`/`setInstanceStatus`/`caseload` +
time-based-analysis/T-14 analytics reads + the native bulk
import/export methods (`importPathways`/`exportPathways`/
`getImportJob`/`getExportJob`/`listBulkJobs`, CPFE-T7) + the duplicate
review-queue methods (`listReviewQueue`/`decideReview`, CPFE-T8), plus
`search()` and the unwired `recentEvents()` — §6.1/§13); SVAR **DataGrid
+ FilterBar** registry, **Kanban** instance board, **Gantt** instance
timeline + intervention-sequence Gantt, and the `/insights` lenses;
detail-page instances section, merge-duplicate action, and audit-trail
toggle; the `/time` cohort/journey view plus its T-14 analytics
extensions (process map, variants sunburst/Sankey, dotted chart,
attrition flowchart, rule-split compare view, stalled-journeys list);
the `/bulk` native import/export job submit-and-monitor UI (CPFE-T7);
the `/review-queue` duplicate-pair list + confirm/reject UI (CPFE-T8);
BFF auth (`src/lib/server/` session cookie + magic-link +
session→PASETO exchange, `/signin` + `/verify` routes, `/api/proxy`
bearer injection — the browser holds no token); form (incl. condition
codes + identifiers editors); SPA config. `pnpm run check` clean;
production build succeeds.

## 15. Roadmap

v0.1: CRUD + duplicate-check UI. v0.2: tests + search box. v0.3:
audit-trail view + recent-activity view + auth token + cross-origin SSO
sign-in handoff (shipped, since superseded by the BFF + cookie-session
model — §13). v0.4 (2026-07-19 – 2026-08-01): rebuilt onto the SVAR
component suite — DataGrid + FilterBar registry, Kanban instance board,
Gantt instance timeline + intervention-sequence Gantt, the five
insights lenses, and Lily theme/locale pickers — retiring the v0.1–v0.3
dependency-light posture (§7). The v0.2 search box and v0.3
recent-activity view were not carried into the v0.4 registry page and
their Playwright coverage (along with merge/audit's) was dropped in the
same rebuild; neither has been re-triaged (§13).

## 16. Open questions

- Real-time duplicate warning on the create form?
- Inline validation of ICD/SNOMED code formats?

## 17. References

- Sibling service spec; SvelteKit + Svelte 5 runes docs.

## 18. Change control

Update this spec with any behavioural change; bump `CHANGELOG.md`.
