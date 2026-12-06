# Agent guide — person-front-end-with-svelte

Sibling to [`person-service-with-axum/`](../person-service-with-axum/). The Rust crate is the system of record; this is a thin presentation layer that calls its REST API.

## Specification Driven Development

**The `spec/` directory is the source of truth.** 
- Before doing anything read all files inside the `spec/` directory using your file-reading tools.
- Treat all files inside `spec/` as strict requirements. Where any file disagrees with the spec, the spec wins: fix the file, or change the spec on purpose and bring the other files into line in the same commit. 
- Do not improvise structure, style, or citation practice.

## Three-part change rule

A behavioural change here is one PR with three parts:

1. **Spec edit** — `spec.md` §13 (Tasks) or the relevant numbered section.
2. **Code edit** — `src/`.
3. **Test edit** — `tests/unit/` (vitest) and/or `tests/e2e/` (playwright).

## Drift policy

Per repo decision (2026-06-02), each `*-front-end-with-svelte` project keeps its own copy of API types, client, and form primitives. Drift between front-ends is accepted — do not factor shared code into a shared package without explicit user approval.

## Tech-stack ground rules

- **Svelte 5 runes only.** No legacy `$:` reactive statements, no `export let`. Use `$state`, `$derived`, `$effect`, `$props`, `$bindable`.
- **SvelteKit 2.** Pages are SPAs by default (no SSR data loading) — add `+page.ts` load functions when SSR fetch is needed; pass `event.fetch` to `new ApiClient`.
- **TypeScript strict + `noUncheckedIndexedAccess`.** No `any` without a comment explaining why.
- **SVAR DataGrid** for tabular data. Native HTML for simple lists.
- **Lily Headless** for accessibility primitives where Lily wins (focus trap, listbox, combobox, dialog). Native HTML elsewhere.
- **No global stores** for HTTP state. Construct a `PersonRepository` per page/component.

## What lives where

| Concern | Location |
| --- | --- |
| Wire format types | `src/lib/api/types.ts` |
| HTTP response and problem handling | `src/lib/api/client.ts` |
| Person endpoints | `src/lib/api/persons.ts` |
| Reusable form pieces | `src/lib/forms/` |
| Person-specific components | `src/lib/components/` |
| BFF server-only config/session/auth helpers (never bundled to the browser) | `src/lib/server/` |
| Routes / pages | `src/routes/` |

## Authentication — the BFF pattern

This front-end is its own Backend-For-Frontend, per
[`../../agents/share/authentication-sessions.md`](../../agents/share/authentication-sessions.md).
The browser never holds a token:

- `/signin` (`src/routes/signin/`) requests a magic link from the
  authentication service, returning to this app's own `/verify`.
- `/verify` (`src/routes/verify/`) consumes the single-use link
  server-side and sets the httpOnly `__Host-mxi_session` cookie
  (`src/lib/server/session.ts`) — no access token ever reaches the
  browser, `localStorage`, or a URL fragment.
- `src/hooks.server.ts` reads that cookie into `locals.sessionId` on
  every request.
- `src/routes/api/proxy/[...path]/+server.ts` is the reverse proxy every
  entity-API call goes through: it strips the browser's cookie,
  exchanges the session for a short-lived PASETO server-side
  (`src/lib/server/auth.ts::exchangeToken`), and forwards with
  `Authorization: Bearer …` to `PERSON_API_URL`.
- Sign-out is the root `+page.server.ts`'s `signout` action: revokes the
  session server-side, then clears the cookie.

**CSRF** (2026-08-28, closes the prior gap noted in `spec/13-tasks.md`
T-22 / `spec/16-open-questions.md` OQ-3): a double-submit cookie
protects mutating browser→BFF calls. `/verify` sets a second,
**non-httpOnly** cookie `__Host-mxi_csrf` alongside the session cookie
(`generateCsrfToken()`/`CSRF_COOKIE`/`CSRF_COOKIE_OPTIONS` in
`src/lib/server/session.ts`); `src/lib/api/client.ts`'s `ApiClient`
reads it from `document.cookie` (guarded — a no-op server-side) and
echoes it as `X-CSRF-Token` on every non-GET/HEAD request; the proxy
(`src/routes/api/proxy/[...path]/+server.ts`) rejects a mismatch with
`403 {"error":"csrf"}` before forwarding upstream, backstopped by an
Origin/Referer check (only rejects when one is present and disagrees).
Sign-out clears both cookies. See
`agents/share/authentication-sessions.md` §4 for the design this
implements.
The cookie holds the **session's** token from the authentication service,
which the token exchange also requires (spec §9); `generateCsrfToken()`
is only the fallback when none was issued.

