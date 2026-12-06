# Authentication & sessions — design

How the Main X Index family authenticates users and services **without
using JWTs for sessions**. This operationalises the principle in
[jwt.md](jwt.md) ("JWTs must not be used to keep users logged in — use
cookie sessions") for a *federated* multi-service system, and **supersedes
the RS256-JWT + JWKS access-token model** described in the
`authentication-service`, `authentication-verifier`, and per-service auth
sections (and the `*_REQUIRE_AUTH` / JWKS notes in their specs §13/§15).
It is a design document: it fixes the session model, the cross-service
token, the cookie/CSRF rules, and the rollout, so each crate adopts it
without re-litigating.

## 1. Why change

The previous design issued **RS256 JWT access tokens** from the
authentication-service, published RSA public keys at
`/.well-known/jwks.json`, and had every peer verify bearer tokens
**offline** via the `authentication-verifier` crate. The browser
front-ends held the token in `localStorage` (`mxi_access_token`).

Per [jwt.md](jwt.md): JWTs are designed for very short-lived tokens, not
sessions; "stateless" auth is not securely feasible (you need state
anyway); a JWT carrying a session is strictly worse than a session cookie;
the JWT spec family is distrusted; and tokens must not live in
`localStorage`. This design moves the **session** to a server-side
**cookie session**, and keeps a **short-lived, offline-verifiable
cross-service token** — but as **PASETO v4** (a spec security experts
trust), used only as the brief signed assertion [jwt.md](jwt.md)
explicitly blesses, never as the session itself.

## 2. Goals & non-goals

**Goals**

- The **human session** is a server-side **Postgres-backed cookie
  session** (opaque id in an httpOnly cookie); no token in browser JS.
- **Cross-service / offline** authentication is preserved (no
  per-request introspection hop) via **short-lived PASETO v4 public
  tokens** verified against a published ed25519 public key.
- Passwordless **magic-link** login is unchanged as the *mechanism*; only
  what it establishes changes (a session, not a JWT).
- CSRF protection for cookie-authenticated mutating requests.
- One uniform model across the family; the `authentication-verifier`
  crate stays the single peer-side verification library (now PASETO).

**Non-goals**

- JWT anywhere in the auth path (removed). Existing RS256/JWKS references
  in specs are superseded by this doc.
- Stateless sessions (rejected per [jwt.md](jwt.md)).
- An external session store / cache — sessions live in Postgres
  (the family avoids external brokers; see [axa.md](axa.md)).
- Long-lived bearer tokens — PASETO tokens are ~5 minutes and derived from
  the session.

## 3. The session (source of truth)

Login (magic-link verified) establishes a **server-side session** and sets
a cookie carrying only an **opaque session id**.

### `sessions` table (authentication-service; Postgres)

Reuses [postgresql-sessions-with-jsonb](postgresql-sessions-with-jsonb/index.md).

```sql
CREATE TABLE sessions (
    sid            TEXT PRIMARY KEY,        -- opaque, high-entropy (NOT a JWT)
    user_pid       UUID NOT NULL,
    data           JSONB NOT NULL DEFAULT '{}',  -- roles, scopes, MFA state, …
    created_at     TIMESTAMPTZ NOT NULL,
    last_seen_at   TIMESTAMPTZ NOT NULL,    -- sliding idle window
    idle_expires_at     TIMESTAMPTZ NOT NULL,    -- now() + idle TTL, bumped on use
    absolute_expires_at TIMESTAMPTZ NOT NULL,    -- hard cap, never extended
    revoked_at     TIMESTAMPTZ              -- explicit logout / admin revoke
);
CREATE INDEX sessions_user ON sessions (user_pid) WHERE revoked_at IS NULL;
```

- **Idle + absolute TTLs** — `idle_expires_at` slides on each use;
  `absolute_expires_at` is a hard ceiling. A session is valid iff
  `revoked_at IS NULL AND now() < idle_expires_at AND now() <
  absolute_expires_at`.
- **Rotation** — the `sid` is rotated on privilege change (login,
  step-up auth) to prevent fixation.
- **Revocation is immediate** — logout / admin action sets `revoked_at`;
  because cross-service tokens are short-lived (§5), revoking the session
  stops new tokens and existing ones expire within the window.

### Cookie attributes

```
Set-Cookie: __Host-mxi_session=<sid>; HttpOnly; Secure; SameSite=Lax; Path=/
```

- `HttpOnly` — browser JS can never read it (kills the `localStorage`
  exfiltration class).
- `Secure` + `__Host-` prefix — HTTPS-only, host-locked.
- `SameSite=Lax` for the SSO and the front-end BFF origins (`Strict`
  where no cross-site top-level navigation is needed).

## 4. CSRF

Cookie auth means CSRF protection is mandatory for **state-changing**
requests (safe methods `GET`/`HEAD` are exempt):

- `SameSite=Lax/Strict` is the first line.
- A **synchroniser / double-submit CSRF token** is required on
  `POST`/`PUT`/`PATCH`/`DELETE`: issued per session, sent in a
  non-httpOnly cookie or page payload, echoed in an `X-CSRF-Token` header,
  compared server-side.
- An `Origin`/`Referer` allow-list check backstops it.

## 5. Cross-service authentication — PASETO v4 (public)

Peers must authenticate requests **offline** (the property the JWKS design
gave us), but JWT is out. The replacement is **PASETO v4 `public`**
(Ed25519-signed, asymmetric):

```
browser ──(__Host-mxi_session cookie)──▶ front-end BFF (SvelteKit server)
front-end BFF ──(session → POST /token)──▶ authentication-service
authentication-service ──(PASETO v4.public, exp ~5 min)──▶ BFF
front-end BFF ──(Authorization: Bearer v4.public.…)──▶ entity service
entity service ──verify OFFLINE via published ed25519 public key──▶ ok
```

- **Issuance** — `POST /token` on the authentication-service exchanges a
  valid **session** for a short-lived PASETO. No long-lived token exists.
- **Format** — PASETO **v4.public** (Ed25519). Payload claims mirror the
  old `Claims` shape: `sub` (user pid), `iss`, `aud`, `iat`, `nbf`, `exp`
  (~5 min), `sid` (originating session, for revocation correlation),
  `scope`/`roles`. **Footer** carries `kid` (key id) for rotation.
- **Offline verification** — the authentication-service publishes its
  **Ed25519 public key(s)** at `/.well-known/paseto-keys` (the JWKS
  analog). Peers fetch once at boot (set `<ENTITY>_PASETO_KEYS_URL`;
  fetch failure falls back to the `<ENTITY>_PASETO_KEYS` env key set so
  the peer always boots — implemented in all nine services 2026-07-04),
  hold the key, and verify `signature`/`iss`/`aud`/`exp`/`kid` locally —
  **no per-request hop**, exactly as before, but with a trusted spec.
- **Key rotation** — multiple published keys keyed by `kid`; the footer's
  `kid` selects the verifier key. Rotating keys never requires a shared
  secret.

### `authentication-verifier` crate → PASETO verifier

The crate keeps its role (peer-side, offline, dependency-light) but its
implementation changes from RS256-JWT to **PASETO v4.public**:

- `Verifier::from_paseto_keys_value` / `from_paseto_keys_url` (behind the
  `fetch` feature) replace `from_jwks_value` / `from_jwks_url`.
- It mirrors the same `Claims` struct and verifies `kid`/`iss`/`aud`/`exp`.
- Published to crates.io; embedded by each service's `src/auth.rs`.

## 5.1 Post-quantum posture and algorithm agility

**The token signature is this system's only Shor-vulnerable component.**
Worth stating precisely, because the surrounding pieces are often assumed
to share the exposure and do not:

- **Sessions** are opaque high-entropy ids (§3). No cryptographic
  assumption, so nothing for a quantum adversary to break.
- **The audit chain and record digests** are hash-based
  (`spec/12-compliance.md` §12.4z). Grover costs a square root, not the
  whole thing; there is no Shor-style break for hashes.
- **Cross-service tokens** are PASETO v4.public, signed with **Ed25519**.
  Shor breaks elliptic-curve signatures outright. This is the piece.

**The urgency is lower than for encryption, for a specific reason.**
There is no harvest-now-forge-later threat against a signature: capturing
a token today gains an attacker nothing, because nobody will verify a
2026 token in 2035. An adversary who breaks Ed25519 forges tokens *then*,
not retroactively. With a ~5-minute lifetime the exposure window is five
minutes on the day it happens.

This is the opposite of the argument for storing a second **hash** now
(§12.4z): a digest attests only to content hashed at write time, so the
option to add one expires. A signature carries no such deadline. The
right posture here is therefore **be ready to switch**, not switch now.

### Being ready

The verifier dispatches on each key's declared algorithm rather than
assuming Ed25519 (`authentication-verifier`):

- Keys are held as an enum, so **verification cannot fall through to a
  default**. An unrecognised key lands in a variant carrying no key
  material, and adding an algorithm breaks the match until it is handled
  deliberately.
- A key set may advertise algorithms this build does not implement. Those
  keys are **kept, not dropped**, so a token naming one is refused with
  `UnsupportedAlgorithm` — which tells an operator to upgrade the binary,
  where the previous `UnknownKid` invited a key-set refetch that would
  never have helped.
- `key_count()` counts only *usable* keys, so a health check cannot be
  reassured by keys it cannot verify with; `unsupported_key_count()` and
  `algorithms()` expose a rollout in progress.
- A duplicate `kid` is rejected rather than last-wins, so the verifier's
  answer cannot depend on JSON array order.

Together these make adopting a second algorithm a **key rotation** —
issuer publishes both, verifiers upgrade, old keys withdraw — rather than
a coordinated code migration.

### When the time comes

There is **no post-quantum PASETO**: v4 is current and there is no v5.
Defining a private version would forfeit the reason to use PASETO at all,
which is that it is a vetted, misuse-resistant spec rather than a
construction kit. The realistic paths, in preference order:

1. **Hybrid Ed25519 + ML-DSA-44** (FIPS 204). Survives both a quantum
   break and a flaw in a young lattice scheme. Cost: ~3.5 KB tokens
   against ~250 B today, on every inter-service call — material, but
   inside the ~8 KB header budget typical servers allow.
2. **COSE/CWT with ML-DSA** if the envelope has to change anyway: it has
   registered algorithm identifiers, where a bespoke PASETO variant has
   none.
3. **FN-DSA-512** (Falcon) if size dominates — ~1.1 KB tokens — but FIPS
   206 was still draft when this was written, and its signing path is
   side-channel hazardous. Verification is not, and this family has one
   issuer and many verifiers, so the hazard is containable.

**SLH-DSA** (SPHINCS+) is the most conservative choice and the wrong one
here: at ~7.9 KB per signature it does not fit an `Authorization` header.
It *is* the right choice for anything long-lived and file-shaped — signed
release artifacts or SBOMs (`scripts/build-reproducible.sh`), which
unlike tokens **do** have to verify years later and so do carry the
retroactive-verification problem.

Two options are deliberately not on the list. **v4.local** (symmetric,
genuinely quantum-resistant) reintroduces the shared secret §2 exists to
avoid, and **opaque tokens with introspection** removes the exposure by
removing offline verification — the property this whole design is built
around.

### 5.2 Cross-service smoke test

`scripts/ci-check.sh auth-smoke` (`scripts/auth-smoke-test.py`, both CI
pipelines) boots the authentication service and the organization service
with `ORGANIZATION_REQUIRE_AUTH` on, signs a user in, and requires that
the peer accepts the issued token and answers `401` to none, garbage, a
tampered token, one signed with a key it does not hold, and one for another
audience; a write by a user with no write attribute is `403`. It proves one
peer: every peer shares the verifier, but not its own configuration names.

## 6. Front-end — the BFF pattern (no token in the browser)

The SvelteKit front-ends are independent SPAs per entity. To honour
"no token in JS" with httpOnly cookies *and* cross-origin entity APIs,
each front-end uses its **own SvelteKit server as a Backend-For-Frontend
(BFF)**:

- The **browser** talks only to its front-end's **own origin**, carrying
  the `__Host-mxi_session` cookie (httpOnly, same-site). It never holds a
  token and never calls an entity service directly.
- The **SvelteKit server** (`hooks.server.ts` / `+server.ts` /
  `+page.server.ts`) holds the session, exchanges it for a short-lived
  PASETO (§5), and calls the entity service server-side with that bearer.
- This removes `mxi_access_token` / `localStorage` usage entirely and
  removes cross-origin credentialed-cookie complexity.
- CSRF (§4) protects the browser↔BFF mutating calls.
- **The BFF keeps the session's CSRF token.** `POST /api/auth/token` is
  cookie-authenticated, so it answers `403` unless the token the
  authentication service issued with the session is echoed in
  `X-CSRF-Token`. At sign-in the BFF re-hosts that token (from the
  upstream `__Host-mxi_csrf` `Set-Cookie`) on its own origin, sends it on
  every exchange, including the one sign-out makes, and clears it at
  sign-out. A value the BFF mints itself does not work. In the
  authentication front end the re-hosted cookie is httpOnly; in the other
  front ends it is readable, and doubles as the browser→BFF token.

> This reverses the prior SPA-talks-directly-to-the-API assumption in the
> front-end specs (`event.fetch` + `new ApiClient` with a client-held
> bearer). Pages that mutate now go through a server route; read-only SPA
> pages may still render client-side but fetch via the BFF.

## 7. Magic-link login (unchanged mechanism)

The passwordless email magic-link flow is unchanged as the login
*mechanism*. The difference is the **outcome**: verifying the magic link
now **creates a session row + sets the cookie** (§3) instead of returning
a JWT. The front-end BFF receives the `Set-Cookie`; the browser is logged
in via the session.

## 7a. Enterprise identity federation — SAML 2.0 and OIDC (design, repo `tasks.md` EV-2)

A deployment with its own enterprise identity provider (Okta, Entra ID,
Ping, Keycloak, …) should be able to make that IdP the sign-in path,
without touching anything downstream of §3: the session row, the
cookie, the PASETO issuance, and every peer's offline verification stay
exactly as they are. Federation is an **alternative front door onto the
same session**, not a second authentication model living beside this
one.

### Goals & non-goals

**Goals**

- **SAML 2.0** (SP-initiated, HTTP-POST binding) and **OIDC**
  (authorization-code flow, PKCE) as upstream identity providers to
  `authentication-service`.
- A successful IdP assertion establishes **the same Postgres session**
  (§3) a magic-link verify does — same table, same cookie attributes,
  same idle/absolute TTLs, same rotation-on-privilege-change rule. No
  second session shape to keep in step with the first.
- IdP claims map into `users.attributes` (`authorization-attributes.md`
  §6), gated by the same `AUTH_ATTRIBUTE_VOCABULARY[_FILE]` allow-set
  (`authorization-attributes.md` §12) a CLI/admin-API assignment
  already goes through — an IdP claim is exactly as fallible as an
  operator's typo, and gets the same protection.
- **Magic link stays the default.** Federation is opt-in, configured
  per deployment; a deployment that configures nothing behaves exactly
  as it does today. A deployment that must accept **only** the IdP sets
  `AUTH_MAGIC_LINK_ENABLED=false`: signup and magic-link issuance are
  then not mounted, while the redeem route stays for the bridge below
  (2026-11-20, NHS Wales NWS-A3).

**Non-goals**

- **SAML/OIDC as a peer-to-peer credential.** This section is about how
  a **human** signs in. Service-to-service authentication stays PASETO
  v4.public (§5); an IdP token is never forwarded downstream, and no
  peer ever verifies a SAML assertion or an OIDC ID token directly.
- **Just-in-time provisioning policy** (auto-create a `users` row on
  first federated sign-in vs. requiring a pre-existing account) — an
  open question (below), not fixed by this design.
- **Multiple simultaneous IdPs per deployment** in v1 — one federated
  IdP, configured once; multi-IdP is a natural extension once the
  single-IdP path is proven, not a v1 requirement.

### The flow

```
browser ──(redirect)──▶ deployment's IdP (SAML AuthnRequest / OIDC authorize)
IdP ──(assertion / ID token, back-channel or POST binding)──▶ authentication-service
authentication-service:
  1. verify signature against the IdP's published metadata/JWKS (fetched
     under the SEC-V1 posture — see below)
  2. map the verified claims to attrs, through AUTH_ATTRIBUTE_VOCABULARY
  3. find-or-refuse the user (provisioning policy — open question)
  4. create a session row + set the __Host-mxi_session cookie (§3) —
     identical to a magic-link verify's outcome
authentication-service ──(Set-Cookie)──▶ browser, now signed in
```

From this point everything downstream — `POST /token` (§5), the BFF
pattern (§6), CSRF (§4), the blanket guard (§8) — is unmodified: it
already only ever looks at the session, never at how the session was
established.

### The fail-closed posture on metadata/certificate fetch

An IdP's SAML metadata document or OIDC JWKS is fetched exactly the
way `authentication-verifier` already fetches this service's own
published PASETO keys (`authentication-sessions.md` §5,
[`security.md`](security.md) SEC-V1): **HTTPS-only** (loopback excepted
for local development), a **request timeout**, and a **response-size
cap**. A MITM-injected metadata document is the SAML/OIDC analogue of a
MITM-injected key set, and it gets the identical defence rather than a
bespoke, unaudited one. The fetched document is cached with an
operator-configurable TTL; a refetch failure keeps serving the last
good copy rather than locking out every federated user over a
transient network blip — the same "the service always boots, warn +
keep the last good state" posture `authentication-verifier`'s own key
refresh loop already holds.

### Attribute mapping

A deployment declares a **claim → attribute key** mapping (e.g. the
OIDC `groups` claim → the `dept` attribute, a SAML `Role` attribute
statement → `access`). The mapping is deployment configuration, not
code — this family has no opinion on any IdP's own claim vocabulary.
Every mapped value still passes through
`AUTH_ATTRIBUTE_VOCABULARY[_FILE]` (`authorization-attributes.md`
§12) exactly as a CLI-assigned or admin-API-assigned attribute does: an
unset vocabulary is unrestricted (today's behaviour, unchanged for a
deployment with no vocabulary configured), and a configured one rejects
an unrecognised key or value rather than silently granting nothing.
This is the same reasoning §12 already gives for a human operator's
typo, extended to an IdP's claim, which is no more trustworthy.

### Rollout

1. **This section** — the contract.
2. **The auth-service task** — SAML 2.0 SP + OIDC RP support in
   `authentication-service`, the metadata/JWKS fetch under the SEC-V1
   posture above, the claim-mapping config surface, and the
   session-creation path reusing §3's existing machinery verbatim (no
   new session table, no new cookie).
   **OIDC RP half landed 2026-09-18** — behind a new `oidc` Cargo
   feature (off by default): `GET /api/auth/oidc/login` / `callback`,
   discovery + PKCE + state + nonce, a real ID-token signature + nonce
   verification (the `openidconnect` crate), claim mapping through the
   `AUTH_ATTRIBUTE_VOCABULARY` gate exactly as designed above. **SAML
   2.0 SP is not implemented** — deliberately separated out: its
   XML-DSig signature-verification surface is a materially larger,
   different piece of security-critical work than OIDC's (where a
   vetted crate does the cryptography), so it is tracked as a distinct
   remaining piece of this rollout step rather than rushed alongside
   OIDC in the same pass.
   **Session-handoff fixed 2026-09-19.** The 2026-09-18 landing set
   `__Host-mxi_session` directly on the `/callback` response and
   redirected to `FRONTEND_URL` — but that cookie is host-locked to
   the auth-service's own origin (§3), and in the reference BFF
   topology (§6) the front end is a *different* origin, so the cookie
   never reached anywhere the browser would send it back. Fixed by
   reusing the existing magic-link consume flow (§7) as a **bridge**:
   the callback mints a single-use `create_magic_link` token for the
   verified user and redirects to `{frontend}/verify?token=…` instead
   of setting a session cookie itself; the front end's `/verify` BFF
   route performs the actual session establishment via the same
   `GET /api/auth/magic-link/{token}` a real magic-link sign-in already
   uses. `GET /api/auth/oidc/login` also gained an optional
   `?return_url=`, the same allow-listed per-app knob the magic-link
   endpoints already give (`controllers::auth::choose_frontend`), so a
   multi-app deployment's federated sign-in lands back on the
   requesting app.
   Verified against a real signed ID token from a stub IdP, driving the
   full two-hop bridge end to end (seven DB-gated tests), not just
   type-checked. See `authentication-service`'s own `spec/index.md`
   §13 EV-2 entries for the full account.
   **SAML 2.0 SP evaluated and deferred, 2026-09-19** — not merely
   unscheduled. A survey of the Rust SAML ecosystem found no crate
   clearing the same bar `openidconnect` cleared for OIDC (a vetted,
   actively-adopted, pure-Rust crate that owns the cryptography
   entirely): `samael` (the most mature/starred option) does its
   XML-DSig verification via a C FFI binding to **xmlsec1**, pulling in
   `openssl`/`libxml2`/`libxslt` and a C toolchain — the opposite of
   this family's rustls-everywhere, no-C-crypto-surface posture, and a
   materially larger, unaudited-by-us attack surface than any dependency
   this family has taken on elsewhere. `saml` (danielkov/saml) is pure
   Rust, but its `rsa-sha` feature — needed for interop with the
   RSA-SHA256 signing essentially every real-world IdP uses — depends
   directly on the `rsa` crate, the **exact** crate this family removed
   family-wide on 2026-08-21 for RUSTSEC-2023-0071 (Marvin timing
   attack, `security.md` §7); it is also pre-alpha (v0.0.1-alpha, 5
   GitHub stars) with no production-readiness claim. Hand-rolling
   XML-DSig verification ourselves is worse than either option — it is
   precisely the "never hand-roll signature verification" case the
   OIDC work's own design explicitly avoided. No option satisfies
   "vetted crate, pure Rust, doesn't reintroduce a banned dependency"
   simultaneously today, so implementing SAML SP now would force a
   real regression against one of two already-deliberate, documented
   security decisions (SEC-I1's `rsa` removal or the rustls-only
   posture) rather than a clean rollout step. **Revisit if**: a new
   pure-Rust SAML crate emerges that avoids `rsa` (e.g. by supporting
   `ring`/`rustls`-backed RSA verification, or ECDSA-only interop
   becomes viable), or a deployment's specific need makes the tradeoff
   worth reopening as its own security-reviewed decision rather than a
   default rollout step.
