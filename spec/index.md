# main-x-service

Monorepo for web services: the **Main X Index** family — a federated
identity index, one entity per directory. Each entity directory holds
a front-end web app, a matcher (or verifier) library crate, a service
API crate, plus entity-level `spec/` and `agents/` umbrella docs.

| Entity | Front-end (Svelte) | Library crate | Service crate | Umbrella docs |
| ------ | ------------------ | ------------- | ------------- | ------------- |
| authentication | [authentication-front-end-with-svelte](../authentication/authentication-front-end-with-svelte/) | [authentication-verifier-rust-crate](../authentication/authentication-verifier-rust-crate/) | [authentication-service-with-axum](../authentication/authentication-service-with-axum/) | [spec](../authentication/spec/index.md) · [AGENTS](../authentication/agents/index.md) |
| care-pathway | [care-pathway-front-end-with-svelte](../care-pathway/care-pathway-front-end-with-svelte/) | [care-pathway-matcher-rust-crate](../care-pathway/care-pathway-matcher-rust-crate/) | [care-pathway-service-with-axum](../care-pathway/care-pathway-service-with-axum/) | [spec](../care-pathway/spec/index.md) · [AGENTS](../care-pathway/agents/index.md) |
| case | [case-front-end-with-svelte](../case/case-front-end-with-svelte/) | [case-matcher-rust-crate](../case/case-matcher-rust-crate/) | [case-service-with-axum](../case/case-service-with-axum/) | [spec](../case/spec/index.md) · [AGENTS](../case/agents/index.md) |
| course | [course-front-end-with-svelte](../course/course-front-end-with-svelte/) | [course-matcher-rust-crate](../course/course-matcher-rust-crate/) | [course-service-with-axum](../course/course-service-with-axum/) | [spec](../course/spec/index.md) · [AGENTS](../course/agents/index.md) |
| event | [event-front-end-with-svelte](../event/event-front-end-with-svelte/) | [event-matcher-rust-crate](../event/event-matcher-rust-crate/) | [event-service-with-axum](../event/event-service-with-axum/) | [spec](../event/spec/index.md) · [AGENTS](../event/agents/index.md) |
| organization | [organization-front-end-with-svelte](../organization/organization-front-end-with-svelte/) | [organization-matcher-rust-crate](../organization/organization-matcher-rust-crate/) | [organization-service-with-axum](../organization/organization-service-with-axum/) | [spec](../organization/spec/index.md) · [AGENTS](../organization/agents/index.md) |
| person | [person-front-end-with-svelte](../person/person-front-end-with-svelte/) | [person-matcher-rust-crate](../person/person-matcher-rust-crate/) | [person-service-with-axum](../person/person-service-with-axum/) | [spec](../person/spec/index.md) · [AGENTS](../person/agents/index.md) |
| place | [place-front-end-with-svelte](../place/place-front-end-with-svelte/) | [place-matcher-rust-crate](../place/place-matcher-rust-crate/) | [place-service-with-axum](../place/place-service-with-axum/) | [spec](../place/spec/index.md) · [AGENTS](../place/agents/index.md) |
| thing | [thing-front-end-with-svelte](../thing/thing-front-end-with-svelte/) | [thing-matcher-rust-crate](../thing/thing-matcher-rust-crate/) | [thing-service-with-axum](../thing/thing-service-with-axum/) | [spec](../thing/spec/index.md) · [AGENTS](../thing/agents/index.md) |
| worker | [worker-front-end-with-svelte](../worker/worker-front-end-with-svelte/) | [worker-matcher-rust-crate](../worker/worker-matcher-rust-crate/) | [worker-service-with-axum](../worker/worker-service-with-axum/) | [spec](../worker/spec/index.md) · [AGENTS](../worker/agents/index.md) |

## Monorepo-wide topic specs

Comprehensive, repo-grounded specs for each cross-cutting topic. Each is
the family-wide source of truth; the briefer versions under
[`../agents/share/`](../agents/share/index.md) remain as quick references.

### Foundations

