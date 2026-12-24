# AGENTS — Course Service

## Specification Driven Development

**The `spec/` directory is the source of truth.** 
- Before doing anything read all files inside the `spec/` directory using your file-reading tools.
- Treat all files inside `spec/` as strict requirements. Where any file disagrees with the spec, the spec wins: fix the file, or change the spec on purpose and bring the other files into line in the same commit. 
- Do not improvise structure, style, or citation practice.

## Crate-local docs (`agents/`)

| Document | Description |
|---|---|
| [agents/index.md](agents/index.md) | Directory index |
| [agents/spec-driven-development.md](agents/spec-driven-development.md) | SDD discipline — three-part PRs, section mapping, anti-patterns |
| [agents/models.md](agents/models.md) | Domain model reference (`Course`, `CourseInstance`, schema.org property mapping) |
| [agents/matching.md](agents/matching.md) | Matching algorithm reference (weights, rules, components) |
| [agents/restful.md](agents/restful.md) | REST API + library API reference |
| [agents/testing.md](agents/testing.md) | Testing strategy and guide |

## Shared docs (project root)

Shared reference docs live at the project root under
[`../agents/share/`](../../agents/share/).

| Document | Description |
|---|---|
| [overview.md](../../agents/share/overview.md) | High-level project overview |
| [architecture.md](../../agents/share/architecture.md) | Layered architecture |
| [rust-axum-stack.md](../../agents/share/rust-axum-stack.md) | Full Rust + axa dependency stack |
| [axa.md](../../agents/share/axa.md) | Tech stack summary |
| [match-search-merge.md](../../agents/share/match-search-merge.md) | Match / search / merge workflows |
| [restful.md](../../agents/share/restful.md) | REST API conventions |
| [postgresql.md](../../agents/share/postgresql.md) | PostgreSQL conventions |
| [auditability.md](../../agents/share/auditability.md) | Audit-log conventions |
| [privacy.md](../../agents/share/privacy.md) | Masking, GDPR, consent |
| [observability.md](../../agents/share/observability.md) | Tracing + OpenTelemetry summary |

## Where work lives

| Concern | Location |
|---|---|
| Behavioural truth | [`spec.md`](spec/index.md) (§1–§18; live work queue in §13) |
| Domain models | `src/models/` |
| REST handlers | `src/api/rest/handlers.rs` |
| Database access | `src/db/` |
| Search index | `src/search/` |
| Matcher adapter | `src/matching/` (thin wrapper over [`course-matcher`](../course-matcher-rust-crate/)) |
| Validation | `src/validation/` (T-5, FR-21..FR-28) |
| Privacy | `src/privacy/` (T-10, mask + GDPR Article-15 export) |
| Audit log | `src/db/audit.rs` (T-9) |
| Event streaming | `src/streaming/` (T-9, in-memory MVP) + the durable transactional-outbox bus: `src/db/outbox.rs` (Phase 2, the `course_outbox` table, T-21) and `src/relay.rs` (Phase 3 relay + retention, T-22; the real-broker `FluvioSink` behind the `fluvio` cargo feature, T-23/BUS-3) |
| Bridge tests | [`tests/duplicate_detection.rs`](tests/duplicate_detection.rs) (T-11) |
| Integration tests | [`tests/api_integration_test.rs`](tests/api_integration_test.rs) (T-12, `#[ignore]`-tagged) |
| Benchmarks | `benches/` (T-13, three criterion files) |
| OpenAPI | served at `/swagger-ui` + `/api-docs/openapi.json` (T-14) |
| Metrics | `src/metrics.rs` (process-wide Prometheus registry, `OnceLock`); served at root `/metrics.prom` via `metrics_routes()` in `src/api/rest/mod.rs` (T-16) |
| Migrations | `migrations/` (plain SQL, `sqlx::migrate!`) |

## OpenTelemetry OTLP export

