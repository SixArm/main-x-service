## 7. Non-Functional Requirements

- **Bundle size**: keep the JS payload of the list page under 250 kB gzipped.
- **Time to first interaction**: under 1 s on a warm dev server.
- **Accessibility**: WAI-ARIA conformance for forms, focus management on navigation.
- **TypeScript**: strict + `noUncheckedIndexedAccess`.
- **No SSR data fetch in MVP**: pages mount and `fetch()` from the browser; SSR fetch is a v0.2 follow-up (§13 T-13).
- **Errors**: every `ApiError` rendered with its `code` and `message` (the problem's `detail`, else its `title`); 422 `details` (the problem's `errors`) rendered field-by-field where possible.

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
