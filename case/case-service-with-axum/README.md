# Case Service

A registry of **governmental case** records: CRUD + matching, built
on **axa** and embedding the canonical
[case-matcher](../case-matcher-rust-crate).

A *case* (case management / case tracking) is an open or historical
matter handled by a public agency on behalf of one or more subjects — a
benefit claim, legal action, social-services referral, licensing
application, complaint, appeal, and so on.

- Spec: [spec/index.md](./spec/index.md)
- Agent guide: [AGENTS.md](./AGENTS.md)
- Sibling UI: [case-front-end-with-svelte](../case-front-end-with-svelte)

## API

| Method | Path | Purpose |
|---|---|---|
| POST | `/api/cases` | Create |
| GET | `/api/cases` | List |
| GET | `/api/cases/search?q=` | Tantivy full-text search (`?fuzzy=`, `?phonetic=`) |
| GET | `/api/cases/{pid}` | Fetch |
| PUT | `/api/cases/{pid}` | Update |
| DELETE | `/api/cases/{pid}` | Soft-delete |
| POST | `/api/cases/{pid}/erase` | GDPR Art. 17 erasure (destructive, `access=admin`) |
| POST | `/api/cases/match` | Rank `{query, candidates}` |
| POST | `/api/cases/check-duplicates` | Match query vs stored cases |
| POST | `/api/cases/merge` | Merge a duplicate into a survivor |
| GET | `/api/cases/whoami` | Verified PASETO-token claims |
| POST/GET | `/api/cases/{pid}/links` · `DELETE .../{id}` | Cross-service `subject_of` edges (case→person) |
| GET/POST/PUT/DELETE | `/fhir/Task{,/{id}}` | FHIR R5 `Task` CRUD + search (best-effort) |
| GET | `/api/compliance` · `/api/compliance/sbom` | Service identification + SBOM |
| POST/GET | `/api/cases/import[/{id}]` | Bulk import (JSONL/CSV) + job status |
| POST/GET | `/api/cases/export[/{id}]` | Bulk export (JSONL/CSV) + job status |
| GET | `/api/cases/bulk-jobs` | Your recent bulk jobs; everyone's for an admin |

The full endpoint list — audit/chain-verification, checkpoints, masked
view, GDPR export, bulk-links reconciliation — is in
[`AGENTS.md`](./AGENTS.md).

The body for a case **is** the `case_matcher::Case` shape (title,
alternate titles, case number + agency, case type, status, priority,
opened date, subjects, keywords, identifiers, sameAs, languages).

## Quick start

Requires PostgreSQL.

```bash
export DB_URL=postgres://postgres:postgres@localhost:5432/case_service_development
export SQLX_OFFLINE=true  # the query! macros read .sqlx/, not the database
cargo run -- start        # migrations auto-run in development

curl -s localhost:5150/api/cases -H 'content-type: application/json' \
  -d '{"title":"Housing benefit appeal","agency_id":"dwp","case_number":"HB-2024-0007","identifiers":[{"scheme":"Docket","value":"CV-2024-001234"}]}'
```

## Database

Persistence is sqlx with no ORM; every statement is a `query!` literal
in `src/models/`, and spec §10 has the rules. The macros check queries
against the committed `.sqlx/` data, so build with `SQLX_OFFLINE=true`
(CI and the image do) unless `DB_URL` points at a **migrated**
database: with it set and the schema missing, the build fails with
"relation does not exist".

```bash
cargo run -- db migrate             # apply migrations/*.up.sql
cargo run -- db status              # each migration, applied or pending
AXA_DESTROY_DATA=true cargo run -- db down 1   # development / test only
AXA_DESTROY_DATA=true cargo run -- db reset    # drop everything, migrate

# After changing a query or a migration, regenerate .sqlx/ against a
# migrated database, and commit it:
SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets
```

## Testing

```bash
cargo test                   # DB-free: matcher embedding, JSON round-trip,
                             # validation / merge / auth / openapi / streaming
cargo test -- --ignored      # request-level tests (need Postgres DB_URL)
cargo clippy --all-targets
```

Validation failures — blank `title`, malformed `opened_date`, blank
identifier value, or blank `subjects` / `keywords` entry — return
`422 Unprocessable Entity`, the family convention.

## Status

Well past MVP: CRUD + Tantivy full-text/fuzzy/phonetic search +
matching, with validation, OpenAPI 3 + Swagger UI, an audit log +
in-memory event stream, record merge, field masking + audited GDPR
export, cross-service `subject_of` links to person records, a
best-effort FHIR R5 `Task` surface, bulk import/export (JSONL/CSV), and
offline PASETO v4.public verification (published Ed25519 key) plus ABAC
authorization. The durable event bus's Phase 1–3 (transactional outbox,
relay, and the real-broker `FluvioSink`) have all landed
(`CASE_EVENT_TRANSPORT` still defaults to `memory`; no deployment yet
points a broker at it). A compliance suite — tamper-evident audit chain,
row-level record integrity, GDPR Art. 17 erasure, external-witness
checkpoints, a keyed integrity MAC, and a CycloneDX SBOM — is live under
`/api/cases/*` and `/api/compliance/*`. What remains is tracked in
[spec §13](./spec/index.md) and is narrower than it looks from the
feature list above: mainly a front-end merge action, S3 bulk-artifact
storage, and the FHIR ONC/HTI certification-grade conformance layer
(profile/terminology validation, SMART, Bulk Data). Auth credentials are
issued by the central
[authentication-service](../../authentication/authentication-service-with-axum).

> Auth pivot done in this crate: the family moved from RS256 JWT + JWKS
> to cookie sessions + offline PASETO v4.public verification — see
> [`agents/share/authentication-sessions.md`](../../agents/share/authentication-sessions.md)
> (source of truth; RS256/JWKS decommissioned). The runtime here
> verifies PASETO v4.public via `authentication-verifier`, with the
> published key set fetched over HTTP once at boot when
> `CASE_PASETO_KEYS_URL` is set (fetched key set wins; falls back to the
> `CASE_PASETO_KEYS` env key set, so the service always boots) — see
> [spec §13](./spec/index.md).
>
> Optional `keycloak` cargo feature (off by default): also accept a Keycloak
> access token as a bearer, configured by `CASE_KEYCLOAK_URL` / `_REALM` /
> `_AUDIENCES` / `_ROLE_MAP[_FILE]` / `_REQUIRE_VERIFIED_EMAIL` (see
> [`agents/share/runbooks/keycloak-sso.md`](../../agents/share/runbooks/keycloak-sso.md)).

## License

Dual-licensed under MIT OR Apache-2.0 OR BSD-3-Clause OR GPL-2.0-only OR
GPL-3.0-only OR OGL-UK-3.0 OR CC-BY-NC-SA-4.0.
