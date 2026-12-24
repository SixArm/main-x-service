# Environment variable reference

Every environment variable a Main X Index service reads at runtime, for
the twelve crates under `agents/share/overview.md`: the ten entity
registries (person, worker, place, thing, event, course, organization,
care-pathway, case, portfolio), authentication-service, and
link-graph-service. Grounded in `std::env::var` call sites and the
`axa::config` defaults each crate states in `src/app.rs`, last
re-verified 2026-08-30 — not in prior docs, several of which had
drifted (see §7).

This is a **reference**, not a tutorial. For how these variables fit
together operationally, see [`axa.md`](axa.md) (the configuration
mechanism), [`jwt-enforcement.md`](jwt-enforcement.md) (the activation
gate), [`authorization-attributes.md`](authorization-attributes.md)
(ABAC), [`authentication-sessions.md`](authentication-sessions.md)
(PASETO), [`event-bus.md`](event-bus.md) (the durable bus), and
[`cross-service-linking.md`](cross-service-linking.md) (link-graph).
`examples/compose/` shows a working set of these values end-to-end.

**Out of scope:** contact-relationship-management, content-management-
system, patient-flow, and workforce-planning-management (the four
consumer apps) follow the same `<ENTITY>_*` shape under their own
prefixes (`CRM_`, `CMS_`, `PATIENT_FLOW_`, `WPM_`) but are not swept
here — file a follow-up if this doc needs to cover them too.

## 1. Two independent config paths — read this first

**Every crate** (all twelve) boots through **axa's configuration**
(`axa::config`), which reads `DB_URL`, `PORT`, `HOST`, and the
`DB_*`/`SMTP_*` variables in §2 from the environment, with each
service's defaults stated in code in `src/app.rs`. There are no config
files; the variable names are listed in the `axa::config` rustdoc.

**Six of them** — person, worker, place, thing, event, course, the
older "person-style" layout (`agents/share/architecture.md`) — **also**
run a second, independent `Config::from_env()` (`src/config/mod.rs`)
for their own `AppState`, with its **own** `SERVER_PORT`/`DB_URL`
reads (§3). The two paths can disagree — e.g. axa binds the
Axum server on `PORT` while these six crates' own state-config also
reads `SERVER_PORT` for a value that, in the shipped Dockerfiles, only
matters to code paths outside the axa-served router. Don't assume
setting one env var reconfigures both surfaces in these six crates;
check which path the behaviour you're changing actually goes through.

## 2. axa configuration variables (all twelve crates)

Read by `axa::config` (the shape below is the same
default value only for entries the family agrees on — course and
link-graph both have documented one-off defaults, called out in the
table).