Export comes from `axa::opentelemetry`, axa's `opentelemetry` feature, since
2026-11-07. The crate's own `src/observability.rs`, a port of
person-service's (PRO-H12), is gone. `App::init_logger` starts it and
installs axa's logger with its layers, `App::with_telemetry` layers its
middleware (the `http.server.request.duration` metric and a `traceparent`
response header) inside axa's standard stack, outermost of the service's
own layers so a `401` or `403` is measured, and `App::on_shutdown` sends
what is queued. Spans are axa's per-request `http-request` span and
whatever the code opens inside it. It sits beside, not in place of,
`metrics::track_http_requests_mw` (T-18's Prometheus counter).

| Variable | Meaning |
|---|---|
| `OTLP_ENDPOINT` | Collector URL. **Unset or blank means export is off**, where the old module exported to `http://localhost:4317` by default |
| `OTLP_SERVICE_NAME` | Replaces `course-service` |
| `OTLP_ALLOW_INSECURE` | `true` allows plain `http` to a host other than this one. Without it such an endpoint stops the service at boot, because spans carry what the logs do |

The variables are deliberately unprefixed, unlike `COURSE_*`.

`tests/otlp_export.rs`, with the in-process collector in
`tests/otlp_collector/`, proves the wiring in a normal `cargo test`: a
request through `App::with_telemetry` and `axa::middleware::apply` reaches
the collector as a span and a metric, and its `traceparent` names the
exported trace. axa tests its own pipeline. None of this needs a database.
The collector's `tonic = "0.14"` dev-dependency needs no rename, because
this crate declares no other `tonic`.

## Database: sqlx, all SQL in `src/db/`

This crate is on sqlx, since 2026-11-07 (spec §10, §13 T-31;
the repo's `spec/tech-stack/index.md` §5; place-service was the pilot).
The rules that keep it reviewable:

- Every statement is a `sqlx::query!` / `query_as!` / `query_scalar!`
  literal in `src/db/`. Handlers, the relay and tests call functions
  there; they never hold SQL.
- No `QueryBuilder`, `raw_sql` or `AssertSqlSafe`. The clippy stage
  refuses them unless `ci/sql-allowlist.txt` names the file. Write an
  optional filter as `($1::text IS NULL OR col = $1)` instead.
- A helper running several statements takes `&mut PgConnection`, so the
  outbox row and the child rows commit in the caller's transaction.
- Course and instance updates write every column, `created_at`
  included. Keep it that way unless
  the spec changes. An update or soft delete matches only a live row,
  and is `NotFound` when there is none.
- A merge folds only what the repository read under its row locks: pass
  `merge` a fold, never a course read earlier.
- Builds read `.sqlx/` with `SQLX_OFFLINE=true`. After changing a query
  or a migration, migrate a database and run `SQLX_OFFLINE=false cargo
  sqlx prepare -- --all-targets`, then commit `.sqlx/`. CI's `test-db`
  stage runs `cargo sqlx prepare --check`.
- Migrations are `migrations/<version>_<name>.up.sql` / `.down.sql`,
  embedded by `sqlx::migrate!` as `db::MIGRATOR`. Never edit an applied
  one: sqlx checks each file's checksum and refuses a changed one.
- Timestamps are `chrono` in the row structs. Do not turn on sqlx's
  `time` feature: axa enables `chrono`, and with both, sqlx 0.9.0's
  macros warn on every timestamp column.

## Container image

`Dockerfile` (multi-stage, Debian 13 slim runtime) builds this crate's
production image. **Build context must be the repository root**, not
this directory — this crate's sibling path dependencies
(`integrity-mac`, `authentication-verifier`, and — as of
`course-matcher` 0.7.0 / PRO-H7 — its matcher `course-matcher` itself,
previously a crates.io-only registry dependency with no sibling COPY)
live outside `course/course-service-with-axum/`:

```sh
podman build -f course/course-service-with-axum/Dockerfile \
  -t course-service .   # run from the repository root
```

Verified end-to-end (2026-08-03): builds clean, boots against a real
Postgres, and `GET /api/health` returns `200`. This crate's Dockerfile
already used a build context one level above this directory
(`course/`), but never copied `integrity-mac` or
`authentication-verifier` (which live outside `course/` entirely) —
so it was just as broken as person/worker/event's `context: .`, only
by a different sibling-dependency gap. Fixed to the repo-root
convention, plus the same three further bugs found by actually running
the built image (not merely getting `podman build` to succeed): no
`config/` copy (boot crash: "no configuration file found in folder:
config"); `CMD` with no `start` subcommand (the axa CLI just prints
`--help` and exits 0); and no `APP_ENV` (would boot in `development`
inside a `production` image). Also: this crate's own
`config/production.yaml` defaults `PORT` to `8084` (its siblings
default to `8080`), so `PORT=8080` is now set explicitly to match
`EXPOSE`/`HEALTHCHECK` rather than relying on the family's usual
default.

See `.containerignore` at the repository root (excludes every crate's
`target/`, or the build context would try to copy hundreds of GB of
build artifacts). The wired multi-service `examples/compose/` stacks
(DEP-1) that build on this are not yet written.