| Topic | Description |
| ----- | ----------- |
| [architecture](architecture/index.md) | System architecture — the family shape, the two service generations (axa vs older Axum), layering, cross-service integration |
| [dataflow](dataflow/index.md) | Request/data flows — create, match, merge, search, read/masked/export, auth |
| [tech-stack](tech-stack/index.md) | Technology stack + hard constraints (Podman/Tokio/MiMalloc/PostgreSQL/chrono) and current drift |
| [agents-directory-name-is-lowercase](agents-directory-name-is-lowercase/index.md) | The agent reference directories are named `agents`, lowercase — the rule, why a case-only mismatch hides on macOS, and the CI stage behind it |
| [local-ci](local-ci/index.md) | Local CI/CD — assessment of hosted-CI cost and reliability, and the plan to run the gate locally first (hook, attestation, container parity, self-hosted runner) |
| [rust-msrv-n-minus-2](rust-msrv-n-minus-2/index.md) | Minimum Supported Rust Version — the N-2 policy, how it is declared and verified, and how to bump it |
| [special-files-for-public-repos](special-files-for-public-repos/index.md) | The special top-level files every public repo carries (LICENSE.md, CITATION.cff, SECURITY.md, AI_STATEMENT.md, …) |
| [free-open-source-funding](free-open-source-funding/index.md) | Funding channels for a free/open-source repo (GitHub Sponsors, Open Collective, `.github/FUNDING.yml`) |
| [trusted-publishing](trusted-publishing/index.md) | OIDC-based crate publishing (no long-lived API tokens) — adopt once production-ready across every forge and target we use |
| [node-current-version](node-current-version/index.md) | The Node.js version policy for every SvelteKit front-end (currently 26): `engines`, `engine-strict`, and per-project pins |
| [monorepo-github-pages](monorepo-github-pages/index.md) | Publishing a monorepo GitHub Pages site via `git subtree` to a sibling read-only export repo — see [`main-x-service.github.io/`](../main-x-service.github.io/) |
| [dependabot](dependabot/index.md) | GitHub Dependabot — repo-level security updates plus a scheduled `.github/dependabot.yml` for update PRs |
| [agent-skills](agent-skills/index.md) | The repo's top-level Claude Code agent skills — `sixarm-services-skill` (explaining the system) and `sixarm-services-maintainer-skill` (making a change to it) |
| [llms-json-and-llms-txt](llms-json-and-llms-txt/index.md) | `llms.json` / `llms.txt` — curated, size-bounded AI-guidance map of the repo's most important content |

### Data & persistence

| Topic | Description |
| ----- | ----------- |
| [postgresql](postgresql/index.md) | PostgreSQL — version, per-service DBs, pooling, the two persistence styles, extensions, JSONB, locks, migrations, ops |
| [data-modeling.md](data-modeling.md) | Data-modeling rules (SQL-first, child tables, discriminators, JSONB policy) |
| [data.md](data.md) | Pointer stub — see data-modeling.md above |
| [latitude-longitude-as-decimal-degrees](latitude-longitude-as-decimal-degrees/index.md) | Pointer stub — see latitude-longitude-altitude-elevation below |
| [latitude-longitude-altitude-elevation](latitude-longitude-altitude-elevation/index.md) | Geo field naming: `*_as_decimal_degrees` / `*_as_decimal_metres` |
| [serde-json-float-roundtrip-arbitrary-precision](serde-json-float-roundtrip-arbitrary-precision/index.md) | Serde JSON float round-trip rules (arbitrary precision) |

### Domain capabilities

| Topic | Description |
| ----- | ----------- |
| [matching](matching/index.md) | Record matching — probabilistic + deterministic algorithms, short-circuits, confidence bands, matcher crates + bridge |
| [search](search/index.md) | Search — Postgres `ILIKE` (today) + Tantivy full-text/fuzzy/phonetic (planned), geo-radius, blocking |
| [merge](merge/index.md) | Record merge — fold duplicate into main, history, soft-delete, events, review queue |
| [validation](validation/index.md) | Data quality & validation — 422 contract, checksum validators (GLN, NHS, Verhoeff, …), normalization |

### Cross-cutting concerns

| Topic | Description |
| ----- | ----------- |
| [authentication](authentication/index.md) | SSO — passwordless magic-link, Postgres cookie sessions, cross-service PASETO v4.public (published Ed25519 key; RS256/JWKS decommissioned), key rotation, rate limiter, blanket enforcement, BFF token handoff |
| [restful](restful/index.md) | REST API conventions — routes, status codes, OpenAPI/Swagger, auth, FHIR/gRPC, pagination, metrics |
| [auditability](auditability/index.md) | Audit log + change-event stream — who/what/when, the actor, event taxonomy |
| [event-streaming](event-streaming/index.md) | Event stream — the in-memory Phase 1 seam + the durable outbox→Fluvio design |
| [privacy](privacy/index.md) | Privacy — masking, GDPR export/erasure, consent, anti-enumeration, per-entity sensitivity |
| [observability](observability/index.md) | Observability — tracing, OpenTelemetry/OTLP, Prometheus `/metrics.prom` |
| [availability](availability/index.md) | Availability — stateless design, pooling, health checks, Podman, horizontal scaling |
| [locales](locales/index.md) | i18n/l10n — the authentication email/UI catalog pattern, supported languages, BCP-47, RTL |
| [testing](testing/index.md) | Testing strategy — un-gated unit, DB-gated request, bridge tests, front-end vitest/Playwright, CI |
| [compliance](compliance/index.md) | Regulatory compliance — target regimes, obligation→control map, data-sensitivity, ISO 42001, gaps |
| [nhs-wales-supplier-assurance](nhs-wales-supplier-assurance/index.md) | Supplying and UK-hosting the family as a managed HR service for NHS Wales — processor obligations, requirement-by-requirement status, shared responsibility, required deployment settings, assurance pack |
| [licenses](licenses/index.md) | Licence options and the SPDX expression |
| [post-quantum-cryptography](post-quantum-cryptography/index.md) | Post-quantum guidance, and [what it means here](post-quantum-cryptography/main-x-service.md): inventory, hybrid TLS status, the database gap |

### Pointers

| Document | Description |
| -------- | ----------- |
| [../AGENTS.md](../AGENTS.md) | Root agent guide — subproject directory and shared reference docs |
| [../agents/share/index.md](../agents/share/index.md) | Shared reference docs (the briefer versions of the topics above) |