| Variable | Default | Effect |
|---|---|---|
| `DB_URL` | **none in production** (boot fails if unset); dev/test default to `postgres://localhost/<entity>_service_{development,test}` | `database.uri` (and `queue.uri`, where the crate uses the Postgres-backed job queue) |
| `DB_ALLOW_INSECURE` | `false` | Lets production reach a database without demanding TLS, for a network that protects its own traffic. Otherwise `DB_URL` must set `sslmode` |
| `TRUSTED_PROXIES` | unset | **Set it in production behind a proxy.** Comma-separated addresses or CIDR ranges of the proxies in front of the service. `X-Forwarded-For` is believed only from these, reading from the right, and audit rows take the client's address from the result (`axa::client::ClientAddr`). Unset, the header is ignored and every row records the proxy's address. A list with any bad entry trusts none. Person and worker read it for gRPC as well. There is no safe default, because the value is each deployment's own |
| `RATE_LIMIT_PER_MINUTE` | unset (off) | Requests one client may make per minute before `429` (`axa::ratelimit::by_client`, `src/client_limits.rs`, every service). A client is the address axa resolved, so behind a proxy `TRUSTED_PROXIES` must list it or every client shares one limit. Each process counts for itself. Anything but a whole number above zero stops the service at boot |
| `CURSOR_KEY` | **none in production** (boot fails if unset); elsewhere a random key per process | person, worker, organization, care-pathway, case, place, thing, event and course: the secret that signs `?cursor=` on list and search (`axa::cursor_pagination`, `src/cursor_key.rs`). At least 32 bytes, e.g. `openssl rand -base64 48`, and **the same on every replica**, or a cursor from one is a `422` on the next. Rotating it makes every cursor in flight a `422`, so a client restarts from the first page. See [restful.md](restful.md) §Pagination |
| `LOCKOUT_AFTER_FAILURES` | unset (off) | `401`s one client may earn in fifteen minutes before `429` (`axa::ratelimit::lock_out_failures`), so guessing a credential is slowed and ordinary use is not. Same client, process and boot rules as `RATE_LIMIT_PER_MINUTE` |
| `<P>_AUDIT_ADDRESS_RETENTION_DAYS` | `7` | person, worker, and authentication (`AUTH_`): days a client address stays on an audit row or session before a sweep removes it. `0` keeps nothing past the next hourly sweep. Anything but a whole number stops boot. The row and its hash chain stay. |
| `PORT` | `8080` (person, worker, place, thing, event) · `8084` (course) · `5150` (organization, care-pathway, case, portfolio, authentication) · `5160` (link-graph) | `server.port` |
| `HOST` | `http://localhost` | `server.host` |
| `DB_CONNECT_TIMEOUT` | `5000` (ms) | How long a request waits for a pooled connection before it fails. Every service |
| `DB_IDLE_TIMEOUT` | `600000` (ms) | How long an idle pooled connection stays open. Every service |
| `DB_MIN_CONNECTIONS` | `2` in production, `1` elsewhere | Pool floor, never above the ceiling. Every service |
| `DB_MAX_CONNECTIONS` | `20` in production; elsewhere `5` (person, worker, place, thing, event, course) or `1` | Pool ceiling, per process. Every service |
| `SMTP_HOST` / `SMTP_PORT` | `localhost` / `587` | Mailer transport — organization, care-pathway, case, portfolio, authentication only (person/worker/place/thing/event/course/link-graph disable mail or have no mailer block at all) |
| `SMTP_USER` / `SMTP_PASSWORD` | `""` / `""` | Mailer auth — same five crates. |

## 3. Person-family `Config::from_env()` (person, worker, place, thing, event, course only)

A second, independent config surface these six crates alone read,
via `dotenvy::dotenv()` best-effort plus `std::env::var` in
`src/config/mod.rs`. A malformed **typed** value here (e.g.
`SERVER_PORT=not-a-number`) is a boot error, not a silently-ignored
default.

