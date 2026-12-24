## 9. API Consumption

The front-end binds 1:1 to the Event Service REST surface (see [`event-service-with-axum/agents/restful.md`](../../event-service-with-axum/agents/restful.md)). URLs are version-free (`/api/events`, not `/api/v1/events` — Event is the family's [API-versioning reference](../../../agents/share/api-versioning.md)); the BFF proxy (`src/routes/api/proxy/[...path]/+server.ts`) sends `Accepts-version: 1.0` on every forwarded request instead.

| Endpoint | Used by |
| --- | --- |
| `GET /api/health` | Dashboard |
| `GET /api/events/search` | `/events` list |
| `GET /api/events/{id}` | `/events/[id]`, `/events/[id]/edit`, merge preview |
| `POST /api/events` | `/events/new` |
| `PUT /api/events/{id}` | `/events/[id]/edit` |
| `DELETE /api/events/{id}` | Detail page (soft-delete button) |
| `POST /api/events/match` | `/events/match` |
| `POST /api/events/check-duplicates` | not used: `POST /api/events` runs the same check and its `409` carries the candidates (T-17) |
| `POST /api/events/merge` | `/events/merge` |
| `POST /api/events/deduplicate` | (available — not yet routed; deferred to roadmap) |
| `GET /api/events/{id}/audit` | `/events/[id]/audit` |
| `GET /api/audit/recent` | Dashboard |
| `GET /api/events/{id}/masked` | (available — not yet routed) |
| `GET /api/events/{id}/export` | (available — not yet routed) |

Response and problem handling is centralised in `ApiClient`: a success is the bare body, and an RFC 9457 problem becomes an `ApiError`. Per-endpoint methods on `EventRepository` return the parsed body.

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
