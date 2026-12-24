# Patient Flow service — edition spec

Stack-specific specification for the Axum edition. The
**cross-cutting spec at [`../../spec/`](../../spec/index.md) is the
single source of truth** for the domain (model, state machines,
journeys, views, auth posture); this file adds only what is specific
to this edition. It will grow topic files (routes, api-contract,
database, examples) as implementation phases land — each PF-T* task
adds its spec detail here in the same PR as the code.

## Stack

Per [architecture](../../spec/architecture.md) and the family
[rust-axum-stack](../../../agents/share/rust-axum-stack.md):
Rust 2024, axa (Axum + sqlx), PostgreSQL 18, plain-SQL crate-root
`migrations/`, controller-style `src/controllers/` layout, pure
`src/flow/` core, stub-first upstream clients, offline PASETO +
ABAC, OpenAPI/Swagger, `Accepts-version` header versioning,
tracing + OTLP, Podman.

## Edition-specific decisions (so far)

- **Config**: the environment only — there are no config files (axa
  reads none). `APP_ENV`, `PORT`, `DB_URL` and the rest of
  `axa::config`, over the defaults in `src/app.rs` (`defaults()`). In
  every environment the upstream clients default to `stub`
  (`PATIENT_FLOW_UPSTREAM_MODE`) and events to
  `PATIENT_FLOW_EVENT_TRANSPORT=memory`.
- **Env vars**: `PATIENT_FLOW_REQUIRE_AUTH`,
  `PATIENT_FLOW_PASETO_KEYS[_URL]`, `PATIENT_FLOW_ABAC_POLICY[_FILE]`,
  `PATIENT_FLOW_EVENT_TRANSPORT`, upstream base URLs
  (`PATIENT_FLOW_PERSON_SERVICE_URL`, …), DTOC grace
  (`PATIENT_FLOW_DTOC_GRACE`, default `midnight`).
- **Identifiers**: public UUID `pid` on every owned record; EntityRef
  URNs for all upstream references.

## Edition-specific implementation notes

- **Layout**: `src/{app,auth,clients,client_limits,metrics,openapi,
  streaming,validation}.rs`, `src/flow/` (pure core), `src/models/`
  (one module per table), `src/controllers/{topology,stays,
  bed_requests,boards,audits,docs,metrics}.rs`, `src/tasks/seed.rs`,
  crate-root `migrations/` and `.sqlx/`.
- **Persistence (sqlx, 2026-11-08)**: every SQL statement the service
  runs is a `sqlx::query!` / `query_as!` / `query_scalar!` literal in
  `src/models/`, the crate's one SQL area (repo
  `spec/tech-stack/index.md` §5). Each module owns one table: a plain
  `Model` row struct, serialized as-is by the read endpoints, and the
  statements against it. Helpers take an `axa::sqlx::Db`, so a handler
  passes its open transaction (`&mut *txn`) and the row change, its
  audit row and its outbox row still commit together (PF-D9). The
  compile-time query data is committed in `.sqlx/` and builds run with
  `SQLX_OFFLINE=true`. There is no `QueryBuilder`, `raw_sql` or
  `AssertSqlSafe`: the whiteboard's `IN` lists are `= ANY($1)`, and
  the partial `PUT` updates are `COALESCE($n, col)`, which leaves an
  absent field as it was.
- **Migrations**: five plain-SQL pairs under `migrations/`
  (`<version>_<name>.up.sql` / `.down.sql`), run by `sqlx::migrate!`
  through `axa::sqlx` for `db migrate | down | reset | status` and the
  boot auto-migrate. `event_outbox` keeps its
  `SERIAL` (`integer`) id; every other table has a `bigint` identity.
- **Lock order & placement invariants** (FLOW-1, FLOW-2): every
  transactional path touching both `bed_requests` and `beds`
  (`allocate`, `cancel`, and `admit` with `bed_request_pid`) locks
  `bed_requests` `FOR UPDATE` **before** locking `beds` `FOR UPDATE`,
  re-checks status and placement facts inside the transaction, and
  guards `bed_requests` state updates with `WHERE id = $1 AND status …`.
  Between the two comes the stay (`stays::Model::lock_active`), which every
  change to a stay or its infection flags locks, or at admission a
  per-person advisory lock (`lock_person`), which holds a person to one
  active stay.
  `POST /api/stays` enforces both `ward.closed_to_admissions` and
  `bay.closed_to_admissions` (including direct admission without a
  request), rejects missing `bed_request_pid` with `404`, and rejects
  mismatched `person_ref`, mismatched `allocated_bed_pid`, or
  already-resolved requests with `422` without mutating stays,
  transfers, bed state, or the request.