3. **Front-ends** — an IdP-initiated sign-in link alongside the
   existing `/signin` magic-link form; no BFF change, since the
   federated flow still ends at the same `Set-Cookie`. **Landed
   2026-09-19** in `authentication-front-end-with-svelte`: a "Sign in
   with SSO" link on `/signin`, opt-in per deployment via
   `PUBLIC_OIDC_SIGNIN_ENABLED`, and a `/signin/sso` server route that
   redirects the *browser* (not a BFF `fetch` — this hop needs the
   browser itself to visit the IdP) to the auth service's
   `/api/auth/oidc/login`. Verified in a real browser.

### Open questions

- ~~**Just-in-time provisioning.**~~ — RESOLVED for the OIDC RP
  (2026-09-18): `AUTH_OIDC_JIT_PROVISIONING`, deployment-configurable,
  **default off**. A sign-in for an email with no existing account is
  `403`, named and audited, unless a deployment opts in — the safer
  lean this question always favoured, now the actual shipped default
  rather than a documented intention. SAML SP will adopt the identical
  flag/default once implemented.
- **Single logout (SLO).** SAML defines a logout flow that can span
  multiple service providers; whether this family's single BFF-per-app
  topology needs it, or whether the existing per-session revoke (§3) is
  sufficient, is unresolved.
