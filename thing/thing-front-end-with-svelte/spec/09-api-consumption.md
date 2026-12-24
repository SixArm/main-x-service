## 9. API Consumption

The front-end binds 1:1 to the Thing Service REST surface (see [`thing-service-with-axum/agents/restful.md`](../../thing-service-with-axum/agents/restful.md)). Calls do not go straight to the service: the browser calls the same-origin BFF proxy (`/api/proxy/...`, `src/routes/api/proxy/[...path]/+server.ts`), which exchanges the session for a short-lived PASETO and forwards to `THING_API_URL` (§8 Architecture). `ThingRepository`/`ApiClient` are unaware of this — their configured base URL is just `/api/proxy`.

| Endpoint | Used by |
| --- | --- |
| `GET /api/health` | Dashboard |
| `GET /api/things/search` | `/things` list |
| `GET /api/things/{id}` | `/things/[id]`, `/things/[id]/edit`, merge preview |
| `POST /api/things` | `/things/new` |
| `PUT /api/things/{id}` | `/things/[id]/edit` |
| `DELETE /api/things/{id}` | Detail page (soft-delete button) |
| `POST /api/things/match` | `/things/match` |
| `POST /api/things/check-duplicates` | not used: `POST /api/things` runs the same check and its `409` carries the candidates (T-17) |
| `POST /api/things/merge` | `/things/merge` |
| `POST /api/things/deduplicate` | `/review` (Run scan button; destructive-classed, never a page-load side effect) |
| `GET /api/things/review-queue` | `/review` (loads the stored queue on mount — a safe read; **Load more** follows `Link: rel="next"`) |
| `POST /api/things/review-queue/{id}/decision` | `/review` (drag a card into Confirmed / Rejected) |
| `GET /api/things/{id}/audit` | `/things/[id]/audit` |
| `GET /api/audit/recent` | Dashboard |
| `GET /api/things/{id}/masked` | (available — not yet routed) |
| `GET /api/things/{id}/export` | (available — not yet routed) |

Auth (not against the Thing Service): `POST /api/auth/magic-link`, `GET /api/auth/magic-link/{token}`, `POST /api/auth/token`, `POST /api/auth/signout` against `AUTH_API_URL` — see `src/lib/server/auth.ts` and §8.

Response handling is centralised in `ApiClient`: a success is the bare JSON body, and a failure is an RFC 9457 problem thrown as `ApiError`; per-endpoint methods on `ThingRepository` return the parsed body.

## Session and CSRF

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
