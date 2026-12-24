# Authentication Service — Specification

> **Single source of truth.** Code conforms to this spec, not the other
> way around. A behavioural change is a three-part PR: spec edit + code
> edit + test edit. Live work queue is §13; open questions are §16.
>
> Sibling front-end:
> [authentication-front-end-with-svelte](../../authentication-front-end-with-svelte/spec/index.md).

## 1. Purpose and vision

The Authentication Service is the **central, single sign-on provider**
for the Main X Index family. It authenticates human operators with
**passwordless email magic links**. The human session is a server-side
Postgres **cookie session** (an opaque `sid` in an httpOnly
`__Host-mxi_session` cookie — no token in browser JS); cross-service
calls exchange that session for a short-lived **PASETO v4.public**
(Ed25519) token that every other service verifies **offline** against a
published Ed25519 key set. There is one place to sign in, one place to
revoke, and one set of keys to trust.

> **Pivot (2026-06-17).** This supersedes the previous **RS256 JWT +
> JWKS** model, per
> [`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md)
> (principle: [`agents/share/jwt.md`](../../../agents/share/jwt.md) —
> "JWTs must not be used to keep users logged in"). RS256 signing and
> `/.well-known/jwks.json` are **decommissioned** (§9, §13 T-12, §15).
> The entity umbrella spec
> ([`../../spec/index.md`](../../spec/index.md)) carries the full
> contract; this file mirrors it.

It is also the family's **reference axa application**: the shape the
other service crates follow.

## 2. Scope

In scope: sign up, sign in, sign out — all via magic link; server-side
cookie sessions; PASETO v4.public minting (`POST /token`); Ed25519
public-key publication (`/.well-known/paseto-keys`); CSRF; session
revocation; the user record; **ABAC attribute sourcing** — the
`users.attributes` map, copied into the session at establishment and
minted into the token's `attrs` claim (shared
[`agents/share/authorization-attributes.md`](../../../agents/share/authorization-attributes.md)
§6).

Out of scope (for now): passwords, OAuth/social login, multi-factor,
authorization *enforcement* (peer services evaluate ABAC policies
locally over the verified `attrs` claim — this service only *sources*
the attributes; the earlier "roles/permissions" wording is superseded
by ABAC), organization/tenant modelling, account self-service beyond
sign-in.

## 3. Stakeholders and users

- **Operators** — humans who sign into any Main X front-end.
- **Peer services** — person/worker/place/thing/event/course services
  that accept this service's tokens.
- **Front-end** — `authentication-front-end-with-svelte`.

## 4. Glossary

- **Magic link** — a one-time, short-lived URL containing an opaque
  token that signs a user in without a password. Redemption now
  establishes a session + cookie (not a token).
- **Session** — server-side `sessions` row keyed by an opaque `sid`,
  carried to the browser only via the `__Host-mxi_session` httpOnly
  cookie. The unit of revocation. Not a JWT.
- **PASETO v4.public** — the short-lived (~5 min) Ed25519-signed
  cross-service token minted by `POST /token`; replaces the RS256 JWT.
- **paseto-keys** — the Ed25519 public key set at
  `/.well-known/paseto-keys` (the JWKS analog) used to verify tokens
  offline, keyed by footer `kid`.
- **CSRF token** — per-session token required on cookie-authenticated
  mutating requests (shared §4).
- **pid** — a user's public UUID, carried as the token `sub` and
  `sessions.user_pid`.

## 5. Domain model

- **users** — `id`, `pid` (UUID), `email` (unique), `name`,
  `email_verified_at`, magic-link columns, `deleted_at`, `attributes`
  (JSONB `NOT NULL DEFAULT '{}'` — the ABAC string→strings
  subject-attribute map, e.g. `{"access": ["write"]}`, per shared
  authorization-attributes.md §6; `{}` = read-only under the family's
  default policy until an operator assigns attributes), audit
  timestamps. `password` exists only to satisfy `NOT NULL` and holds an
  unusable random hash. `deleted_at` (GDPR Art. 17) soft-deletes the
  account: when set, the `email`/`name` are anonymised to a tombstone
  and every read path treats the user as gone.
- **sessions** — server-side cookie session (per shared §3): `jid`
  (the opaque session id, unique, stored hashed; **not** a JWT — the
  shared design's `sid`; the pk is a bigint `id`), `user_pid`, `data` (JSONB — session
  payload; holds the user's ABAC attributes under `attrs`, copied at
  establishment so `POST /token` mints the `attrs` claim from the
  session alone), `created_at`, `last_seen_at`, `idle_expires_at`,
  `absolute_expires_at`, `revoked_at`. One row per logged-in browser;
  the unit of revocation. Valid iff `revoked_at IS NULL AND now() <
  idle_expires_at AND now() < absolute_expires_at`. *(Target shape per
  shared §3 — landed: the `data` JSONB column (ABAC sourcing) and the
  `last_seen_at`/`idle_expires_at`/`absolute_expires_at` TTL columns +
  the `sessions_active_user` partial index (§13, 2026-07-05) are both
  in place. The opaque session id stays the legacy `jid` column
  (`sid` = `jid`) — a `sid`-pk rename was judged lower-value and is
  deliberately not planned. Either way the session is an opaque
  server-side row — not a JWT.)*
- **PASETO key material** — an Ed25519 keypair (not in the DB; env /
  files per §8). The private key signs `POST /token`; the public
  key(s) are published at `/.well-known/paseto-keys`, keyed by `kid`.
- **auth_events** — `id`, `event`, `email`, `user_pid`, `detail`,
  timestamps. The durable authentication audit trail (T-10). Never
  stores tokens or secrets.

**Removed Loco scaffolding (2026-09-06).** The generated mailer
(`src/mailers/auth.rs`) used to carry `Emailer::send_welcome` /
`Emailer::forgot_password`, the `welcome` / `forgot` embedded template
dirs, and the password-era model helper `users::set_forgot_password_sent`.
They were **unwired** axa starter code from the start: the passwordless
flow never checks a password and no route ever called them. Retained for
a period to keep the generated schema/model surface intact and ease
diffs against fresh Loco scaffolds, they are now removed per the §13
task, along with the password-era model test (`can_set_forgot_password_sent`)
that only existed to exercise them. The `reset_token`/`reset_sent_at`
columns and the (also-dead, but not named by the removal task)
`users::find_by_reset_token` helper are left in place — out of scope
for this pass, since removing the columns is a schema change, not a
code-cleanup one. The live magic-link email path does **not** use the
removed templates — it renders from the `src/i18n.rs` catalog (§6.11).

## 6. Functional requirements

1. `POST /api/auth/signup {email, name?, locale?}` — create a
   passwordless account and issue a magic link. Always `200` (no
   enumeration). The optional `locale` (BCP-47; `en` / `cy`; unknown or
   absent ⇒ `en`) selects only the **language of the magic-link email**;
   it never changes the response shape, so the anti-enumeration contract
   holds (see §6.11). An `email` over 254 bytes, the longest that can be
   delivered to, gets the same `200` and nothing else: it is not rate-limited
   (§6.7), audited or stored, so an unauthenticated caller cannot fill the
   database with one. §6.2 does the same.
2. `POST /api/auth/magic-link {email, locale?}` — issue a magic link for
   an existing account. Always `200`. `locale` behaves exactly as in
   §6.1.
   **Both issuance routes (§6.1, §6.2) are absent (`404`) when
   `AUTH_MAGIC_LINK_ENABLED=false`**, for an instance whose only sign-in
   is an enterprise IdP (§13 NW-1). The redeem route (§6.3) stays: the
   OIDC callback hands its user over through it, and with email issuance
   gone only the IdP can mint a token. The server refuses to start with
   the setting malformed (anything but `true`/`false`/`1`/`0`), or off
   with no OIDC configuration, rather than offering a login nobody meant
   to, or none at all.
3. `GET /api/auth/magic-link/{token}` — validate the (unexpired) token,
   mark the email verified, **create a session row and set the
   `__Host-mxi_session` cookie** (HttpOnly/Secure/SameSite/`Path=/`),
   issue a CSRF token, and return `{token, pid, name, email,
   is_verified}`. **The credential of record is the `Set-Cookie`, not
   the body** — but the response body **still also carries a PASETO
   v4.public bearer token today** (`views::auth::LoginResponse`),
   transitionally, until every front-end adopts the BFF
   pattern (§6, `POST /token`) and stops reading it. Live-verified: a
   real `GET /api/auth/magic-link/{token}` response body is
   `{"token":"v4.public…","pid":…,"name":…,"email":…,"is_verified":…}`.
   Mechanism unchanged per shared §7; only the outcome
   changes. Session establishment **copies the user's ABAC
   `attributes` into the session** (`sessions.data.attrs`) per shared
   authorization-attributes.md §6, so token minting reads only the
   session.
4. `POST /token` (session cookie, CSRF-protected) — exchange the valid
   session for a short-lived **PASETO v4.public** (`exp` ~5 min, footer
   `kid`) for use as `Authorization: Bearer v4.public.…` at peers. The
   token's **`attrs` claim** carries the session's copied ABAC
   attributes (empty map ⇒ the claim is omitted from the wire, keeping
   the pre-ABAC payload shape).
5. `GET /api/auth/me` (session cookie) — resolve + slide the session,
   reject expired/revoked (`401`), return the current user.
6. `POST /api/auth/signout` (session cookie, CSRF-protected) — set
   `sessions.revoked_at` and clear the cookie.
6a. `GET /.well-known/paseto-keys` — publish the Ed25519 public key(s)
   (the JWKS analog). **Decommissions** `/.well-known/jwks.json`.
6b. **CSRF.** Cookie-authenticated mutating requests
   (`POST`/`PUT`/`PATCH`/`DELETE`, incl. `POST /token`, signout,
   `DELETE /api/auth/account`) require a per-session CSRF token
   (`X-CSRF-Token`) backstopped by an `Origin`/`Referer` allow-list
   (shared §4).

Magic links expire after 5 minutes (`MAGIC_LINK_EXPIRATION_MIN`) and are
single-use (cleared on consumption).

7. **Rate-limited issuance.** The two issuance endpoints (signup,
   magic-link) are throttled per normalised (trimmed, lowercased) email:
   at most `MAX_REQUESTS` (5) requests per `WINDOW` (5 minutes). Over the
   limit the endpoint returns `429 Too Many Requests`
   (a problem with `"code":"rate_limited"`) and issues no token / sends no mail.
   The limiter keys on request *volume*, not account existence, so the
   always-`200` anti-enumeration shape of the success path is preserved.
   The window log is stored in Postgres (the `auth_rate_limits` table) and
   each check runs under a per-key advisory lock, so the quota is exact and
   **shared across horizontally-scaled instances**. The window is wall-clock
   (`TIMESTAMPTZ`); `src/rate_limit.rs` exposes a clock-injecting
   `check_at(db, key, now)` plus a `reset(db)` test helper, so the
   sliding-window behaviour is verified by DB-gated tests. A DB error fails
   open (the request is allowed) — the surrounding handler needs the DB
   anyway, so failing closed would only lock out legitimate sign-ins.
   Each row holds an email address, so rows past the window are deleted by
   the hourly address-retention sweep, and erasure (§6.9) deletes the
   subject's.

8. `GET /api-docs/openapi.json` + `GET /swagger-ui` — the hand-written
   OpenAPI 3 document and a Swagger UI page.

9. **GDPR subject rights (account).** All cookie-authenticated; the
   mutating `DELETE` is CSRF-protected (§6b).
   - `GET /api/auth/account/export` (session cookie) — **right of
     access** (Art. 15): a JSON document of everything the service holds
     about the authenticated subject — their `users` row, their
     `sessions`, and their `auth_events` audit trail. No tokens, key
     material, password hash, or api key.
   - `GET /api/auth/account/audit` (session cookie) — the subject's own
     audit trail (per-subject counterpart to the admin-gated system-wide
     `/audit/recent`, §12).
   - `DELETE /api/auth/account` (session cookie, CSRF-protected) —
     **right to erasure** (Art. 17): soft-delete + anonymise the `users`
     row (stamp `deleted_at`, tombstone `email`/`name`), remove the
     address from `auth_events` and `auth_rate_limits`, clear the subject
     from the free text of attribute grants (§12), revoke all the
     subject's sessions, and record an `account_erased` audit row. After
     erasure `/me` and the export treat the subject as gone (`401`); any
     already-minted PASETO expires within its ~5-min TTL. Idempotent.

10. **Prometheus metrics.** `GET /metrics.prom` (root path, no `/api`
    prefix, unauthenticated) renders a process-wide registry in
    Prometheus text-exposition format (`Content-Type:
    text/plain; version=0.0.4`), for parity with the older Axum services.
    The metric set is auth-specific (this service has no entity CRUD):
    `auth_signup_total`, `auth_magic_link_issued_total`,
    `auth_magic_link_redeemed_total`, `auth_signout_total`,
    `auth_rate_limited_total` (counters) plus `http_requests_total`
    (counter vec labelled `method` / `path` / `status`). Labels never
    carry a subject identifier — no email, token, pid, or magic-link
    material — so the monitoring system holds no personal data
    (`src/metrics.rs`; the no-secret-labels contract is unit-tested
    DB-free).

11. **Localized magic-link email (en / cy).** The magic-link email ships
    in **English (`en`)** and **Welsh (`cy`)**. `SignupParams` and
    `MagicLinkParams` carry an optional `locale` field; both issuance
    handlers call `i18n::select_locale(params.locale)` and render the
    email via `Emailer::send_magic_link(ctx, user, locale)`. The catalog
    (`src/i18n.rs`) is a dependency-light pure function over a locale
    string — no templating engine, no on-disk template, testable DB-free.
    `select_locale` normalises the request-body `locale` (case-insensitive,
    region subtag dropped: `cy-GB` → `cy`), falling back to `en` for any
    unsupported or absent tag. The **only** wired selection input is the
    request-body field (no `Accept-Language` parsing today). Locale
    affects only the email language: the always-`200`,
    identical-shape anti-enumeration response is unchanged across locales.
    The magic-link URL is locale-independent. The compliance basis is the
    Welsh Language (Wales) Measure 2011 (see §12); add a locale by
    extending `SUPPORTED_LOCALES` + `magic_link_email`.

12. **ABAC attribute sourcing** (shared
    [`authorization-attributes.md`](../../../agents/share/authorization-attributes.md)
    §6). The auth service is the *sourcing* side of the family's ABAC
    model; peers enforce. Three legs:
    - `users.attributes` (JSONB `NOT NULL DEFAULT '{}'`) holds the
      subject's string→strings attribute map (e.g. `access: ["write"]`,
      `svc: ["true"]` for machine peers).
    - Magic-link redemption copies the map into the new session's
      `data.attrs` (§6.3) — the session is then the single read for
      minting.
    - `POST /token` (and the transitional redemption-body token) mints
      the map into the PASETO **`attrs`** claim (§6.4), mirrored
      byte-for-byte by `authentication_verifier::Claims` 0.3. Parsing of
      the stored JSONB is tolerant (`users::attributes_map`):
      malformed entries are inert and can never fail minting.
    - Attribute **assignment** is an operator action, with **two
      landed surfaces**: the **CLI task** (`user_attributes`,
      `src/tasks/attributes.rs`): `op:show|set|unset|clear|sweep` over one
      user's `users.attributes` and time-bound `attribute_grants`,
      selected by `email:` or `pid:`; and the **HTTP admin API**
      (`GET`/`PUT /api/auth/admin/users/{pid}/attributes`, `POST`
      `/api/auth/admin/users/{pid}/attribute-grants`, `DELETE`
      `/api/auth/admin/users/{pid}/attribute-grants/{grant_id}`,
      `src/controllers/admin.rs`, gated by a caller whose own `attrs`
      include `access=admin` — the bootstrap admin is assigned via the
      CLI). Both validate keys/values as short lowercase tokens
      (reserved `sub`/`email`/`entity` refused), write an
      `attributes_assigned` `auth_events` audit row (carrying optional or
      mandatory `approver`, `reason`, and `expires_at` metadata for
      time-bound grants), and revoke every session for the affected user
      (SEC-A8), so a session cannot keep minting a stale `attrs`
      snapshot. Under `NW-4` (`2026-12-02`), setting
      `AUTH_ADMIN_REQUIRE_EXPIRY=true` refuses standing `access=admin`
      assignments, active grants cap session and PASETO lifetimes to the
      earliest grant expiry, and `compliance::attribute_grant_expiry`
      sweeps due grants on `AUTH_ATTRIBUTE_GRANT_SWEEP_SECS` (default 30s)
      to mark them expired, revoke live sessions, and audit `op=expire`.
      An expiry that is malformed, or beyond the last date the service can
      represent, is refused (`422` over HTTP).
      Until assigned, users hold `{}` and are read-only under the
      family's default policy.
    - **OIDC claims** (`oidc` feature) are the third source. With a valid,
      non-empty `AUTH_OIDC_CLAIM_MAP[_FILE]`, each sign-in **replaces** the
      user's permanent attributes with what the map yields: a claim the token
      leaves out removes the attribute it maps to. A change is stored and the
      user's live sessions revoked in one transaction, and it writes an
      `attributes_assigned` row with `actor=oidc`. A sign-in that yields the
      values the user already has, in any order, writes nothing and revokes
      nothing. With
      `AUTH_ADMIN_REQUIRE_EXPIRY=true` a mapped `access=admin` is withheld,
      the rest is stored, the sign-in goes on, and an `oidc_sign_in` row
      records `standing_admin_withheld`. With no map, or an empty one, a
      sign-in leaves the attributes and live sessions alone. An invalid map
      (bad JSON, or an unreadable file) does the same and is logged as an
      error that names the variable and never its contents.
      A readable map in which **no** attribute key is usable (each is
      malformed, reserved, or not in `AUTH_ATTRIBUTE_VOCABULARY`) **refuses
      the sign-in**: `500`, an `oidc_sign_in` row with
      `claim_map_unusable`, and no change to accounts, attributes or
      sessions. Such a map shows the deployment means the provider to decide
      attributes but cannot say what they are. Applying it would clear an
      operator's assignments, and ignoring it would keep a privilege the
      provider may have withdrawn. A map with at least one usable key is
      applied, and each unusable key is logged and yields nothing.

13. **Keyed integrity verification** (`src/compliance/`, landed
    2026-07-28 — see §13 for the doc-catch-up note). `GET
    /api/compliance/audit/verify` recomputes, per `auth_events` row, a
    SHA-256 digest, a SHA3-256 digest, and — where a key is configured
    — an HMAC-SHA256 MAC (the shared `integrity-mac` crate,
    HKDF-domain-separated per (service, domain)), and reports any row
    whose recomputed value no longer matches what was stored. The two
    unkeyed digests are written unconditionally, so a deployment that
    has not configured a MAC key still gets *some* integrity signal
    rather than none. **Default off**: with no `AUTH_INTEGRITY_MAC_KEY`
    (or `_KEY_FILE`) configured, no MAC is written and affected rows
    report `mac_absent` rather than a mismatch. Env vars:
    `AUTH_INTEGRITY_MAC_KEY`, `AUTH_INTEGRITY_MAC_KEY_FILE` (takes
    precedence), `AUTH_INTEGRITY_MAC_KEY_ID`,
    `AUTH_INTEGRITY_MAC_KEYS_RETIRED`. **Known limit** (stated in the
    module docs): a MAC proves a row's *content* is unchanged since it
    was written; it says nothing about a row **deleted wholesale** —
    this crate takes no hash chain and no external-witness checkpoint,
    unlike care-pathway/case/person/worker (see
    [`agents/share/runbooks/integrity-activation.md`](../../../agents/share/runbooks/integrity-activation.md),
    which scopes to those four). **Decided (§16, PRO-P23): requires a
    bearer token, not admin-gated.** Unlike the sibling controller-style
    services (e.g. case-service's equivalent, gated behind its blanket
    `CASE_REQUIRE_AUTH` guard), this crate has no blanket `/api/*`
    guard to sit behind, so the handler now gates itself directly with
    the `AuthUser` extractor (`401` without a valid PASETO bearer) —
    the same per-handler pattern every other endpoint here uses
    (session cookie, PASETO bearer, or the admin handler's own
    `access=admin` check). It is deliberately **not** admin-gated like
    `GET /api/auth/audit/recent`: the report leaks no PII (row counts
    and row ids only, never an email), so the reason to gate it is
    **cost, not disclosure** — the handler recomputes SHA-256, SHA-3,
    and (where configured) an HMAC over up to `VERIFY_MAX_LIMIT`
    (10,000) real DB rows on every call, which is genuine CPU + DB
    work an anonymous caller could otherwise trigger repeatedly for
    free. Requiring authentication removes that anonymous-internet
    abuse; it does not add a dedicated rate limit, matching how every
    other bearer-gated route in this crate is protected.

## 7. Non-functional requirements

- **Asymmetric, not HS256.** Post-pivot: PASETO v4.public (Ed25519) —
  no shared secret; peer services verify offline.
- **No token in the browser.** The human session is a server-side
  cookie session; only the httpOnly `__Host-mxi_session` cookie reaches
  the browser. No `localStorage` credentials.
- **Short token TTL** (PASETO ~5 min) bounds the staleness window of
  offline verification against revocation.
- **No SMTP in dev**: links are logged to the tracing console.
- **Dependency-light i18n**: user-facing email copy is a pure-Rust
  catalog (`src/i18n.rs`, en / cy) — no templating engine, no extra
  crate, no DB. See §6.11.
- **Deterministic keys**: a stable built-in dev Ed25519 seed (no
  committed key files) so the
  `/.well-known/paseto-keys` set is stable across restarts in dev.
- **Abuse resistance**: per-email sliding-window rate limiting on
  magic-link issuance (`MAX_REQUESTS` = 5 per `WINDOW` = 5 min) bounds
  email-bombing and account-probing without breaking anti-enumeration.
  Backed by Postgres (the `auth_rate_limits` table) under a per-key
  advisory lock, so the quota is exact and shared across
  horizontally-scaled instances.

### OTLP export

With `OTLP_ENDPOINT` set, the service MUST export spans and the
`http.server.request.duration` metric over OTLP/gRPC and answer each
request with a `traceparent`; unset, export is off. Plain `http` to another
host MUST stop the boot unless `OTLP_ALLOW_INSECURE` is set
([observability](../../../agents/share/observability.md)). While export is on, the sign-in link MUST NOT be logged, in any
environment. Account email addresses are logged, so they reach the collector.

### Request metrics

Every answer MUST be counted in `http_requests_total` on
`GET /metrics.prom`, labelled `method`, `path`, `status`, where `path` is the matched route
template, or `unmatched`: never a raw path. Refusals, rate limits,
timeouts and caught panics count too.

## 8. Architecture

axa `App` (`src/app.rs`) registers the `auth`, `token`,
`paseto_keys`, `docs`, and `metrics` controllers and the
Postgres-backed worker queue. Token crypto is a self-contained module
(`src/auth`); it mints + verifies **PASETO v4.public**
(Ed25519, via `rusty_paseto`) — RS256 JWTs are decommissioned. The
session/cookie extractor and the PASETO bearer extractor are plain Axum
`FromRequestParts`, so peer services can reuse the same verification
approach.

> The key-set + zero-downtime rotation structure below carried over
> unchanged from the decommissioned RS256/JWKS model, swapping
> RSA→Ed25519 and `/.well-known/jwks.json`→`/.well-known/paseto-keys`;
> see the umbrella
> [`../../spec/08-architecture.md`](../../spec/08-architecture.md)
> and shared
> [`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md).

**Key set & rotation.** `auth::AuthKeys` holds a **set** of keys: one
primary Ed25519 signing seed (`TOKEN_PRIVATE_KEY_SEED` /
`TOKEN_PRIVATE_KEY_FILE`; unset ⇒ the built-in dev seed) plus zero or
more additional verify-only public keys
(`TOKEN_ADDITIONAL_PUBLIC_KEYS`; unset ⇒ just the primary,
backward-compatible). Signing uses the primary and stamps its `kid`
into the token footer; verification selects the key by `kid` from
{primary} ∪ {additional};
the published key set carries all keys (primary first). This enables
operator-driven, **zero-downtime key rotation** — see the entity spec
§8.4 runbook and
[`config/keys/README.md`](../config/keys/README.md). No auto-rotation
scheduler (follow-up).

## 9. API surface

See §6. Responses are raw axa JSON (no envelope). Errors use axa's
standard error responses (`401` unauthorized, `400` bad request, `403`
CSRF failure, `429` too many requests on throttled issuance). The
login/verify path returns `Set-Cookie: __Host-mxi_session`; `POST /token`
returns a PASETO v4.public; `/.well-known/paseto-keys` publishes the
Ed25519 keys. **Decommissioned:** `/.well-known/jwks.json` and the
RS256 bearer-token response body (shared §9).

The API is described by a hand-written **OpenAPI 3.0.3** document
(`src/openapi.rs`; the family authors these by hand rather than via
`utoipa`). It is served by the docs controller
(`src/controllers/docs.rs`) at `GET /api-docs/openapi.json`, with a
Swagger UI page at `GET /swagger-ui` (CDN assets). The document covers
every endpoint, including `GET /api/compliance/audit/verify` (§6.13;
the OpenAPI entry + `AuditIntegrityReport` schema landed alongside the
PRO-P23 bearer-gating decision — previously a tracked gap in §13) plus
the `SignupParams` /
`MagicLinkParams` / `CurrentResponse` / `Claims` (PASETO) /
`PasetoKeys` / `PasetoKey` / `AuthEvent` / `AccountExport`
(+ `AccountUserExport` / `AccountSessionExport` / `AccountAuditExport`)
schemas, the `429` rate-limit and `403` CSRF responses, the
`__Host-mxi_session` cookie security scheme applied to the cookie-gated
endpoints (`me` / `token` / `signout` / `account/export` /
`account/audit` / `account` DELETE), and the `GET /metrics.prom`
Prometheus endpoint. The decommissioned `LoginResponse` / `Jwks` /
`Jwk` / JWKS path are removed. Un-gated `spec()` unit tests pin its
well-formedness, the documented paths (including `/metrics.prom`), the
security scheme, and the schemas.

A separate `GET /metrics.prom` (root, unauthenticated) serves the
Prometheus registry (see §6.10) — not JSON, so it sits outside the
bare-JSON envelope above.

## 10. Persistence

PostgreSQL via **sqlx**, no ORM (spec/tech-stack §5, 2026-11-08). Every
statement is a `query!` / `query_as!` / `query_scalar!` literal in
`src/models/`, the crate's one SQL area — including the rate limiter's
(`models::auth_rate_limits`), the address-retention sweep's, and the
audit-verify read that used to live in `controllers/compliance.rs`. The
literals are checked at compile time against the committed `.sqlx/`
data (`SQLX_OFFLINE=true` builds need no database), and
`scripts/ci-check.sh test-db` runs `cargo sqlx prepare --check` against
the migrated schema. Nothing builds SQL from text.

The schema is the plain SQL under `migrations/`, run by
`sqlx::migrate!` through `axa::sqlx` (`db migrate | down | reset |
status`, and the test boot). One reversible
`<version>_<name>.up.sql` / `.down.sql` pair per change, in order: `2022010100000001_users`,
`2022010100000002_sessions`, `2022010100000003_auth_events`,
`2022010100000004_users_deleted_at` (the GDPR-erasure soft-delete
column), `2022010100000005_auth_rate_limits` (the magic-link
rate-limiter window log), `2022010100000006_users_attributes` (the ABAC
subject-attribute map, JSONB `NOT NULL DEFAULT '{}'`),
`2022010100000007_sessions_data` (the session payload JSONB holding the
copied `attrs`), `2022010100000008_sessions_ttls` (the
`last_seen_at`/idle/absolute TTL columns + `sessions_active_user`
partial index, §13), `2022010100000009_hash_credentials_at_rest`
(SEC-A9: hashes the magic-link token / session `jid` / CSRF token at
rest; its down is a no-op), `2026072800000001_add_auth_event_mac`
(adds `auth_events.hash` / `hash_sha3` / `mac` — the keyed-integrity
columns §6.13 verifies), the two T-14 `source_ip` columns
(`2026090600000001_sessions_source_ip`,
`2026090600000002_auth_events_source_ip`), time-bound ABAC grants
(`2026120200000001_attribute_grants`, NW-4), and the monotonic SIEM export
cursor (`2026120200000002_siem_export_cursor`, NW-7).

`auto_migrate` is on in development, off in production.

**Cookie sessions.** The cookie session reuses the existing `sessions`
table (`sid` = the legacy `jid` column — a `sid`-pk rename was judged
lower-value and is deliberately not planned). The `data` JSONB column
(ABAC sourcing, §6.12) and the rest of the shared-§3 reshape
(`last_seen_at`, `idle_expires_at`/`absolute_expires_at`, the
`sessions_active_user` partial index on `(user_pid) WHERE revoked_at IS
NULL`) have both landed (§13, 2026-07-05); `is_active` enforces
revocation + idle + absolute. The **Ed25519** PASETO signing seed lives in
env / a file (not the DB; built-in dev seed otherwise), public keys
published at `/.well-known/paseto-keys`. RS256 RSA keys are
decommissioned.

## 11. Testing strategy

- **Unit (DB-free):** `src/auth` — PASETO sign/verify roundtrip,
  published key-set shape (Ed25519 entries, `kid` =
  base64url(SHA-256(public bytes))),
  tampered/garbage-token rejection, and **key rotation**: a single-key
  set is backward-compatible (same `kid`), a multi-key set
  publishes all keys (primary first), a token signed by a now-additional
  (verify-only) key still verifies via footer-`kid` lookup, and an
  unknown `kid` is
  rejected. Run with `cargo test --lib`.
- **Request tests:** axa's `tests/requests/auth.rs` exercises the §6
  magic-link surface (signup / magic-link / redeem incl. single-use and
  anti-enumeration / me / signout / paseto-keys). The HTTP tests require a
  Postgres instance (standard axa) and are `#[ignore]`d so plain
  `cargo test` stays green; run them with `cargo test -- --ignored`.
  DB-free route-table and params-contract assertions always run.
- **Rate-limit tests:** the pure key normalisation is unit-tested DB-free
  in `src/rate_limit.rs`. The sliding-window behaviour is DB-gated
  (`tests/requests/rate_limit.rs`, `#[ignore]`d): allow up to
  `MAX_REQUESTS`, reject the next, window reset, sliding-window single-slot
  release, per-key isolation, normalised-key sharing, non-consuming
  rejection — each driving the real `auth_rate_limits` table with a `now`
  injected via `check_at`. The end-to-end `magic_link_issuance_is_rate_limited`
  request test asserts the `(MAX_REQUESTS+1)`th magic-link POST returns `429`.
- **OpenAPI unit tests (DB-free):** `src/openapi.rs` `spec()` — well-formed,
  documents every endpoint, the bearer scheme is present + applied (incl.
  the GDPR account endpoints), core schemas exist, and the account export
  schema advertises no credential/secret fields. The docs route table is
  asserted in `tests/requests/auth.rs`.
- **GDPR unit tests (DB-free):** `src/models/users.rs` — the
  `tombstone_email` transform is pid-keyed, unroutable, irreversible;
  `src/views/auth.rs` — `AccountExport::new` assembles user + sessions +
  audit rows from in-memory models and serialises **no** password hash /
  api key / token. DB-gated request tests (`tests/requests/auth.rs`,
  `#[ignore]`d): export returns the caller's data; erasure soft-deletes +
  anonymises + revokes sessions + writes the `account_erased` row;
  post-erasure `/me` + export are `401`; unauthenticated
  export/audit/delete are `401`.
- **i18n unit tests (DB-free):** `src/i18n.rs` — `magic_link_email`
  returns the English / Welsh copy, an unknown tag falls back to English,
  a region subtag reduces to its primary language (`cy-GB` → `cy`),
  `render` substitutes the `{link}` placeholder in both bodies,
  `select_locale` maps input to a supported tag (or `en`), and every
  `SUPPORTED_LOCALES` entry has distinct copy (guards a missing
  translation). `tests/requests/auth.rs` adds the params-contract tests
  (`SignupParams` / `MagicLinkParams` accept an optional `locale`), a
  DB-gated anti-enumeration test
  (`signup_locale_does_not_change_the_response_shape`), and a DB-free
  mailer-bridge unit test (`selected_locale_renders_the_mailer_email_copy`)
  that pins the exact `select_locale → magic_link_email → render`
  expression `Emailer::send_magic_link` evaluates — including the
  `{frontend}/verify?token={token}` link substitution and the
  English fallback — so the `params.locale → …` path is pinned at the
  catalog boundary without SMTP or a database. A connected
  handler→mailer SMTP test (needing a mail-capture harness) remains the
  §13 follow-up.
- **Metrics unit tests (DB-free):** `src/metrics.rs` — `render()` emits
  valid Prometheus text (every metric name plus its `# HELP` / `# TYPE`
  header lines after the counters are incremented) and the exposition
  carries **no secret-ish labels** (`email` / `token` / `magic_link` /
  `pid` / `jti` / `user_pid`). Run with `cargo test --lib`.
- **Cross-crate contract test (DB-free):** `tests/sign_verify_contract.rs`
  pins the convention shared with
  [`authentication-verifier`](../../authentication-verifier-rust-crate/index.md):
  a PASETO signed by `auth::sign_access_token` verifies through the
  verifier crate built from this service's published key set; the claims
  round-trip and `kid` = base64url(SHA-256(public key bytes)) holds; a
  `kid`
  mismatch fails. A **multi-key** case asserts a verifier built from a
  key set carrying more than the primary key still verifies a
  primary-signed
  token and rejects a token whose `kid` is absent from the set. Since
  verifier 0.3 the contract also pins the ABAC **`attrs`** claim: a
  non-empty map minted here round-trips through the peer verifier, and
  an empty map is **omitted from the wire** (`skip_serializing_if`) yet
  still verifies to an empty map (pre-ABAC payload shape preserved).
- **ABAC sourcing unit tests (DB-free):** `src/models/users.rs` —
  `attributes_map` parses the string→strings shape and is tolerant of
  malformed stored values (bare string coerces, non-string list items
  skipped, other shapes inert); `src/models/sessions.rs` — the §6 copy
  path round-trips (`users.attributes` → `session_data` →
  `Model::attrs`), and a pre-ABAC session (`{}` / no `attrs`) yields an
  empty map; `src/auth` — a non-empty `attrs` claim round-trips
  mint→verify and an empty map is omitted from the serialized payload;
  `src/openapi.rs` — the `Claims` schema documents `attrs` as an
  optional string→string-array map.

## 12. Compliance

Email is personal data: minimise, never log tokens alongside avoidable
PII in production, and honour the family's GDPR posture. Sessions give
an audit trail of login and revocation; `auth_events` is the durable
authentication audit trail.

**Session-cookie posture (post-pivot, GDPR Art. 32).** The human
credential is a server-side cookie session: the browser holds only the
`__Host-mxi_session` httpOnly/Secure/host-locked cookie (no token in
browser JS — killing the `localStorage` exfiltration class), CSRF
protection guards cookie-authenticated mutations, and the cross-service
PASETO is short-lived (~5 min) and held server-side at the BFF, never
in the browser. The decommissioned RS256 JWT + `localStorage` storage
are removed.

**Welsh-language duty.** As a UK governmental-style single sign-on
provider, the service honours the **Welsh Language (Wales) Measure
2011** (the public-sector "treat Welsh no less favourably than English"
expectation): the magic-link email ships in both English (`en`) and
Welsh (`cy`), selected per request via the optional `locale` field
(§6.11). Additional locales are added by extending the `src/i18n.rs`
catalog.

**GDPR subject rights (T-9).**
- *Right of access (Art. 15)* — `GET /api/auth/account/export` (bearer)
  returns the subject's `users` row + `sessions` + `auth_events`. No
  tokens, key material, password hash, or api key are exported.
- *Right to erasure (Art. 17)* — `DELETE /api/auth/account` (bearer)
  **soft-deletes + anonymises**: stamp `users.deleted_at`, replace
  `email` with a `pid`-keyed unroutable tombstone
  (`deleted+<pid>@invalid`) and `name` with `"deleted user"`, remove the
  address from `auth_events` and `auth_rate_limits`, revoke all
  the subject's sessions, and record an `account_erased` audit row. An
  attribute grant's `approver` and `reason` are free text, kept in
  `attribute_grants` and in the `detail` of its `attributes_assigned` row.
  In the same transaction the subject's email is replaced there with
  `"deleted user"` in every row, and their name in their own rows. A name in
  another person's row stays, because it may be a namesake's. A scrubbed audit
  row no longer matches its digests, as for the `email` column. The
  row survives so referential history and the audit trail keep their
  integrity (erasure is anonymisation, not deletion). Every read path
  (`/me`, export) treats a `deleted_at` user as gone (`401`), even while
  the already-issued bearer token verifies cryptographically until `exp`
  (bounded by the short TTL).

**Audit gating decision (revised — SEC-A2, 2026-07-13).** The system-wide
`GET /api/auth/audit/recent` is now **admin-gated** (a valid PASETO bearer
whose attributes include `access=admin`; `401` without a token, `403` for a
non-admin). Although the rows carry no tokens or secrets, they DO carry
registered **emails** plus outcome markers (`created`/`existing`,
`unknown_email`/`issued`, `rate_limited`), which — left unauthenticated —
form an **account-enumeration oracle**: an attacker triggers a signup for a
target email and reads back the outcome, undoing the always-`200`
anti-enumeration contract the unauthenticated endpoints preserve. (This
supersedes the earlier "left open, mirrors care-pathway" decision.) The
GDPR right-of-access requirement is still met by the session/bearer-gated
per-subject `GET /api/auth/account/audit` — a subject's own trail reachable
only by that subject.

## 13. Tasks (live work queue)

- [x] **2026-12-24 — OIDC attribute changes and erasure (UPD-7).** Each has a
      test that failed before its fix.
      1. Every OIDC sign-in with a claim map revoked the user's other
         sessions, changed or not (§6.12):
         `callback_revokes_sessions_only_when_the_attributes_change`.
      2. A claim map with no usable attribute key cleared the user's
         attributes (§6.12):
         `callback_refuses_a_claim_map_with_no_usable_attribute`.
      3. Erasure left the subject's email and name in the free text of
         attribute grants and their audit rows (§12):
         `erasure_removes_the_subject_from_grant_free_text`,
         `erasure_leaves_the_audit_actor_alone`.
      4. Signing out with an erased account's bearer wrote the email back into
         the audit trail:
         `signing_out_after_erasure_does_not_record_the_email_again`.
      5. `cargo doc --features oidc` failed on two links in `src/oidc.rs`.

- [x] **2026-12-24 — Five audit defects in sign-in and attribute handling.**
      Each has a test that failed before its fix.
      1. OIDC claims skipped `AUTH_ADMIN_REQUIRE_EXPIRY` and the
         `attributes_assigned` audit row (§6.12):
         `callback_withholds_a_standing_admin_and_audits_the_assignment`.
      2. An unset or malformed `AUTH_OIDC_CLAIM_MAP` cleared the user's
         attributes at sign-in (§6.12):
         `callback_leaves_attributes_alone_without_a_usable_claim_map`.
      3. Erasure left the address in `auth_rate_limits`, and nothing pruned
         an address asked about once (§6.7, §6.9):
         `erasure_removes_the_address_from_the_rate_limiter`,
         `the_sweep_drops_rate_limiter_rows_past_the_window`.
      4. The issuance endpoints stored an `email` of any length (§6.1):
         `an_overlong_email_is_answered_as_usual_and_stored_nowhere`.
      5. A grant duration with a multi-byte unit, or past the last date,
         panicked (§6.12): two unit tests in `src/models/attribute_grants.rs`
         and `revoke_attribute_grant_early_and_reject_missing_reason`.

- [x] **2026-11-20 — SEC-A1 follow-up: the boot check loads the seed.**
      `ensure_signing_seed` checked only that `TOKEN_PRIVATE_KEY_SEED` or
      `TOKEN_PRIVATE_KEY_FILE` was *set*, so in production an empty,
      non-base64url, wrong-length or unreadable seed passed it and made
      `keys()` panic on the first token request instead. It now loads the
      seed, so each of those stops `start` with the reason, in every
      environment. Seed and `TOKEN_ADDITIONAL_PUBLIC_KEYS` loading read
      through a lookup and are unit-tested without the environment.
      **Verified:** the binary refuses to start in production with an
      empty seed and in development with a malformed one, and starts in
      development with none and in production with a valid one.

- [x] **2026-11-20 — NW-1: magic-link sign-in can be turned off.**
      `AUTH_MAGIC_LINK_ENABLED=false` leaves `POST /api/auth/signup` and
      `POST /api/auth/magic-link` unmounted (§6.1–§6.2), so an instance
      federated to an enterprise IdP accepts no local login
      ([`spec/nhs-wales-supplier-assurance`](../../../spec/nhs-wales-supplier-assurance/index.md)
      NWS-A3). Redeem stays mounted for the OIDC bridge. `start` refuses
      a malformed value, and refuses `false` unless the `oidc` feature is
      built and `AUTH_OIDC_*` is complete. `src/magic_link.rs`,
      `controllers::auth::routes_with`. **Verified:** unit tests for
      parsing, the no-sign-in refusal and the mounted routes; a live
      server answering `404` to both issuance routes with the setting
      off and `200` by default, and refusing to boot on `flase` and on
      `false` with no IdP; the seven DB-gated `requests::oidc::*` tests,
      including the full callback → redeem → session bridge, run green
      **with the setting off**. The sibling front end's matching
      `PUBLIC_MAGIC_LINK_SIGNIN_ENABLED` landed with it.

- [x] **2026-11-08 — AU-G1: GDPR erasure is one transaction.**
      `DELETE /api/auth/account` ran its four statements (revoke the
      sessions, tombstone the user, NULL `auth_events.email`, NULL
      `sessions.user_agent`) each on the pool, so a failure part-way left
      the subject half erased. They now run in one transaction
      (`users::Model::erase`, `AuthEvent::scrub_subject_email` and
      `sessions::Model::scrub_user_agent_for_user` take
      `impl Into<axa::sqlx::Db>` so they can join it). The
      `account_erased` audit row is still written best-effort on the pool
      after the commit, so it records only an erasure that happened and
      cannot abort one. Test
      `account_erasure_failing_late_leaves_nothing_changed` installs a
      trigger that refuses the user-agent scrub and checks the sessions,
      the account and the audit emails are all untouched, then that a
      retry erases fully; it failed before the fix.
- [x] **2026-11-08 — AU-T1: `db truncate` clears `auth_rate_limits`.**
      `models::delete_all_rows` now empties the rate limiter's table with
      the other three, so a truncated database no longer throttles
      addresses it has no record of. Test `truncate_clears_rate_limit_state`
      (failed before the fix).
- [x] **2026-11-08 — AU-D1: the entity spec's sessions schema.**
      `authentication/spec/10-persistence.md` described a `sid`-primary-key
      sessions table that never shipped. It now gives the tables the
      migrations build: `sessions` keyed by a bigint `id` with the opaque
      id in the hashed, unique `jid`, plus `users`, `auth_events` and
      `auth_rate_limits` with every later column.

- [x] **2026-11-08 — Move from SeaORM to sqlx** (spec/tech-stack §5).
      Every statement is a `query!` / `query_as!` / `query_scalar!`
      literal in `src/models/` (38 there; the SQL from `rate_limit.rs`,
      `compliance/address_retention.rs`, `controllers/compliance.rs`
      and the `app.rs` truncate moved in), with `.sqlx/` committed. No
      `QueryBuilder`, `raw_sql` or `AssertSqlSafe`, so no
      `ci/sql-allowlist.txt` entry. The twelve schema-builder migrations
      under `src/migration/` are written out as plain SQL under
      `migrations/` from a `pg_dump` of the old schema, in the same
      order; the dump of old and new is identical. `_entities/` and
      `ActiveModel` are gone: updates are `Model` methods that write only
      the columns they change, keyed by `id`, validate name and email
      first exactly as `before_save` did, and report a write that
      matches no row as `ModelError::RecordNotUpdated`. The security
      controls are unchanged and their tests untouched apart from
      dropping `into_active_model()`: SEC-A4's consume is still one
      `UPDATE … WHERE magic_link_token = $1 AND magic_link_expiration >=
      now() RETURNING`, the rate limiter still takes
      `pg_advisory_xact_lock` and prunes, counts and inserts in one
      transaction, and the `auth_events` pre-image, MAC and digests are
      unchanged. Unit tests 123, DB suite 52, both as before.

- [x] **2026-07-28 — Keyed integrity verification (MAC + digests) over
      `auth_events`.** *Landed but never recorded here until this doc
      pass (2026-08-04, DOC-2) found the gap: shipped, tested, and
      reachable (`GET /api/compliance/audit/verify`), with no `spec`
      entry anywhere, no `CHANGELOG.md` entry, and no `AGENTS.md`
      endpoint/config-table row.* Adds `src/compliance/` (`mac`,
      `audit_integrity`) — SHA-256 + SHA3-256 digests and a keyed
      HMAC-SHA256 MAC (via the shared `integrity-mac` crate) over each
      `auth_events` row; migration `m20260728_000001_add_auth_event_mac`.
      See §6.13 for the full description and env vars. Now documented in
      §6.13/§10/§16 here and in `AGENTS.md`'s API surface + configuration
      tables.
  - [x] **PRO-P23 (2026-08-29): gated with a required bearer, not
        admin-gated.** This crate has **no blanket `/api/*` guard at
        all**, unlike sibling crates' equivalents (case-service's is
        behind `CASE_REQUIRE_AUTH`) — so `verify_audit` now takes the
        `AuthUser` extractor directly (`401` without a valid PASETO
        bearer), the same per-handler pattern every other endpoint
        here uses. Not admin-gated like `/api/auth/audit/recent`: the
        report carries no PII (row counts and row ids only), so the
        gate exists for **cost** (the handler recomputes SHA-256/
        SHA-3/HMAC over up to 10,000 real DB rows on every call — an
        unauthenticated CPU/DB denial-of-service surface), not
        disclosure. See §6.13/§16.
  - [x] **PRO-P23 (2026-08-29): added to the OpenAPI document.**
        `src/openapi.rs` now documents `GET /api/compliance/audit/verify`
        (bearer security scheme, `401` response, no `403` — pinned by
        `documents_audit_verify_as_bearer_gated_not_admin_gated`) and
        the `AuditIntegrityReport` schema.

- [x] **SEC-A9 (security): hash bearer-equivalent secrets at rest.** The
      magic-link token (`users.magic_link_token`), the opaque session id
      (`sessions.jid` — the `__Host-mxi_session` cookie value + PASETO `sid`
      claim), and the CSRF synchroniser token (`sessions.data.csrf`) were
      stored in plaintext — a read at rest yielded a replayable credential.
      The DB now stores only a one-way **SHA-256 hash** (`secret_hash`
      module); the plaintext lives only in transit. A fast unsalted hash is
      correct (high-entropy tokens ⇒ brute-force infeasible; deterministic ⇒
      lookup-by-hash in one indexed query; Argon2 would be unlookup-able and
      pointless here). `create_magic_link` stores the hash but returns the
      plaintext in-memory for the email/log; `consume_magic_token` /
      `find_by_magic_token` / `find_by_jid` match on the presented token's
      hash; `session_data` stores the CSRF hash and `POST /token` compares
      `hash(X-CSRF-Token)`. Migration `_000009` enables `pgcrypto` and hashes
      existing rows in place (`encode(digest(x,'sha256'),'hex')`, guarded on
      `length <> 64`) so live links/sessions survive the deploy. `secret_hash`
      unit vectors + DB-free `session_data` hash assertion + DB-gated
      at-rest/round-trip tests for users + sessions. (Repo tasks.md Phase 5
      SEC-A9.)

- [x] **SEC-A10 (security): CSRF origin backstop on `POST /token`.** The
      token exchange only required `X-CSRF-Token` when the session carried a
      synchroniser token, and only enforced the `Origin` allow-list when
      `AUTH_ALLOWED_ORIGINS` was set — so a **legacy** (token-less) session
      could bypass *both* checks. The decision is now a single pure
      `csrf_token_gate(is_production, origin_ok, session_csrf, provided_csrf)`:
      a token-carrying session must echo it (constant-time compare); a legacy
      session must instead prove same-origin and is refused in production
      without it (dev stays permissive). Unset allow-list in production warns
      once (`warn_missing_allowed_origins`). `csrf_gate_matrix` unit test pins
      the grid (matching origin does not excuse a bad token; the legacy bypass
      is closed in production). (Repo tasks.md Phase 5 SEC-A10.)

- [x] **SEC-A6 (security): rate-limit canonicalisation + case-consistent
      email.** `rate_limit::normalize_key` folds `+tag` and Gmail dots (plus
      trim/lowercase) so lookalikes of one inbox share a throttle bucket;
      `users::find_by_email`/`create_passwordless` are case-insensitive
      (`LOWER(email)` + `normalize_email` store) so a case variant is the same
      account, not a duplicate. Bucket folds aggressively (throttle-only);
      identity is case-only. Pure key tests + a DB-gated case-variant signup
      test. (Repo tasks.md Phase 5 SEC-A6.)

- [x] **SEC-A5 (security): constant-work signup timing.** `create_passwordless`
      returns `EntityAlreadyExists` before its Argon2 hash, so only the
      new-account signup path paid the deliberately-slow hash — a timing
      oracle for account enumeration. The existing-email branch now runs one
      equivalent Argon2 hash (`constant_work_hash`, discarded) so signup
      latency is indistinguishable between a new and an existing email. Unit
      test pins that a real `$argon2` hash is performed. (Repo tasks.md
      Phase 5 SEC-A5.)

- [x] **SEC-A7 (security): complete GDPR erasure.** Account erasure now
      scrubs the subject's email from `auth_events` (`scrub_subject_email`,
      pid OR normalised-email match) and `sessions.user_agent`
      (`scrub_user_agent_for_user`), and writes the terminal `account_erased`
      row without the email. (Repo tasks.md SEC-A7.)
- [x] **SEC-A8 (security): revoke sessions on attribute change.** The admin
      attribute API + the `user_attributes` CLI task now
      `revoke_all_for_user` after a change, so a session that snapshotted the
      old ABAC attributes can't keep minting stale-attribute tokens until its
      absolute TTL — the next login re-copies fresh attributes. (Repo
      tasks.md SEC-A8.)
- [x] **SEC-A4 (security): atomic single-use magic-link consume.** Redemption
      was `find_by_magic_token` (SELECT) + `clear_magic_link` (UPDATE), so two
      concurrent redemptions both passed the read and each minted a session.
      `Model::consume_magic_token` now clears-and-returns in one
      `UPDATE … WHERE magic_link_token=$1 AND not-expired RETURNING *`, so
      exactly one concurrent redemption wins (loser ⇒ `401`). DB-gated
      `concurrent_magic_link_redemptions_only_one_wins`. (Repo tasks.md SEC-A4.)
- [x] **SEC-A1 (security): refuse the dev signing seed in production.**
      `load_seed()` fell back to the committed `DEV_SEED` with no
      environment guard, so a prod deploy missing `TOKEN_PRIVATE_KEY_SEED`
      would sign forgeable PASETOs. Now the `DEV_SEED` fallback is refused
      when `APP_ENV`/`RUST_ENV` = `production` (`load_keys()` errors →
      `keys()` boot-panics); dev/test still fall back. Pure
      `dev_seed_fallback` + unit test. (Repo tasks.md Phase 5 SEC-A1.)
- [x] Rework `tests/requests/auth.rs` + snapshots for the magic-link /
      signout / me / JWKS surface (drop password-flow tests). Done:
      assertion-based tests covering signup / magic-link / redeem
      (incl. single-use + anti-enumeration) / me / signout / JWKS;
      Postgres-requiring tests are `#[ignore]`d (run with
      `cargo test -- --ignored`); the old password-flow snapshots are
      removed.
- [x] A reusable verifier crate/snippet for peer services to consume the
      JWKS (input to the Loco conversion of the other crates). Done:
      [`../authentication-verifier-rust-crate/`](../../authentication-verifier-rust-crate/index.md)
      — offline RS256 verification (`Verifier::from_jwks_value` /
      `from_jwks_url` behind the `fetch` feature), mirrored `Claims`.
- [x] Cross-crate contract test: `tests/sign_verify_contract.rs` signs
      with this crate's `auth` module and verifies through the
      `authentication-verifier` dev-dependency, pinning the `Claims`
      round-trip and the `kid` thumbprint contract. DB-free, un-gated.
- [x] Binary/library lint conformance: `src/bin/main.rs` carries the
      `//!` crate doc, `#![warn(clippy::pedantic)]`,
      `#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`, and the
      `cfg(target_env = "musl")` `mimalloc` global allocator; `src/lib.rs`
      carries the same three lints with `deny(missing_docs)` satisfied
      across the whole crate (generated `_entities` are `allow`ed at the
      module). Clippy is warning-free. *(2026-06-13)*
- [x] Rate-limit magic-link issuance (`src/rate_limit.rs`): per-email
      sliding window (`MAX_REQUESTS` = 5 / `WINDOW` = 5 min), monotonic
      `Instant` clock, wired into signup + magic-link → `429` over the
      cap with the always-`200` anti-enumeration shape preserved.
      Un-gated unit tests + a DB-gated request test. *(2026-06-13;
      entity spec T-6.)*
- [x] OpenAPI 3 + Swagger UI: hand-written `src/openapi.rs` served by
      `src/controllers/docs.rs` at `/api-docs/openapi.json` +
      `/swagger-ui`; documents all six endpoints + schemas + bearer
      scheme; un-gated `spec()` tests. *(2026-06-13; entity spec T-8.)*
- [x] Authentication event audit trail (`auth_events` table, migration
      `m20220101_000003_auth_events`): durable rows
      `(id, event, email, user_pid, detail, created_at)` for signup /
      magic-link request / redeem / signout, written best-effort
      (`models/auth_events.rs`, never fails the request, never stores a
      token). Anti-enumeration preserved (the row distinguishes
      `unknown_email` / `rate_limited`, the 200 response does not).
      Queryable at `GET /api/auth/audit/recent`; OpenAPI documents the
      endpoint + `AuthEvent` schema. Un-gated unit tests + a DB-gated
      request test (`auth_events_are_recorded_and_queryable`).
      *(2026-06-13; entity spec T-10.)*
- [x] GDPR subject-rights workflow (`account` controller surface):
      **right of access** `GET /api/auth/account/export` (bearer) — the
      subject's `users` row + `sessions` + `auth_events` (no tokens / key
      material / password hash / api key; `views/auth::AccountExport`);
      **right to erasure** `DELETE /api/auth/account` (bearer) —
      soft-delete + anonymise (`users.deleted_at`, migration
      `m20220101_000004_users_deleted_at`; email→`deleted+<pid>@invalid`,
      name→`"deleted user"`), revoke all sessions, write an
      `account_erased` audit row; `/me` + export then `401` for the
      erased subject (`users::find_active_by_pid`). Per-subject
      `GET /api/auth/account/audit` (bearer) added; system-wide
      `/audit/recent` was left open at the time, later revised to
      admin-gated by SEC-A2 (§12). Un-gated unit tests +
      DB-gated request tests; OpenAPI documents the three endpoints +
      `AccountExport`/`AccountSessionExport`/`AccountAuditExport`
      schemas. *(2026-06-13; entity spec T-9.)*
- [x] Key rotation (`src/auth`): `AuthKeys` is a **key set** — one
      primary signing key + zero or more additional verify-only public
      keys from `JWT_ADDITIONAL_PUBLIC_KEY_FILES` /
      `JWT_ADDITIONAL_PUBLIC_KEY_PEMS` (unset ⇒ single primary,
      backward-compatible). `sign_access_token` signs with the primary;
      `verify_token` selects by token-header `kid`; the JWKS publishes all
      keys (primary first); unknown `kid` rejected. `load_from(...)` test
      constructor + un-gated unit tests; multi-key contract test in
      `tests/sign_verify_contract.rs`. Operator runbook in §8.4 /
      `config/keys/README.md`. *(2026-06-13; entity spec T-5.)*
- [x] Localized magic-link email (en / cy): dependency-light
      `src/i18n.rs` catalog (`magic_link_email` / `select_locale` /
      `EmailStrings::render`); optional `locale` field on `SignupParams`
      / `MagicLinkParams`; both issuance handlers select the locale and
      `Emailer::send_magic_link` renders it. OpenAPI documents the field;
      anti-enumeration response shape unchanged across locales; Welsh
      Language (Wales) Measure 2011 compliance basis (§12). Un-gated i18n
      + params + mailer-bridge render unit tests + a DB-gated
      anti-enumeration request test. *(2026-06-15.)*
- [ ] Optional Mailpit docker-compose service for realistic dev email.
- [x] Remove the unwired password-era Loco scaffolding (mailer
      `send_welcome` / `forgot_password`, the `welcome` / `forgot`
      template dirs, `users::set_forgot_password_sent` and the password-era
      model tests) now that the decision to retain them is recorded (§5).
      *(Resolved 2026-09-06.)* All four removed from
      `src/mailers/auth.rs` (+ the `welcome`/`forgot` template
      directories), `src/models/users.rs`, and
      `tests/models/users.rs`. `reset_token`/`reset_sent_at`
      columns and `users::find_by_reset_token` (also dead, but not
      named by this task) are deliberately left in place — a schema
      change, not a code-cleanup one. `cargo test --lib` 90/90; the
      DB-gated suite (`scripts/ci-check.sh test-db`) 40/40; `cargo
      clippy --all-targets -- -D warnings` / `cargo fmt --check`
      clean.
- [ ] Add an end-to-end handler test that a `cy` issuance request renders
      the Welsh subject/body through `Emailer::send_magic_link` (the
      current coverage pins the catalog + params + anti-enumeration shape,
      and a DB-free mailer-render unit test, but not the connected
      handler→mailer SMTP path). Needs a mail capture harness.
- [x] **Pivot off JWT-for-sessions → cookie sessions + PASETO v4.public**
      (entity spec §13 T-12; supersedes the RS256 JWT + JWKS model). Per
      [`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md).
      **Landed** (see CHANGELOG `[Unreleased]`), with two deferred
      refinements tracked below:
  - [x] **Sessions + cookie issuance.** Magic-link redemption creates a
        session and sets the
        `__Host-mxi_session` cookie (HttpOnly/Secure/SameSite/`Path=/`);
        `/me` resolves the
        session; signout sets `revoked_at` + clears the cookie. The
        cookie session reuses the existing `sessions` table
        (`sid` = the legacy `jid` column). Transitionally, redemption
        *also* still returns the PASETO in the body until every
        front-end adopts the BFF.
  - [x] **`POST /token` PASETO minting.** Exchanges a valid session for a
        short-lived (~5 min) PASETO **v4.public** (Ed25519, claims as
        §5, footer `kid`); `rusty_paseto` + `ed25519-dalek`
        (`#![forbid(unsafe_code)]` holds).
  - [x] **Ed25519 key publication.** `/.well-known/paseto-keys`
        (`src/controllers/paseto_keys.rs`); Ed25519 seed from
        `TOKEN_PRIVATE_KEY_SEED` / `TOKEN_PRIVATE_KEY_FILE`, built-in
        dev seed otherwise — no committed key files.
  - [x] **Remove RS256/JWKS.** Dropped `src/controllers/jwks.rs`,
        `/.well-known/jwks.json`, RS256 signing + the `Jwks` /
        `Jwk` schemas from OpenAPI; the `jsonwebtoken`/`rsa` stack is
        gone.
  - [x] **CSRF synchroniser token** *(2026-07-05)*. Per-session token
        minted at `verify`, stored in `sessions.data.csrf`, delivered in
        the readable `__Host-mxi_csrf` cookie; `POST /token` requires the
        `X-CSRF-Token` header to match (constant-time) → `403` on
        mismatch; composes with the `Origin` backstop. Legacy sessions
        (no token) skip the check. `src/csrf.rs` + DB-free tests.
  - [x] **Sessions-table reshape (idle/absolute TTLs)** *(2026-07-05)*.
        Migration `…_000008_sessions_ttls` adds `last_seen_at` /
        `idle_expires_at` / `absolute_expires_at` (nullable) + the
        `sessions_active_user` partial index. `is_active` now enforces
        idle + absolute (was revocation-only); `issue` sets the TTLs
        (`AUTH_SESSION_IDLE_TTL_SECS` def 30 m, `AUTH_SESSION_ABSOLUTE_TTL_SECS`
        def 12 h, independent of the token exp); `touch` slides the idle
        window on `/me` (capped at absolute). `sid` rotates per
        magic-link login already. Pure `is_active_at` test. *(The `jid`
        column stays the opaque `sid`; a `sid`-pk rename was judged a
        larger, lower-value migration and deliberately deferred.)*
  - **Acceptance (met):** redemption returns
        `Set-Cookie: __Host-mxi_session`; `POST /token` mints a PASETO a
        verifier built from
        `/.well-known/paseto-keys` accepts; signout sets `revoked_at`; no
        RS256/JWKS path remains; OpenAPI + the cross-crate contract test
        cover PASETO.
- [x] **ABAC sourcing (attrs)** (shared
      [`authorization-attributes.md`](../../../agents/share/authorization-attributes.md)
      §6, rollout step 4; supersedes any per-crate roles/RBAC sketch).
      `users.attributes` JSONB `NOT NULL DEFAULT '{}'` (migration
      `m20220101_000006_users_attributes`) + `sessions.data` JSONB
      (migration `m20220101_000007_sessions_data`); magic-link
      redemption copies the user's attributes into the session
      (`sessions::session_data`); `POST /api/auth/token` (and the
      transitional redemption body) mints the session's attributes into
      the PASETO **`attrs`** claim — `auth::Claims` stays byte-identical
      to `authentication_verifier::Claims` 0.3
      (`#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]`).
      Tolerant `users::attributes_map` parsing (malformed stored values
      are inert, never fail minting); the GDPR account export includes
      `attributes` (subject data); OpenAPI documents `attrs` +
      `attributes` and deprecates `scope`/`roles` for authorization.
      DB-free unit tests (parser, copy round-trip, claim
      serialization, OpenAPI) + two new cross-crate contract tests
      (non-empty `attrs` round-trips; empty `attrs` omitted on the wire
      and still verifies). *(2026-07-05.)*
- [x] **ABAC attribute assignment surface — CLI task** (follow-up to
      the above, per shared authorization-attributes.md §6). The
      `user_attributes` axa task (`src/tasks/attributes.rs`, registered
      in `App::register_tasks`) sets/inspects `users.attributes` for one
      operator-selected user: `cargo run -- task user_attributes
      (email:<addr>|pid:<uuid>) [op:show|set|unset|clear] [key:<name>]
      [values:<v1,v2,…>]`. `set` replaces a key's value list, `unset`
      removes a key, `clear` empties the map, `show` (default) prints it;
      it writes via `users::ActiveModel::set_attributes` (canonicalised
      by `users::attributes_to_value`, the lossless inverse of
      `attributes_map`) and prints a before/after report, logging the
      change via `tracing`. Keys/values are validated as short lowercase
      tokens and the reserved pseudo-attributes `sub`/`email`/`entity`
      are refused. Machine peers get `svc=true` tokens from ops. DB-free
      unit tests pin value parsing, key/value validation, command
      parsing, and the map-mutation ops. *(2026-07-05.)*
  - [x] **HTTP admin API + per-assignment audit** *(2026-07-05)*.
        `GET`/`PUT /api/auth/admin/users/{pid}/attributes`
        (`src/controllers/admin.rs`, mounted in `App::routes`): show /
        replace a user's `users.attributes` from an authenticated caller
        whose own attributes include `access=admin` (bootstrap admin via
        the CLI). `401` no/invalid token; `403` valid non-admin; `404`
        unknown/erased user; `422` on a bad body (keys/values validated
        with the CLI task's `validate_key`/`validate_value` — reserved
        `sub`/`email`/`entity` refused, no empty value lists). Both the
        CLI task and this endpoint now write an **`attributes_assigned`**
        `auth_events` row (`Model::record_attribute_assignment_best_effort`;
        actor = `cli` or the admin's `pid:<uuid>`; attribute values
        omitted from the audit detail). OpenAPI documents both verbs
        (`UserAttributes` / `ReplaceUserAttributes` schemas, `admin`
        tag). DB-free tests: `require_admin` gate, `validate_map`,
        OpenAPI admin-path assertions; DB-gated request tests
        (`tests/requests/admin.rs`): admin replace+show+audit, non-admin
        `403`, missing-token `401`.
  - [x] **Time-bound attribute grants + expiry enforcement (NW-4, NWS-H3)** *(2026-12-02)*.
        Added `attribute_grants` table (migration
        `2026120200000001_attribute_grants`), `models::attribute_grants`
        (`effective_attrs_for_user`, `resolve_expiry`, `expire_due`,
        `AUTH_ADMIN_REQUIRE_EXPIRY`, `AUTH_ADMIN_MAX_GRANT_TTL_SECS`),
        `compliance::attribute_grant_expiry` background sweeper
        (`AUTH_ATTRIBUTE_GRANT_SWEEP_SECS`, default 30 s), session/PASETO
        ceiling clamping (`issue_with_ceiling`, `sign_access_token_with_max_exp`),
        `POST`/`DELETE .../attribute-grants` endpoints + OpenAPI schemas,
        and `user_attributes` grant/sweep CLI args, plus DB-free unit tests
        and DB-gated admin & CLI integration tests (`tests/requests/admin.rs`,
        `tests/tasks/mod.rs`).
  - [x] **SIEM export of `auth_events` via OTLP/HTTP JSON Logs (NW-7, NWS-A6)** *(2026-12-02)*.
        Added `siem_export_cursor` table (migration
        `2026120200000002_siem_export_cursor`), `AuthEvent::after_id` /
        `siem_cursor_get` / `siem_cursor_advance`, and
        `compliance::siem_export` (`AUTH_SIEM_ENDPOINT`,
        `AUTH_SIEM_BEARER_TOKEN_FILE`, `AUTH_SIEM_BATCH_SIZE`,
        `AUTH_SIEM_INTERVAL_SECS`, `AUTH_SIEM_TIMEOUT_SECS`,
        `AUTH_SIEM_ALLOW_INSECURE`), shipping committed `auth_events` with
        their integrity `hash`/`hash_sha3`/`mac` fields to `POST .../v1/logs`
        at-least-once and failing closed on plain `http://` to non-loopback
        hosts unless `AUTH_SIEM_ALLOW_INSECURE=true`. Verified with DB-free
        unit/loopback HTTP tests and DB-gated cursor/retry tests.
  - [x] **SIEM export no longer counts rejected records as delivered (AUD-C8)**
        *(2026-12-04)*. A `2xx` response is read: an OTLP partial success
        advances the cursor and records the batch's `id` range and rejected
        count in `siem_export_rejections`
        (migration `2026120400000002`), counted by
        `auth_siem_rejected_records_total`, never replayed. A body that is not
        an OTLP response retains the cursor, and redirects are not followed.

- [x] **T-13 (S) Adopt the `Accepts-version` header helper.** *(resolved 2026-09-04.)* Per
      [`agents/share/api-versioning.md`](../../../agents/share/api-versioning.md)
      §6 step 6 ("later services adopt the header helper when next
      touched — they already have version-free URLs, so this is
      additive"). This crate's routes (`/api/auth/*`,
      `/.well-known/paseto-keys`, `/api-docs/*`) are already
      version-free, but *(verified: `grep -rn "Accepts-version\|
      resolve_version" src/` returns no hits)* it carries no
      `resolve_version` helper or response-header stamping at all,
      unlike `event`/`worker`/`portfolio`. Add `src/version.rs`
      (`resolve_version(header) -> Result<&'static str, …>` over
      `SUPPORTED_API_VERSIONS = ["1.0"]` / `CURRENT_API_VERSION =
      "1.0"`) and layer a small middleware in `app.rs` next to the auth
      layer that stamps the response `Accepts-version` header and
      returns `406` on an explicitly-unsupported request value.
      Three-part change (this spec + code + tests): unit tests for
      `resolve_version` (no header ⇒ current; supported ⇒ echoed; bare
      major `1` ⇒ aliased to `1.0`; unsupported ⇒ error) plus a
      DB-free request test that a plain `GET /api/auth/audit/recent`
      (with a bearer) echoes `Accepts-version: 1.0`.
      **Acceptance:** `cargo test --lib` green; every `/api/*` response
      carries `Accepts-version`; an explicit unsupported version
      (`Accepts-version: 9.9`) gets `406`.
      - **Resolved.** Added `src/version.rs` (ported from `case`/
        `care-pathway`'s reference implementation) — `resolve_version`
        over `SUPPORTED_API_VERSIONS = ["1.0"]` /
        `CURRENT_API_VERSION = "1.0"`, and `require_version_mw`,
        layered in a new `after_routes` (this crate had none before —
        it is the only router-construction surface, matching every
        other controller-style crate). Versions `/api/auth/*` **and**
        `/api/compliance/*` uniformly (`path == "/api" ||
        path.starts_with("/api/")`); `/.well-known/paseto-keys`,
        `/api-docs/*`, and `/metrics.prom` are exempt. 5 new DB-free
        unit tests in `src/version.rs`. The task text's "DB-free
        request test" line turned out not to be achievable in this
        crate: `tests/requests/*`'s `request()` harness boots a real
        axa `App` (a real Postgres connection) to run at all — *every*
        existing HTTP-level test in this crate is already `#[ignore]`d
        for that reason, with no DB-free exception. The new
        `tests/requests/auth.rs::api_responses_carry_the_accepts_version_header`
        follows that same established, `#[ignore]`d pattern instead of
        forcing an unprecedented DB-free HTTP round trip; it pins the
        header on a `403`, a `406` on an explicit unsupported version,
        and the exemption on `/.well-known/paseto-keys`.

- [x] **T-14 (S) Capture the source IP on sessions and `auth_events`.**
      [`agents/share/auditability.md`](../../../agents/share/auditability.md)
      documents family-wide audit rows as tracking
      `user_id, user_ip_address, user_agent`, and
      [`agents/share/compliance-for-healthcare.md`](../../../agents/share/compliance-for-healthcare.md)
      §2.1 HIPAA §164.312(b) treats audit rows as the record of *who did
      what from where*. *(verified: `grep -rn "ip_address\|user_ip\|
      X-Forwarded-For\|client_ip" src/` returns no hits at all; the
      `sessions` table (`src/migration/m20220101_000002_sessions.rs`)
      has `user_agent` but no IP column, and `auth_events`
      (`src/models/auth_events.rs`) records only `email`/`user_pid`/
      `detail`)* — this crate is the one place in the family that issues
      every session and never records where the request came from.
      Add a nullable `source_ip` column to both `sessions` and
      `auth_events` (migrations), thread the connecting peer address
      (or `X-Forwarded-For`, first hop, behind a documented trust
      boundary) from the controller into `sessions::issue` and
      `AuthEvent::record`, and include it in the GDPR account export
      (`GET /api/auth/account/export`) alongside the existing
      `user_agent`. Spec + code + tests (unit: IP threading is
      captured on issue/record; DB-gated: a signup/magic-link redeem
      round-trip stores a non-null `source_ip`).
      **Acceptance:** DB-gated suite green; `sessions.source_ip` and
      `auth_events.source_ip` are populated on real requests; GDPR
      export includes the field.
      **Resolved.** Used the connecting-peer address via
      `axum::extract::ConnectInfo<SocketAddr>` (the family's `axa`
      already binds `into_make_service_with_connect_info` both in
      production, `axa::app`, and in the `axa::testing`
      request harness — confirmed by reading axa's own source
      rather than assumed — so the DB-gated round-trip test observes a
      real peer address with no extra test-harness wiring). `X-
      Forwarded-For` is a documented follow-up, not implemented: behind
      a reverse proxy the captured address would name the proxy, which
      is honestly scoped rather than silently wrong (added to §16).
      **Superseded.** `source_ip` now comes from `axa::client::ClientAddr`:
      the connecting peer, or, when that peer is listed in `TRUSTED_PROXIES`,
      the rightmost `X-Forwarded-For` entry not written by a listed proxy. A
      caller cannot choose it by sending the header. With `TRUSTED_PROXIES`
      unset, a service behind a proxy records the proxy's address.
      **Deliberately excluded `source_ip` from the `auth_events`
      keyed-integrity pre-image** (`compliance::audit_integrity::
      AuditInput`/`AUDIT_MAC_VERSION`) — that pre-image has no per-row
      version marker, so widening it would make every pre-existing
      row's stored digest unrecomputable and report as tampered on the
      next `/api/compliance/audit/verify`, which would be worse than
      the gap this task closes. `source_ip` is metadata alongside the
      row, the same posture the family already gives
      `sessions.user_agent`. Two new migrations (`m20260906_000001`/
      `m20260906_000002`, one per table, matching this crate's existing
      one-schema-change-per-migration convention). Threaded through
      `signup`, `magic-link` request, `verify` (redeem), `signout`, and
      `DELETE /account` (erasure); also threaded through the admin
      attribute-view/-assignment audit rows (`controllers/admin.rs`)
      for consistency, since the compiler-forced signature change on
      `AuthEvent::record_best_effort` touches those call sites anyway —
      a CLI-issued attribute change (`tasks/attributes.rs`) has no
      request context and records `None`. **Found and fixed in
      passing**: `verify`'s `sessions::Model::issue` call hardcoded
      `user_agent: None` regardless of the request — the column existed
      and was documented as "best-effort user agent captured at
      issuance" since day one, but nothing ever read the header. Fixed
      at the same call site while adding `source_ip`, rather than
      leaving one half of the pair broken next to the other. **Testing:**
      `tests/requests/auth.rs::source_ip_is_captured_on_signup_and_redeem`
      (new, DB-gated) proves a real signup→redeem HTTP round trip
      populates a non-empty `sessions.source_ip` and a `source_ip` on
      every `auth_events` row the flow writes; `account_export_returns_
      the_callers_data` gained an assertion that the export surfaces
      it. Confirmed to fail (reverted the `verify` call site to `None`)
      before restoring the fix. `cargo test --lib` (90/90), the
      DB-gated suite (41/41), `cargo clippy --all-targets -- -D
      warnings`, and `cargo fmt --check` all clean.

- [x] **T-15 (S) Audit admin reads of another user's ABAC attributes.** *(resolved 2026-09-05.)*
      `src/controllers/admin.rs::show_attributes`
      (`GET /api/auth/admin/users/{pid}/attributes`) is admin-gated but
      writes **no** `auth_events` row — only the `PUT` (replace) path
      does, via `Model::record_attribute_assignment_best_effort`.
      *(verified: reading `show_attributes` end-to-end shows it calls
      only `users::Model::find_active_by_pid` +
      `format::json(AttributesResponse::new(&user))`, no audit call;
      `tests/requests/admin.rs::admin_can_replace_and_show_user_attributes`
      asserts an audit row exists only for the replace, not the show)*.
      Per
      [`agents/share/compliance-for-healthcare.md`](../../../agents/share/compliance-for-healthcare.md)
      §2.1 ("recording *mutations only* does not satisfy \[HIPAA
      §164.312(b)\] — reads are activity") and
      [`agents/share/security.md`](../../../agents/share/security.md)
      invariant 5, an admin viewing a *different* user's privilege
      attributes is exactly the read HIPAA's audit-controls provision
      exists for. Add a best-effort `attributes_viewed` (or similar)
      `auth_events` row on `show_attributes`, actor = the admin's
      `pid:<uuid>`, target = the viewed user — mirroring the existing
      `attributes_assigned` shape but with no value payload (attribute
      *values* stay out of the audit detail, as `record_attribute_
      assignment_best_effort` already does). Spec + code + tests
      (DB-gated: a `GET` writes exactly one new audit row of the new
      kind).
      **Acceptance:** DB-gated suite green; a `GET` on the admin
      attributes endpoint leaves an `auth_events` row an operator can
      find via the existing per-subject/system-wide audit endpoints.
      - **Resolved.** Added the `attributes_viewed` `auth_events` kind
        (`src/models/auth_events.rs`) and a
        `record_attribute_view_best_effort` helper mirroring
        `record_attribute_assignment_best_effort`'s shape — target
        subject, no value payload, actor rides in `detail` as
        `pid:<uuid>`. `show_attributes` now calls it after the lookup
        and before responding. Extended the existing
        `admin_can_replace_and_show_user_attributes` DB-gated test
        (rather than adding a parallel fixture) to assert exactly one
        `attributes_viewed` row exists after the `GET`, distinct from
        the `attributes_assigned` row the `PUT` above it already
        asserts. Verified against a real Postgres 18 via
        `scripts/ci-check.sh test-db
        authentication/authentication-service-with-axum`: full
        DB-gated suite passes (41 tests), 0 failed; `cargo test --lib`:
        90 passed (unchanged), 0 failed; `cargo build`/`clippy
        --all-targets -- -D warnings` clean.

- [ ] **T-16 (M) Hash-chain `auth_events` rows (tamper-evident deletion
      detection).** `src/compliance/audit_integrity.rs`'s own doc
      comment states the honest limit: *"Does not detect: a row deleted
      wholesale, or rows reordered. […] Catching deletion needs a hash
      chain plus external-witness checkpoints, which this service does
      not have."* *(verified: `grep -rn "prev_hash\|hash_chain\|
      chained" src/` returns no hits — no chaining column or logic
      anywhere in this crate)*.
      [`agents/share/overview.md`](../../../agents/share/overview.md)
      confirms person, worker, care-pathway, and case already chain
      their audit rows with external-witness checkpoints, but
      authentication-service — the crate whose audit trail records
      *who was granted `access=admin`* — is not one of them. Add a
      `prev_hash`/`hash` pair to `auth_events` (migration), compute the
      chain hash over `(prev_hash, existing MAC pre-image)` on write,
      and extend `GET /api/compliance/audit/verify` to walk the chain
      and report a broken link. Follow
      [`agents/share/runbooks/integrity-activation.md`](../../../agents/share/runbooks/integrity-activation.md)
      for checkpoint storage. Given the size, land it as: (a) the
      chain column + write-path hashing, (b) the verify-endpoint walk +
      report shape, (c) checkpoint storage — each its own spec + code +
      test slice, `CHANGELOG.md` entry per slice.
      **Acceptance:** DB-gated suite green; a test that deletes or
      reorders a row in a chained sequence is detected by
      `GET /api/compliance/audit/verify`; the doc comment's stated
      limitation is removed once true.

- [x] **T-17 (S, 2026-09-19) — `GET /api/auth/me` exposes the caller's
      own ABAC attrs (repo `tasks.md` EV-1 T-28f).** Found while
      implementing portfolio's role-tailored navigation: T-28f's own
      text assumed "the front-end reads the attrs the BFF already gets
      from `/whoami`" — factually wrong, verified by reading
      `src/views/auth.rs`'s `CurrentResponse` and every front-end's
      `src/lib/server/auth.ts`/`config.ts` (`grep -rln "attrs" */*-
      front-end-with-svelte/src/lib/server/*.ts` — no hits anywhere in
      the family); no front-end BFF decodes the PASETO token itself
      (doing so would mean hand-rolling a second PASETO verifier in
      TypeScript, exactly the "vetted crate does the crypto" principle
      this crate's own auth stack exists to honour), so `attrs` was
      never reachable client-side at all. Fixed at the source instead
      of working around it in one front-end: `CurrentResponse` gains
      `attrs` (`user.attrs()` — the **live** `users.attributes`, not
      the PASETO claim's up-to-`TOKEN_EXPIRATION`-stale snapshot, since
      `/me` already does a fresh DB lookup for every other field).
      Additive; every existing caller is unaffected.
      **Verified:** two new unit tests in `src/views/auth.rs`
      (`current_response_carries_the_users_live_attrs`,
      `current_response_attrs_is_empty_not_absent_when_unset`) plus a
      new DB-gated request test,
      `tests/requests/auth.rs::current_user_carries_live_abac_attrs`,
      which deliberately assigns attrs **after** minting the bearer
      token, so a stale-claim implementation would fail it while the
      live-DB-read implementation passes. `cargo test --lib --features
      oidc` 97/97 (+2), `scripts/ci-check.sh test-db` 49/49 (+1) against
      real Postgres, `clippy --all-targets --features oidc -- -D
      warnings` and `cargo fmt --check` both clean.

- [x] **EV-2 (2026-09-18) — Enterprise identity federation: OIDC relying
      party.** Design in
      [`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md)
      §7a (written 2026-09-18, same day). Behind a new `oidc` Cargo
      feature (off by default — a build without it pulls in no extra
      HTTP/JWT stack): `GET /api/auth/oidc/login` (discovery, PKCE +
      state + nonce, redirect) and `GET /api/auth/oidc/callback`
      (authorization-code exchange, ID-token signature + nonce
      verification via the `openidconnect` crate, claim mapping,
      session establishment). Both routes are `404` unless
      `AUTH_OIDC_ISSUER_URL` (and the other three required vars) are
      set — federation stays invisible to a deployment that has not
      opted in, exactly as §7a requires.
      `src/oidc.rs` (`OidcConfig::from_env`, `map_claims` — pure,
      unit-tested) + `src/controllers/oidc.rs` (the HTTP surface,
      reusing `controllers::auth::verify`'s exact session-establishment
      sequence — same `sessions::Model::issue`, same
      `sign_access_token`, same two cookies).
      **Claim mapping** goes through **exactly** the same validation an
      operator's CLI/admin-API attribute assignment does
      (`tasks::attributes::{validate_key, validate_value, vocabulary}`)
      — an IdP claim is no more trustworthy than an operator's typo. A
      claim that fails mapping is skipped and logged, never fatal to
      the sign-in.
      **Provisioning (resolves §7a's open question):** JIT
      auto-provisioning is **off by default**
      (`AUTH_OIDC_JIT_PROVISIONING`) — the safer of the two documented
      leans, since auto-provisioning would let the IdP control account
      creation. A sign-in for an email with no existing account is
      `403`, named and audited (`oidc_sign_in`, detail `no_account`),
      unless the deployment opts in.
      **Fail-closed metadata fetch, mirroring SEC-V1**: discovery and
      the JWKS fetch share one non-redirecting, 10s-timeout HTTP client
      (`redirect::Policy::none()`), the identical MITM-injected-document
      defence `authentication-verifier`'s own boot-time key-set fetch
      already applies.
      **Verified against a real signed ID token, not just
      type-checked**: `tests/requests/oidc.rs` (its own
      `#[cfg(feature = "oidc")]`-gated module in the shared request-test
      binary) serves a minimal stub IdP from a local ephemeral-port
      listener (discovery document, JWKS, token endpoint) and signs its
      ID tokens **ES256** (P-256 ECDSA, a dev-only direct `p256`
      dependency) — deliberately not `RS256`/`jsonwebtoken`, which would
      reintroduce the `rsa` crate this family removed for
      RUSTSEC-2023-0071 (`security.md` §7, 2026-08-21). Six DB-gated
      tests, including the full round trip: login → a real cryptographic
      ID-token exchange and verification → claim mapping lands in
      `users.attributes` → the existing account is found (JIT off) →
      session established, `__Host-mxi_session` cookie set.
      **Decided rather than guessed:**
      1. *SAML 2.0 is explicitly out of scope for this pass* — its
         XML-DSig signature-verification surface is a materially
         different, larger piece of security-critical work than OIDC's
         (where a vetted crate does the cryptography), and warrants its
         own dedicated, carefully-reviewed pass rather than being rushed
         alongside OIDC in the same session. Tracked as the remaining
         half of root `tasks.md` EV-2.
      2. *Claims are read twice from the same already-verified ID
         token* — once through `openidconnect`'s typed, cryptographically
         checked view (subject/email/nonce), once as raw JSON (for the
         deployment's `AUTH_OIDC_CLAIM_MAP`, which names claims the typed
         view has no field for). Both reads decode the identical signed
         bytes; nothing between them is untrusted.
      3. *`GET`, not `POST`, for `/callback`* — this is a browser
         top-level navigation returning from the IdP's own redirect
         (an OAuth2/OIDC authorization-code response), never an XHR/BFF
         call, so it follows the IdP's own required method rather than
         this crate's other endpoints' POST convention.
      **Env vars** — see `AGENTS.md`'s Configuration table:
      `AUTH_OIDC_ISSUER_URL`, `AUTH_OIDC_CLIENT_ID`,
      `AUTH_OIDC_CLIENT_SECRET[_FILE]`, `AUTH_OIDC_REDIRECT_URL`,
      `AUTH_OIDC_CLAIM_MAP[_FILE]`, `AUTH_OIDC_JIT_PROVISIONING`,
      `AUTH_OIDC_REQUIRED_AMR`, `AUTH_OIDC_REQUIRED_ACR` (NW-2: optional
      comma-separated `amr` / `acr` ID-token MFA enforcement; `403` +
      `mfa_required` audit row on failure).
      **Verified:** `cargo test --lib --features oidc` (95/95, +5 pure
      `oidc::` tests), `cargo test --features oidc -- --ignored`
      (DB-gated suite green, +6 new `requests::oidc::*`), `cargo build`/
      `clippy --all-targets --features oidc -- -D warnings` clean,
      `cargo fmt --check` clean, `cargo deny check` clean (no new
      advisory — confirmed the duplicate `reqwest` 0.12/0.13 the
      `oauth2`/`openidconnect` dependency chain pulls in resolves
      without `native-tls`/`openssl` in the lock file either way), and
      the default build (no `oidc` feature) is bit-for-bit unaffected
      (90/90 lib tests, unchanged). `scripts/ci-check.sh`'s
      `extra_test_features_for()` now threads `--features oidc` through
      **both** the plain `test` stage and the DB-gated `test-db` stage
      (the latter previously ignored that function entirely for every
      crate — a real, pre-existing gap, fixed in the same change,
      since without it this whole feature's request-test suite would
      never run in CI at all).
- [x] **EV-2 follow-up (2026-09-19) — fix the OIDC callback's session
      handoff; add the front-end IdP-initiated sign-in link (§7a
      rollout step 3).** The 2026-09-18 landing set
      `__Host-mxi_session` directly on the `/callback` response and
      redirected to `FRONTEND_URL`. That cookie is **host-locked to
      this service's own origin** (`src/cookie.rs`'s `__Host-` prefix),
      and in the reference BFF topology the front end is a *different*
      origin (`:5173` vs. this service's `:5150`) — the cookie never
      reached anywhere the browser would send it back, so a real
      cross-origin deployment's federated sign-in silently failed to
      actually establish a usable session, even though the DB-gated
      test suite was green (it asserted the `Set-Cookie` header on the
      direct same-client response, which is a correct assertion about
      this service's own HTTP contract but does not model a browser
      leaving for a different origin).
      **Fix:** the callback now reuses the existing magic-link bridge
      verbatim — `users::Model::create_magic_link` mints a single-use,
      ~5-minute, hash-at-rest (SEC-A9) token for the verified user, and
      the callback redirects to `{frontend}/verify?token=…` instead of
      setting a session cookie itself. The front end's already-tested
      `/verify` BFF route (a server-to-server `GET
      /api/auth/magic-link/{token}`) performs the actual session
      establishment and cookie re-hosting — the identical mechanism a
      real magic-link sign-in already uses, not a new one. `GET
      /api/auth/oidc/login` also gained an optional `?return_url=`,
      reusing `controllers::auth::{choose_frontend, allowed_frontends,
      default_frontend}` (made `pub(crate)`) so a multi-app deployment's
      federated sign-in lands back on the requesting app rather than
      always the family-wide default — the same allow-listed knob
      `MagicLinkParams::return_url` already gives the magic-link flow.
      See `src/controllers/oidc.rs`'s module doc comment for the full
      "why bridge, not establish directly" reasoning.
      **Trade, documented rather than silently accepted:** the audit
      trail now records the OIDC identity event (`oidc_sign_in`) and
      the generic session-establishment mechanics
      (`magic_link_redeemed`) as two adjacent rows instead of one
      OIDC-named row — correlatable by `pid`/`source_ip`/timestamp.
      **Front end** (`authentication-front-end-with-svelte`): a "Sign
      in with SSO" link on `/signin`, gated on
      `PUBLIC_OIDC_SIGNIN_ENABLED` (this app's own opt-in — unset hides
      it entirely, matching magic link staying the default) and a new
      `/signin/sso` server route that 303-redirects the *browser* (not
      a BFF `fetch` — the OIDC flow needs the browser itself to visit
      the IdP and come back) to this service's `/api/auth/oidc/login`
      with `return_url` set to the front end's own origin. Verified in
      a real browser (Playwright): the link renders with the correct
      text/href, and clicking it drives the 303 chain to
      `{AUTH_API_URL}/api/auth/oidc/login?return_url=…` with the
      correct encoded origin.
      **Verified:** `tests/requests/oidc.rs` grew from 6 to 7 DB-gated
      tests (the round-trip test now drives the full two-hop bridge —
      `/callback` → extract the bridge token from the `Location` header
      → `GET /api/auth/magic-link/{token}` → assert the session cookie
      — plus a new `return_url` test); `cargo build`/`clippy
      --all-targets --features oidc -- -D warnings` clean, `cargo fmt
      --check` clean, `cargo test --lib` 95/95 (`oidc`) and 90/90
      (default, unaffected), `cargo deny check` clean, and the full
      `scripts/ci-check.sh test-db` run against real Postgres, all 7
      OIDC tests green. Front end: `pnpm run check` (0 errors), `pnpm
      exec vitest run` (32/32, +4 new), `pnpm run build`, `pnpm run
      lint` all clean.
- [x] **KC-1 (2026-09-29) — `paseto` Cargo feature (default on).**
      PASETO v4.public issuance is optional: `rusty_paseto` /
      `ed25519-dalek` are optional deps behind `paseto`, which is a
      default feature so default behaviour is byte-for-byte unchanged.
      Without it: no `POST /api/auth/token`, no
      `GET /.well-known/paseto-keys` (both 404), no `token` in the
      magic-link body, and openapi advertises none of them; bearer-gated
      routes authenticate the session cookie (+ CSRF on unsafe methods)
      via `AuthUser`'s alternate impl (`src/auth/session.rs`). No
      `keycloak` feature: this crate federates Keycloak via `oidc`.
      Verified in all four shapes (default / `--no-default-features` /
      `+oidc` / both) for clippy `-D warnings` and `cargo test`; the
      DB-gated request suites that mint bearers are `cfg(feature =
      "paseto")` and stay `#[ignore]`d.
- [x] **EV-2 fix (2026-12-06) — OIDC could not reach an `https`
      provider.** `openidconnect`'s `reqwest` feature brings `reqwest` 0.12
      with no TLS, and no version of the lock file had any, so discovery,
      JWKS and token exchange failed against every real identity provider.
      The stub-provider tests speak `http` on loopback and could not see it.
      The `oidc` feature now turns on `rustls` (the process-default
      provider, system certificates).
      `the_oidc_client_negotiates_the_post_quantum_hybrid` failed before
      the change and passes after; a one-off fetch of a public provider's
      discovery document answered `200`. No sign-in against a real `https`
      provider has been run end to end.
- [x] **EV-2 (2026-09-19) — SAML 2.0 SP evaluated and deferred (not
      merely unscheduled).** Surveyed the Rust SAML ecosystem for a
      crate clearing the same bar `openidconnect` cleared for the OIDC
      half — vetted, actively-adopted, pure Rust, owns the cryptography
      entirely — and found none:
      - **`samael`** (the most mature/starred candidate) verifies
        XML-DSig via a C FFI binding to **xmlsec1**, pulling in
        `openssl` + `libxml2` + `libxslt` and a C toolchain at build
        time. This is exactly the class of dependency this family has
        avoided everywhere else (rustls over openssl,
        `agents/share/rust-axum-stack.md`'s "rustls" constraint; every
        axa crate's `default-features = false` without `auth` to keep
        `rsa`/OpenSSL-adjacent transitive dependencies out,
        `security.md`'s 2026-08-21 update) — a materially larger,
        unaudited-by-us attack surface than any crate this family has
        taken on.
      - **`saml`** (danielkov/saml) is pure Rust, but its `rsa-sha`
        feature — required for interop with the RSA-SHA256 signing
        essentially every real-world IdP uses — depends directly on
        the `rsa` crate: the **exact** crate this family removed
        family-wide on 2026-08-21 for RUSTSEC-2023-0071 (the Marvin
        timing attack, `security.md` §7's "the supply-chain gate is
        green again" entry). It is also pre-alpha (v0.0.1-alpha, 5
        GitHub stars), with no production-readiness or audit claim.
      Hand-rolling XML-DSig verification is not a third option — it is
      precisely the "never hand-roll signature verification" case
      this crate's own OIDC design explicitly avoided by choosing
      `openidconnect`. Implementing SAML SP today would force a real
      regression against one of two already-deliberate security
      decisions (the `rsa` removal or the rustls-only posture) rather
      than a clean rollout step. **Not an implementation gap to be
      filled next session** — see
      `agents/share/authentication-sessions.md` §7a's rollout step 2
      for the full finding and the "revisit if" condition (a new
      pure-Rust SAML crate that avoids `rsa`, or a deployment-specific
      need that justifies reopening the tradeoff as its own
      security-reviewed decision).

## 14. Implementation status

> **Pivot landed.** The code reality is cookie sessions + PASETO
> v4.public (§1, §13 T-12,
> [`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md));
> RS256 JWT + JWKS are removed. The CSRF synchroniser token + origin
> backstop (SEC-A10) and the sessions-table TTL reshape have both
> landed (§13, 2026-07-05); remaining refinements are Mailpit and an
> auto-rotation scheduler (§15).

Done: real Loco scaffold, now plain Axum on axa with **sqlx** and
plain-SQL migrations (§10, 2026-11-08); passwordless magic-link flow; PASETO
v4.public signing (Ed25519); `/.well-known/paseto-keys` key set;
cookie sessions (`__Host-mxi_session`) + `POST /token` session→PASETO
exchange + signout; console magic links; Postgres queue;
green `cargo build`, clippy clean, DB-free unit tests passing;
magic-link request tests (Postgres-gated); peer-service verifier crate
(`../authentication-verifier-rust-crate/`) with a DB-free cross-crate
contract test; per-email rate limiting on magic-link issuance (`429`);
hand-written OpenAPI 3 + Swagger UI; durable `auth_events` audit trail
(`GET /api/auth/audit/recent`); GDPR subject-rights workflow
(`GET /api/auth/account/export`, `GET /api/auth/account/audit`,
`DELETE /api/auth/account` — right of access + soft-delete/anonymise
erasure, `users.deleted_at`); operator-driven **zero-downtime key
rotation** (`AuthKeys` is a primary + additional verify-only key set;
the published key set carries all keys; `verify_token` selects by the
footer `kid`); localized
magic-link email (en / cy via `src/i18n.rs`, optional request `locale`);
**ABAC attribute sourcing** (`users.attributes` → session `data.attrs`
→ PASETO `attrs` claim, per shared authorization-attributes.md §6);
the **assignment surface has landed** — both the `user_attributes` CLI
task and the `access=admin`-gated HTTP admin API, each writing an
`attributes_assigned` audit row (§13); keyed integrity verification
over `auth_events` (`GET /api/compliance/audit/verify`, §6.13);
**OIDC relying-party identity federation** (`oidc` Cargo feature, off
by default — `GET /api/auth/oidc/{login,callback}`, §13 EV-2) as an
alternative front door onto the same session, reached via a
magic-link bridge token rather than a direct cross-origin cookie set
(§13's 2026-09-19 follow-up); the sibling front end's IdP-initiated
"Sign in with SSO" link (§7a rollout step 3) has also landed, opt-in
via `PUBLIC_OIDC_SIGNIN_ENABLED`. Magic link stays the default, and a
deployment can turn it off (`AUTH_MAGIC_LINK_ENABLED=false`, §13 NW-1).
**SAML 2.0 SP is not implemented — evaluated and deliberately deferred**
(§13's 2026-09-19 entry): no Rust crate today clears the "vetted,
pure-Rust, owns the crypto" bar `openidconnect` cleared for OIDC
without reintroducing either the banned `rsa` crate or an
openssl/xmlsec1 C FFI surface.

## 15. Roadmap

v0.1: core magic-link + RS256/JWKS + signout, reworked request
tests, peer-service verifier + contract test, operator-driven key
rotation (multi-key set). **v0.2 (the pivot — landed):**
the human session moved to a `__Host-mxi_session` cookie session,
cross-service auth to **PASETO v4.public** (`POST /token` +
`/.well-known/paseto-keys`), front-ends to the BFF
pattern, and RS256 + JWKS decommissioned — per
[`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md).
This **supersedes** the JWT model. The CSRF synchroniser token +
origin backstop and the sessions-table TTL reshape have both landed;
remaining v0.2 items: Mailpit, an auto-rotation scheduler. v0.3: convert
the sibling services using this as the template
(peers adopt the PASETO `authentication-verifier`); **ABAC** — both
the sourcing side (attributes → session → `attrs` claim) *and* the
operator attribute-assignment surface (CLI task + HTTP admin API) have
landed here; peers enforce via the shared `abac` engine in verifier 0.3
(per shared authorization-attributes.md — authorization is
attribute-based, not a fixed role list).

## 16. Open questions

- Refresh tokens vs. short-lived tokens only? (Post-pivot the human
  session is a cookie session with idle + absolute TTLs; the
  cross-service PASETO is ~5 min and re-minted from the session.)
- Should cross-service revocation propagate to peers (an optional `sid`
  deny-list peers poll) or rely on the short PASETO `exp`? (Lean:
  expiry only — shared §10.)
- Audience model when peers need distinct audiences.
- ~~PASETO library choice~~ — resolved: `rusty_paseto` (+
  `ed25519-dalek`) shipped. Still open: BFF token-exchange
  caching (shared §10).
- ~~**Should `GET /api/compliance/audit/verify` (§6.13) require
  authentication?**~~ — **RESOLVED (PRO-P23, 2026-08-29): yes, gate
  it, but with a plain bearer requirement rather than admin (a
  variant of option (b) below).** Its own source doc comment
  previously (wrongly) claimed it sat behind a blanket
  `AUTH_REQUIRE_AUTH` guard that does not exist here — copied,
  unadapted, from a sibling crate that does have one. The options
  considered were: (a) build a minimal blanket guard for this crate —
  rejected as disproportionate: no other endpoint here uses that
  pattern, every other route is gated per-handler, and one endpoint
  does not justify a new middleware layer; (b) gate this one handler
  the same way `admin.rs` does (`access=admin`) — rejected as
  *stricter than the disclosure warrants*: the report carries no PII
  (row counts and row ids only, unlike `/api/auth/audit/recent`'s
  emails), so demanding the elevated admin attribute would block
  legitimate ops/monitoring callers for no privacy reason; (c) leave
  it open — rejected, because the handler is not cheap: it recomputes
  SHA-256, SHA-3, and (where configured) an HMAC over up to
  `VERIFY_MAX_LIMIT` (10,000) real `auth_events` rows read fresh from
  the database on **every call**, so an unauthenticated caller could
  trigger real CPU + DB load for free — an unauthenticated
  denial-of-service surface even though the boolean-ish output is
  harmless. **Decision: require a valid PASETO bearer (`AuthUser`,
  `401` without one), any authenticated caller** — this removes the
  anonymous-internet abuse (the actual risk) without imposing a
  disclosure-driven restriction the data does not warrant. No
  dedicated additional rate limit was added beyond authentication,
  matching how every other bearer-gated route in this crate is
  protected. Implemented in `src/controllers/compliance.rs`, documented
  in `src/openapi.rs` (`AuditIntegrityReport` schema + the `401`/no-`403`
  contract), and pinned by
  `tests/requests/compliance.rs::{missing_token_is_unauthorized,
  any_authenticated_caller_is_allowed}` plus
  `src/openapi.rs::documents_audit_verify_as_bearer_gated_not_admin_gated`.

## 17. References

- axa — https://axa/
- [`agents/share/authentication-sessions.md`](../../../agents/share/authentication-sessions.md)
  (session + PASETO design — the pivot's source of truth);
  [`agents/share/jwt.md`](../../../agents/share/jwt.md) (the principle).
- PASETO v4 — https://paseto.io/ ; Ed25519 (RFC 8032); RFC 6265bis
  (cookies — `__Host-` prefix, `SameSite`).
- RFC 7519 (JWT), RFC 7517 (JWK), RFC 7518 (JWA / RS256) —
  **decommissioned** model, kept for historical reference.

## 18. Change control

Update this spec in the same PR as any behavioural change. Bump
`CHANGELOG.md` under `[Unreleased]`.
