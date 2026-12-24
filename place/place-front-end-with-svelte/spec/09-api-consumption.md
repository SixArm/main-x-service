## 9. API Consumption

The front-end binds 1:1 to the Place Service REST surface (see [`place-service-with-axum/agents/restful.md`](../../place-service-with-axum/agents/restful.md)). Since T-22 (BFF auth), the browser calls these paths through the same-origin `/api/proxy/[...path]` reverse proxy rather than the Place Service directly — the SvelteKit server exchanges the session for a short-lived PASETO and forwards with `Authorization: Bearer <paseto>` (see `AGENTS.md` "Authentication — the BFF pattern"). The table below still names the upstream Place Service path each route ultimately reaches.

| Endpoint | Used by |
| --- | --- |
| `GET /api/health` | Dashboard |
| `GET /api/places/search` | `/places` list |
| `GET /api/places/{id}` | `/places/[id]`, `/places/[id]/edit`, merge preview |
| `POST /api/places` | `/places/new` |
| `PUT /api/places/{id}` | `/places/[id]/edit` |
| `DELETE /api/places/{id}` | Detail page (soft-delete button) |
| `POST /api/places/match` | `/places/match` |
| `POST /api/places/check-duplicates` | not used: `POST /api/places` runs the same check and its `409` carries the candidates (T-17) |
| `POST /api/places/merge` | `/places/merge` |
| `POST /api/places/deduplicate` | `/review` (scan button; destructive-classed, never a page-load side effect) |
| `GET /api/places/review-queue` | `/review` (loads the stored queue on mount; **Load more** follows `Link: rel="next"`) |
| `POST /api/places/review-queue/{id}/decision` | `/review` (drag-to-decide) |
| `GET /api/places/{id}/audit` | `/places/[id]/audit` |
| `GET /api/audit/recent` | Dashboard |
| `GET /api/places/{id}/masked` | (available — not yet routed; T-19) |
| `GET /api/places/{id}/export` | (available — not yet routed; T-20) |

Response handling is centralised in `ApiClient`: a success is the bare body, and an RFC 9457 problem becomes an `ApiError`; per-endpoint methods on `PlaceRepository` return the body.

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