| Variable | Default | Effect |
|---|---|---|
| `DB_URL` | `postgres://localhost/<entity>_service` | `database.url` on this crate's own `AppState` — a second, separate consumer of the same var name as §2 |
| `DATABASE_MAX_CONNECTIONS` | `10` | Pool ceiling (this surface) |
| `DATABASE_MIN_CONNECTIONS` | `2` | Pool floor (this surface) |
| `SERVER_HOST` | `0.0.0.0` | Bind host (this surface) |
| `SERVER_PORT` | `8080` | Bind port (this surface — distinct from §2's `PORT`) |
| `GRPC_PORT` | `50051` | gRPC listener (person, worker, event only carry a live gRPC stub) |
| `SEARCH_INDEX_PATH` | `./data/search_index` | Tantivy index directory |
| `SEARCH_CACHE_SIZE_MB` | `512` | Tantivy cache budget |
| `SEARCH_SYNC_INTERVAL_MS` | `1000` | person, worker, event, place, thing, course: search catch-up interval; `0` turns it off |
| `SEARCH_SYNC_BATCH_SIZE` | `200` | person, worker, event, place, thing, course: catch-up rows per page; at least 1 |
| `ORGANIZATION_SEARCH_SYNC_INTERVAL_MS` | `1000` | organization: search catch-up interval; `0` turns it off |
| `ORGANIZATION_SEARCH_SYNC_BATCH_SIZE` | `200` | organization: catch-up rows per page; at least 1 |
| `CARE_PATHWAY_SEARCH_SYNC_INTERVAL_MS` | `1000` | care-pathway: search catch-up interval; `0` turns it off |
| `CARE_PATHWAY_SEARCH_SYNC_BATCH_SIZE` | `200` | care-pathway: catch-up rows per page; at least 1 |
| `CASE_SEARCH_SYNC_INTERVAL_MS` | `1000` | case: search catch-up interval; `0` turns it off |
| `CASE_SEARCH_SYNC_BATCH_SIZE` | `200` | case: catch-up rows per page; at least 1 |
| `MATCHING_THRESHOLD` | `0.85` (`0.7` in some crates' own docs — check the crate) | Probabilistic match cutoff |
| `OTLP_SERVICE_NAME` | `<entity>-service` | OTel `service.name`, read by `axa::opentelemetry` in every service that exports (see [`rust-tracing-opentelemetry-stack.md`](rust-tracing-opentelemetry-stack.md)) |
| `OTLP_ENDPOINT` | unset (export off) | OTLP/gRPC collector URL. Unset or blank turns export off; it was on, to `http://localhost:4317`, until 2026-11-07. Must be `https` or loopback unless `OTLP_ALLOW_INSECURE` is set |
| `OTLP_ALLOW_INSECURE` | off | `true`, `1`, `yes`, or `on` allows plain `http` to a remote collector. Without it such an endpoint stops the service at boot, because spans carry what the logs do |
| `RUST_LOG` | `info` | Log level — also read directly by `tracing_subscriber` itself in every crate, not just this config struct |
| `STREAMING_BROKER_URL` | `localhost:9003` | Legacy broker-URL field predating the durable-bus `FLUVIO_ENDPOINT` (§5) — check which your change actually needs |
| `STREAMING_TOPIC` | `<entity>-events` | Legacy topic field, same caveat |

## 4. Auth: PASETO verification + ABAC (all ten entity services + link-graph)

Every one of these is prefixed by the crate's own token (§6). Not
present on authentication-service, which **issues** rather than
verifies (its own vars are in §8).

| Pattern | Default | Effect |
|---|---|---|
| `<P>_REQUIRE_AUTH` | **off** (falsy/unset); truthy = `1`/`true`/`yes`/`on`, case-insensitive | Blanket bearer-auth enforcement. Read **once**, cached in a `OnceLock` — changing it needs a restart. [`jwt-enforcement.md`](jwt-enforcement.md) |
| `<P>_PASETO_KEYS` | `{"keys":[]}` (rejects every token) | Inline JSON PASETO public-key set |
| `<P>_PASETO_KEYS_URL` | unset ⇒ the env-built verifier stands | Fetch authentication-service's published key set at boot; **wins** over `_PASETO_KEYS` on success, falls back to it on failure (the service always boots) |
| `<P>_PASETO_KEYS_REFRESH_SECS` | `3600`; `0` disables the refresh loop | Key-rotation poll interval, only meaningful with `_PASETO_KEYS_URL` set |
| `<P>_TOKEN_ISSUER` | `authentication-service` | Expected `iss` claim |
| `<P>_TOKEN_AUDIENCE` | `main-x-service` | Expected `aud` claim |
| `<P>_ABAC_POLICY` | built-in default policy | Inline JSON policy (wins over `_FILE`) |
| `<P>_ABAC_POLICY_FILE` | unset ⇒ inline/built-in policy | Policy file path; also enables a 15 s mtime-poll hot-reload watcher |

[`authentication-sessions.md`](authentication-sessions.md) §5 and
[`authorization-attributes.md`](authorization-attributes.md) are the
design docs behind this table.

## 5. Durable event bus (all ten entity services; not link-graph, not authentication)

| Pattern | Default | Effect |
|---|---|---|
| `<P>_EVENT_TRANSPORT` | `memory` (unset or unrecognised) | `memory` vs `outbox` transport. `outbox` also makes the mutation's audit write fail-closed inside the same transaction |
| `<P>_EVENT_RELAY` | off | Run the outbox → sink relay loop |
| `<P>_EVENT_RELAY_INTERVAL_SECS` | `5`, floored at `1` | Relay poll interval |
| `<P>_EVENT_RETENTION_DAYS` | `7` | Outbox row retention (Phase-3 cleanup) |
| `<P>_FLUVIO_ENDPOINT` | unset/blank ⇒ `LoggingSink` (no real broker); **set without the crate's `fluvio` Cargo feature ⇒ refuses to start the relay** (logged error, not a silent no-broker fallback) | Real-broker relay sink. A broker not on loopback needs `<P>_FLUVIO_TLS_DOMAIN`, `_TLS_CA_FILE`, `_TLS_CERT_FILE` and `_TLS_KEY_FILE` (all four), or `<P>_FLUVIO_ALLOW_INSECURE=true`; the same for `LINK_GRAPH_`. [event-bus.md](event-bus.md#fluvio-connection-security) |
| `<P>_EVENT_TOPIC` | `mxi-<entity>-events` — **except portfolio, which publishes to `mxi-plan-events`** (the entity's actual streaming/topic token is `plan`, not `portfolio` — see `overview.md`'s dual-ENTITY-constant note) | Publish topic |

[`event-bus.md`](event-bus.md) is the design doc.

## 6. Prefix table — and where it is NOT what you'd guess

| Crate | Prefix | Note |
|---|---|---|
| person | `PERSON_` | |
| worker | `WORKER_` | |
| place | `PLACE_` | |
| thing | `THING_` | |
| event | `EVENT_` | **Doubles up**: `EVENT_EVENT_TRANSPORT`, `EVENT_EVENT_RELAY`, `EVENT_EVENT_RELAY_INTERVAL_SECS`, `EVENT_EVENT_RETENTION_DAYS`, `EVENT_EVENT_TOPIC` are correct as written — the crate prefix `EVENT_` composes with the pattern's own `EVENT_*` name. Do not "fix" these to single `EVENT_` in a future edit. |
| course | `COURSE_` | |
| organization | `ORGANIZATION_` | |
| care-pathway | `CARE_PATHWAY_` | |
| case | `CASE_` | |
| portfolio | `PROJECT_PORTFOLIO_MANAGEMENT_` | **Except** the integrity-MAC family (§9), which uses `PORTFOLIO_INTEGRITY_MAC_*` — a real, standing inconsistency, not a typo to silently correct without checking `src/compliance/mac.rs`'s `KeyConfig::new(..., "PORTFOLIO")` call first. |
| authentication | *(unprefixed)* `TOKEN_*` / `AUTH_*` | See §8 |
| link-graph | `LINK_GRAPH_` | Per-entity vars additionally suffix an entity token (§7): `LINK_GRAPH_RECONCILE_URL_<ENTITY>`, `LINK_GRAPH_PROBE_URL_<ENTITY>`, `LINK_GRAPH_SUGGEST_URL_<ENTITY>` (T-31, only `PERSON`/`WORKER` in use). Those tokens are `PERSON`, `WORKER`, `ORGANIZATION`, `CASE`, `PLACE`, `THING`, `EVENT`, `COURSE`, `COURSEINSTANCE` (no underscore), `CARE_PATHWAY` (with one) — the uppercased `EntityType::as_str()` from the shared `entity-ref` crate, not the service's own compose/topic prefix. |

## 7. Link-graph — consumption, reconciliation, probing

Beyond §4's auth set (`LINK_GRAPH_REQUIRE_AUTH`, `_PASETO_KEYS[_URL]`,
`_ABAC_POLICY[_FILE]`, `_TOKEN_ISSUER`/`_AUDIENCE`):

| Variable | Default | Effect |
|---|---|---|
| `LINK_GRAPH_FLUVIO_ENDPOINT` | unset ⇒ no bus consumption at all | Broker the consumer reads all ten entity topics from |
| `LINK_GRAPH_PROCESSED_EVENTS_RETENTION_DAYS` | `7` | `processed_events` dedup-table retention |
| `LINK_GRAPH_PROCESSED_EVENTS_PURGE_INTERVAL_SECS` | `3600`, floored at `1` | Purge loop period |
| `LINK_GRAPH_RECONCILE_SECS` | `300`; must be `> 0` | Reconciliation pass period |
| `LINK_GRAPH_RECONCILE_URL_<ENTITY>` | unset ⇒ that entity is not reconciled | That entity's bulk `/links` pull URL. Only **person** and **case** have a live bulk endpoint to point this at today (`cross-service-linking.md` §11) |
| `LINK_GRAPH_RECONCILE_TOKEN` | unset ⇒ **any non-loopback `_RECONCILE_URL_*` is refused** (SEC-B7) | Bearer token sent on reconcile pulls — must be a real PASETO the target service's own guard accepts, not an arbitrary shared secret, once that service has `<P>_REQUIRE_AUTH` on |
| `LINK_GRAPH_PROBE_URL_<ENTITY>` | unset ⇒ that entity is not probed | By-id presence-probe URL template containing a literal `{id}` |
| `LINK_GRAPH_LAZY_VERIFY` | off | Verify-on-read for endpoints not yet covered by the durable bus |
| `LINK_GRAPH_SUGGEST_URL_PERSON` | unset ⇒ the suggestion job (T-31) does not start | Person's **collection base** URL (e.g. `http://host/api/persons`) — doubles as both the fetch source (`GET {url}?limit=&offset=`, person's database-backed list endpoint — corrected from an earlier `search?q=*` approach after a live check found the Tantivy index could drift from the database, see `spec/13-tasks.md` T-31) and the write target (`{url}/{id}/links`), since person is this job's sole write target |
| `LINK_GRAPH_SUGGEST_URL_WORKER` | unset ⇒ the suggestion job does not start (even with `_URL_PERSON` set) | Worker's collection base URL (e.g. `http://host/api/workers`), used **only** to fetch — never to write. Not part of OQ-9(c)'s literal pinned set; added because the job cannot produce a candidate without also reading worker's collection, named to match this section's own `_URL_<ENTITY>` convention |
| `LINK_GRAPH_SUGGEST_TOKEN` | unset ⇒ **any non-loopback `_SUGGEST_URL_*` is refused** (SEC-B7, same rule as `_RECONCILE_TOKEN`) | Bearer sent on every suggestion-job call (both fetches **and** the POST) — a **dedicated** token, not `LINK_GRAPH_RECONCILE_TOKEN`, since this job writes while reconcile only reads |
| `LINK_GRAPH_SUGGEST_SECS` | `3600`; must be `> 0` | Suggestion pass period — coarser than `_RECONCILE_SECS`'s 300s default because this job does real `O(pairs)` scoring work, not a cheap diff |
| `LINK_GRAPH_SUGGEST_MAX_CANDIDATES` | `50`; unset/zero/unparseable falls back to the default | (T-33, OQ-9(d)) Same-block comparisons per person anchor within one pass — mirrors `BatchDeduplicationRequest::max_candidates`'s default and per-anchor `.take()` semantics exactly (`person-service-with-axum/src/models/review_queue.rs`) |
| `LINK_GRAPH_SUGGEST_MAX_EDGES_PER_RUN` | `200`; unset/zero/unparseable falls back to the default | (T-33, OQ-9(d)) Caps how many suggestions one pass `POST`s; when the candidate count exceeds this, only the highest-confidence survivors are sent — the rest are simply found again next pass (the fetch is idempotent) |