- **Metadata refresh cadence.** A fixed TTL vs. honouring the IdP
  metadata document's own `validUntil`/`cacheDuration` hints — unresolved,
  parallel to `authentication-verifier`'s own still-open key-refresh
  cadence questions.

## 8. Blanket enforcement

[jwt-enforcement.md](jwt-enforcement.md) is updated in lockstep: the
coordinated blanket `/api/*` guard now requires a **valid PASETO token**
(service-to-service) or a **valid session** (BFF/browser), not a JWT. The
`*_REQUIRE_AUTH` env flag and roll-out semantics are unchanged; only the
credential it checks changes.

## 9. Rollout / migration

1. **Sessions.** Add the `sessions` table + cookie issuance to the
   authentication-service; magic-link verify creates a session (§3, §7).
2. **PASETO issuance.** Add `POST /token` (session → PASETO v4.public) and
   publish `/.well-known/paseto-keys`; keep JWKS temporarily for overlap.
3. **Verifier.** Ship `authentication-verifier` PASETO support
   (`from_paseto_keys_*`), same `Claims`; peers add it alongside JWT.
4. **Peers flip.** Each service switches `src/auth.rs` to verify PASETO;
   `*_REQUIRE_AUTH` semantics unchanged. Remove JWT/JWKS once all peers
   verify PASETO.
