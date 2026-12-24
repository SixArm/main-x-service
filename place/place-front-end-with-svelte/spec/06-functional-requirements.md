## 6. Functional Requirements

| ID | Requirement |
| --- | --- |
| FR-1 | List page MUST issue `GET /api/places/search?q=…` on mount and on search submission. An answer to a search since replaced MUST be discarded, and each record listed once. Turning `mask_sensitive` on or off MUST repeat the search in the box. |
| FR-2 | List page MUST expose toggles for `fuzzy` and `phonetic`. |
| FR-3 | Create page MUST capture HTTP 409 from `POST /api/places` and render the match candidates from the problem's `errors`. |
| FR-4 | Create page MUST surface inline field-level validation (name required, latitude −90…90, longitude −180…180, GLN 13 digits). |
| FR-5 | Detail page MUST render address, geo coordinates, identifiers, opening hours, amenities when present. |
| FR-6 | Edit page MUST PUT the full Place record. |
| FR-7 | Soft-delete MUST be confirmed via `confirm()` before issuing DELETE. |
| FR-8 | Match page MUST POST to `/api/places/match` and render quality + score breakdown. The service takes no threshold and answers every candidate it scored, so the page MUST apply the threshold itself, without a new request, and MUST NOT send one. |
| FR-9 | Merge page MUST issue a per-ID GET to render preview before POST `/api/places/merge`. |
| FR-10 | All pages MUST render the layout shell even when the API is unreachable; API errors render as inline banners. |
| FR-11 | The layout shell MUST present global navigation as a full-width **top bar** (header) with a **hamburger** toggle on narrow viewports — NOT a left sidebar — and the main content area MUST be full-width. |
| FR-12 | Review page MUST page the stored queue: `?limit=` sets the page size, and a **Load more** control follows `Link: rel="next"` while the service sends one, holding each item once. That link carries the filter it was made for, so **Load more** MUST go as soon as the list reloads, and an answer to a filter since replaced MUST be discarded. |