[`cross-service-linking.md`](cross-service-linking.md) is the design doc.

## 8. authentication-service — the one crate with its own vocabulary

Unprefixed, because this crate issues tokens rather than verifying
siblings' — there is no `<P>_` pattern to fit into.

| Variable | Default | Effect |
|---|---|---|
| `TOKEN_PRIVATE_KEY_SEED` | falls through to `_FILE`, then a built-in dev seed | Inline base64url 32-byte Ed25519 signing seed |
| `TOKEN_PRIVATE_KEY_FILE` | — | File holding the same seed |
| `APP_ENV` / `RUST_ENV` | — | Either `== production` **refuses** the dev-seed fallback outright (SEC-A1 fail-closed) — a production deploy that forgets the real seed does not boot, rather than silently signing with a public value |
| `TOKEN_ADDITIONAL_PUBLIC_KEYS` | none | Comma-separated base64url verify-only public keys, for rotation overlap |
| `TOKEN_ISSUER` | `authentication-service` | Issued `iss` |
| `TOKEN_AUDIENCE` | `main-x-service` | Issued `aud` |
| `TOKEN_EXPIRATION` | `300` s | Issued-token lifetime |
| `AUTH_SESSION_IDLE_TTL_SECS` | `1800` (30 min); must be `> 0` | Sliding idle session TTL |
| `AUTH_SESSION_ABSOLUTE_TTL_SECS` | `43200` (12 h) | Hard session ceiling, never extended |
| `AUTH_ALLOWED_FRONTENDS` | empty ⇒ only `FRONTEND_URL` | Comma-separated exact-origin allow-list for a magic-link `return_url` (open-redirect guard) |
| `FRONTEND_URL` | `http://localhost:5173` | Default magic-link base URL |
| `AUTH_ALLOWED_ORIGINS` | unset ⇒ permissive in dev, **warns** (does not fail closed) in production | CSRF/origin backstop on `POST /token`; when set, a non-matching `Origin` is rejected outright (SEC-A10) |
| `AUTH_ATTRIBUTE_VOCABULARY` | unrestricted | Inline JSON allow-set of attribute keys→values for the operator attribute-assignment surfaces |
| `AUTH_ATTRIBUTE_VOCABULARY_FILE` | — | Path form; inline wins |
| `AUTH_MAGIC_LINK_ENABLED` | `true` | `false` removes magic-link signup and issuance (`404`), for an instance whose only sign-in is the IdP; redeem stays for the OIDC bridge. Any value but `true`/`false`/`1`/`0` stops boot, as does `false` without a complete `AUTH_OIDC_*` configuration |
| `AUTH_OIDC_ISSUER_URL` | unset ⇒ OIDC federation dormant (needs the `oidc` cargo feature) | OIDC provider issuer, e.g. a Keycloak realm URL; discovery is `{issuer}/.well-known/openid-configuration` |
| `AUTH_OIDC_CLIENT_ID` | — | This service's registered OAuth2 client id |
| `AUTH_OIDC_CLIENT_SECRET_FILE` | — | File holding the client secret; outranks `AUTH_OIDC_CLIENT_SECRET` |
| `AUTH_OIDC_CLIENT_SECRET` | — | Inline client secret |
| `AUTH_OIDC_REDIRECT_URL` | — | This service's callback (`…/api/auth/oidc/callback`), exactly as registered at the provider |
| `AUTH_OIDC_CLAIM_MAP` / `_FILE` | none | JSON claim-name → ABAC attribute key; top-level string or string-array claims only; `_FILE` wins. A sign-in replaces the user's attributes, and revokes their sessions, only if that changes them; a map with no usable attribute key refuses the sign-in (`500`) |
| `AUTH_OIDC_JIT_PROVISIONING` | off | `1`/`true` auto-creates an account on a first federated sign-in; default answers `403` |

