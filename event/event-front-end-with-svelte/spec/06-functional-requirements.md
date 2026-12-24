## 6. Functional Requirements

| ID | Requirement |
| --- | --- |
| FR-1 | List page MUST issue `GET /api/events/search?q=…` on mount and on search submission. While the response names a next page (`Link: rel="next"`, relayed by the proxy), it MUST offer "Load more" and show the count as `N+`. It MUST discard an answer to a search since replaced, and MUST list each record once. Changing the toggle or a filter MUST NOT replace a typed search with the one in the URL. |
| FR-2 | List page MUST expose a `fuzzy` toggle wired into the search query. (Phonetic search is **not** a service search parameter — Soundex is internal to the matcher only — so no phonetic toggle is implemented; deferred as §13 T-22.) |
| FR-3 | Create page MUST capture HTTP 409 from `POST /api/events` and render the match candidates from `error.details`. |
| FR-4 | Create page MUST surface inline field-level validation (name + start date required, end date >= start date, door time <= start date). |
| FR-5 | Detail page MUST render locations, organizers, performers, identifiers, offers when present. |
| FR-6 | Edit page MUST PUT the full Event record. |
| FR-7 | Soft-delete MUST be confirmed via `confirm()` before issuing DELETE. |
| FR-8 | Match page MUST POST to `/api/events/match`, take the candidates from the service's `{ matches, total }`, and render each one's quality + `score_breakdown`. It MUST require the name and the start, as the service does. |
| FR-9 | Merge page MUST issue a per-ID GET to render preview before POST `/api/events/merge`. |
| FR-10 | All pages MUST render the layout shell even when the API is unreachable; API errors render as inline banners. |
| FR-11 | The layout shell MUST present global navigation as a full-width **top bar** (header) with a **hamburger** toggle on narrow viewports — NOT a left sidebar — and the main content area MUST be full-width. |
| FR-12 | `/calendar` loads one page of events and MUST show a notice when the service names a next page (`Link: rel="next"`). It MUST NOT infer this from `total`, which counts only the rows sent. |