- **`updated_at` is stamped in the SQL** (PF-U1): every `UPDATE` that
  changes a row — partial `PUT`s, transitions, soft deletes, the relay
  ack — sets `updated_at = now()` itself, and the `Red2Green` upsert
  does the same on its conflict branch. There is no trigger, so a
  statement that leaves it out leaves it unchanged. Before PF-U1 none
  set it, and it always equalled `created_at`.
- **`Red2Green` is one upsert** (PF-R1): `POST /api/stays/{pid}/red-green`
  writes `INSERT … ON CONFLICT (stay_pid, day) DO UPDATE` on the
  `red_green_stay_day` key, inside the handler's transaction with its
  audit and outbox rows, and answers the day's row as before. Two
  concurrent same-day POSTs both succeed and leave one row, holding the
  later write; the old read-then-insert let the second one break the
  unique index and answer `409`.
- **Outbox relay poll** (PF-O1): `event_outbox::Model::unpublished`
  (oldest unpublished rows, `FOR UPDATE SKIP LOCKED`) and
  `mark_published` are the poll and ack of the relay
  [`../../spec/integrations.md`](../../spec/integrations.md) and
  [`../../spec/audit.md`](../../spec/audit.md) specify (outbox → Fluvio,
  Phase 3). No relay runs in this crate yet; they are kept for it, and a
  DB test pins that a second relay does not see rows the first holds.
- **Clients**: one `src/clients.rs` module (mode-switched `stub` /
  `http` via `PATIENT_FLOW_UPSTREAM_MODE`, default `stub`) rather
  than per-service trait modules — patient-flow needs only
  display-name resolution.
- **Topology takes the record-level decision** (repo `tasks.md` UPD-2):
  `create_ward` decides on `auth::new_ward_resource_attrs` (the ward to be
  created), `update_ward` on the locked row before and after the change,
  `create_bay` / `update_bay` / `create_bed` on the ward they belong to, and
  `create_site` with no resource attributes, as `delete_site` does. Reads use
  `topology::may_read_ward`: `GET /api/wards`, the eligible beds of a request
  and their count, and the ward rows of `at-a-glance` and `capacity/metrics`
  leave out a ward the caller may not read; `GET /api/wards/{pid}` and
  `GET /api/beds/{pid}` answer `403`. The site tiles and the Prometheus gauges
  count every ward, so a caller who may read all wards but one can work out
  that ward's totals from the tiles. `GET /api/sites` takes no record-level
  decision: a site has no ward attributes. A `mask` obligation changes none of
  these reads, which hold no name, alert or note; it does refuse the writes.
- **`/events/recent`** reads the in-memory ring under the `memory`
  transport and the `event_outbox` table under `outbox`.
- **Corridor whiteboard masking** (DEPLOY-1): `GET /api/whiteboard/{ward_pid}`
  honours `?masked=1` (`1`/`true`/`yes`/`on`) monotonically alongside
  the ABAC `mask` obligation — redacting `display_name` (`•••`) and
  clearing `alerts` in the server payload (both initial loads and ETag
  conditional polls, with distinct ETags for masked vs unmasked views).
  A caller may request additional masking, never suppress ABAC `mask`.
  `auth::must_mask` reads the obligations everywhere: any `mask:<group>` is
  the full mask.

## Delivery

The queue is [../../spec/tasks.md](../../spec/tasks.md): PF-T1–T14
and PF-T17 (ETag conditional board reads + the DB-gated request /
enforcement suites — run with `cargo test -- --ignored` against
Postgres) **delivered 2026-07-18**. Tests per
[../../spec/testing.md](../../spec/testing.md).

## Container image

`Dockerfile` builds the server on `debian:13-slim` and runs it as a non-root
user on port 5150. Build from the repository root:

```sh
podman build -f patient-flow/patient-flow-service-with-rust/Dockerfile -t patient-flow-service .
```

The image does not migrate by itself: run `db migrate` first, or set
`DB_AUTO_MIGRATE=true`. It needs `DB_URL`, with `sslmode` as
`agents/share/axa.md` requires in production.

### OTLP export

With `OTLP_ENDPOINT` set, the service MUST export spans and the
`http.server.request.duration` metric over OTLP/gRPC and answer each
request with a `traceparent`; unset, export is off. Plain `http` to another
host MUST stop the boot unless `OTLP_ALLOW_INSECURE` is set
([observability](../../../agents/share/observability.md)).