Front-end side (each SvelteKit app, not the service): `PUBLIC_OIDC_SIGNIN_ENABLED=true`
shows the "Sign in with SSO" link. In authentication-front-end,
`PUBLIC_MAGIC_LINK_SIGNIN_ENABLED=false` hides the email form and sign-up,
to pair with `AUTH_MAGIC_LINK_ENABLED=false`. Setup end to end:
[`runbooks/keycloak-sso.md`](runbooks/keycloak-sso.md).

[`authentication-sessions.md`](authentication-sessions.md) is the
design doc for the token/session vars;
[`authorization-attributes.md`](authorization-attributes.md) §6 for
`AUTH_ATTRIBUTE_VOCABULARY*`.

## 8a. Optional Keycloak bearer acceptance (any service built with `--features keycloak`)

Every value below is per service, with the service's own prefix
(`ORGANIZATION_`, `PERSON_`, …). All ignored unless the service was built
with the `keycloak` cargo feature; `<PREFIX>_KEYCLOAK_URL` unset ⇒ off.

| Variable | Default | Effect |
|---|---|---|
| `<PREFIX>_KEYCLOAK_URL` | unset ⇒ Keycloak off | Server base URL; must be `https` (loopback excepted) |
| `<PREFIX>_KEYCLOAK_REALM` | — (required with the URL) | Realm; the token `iss` must equal `{url}/realms/{realm}` |
| `<PREFIX>_KEYCLOAK_AUDIENCES` | — (required) | Comma-separated accepted `aud` values |
| `<PREFIX>_KEYCLOAK_ROLE_MAP_FILE` | — | JSON role → ABAC attributes; wins over the inline form |
| `<PREFIX>_KEYCLOAK_ROLE_MAP` | `{}` ⇒ no role grants anything | Inline JSON `{"<role>": {"<attr>": ["<value>"]}}`; client role key `"<client>:<role>"` |
| `<PREFIX>_KEYCLOAK_REQUIRE_VERIFIED_EMAIL` | on | `false`/`0`/`no`/`off` disables the `email_verified` check |