5. **Front-ends.** Introduce the BFF (§6); remove `mxi_access_token` /
   `localStorage`; add CSRF. Browser holds only the httpOnly cookie.
6. **Decommission JWT.** Drop RS256 signing, JWKS, and all JWT references
   once no peer or front-end depends on them.

## 10. Open questions

- **Token-exchange caching at the BFF** — cache the minted PASETO for its
  ~5-min lifetime per session vs mint per outbound call? (Lean: cache to
  expiry.)
- ~~**PASETO library**~~ — RESOLVED: `rusty_paseto` 0.10
  (`default-features = false`, `v4_public` + `serde_json`) is in
  production use in the verifier crate and every service, compatible
  with `#![forbid(unsafe_code)]`.
- ~~**Session store sharing**~~ — RESOLVED: no peer reads `sessions`.
  All nine services verify the PASETO offline (env or boot-fetched key
  set); none takes a database dependency on the auth service.
- ~~**CSRF token transport**~~ — RESOLVED: a **synchroniser token**
  stored server-side in the session, delivered in a readable
  `__Host-mxi_csrf` cookie, and echoed in the `X-CSRF-Token` header
  (constant-time compared) on `POST /api/auth/token`. Landed 2026-07-05
  (`authentication-service` `src/csrf.rs`).
- ~~**Sessions-table reshape**~~ — DONE (idle/absolute TTLs +
  `last_seen_at` + active-session partial index; idle-slide on `/me`;
  `is_active` enforces both). The `jid` column stays the opaque `sid`
  (a `sid`-pk rename was judged lower-value and deferred).
- **Immediate cross-service revocation** — rely on the ~5-min PASETO
  expiry, or add an optional `sid` deny-list peers poll? (Lean: expiry
  only; add deny-list if a hard-revoke SLA appears.)
