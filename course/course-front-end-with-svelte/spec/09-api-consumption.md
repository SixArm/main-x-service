## 9. API Consumption

The front-end binds 1:1 to the Course Service REST surface (see [`course-service-with-axum/agents/restful.md`](../../course-service-with-axum/agents/restful.md)):

| Endpoint | Used by |
| --- | --- |
| `GET /api/health` | Dashboard |
| `GET /api/courses/search` | `/courses` list |
| `GET /api/courses/{id}` | `/courses/[id]`, `/courses/[id]/edit`, merge preview |
| `POST /api/courses` | `/courses/new` |
| `PUT /api/courses/{id}` | `/courses/[id]/edit` |
| `DELETE /api/courses/{id}` | Detail page (soft-delete button) |
| `POST /api/courses/match` | `/courses/match` |
| `POST /api/courses/check-duplicates` | (available — not yet routed) |
| `POST /api/courses/merge` | `/courses/merge` |
| `POST /api/courses/deduplicate` | (available — not yet routed; deferred to roadmap) |
| `GET /api/courses/{id}/audit` | `/courses/[id]/audit` |
| `GET /api/audit/recent` | Dashboard |
| `GET /api/courses/{id}/masked` | (available — not yet routed) |
| `GET /api/courses/{id}/export` | (available — not yet routed) |

Response handling is centralised in `ApiClient`: a success is the bare JSON body, and an RFC 9457 problem becomes an `ApiError` (`detail` → message, `code`, `errors` → `details`). Per-endpoint methods on `CourseRepository` return the body.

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