A malformed configuration logs an error and leaves Keycloak off (tokens
refused); the service still boots. Cargo features on each service:
`paseto` (**default on**: PASETO verification, boot key fetch, rotation
refresh; `--no-default-features` removes it) and `keycloak` (off).
Setup: [`runbooks/keycloak-sso.md`](runbooks/keycloak-sso.md).

## 9. Integrity MAC (all twelve crates)

Names are **constructed**, not literal — `integrity-mac`'s
`KeyConfig::{key_env,key_file_env,key_id_env,retired_keys_env}` format
`<PREFIX>_INTEGRITY_MAC_KEY[_FILE|_ID]` /
`<PREFIX>_INTEGRITY_MAC_KEYS_RETIRED` from each crate's own
`KeyConfig::new(..., "<PREFIX>")` call in its `src/compliance/mac.rs` —
invisible to a plain `env::var("...")` grep. `<PREFIX>` is the crate's
own §6 prefix with the trailing underscore stripped (portfolio is the
one exception: `PORTFOLIO`, not `PROJECT_PORTFOLIO_MANAGEMENT`).

| Variable | Default | Effect |
|---|---|---|
| `<PREFIX>_INTEGRITY_MAC_KEY` | unset ⇒ MAC disabled entirely | Inline hex root key |
| `<PREFIX>_INTEGRITY_MAC_KEY_FILE` | — | File holding the key; **takes precedence** over the inline var |
| `<PREFIX>_INTEGRITY_MAC_KEY_ID` | `k1` | Key id written into the `d1.<id>:` MAC prefix |
| `<PREFIX>_INTEGRITY_MAC_KEYS_RETIRED` | none | Retired keys as `id:hex,id:hex,…`, verify-only (rotation) |