## Page-visit guard (PRO-H10, 2026-08-29)

Every page whose sole purpose is submitting a mutation
(`/persons/new`, `/persons/[id]/edit`, `/persons/merge`,
`/persons/bulk`, `/review`) carries a `+page.server.ts` load function
calling `requireSignedIn(locals)` (`src/lib/server/session.ts`), which
redirects an unauthenticated visitor to `/signin` (303) rather than
render a form whose submit would fail. Read/list/search/view pages
(`/persons`, `/persons/[id]`, `/persons/[id]/audit`, `/persons/match`)
stay public — this mirrors the backend's own default-allow-read /
mutation-deny ABAC posture
(`agents/share/authorization-attributes.md` §5) rather than inventing
a separate front-end policy. `locals.sessionId` is presence-only (set
from the httpOnly cookie, never re-validated here) — a UX convenience
in front of the backend's real enforcement, not a substitute for it.

**Known v1 limitation, not an oversight**: no `next`-param round trip
back to the originally-requested page after signing in — the
magic-link flow only preserves `return_url`'s origin today
(`src/lib/server/auth.ts::requestMagicLink`), and carrying a return
path through it would touch the authentication-service contract, not
just this app. A visitor who signs in from a guarded page lands on
`/` and navigates back manually.

This guard is why `tests/integration/` needs a real signed-in session
— see the next section.

## Live-integration testing needs a real sign-in (T-27, PRO-P32)

`tests/integration/golden-paths.spec.ts` exercises the guard + CSRF
check above for real, so it needs a real session, not a stub. A
Playwright **`setup` project** (`tests/integration/auth.setup.ts`)
runs once before `integration` (a `dependencies: ["setup"]` project
relationship in `playwright.config.ts`, not a top-level
`globalSetup` — the latter runs for every `--project`, which would
force the deliberately service-free `smoke` project to need a live
authentication-service too):

1. `POST /api/auth/signup` against a live authentication-service.
2. Poll the container's own console log for the issued magic-link
   token (ANSI-stripped — the binary's tracing output stays coloured
   through a plain pipe). There is no other way to retrieve it: the
   HTTP response never carries it (anti-enumeration), and the token is
   hashed at rest (SEC-A9) so a database read can't recover it either.
3. `page.goto` the real `/verify?token=…` URL — same path a real
   user's inbox click takes — and save the resulting
   `__Host-mxi_session` / `__Host-mxi_csrf` cookies as a Playwright
   `storageState` that `integration` reuses for every test.

Step 2 only works against authentication-service running in
`APP_ENV=development`: `deliver_magic_link` (its own
`src/controllers/auth.rs`) logs the link **only** in that environment
(SEC-A3 — a production-mode container never discloses a live login
token to its logs). That's `examples/compose/authentication-dev.yml`
(family-reusable, not person-specific) — never `examples/compose/
full-family.yml`, which pins production mode. `bin/e2e` brings up and
health-checks both person-service and authentication-service before
invoking Playwright.

## What does NOT live here

- FHIR Person UI. Out of scope for MVP.
- Consent management UI. Out of scope for MVP (Person Service has `/consents` endpoints but no front-end yet).

GDPR-export download UI **was** out of scope — corrected 2026-09-08:
it landed on the detail page (`repo.exportGdpr` / the "Export data
(GDPR)" button in `src/routes/persons/[id]/+page.svelte`) as part of
the family-wide WEB-5 roll-out (this crate was the reference
implementation); this line was stale, not a live gap — the same stale
claim was found and fixed the same way across every sibling
front-end's own `AGENTS.md`.