See [`runbooks/integrity-activation.md`](runbooks/integrity-activation.md)
for the activation walkthrough and [`security.md`](security.md) for
why this is the one stored value an adversary holding just the
database cannot forge.

## 10. Per-crate additions beyond §2–§6

Not every crate has every capability (`overview.md`'s honest capability
matrix) — these vars only exist where the capability does.

**Time-based-analysis flow gauges** (care-pathway, portfolio):

| Variable | Default | Effect |
|---|---|---|
| `<P>_FLOW_METRICS_SECS` | **unset ⇒ off** | Refresh interval in seconds. `0`, blank or unparsable also reads as off — a typo must not become a busy loop against the database. The `*_flow_*` gauge family never appears until this is set. |
| `CARE_PATHWAY_FLOW_METRICS_MAX_PATHWAYS` / `PROJECT_PORTFOLIO_MANAGEMENT_FLOW_METRICS_MAX_PLANS` | `50` | Cap on per-record gauge series. Zero falls back to the default rather than exporting nothing. |
| `CARE_PATHWAY_FLOW_METRICS_MIN_COHORT` / `PROJECT_PORTFOLIO_MANAGEMENT_FLOW_METRICS_MIN_TASKS` | `5` | Records with a smaller cohort/board are counted but never labelled. |

Two properties are worth understanding before turning these on, because
**`/metrics.prom` is on the public allow-list** — it stays scrapeable
with `<P>_REQUIRE_AUTH` on, so anything exported there is readable by
whoever can reach the port:

- The **suppression floor** is the same reasoning as the API's
  small-cohort suppression. A p90 lead time over three patients *is* a
  patient's lead time, and a flow efficiency over two tasks describes
  two people's week; the API withholds both, so the exporter must too,
  or the figure simply leaves by the side door.
- The **series cap** exists because per-record labels are unbounded
  cardinality, and a metric that takes the monitoring down is worse
  than no metric. Neither bound is silent: `*_suppressed` and
  `*_dropped` are exported beside the rows, and
  `*_last_refresh_timestamp_seconds` is what a scraper alerts on to
  tell a healthy zero from a refresh loop that died.

Labels carry the record's **pid**, never its name — a rename would fork
the series and silently reset its history.

**Tantivy search** (organization, care-pathway, case, portfolio):

| Variable | Default | Effect |
|---|---|---|
| `<P>_SEARCH_INDEX_PATH` | `data/search-index` | Index directory |
| `<P>_SEARCH_BOOT_REINDEX` | **on** (only `0`/`false`/`no`/`off` disables) | Rebuild the index at boot if it's missing/empty |

(person/worker/place/thing/event/course use the unprefixed
`SEARCH_INDEX_PATH` from §3 instead — a different mechanism, not a
missing prefix.)

**Bulk import/export** (person, care-pathway, organization, case — see
`overview.md`'s capability matrix for which):

| Variable | Default | Effect |
|---|---|---|
| `<P>_BULK_ARTIFACT_BACKEND` | `""` ⇒ `local`; unrecognised value ⇒ `local` + warn | `local` or `s3` (`s3` needs the crate's own `s3` Cargo feature) |
| `<P>_BULK_ARTIFACT_DIR` | `$TMPDIR/<entity>-bulk-artifacts` | Local artifact directory |
| `<P>_BULK_S3_BUCKET` | **required** when backend=`s3` (hard error otherwise) | S3 bucket |
| `<P>_BULK_S3_REGION` | `us-east-1` | S3 region |
| `<P>_BULK_S3_ENDPOINT` | unset ⇒ AWS default | Custom endpoint (MinIO/Ceph/R2) |
| `<P>_BULK_S3_FORCE_PATH_STYLE` | **on** when unset | Path-style addressing (self-hosted targets usually need this) |

Only person and care-pathway implement the S3 backend today;
organization and case have `_BULK_ARTIFACT_DIR` but no S3 vars at all
(local-filesystem-only, see `bulk-import-export.md` §11). See
[`bulk-import-export.md`](bulk-import-export.md).

**Read auditing** (person, worker, care-pathway, case):

| Variable | Default | Effect |
|---|---|---|
| `<P>_AUDIT_READS` | off | Record an audit row on read/disclosure, not just mutation |
| `<P>_AUDIT_FAIL_CLOSED` | off | Fail the read itself if its audit row can't be written |

**Data-protection declarations** (person, worker, care-pathway): each is
`undeclared` until set, reported under `data_protection` at
`GET /api/compliance` and stamped on every audited access.

| Variable | Default | Effect |
|---|---|---|
| `<P>_DATA_RESIDENCY` | `undeclared` | GDPR Ch. V region the data is confined to (e.g. `uk`); an access whose `X-Destination-Region` lies outside it is recorded `cross_border: true`. Records, does not block |
| `<P>_LAWFUL_BASIS` | `undeclared` | GDPR Art. 6 basis |
| `<P>_ART9_CONDITION` | `undeclared` | GDPR Art. 9(2) condition for special-category data |
| `<P>_TRANSFER_SAFEGUARD` | `undeclared` | GDPR Ch. V transfer safeguard |

**Portfolio-only** (no other crate has these — domain-specific to the
plan/task/goal/burndown surface):

| Variable | Default | Effect |
|---|---|---|
| `PROJECT_PORTFOLIO_MANAGEMENT_SNAPSHOT_HOURS` | `0` ⇒ off | Estate-snapshot capture period |
| `PROJECT_PORTFOLIO_MANAGEMENT_SCHEDULER_MINUTES` | unset/invalid ⇒ off + warn; must be ≥ the crate's own minimum period | Scheduled-action sweep period |
| `PROJECT_PORTFOLIO_MANAGEMENT_RISK_APPETITE` | unset ⇒ no declared appetite, no breach checks | Declared risk appetite |
| `PROJECT_PORTFOLIO_MANAGEMENT_SMART_SCORE_WEIGHTS` | built-in default weights; malformed ⇒ warn + defaults wholesale | Prioritisation scoring weights (basis-point map) |
| `PROJECT_PORTFOLIO_MANAGEMENT_STALL_DAYS` | `30`; must be `> 0` | Stall-detection threshold |
| `PROJECT_PORTFOLIO_MANAGEMENT_WIP_LIMITS` | unset ⇒ no caps | Per-column WIP limits on the plan board |

## 11. Defaults worth knowing are security-relevant

- `<P>_REQUIRE_AUTH`, `<P>_AUDIT_READS`, `<P>_AUDIT_FAIL_CLOSED` all
  default **off** — the shipped default is wide open (`security.md` §4).
- `<P>_SEARCH_BOOT_REINDEX` and `<P>_BULK_S3_FORCE_PATH_STYLE` both
  default **on** — the opposite direction, chosen for correctness over
  a quiet failure mode.
- `LINK_GRAPH_RECONCILE_TOKEN` unset makes any **non-loopback**
  `_RECONCILE_URL_*`/`_PROBE_URL_*` silently unusable rather than an
  unauthenticated pull (SEC-B7) — "configured but refused" is the
  correct reading of a warning log here, not a bug.
- `TOKEN_PRIVATE_KEY_SEED` unset is a **hard boot failure** in
  production (SEC-A1), the one variable in this whole reference where
  "unset" does not mean "falls back to a safe default."

## 12. Boot-fails-if-unset, in one place

- `DB_URL` — every crate, production only (no default).
- `<P>_BULK_S3_BUCKET` — only when `<P>_BULK_ARTIFACT_BACKEND=s3`.
- `TOKEN_PRIVATE_KEY_SEED` (or `_FILE`) — authentication-service,
  production only (SEC-A1).
- Any person-family (§3) typed variable with a malformed value
  (`SERVER_PORT=not-a-number`, an out-of-range port, …) — these six
  crates raise a config error rather than silently using the default.
