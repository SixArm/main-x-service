# Case Tracking — Axum JSON API

A back-end **JSON API** that tracks the physical location of paper
case-note folders in a UK NHS hospital setting. Implemented in Rust on
[axa](https://github.com/publicprojects-io/axa) over Axum, with no
database of its own. There is no built-in user
interface — front-ends consume this service over HTTP.

**Domain.** Case Tracking is a **pure aggregator API** — it
owns no domain tables. Everything it manages lives in one of five
external HTTP services:

| External service         | Owns                                                                  |
| ------------------------ | --------------------------------------------------------------------- |
| **Main Patient Service** | Patient records (NHS Number, name, date of birth)                     |
| **Main Place Service**   | Physical places — buildings, rooms, cabinets (with parent chain)      |
| **Main Worker Service**  | Workforce (clinicians, doctors, nurses, administrators, secretaries)  |
| **Main Thing Service**   | Folders — each folder is a `Thing` with `thing_type = "CaseFile"`     |
| **Main Event Service**   | Move audit log — each move is an `Event` with `event_type = "FolderMove"` |

Folders cross-reference patients (Main Patient Service UUID) and
cabinets (Main Place Service UUID). Each move event snapshots every
label (patient details, cabinet labels, worker name + role) so the
audit log remains useful even when the upstream services rename
records or go offline.

- **Axum** on **[axa](https://github.com/publicprojects-io/axa)** 0.11 — the shared routes, middleware, health checks, configuration and command line
- **No database** — the tracker owns no tables, and axa is built without a database feature, so it boots with no Postgres.
- **[person-service-with-axum](../../person/person-service-with-axum)** — Main Patient Service backend
- **[place-service-with-axum](../../place/place-service-with-axum)** — Main Place Service backend
- **[worker-service-with-axum](../../worker/worker-service-with-axum)** — Main Worker Service backend
- **[thing-service-with-axum](../../thing/thing-service-with-axum)** — Main Thing Service backend *(see caveat below)*
- **[event-service-with-axum](../../event/event-service-with-axum)** — Main Event Service backend

> ⚠️ **Thing-service caveat.** As of writing, `main-thing-service`
> ships a working web UI but **no REST endpoints yet** — its spec
> describes 15 endpoints at `/api/things/*`, but those routes aren't
> wired in the crate's `web::routes::router()`. The axa app's HTTP
> client targets the spec'd surface and works against the in-process
> stub used in tests; against a real deployment it will fail until the
> upstream crate exposes the routes.

> ⚠️ Demo software. Same regulatory caveats as the Svelte sibling
> project apply — see [spec/database.md](spec/database.md).

## API versioning

Routes are mounted under `/api/...` with **no version prefix in the
URL**. API versioning is signalled through HTTP — clients can
negotiate via `Accept: application/json; version=1` or an explicit
`Accept: application/vnd.case-folder.v1+json` mediatype once
multiple versions exist. For now the service emits `application/json`
and treats every request as the current version.

## Prerequisites

- Rust stable (the workspace pins it via `rust-toolchain.toml`)
- A running PostgreSQL, tested with 18 (boot-time only; no tables created)
- Optional external services (the API soft-fails or returns `503` when
  any of them is unreachable — see [spec/api-contract.md](spec/api-contract.md)):
  - **Main Patient Service** on `http://localhost:5151` — env override `MAIN_PATIENT_SERVICE_BASE_URL`
  - **Main Worker Service** on `http://localhost:5152` — env override `MAIN_WORKER_SERVICE_BASE_URL`
  - **Main Place Service** on `http://localhost:5153` — env override `MAIN_PLACE_SERVICE_BASE_URL`
  - **Main Thing Service** on `http://localhost:5154` — env override `MAIN_THING_SERVICE_BASE_URL`
  - **Main Event Service** on `http://localhost:5155` — env override `MAIN_EVENT_SERVICE_BASE_URL`
- (Optional) the axa CLI: `# no extra CLI needed`

## Quick start

```bash
# 1) Create the database (boot-time dependency only)
createdb case_folder_development

# 2) Set DB_URL (or accept the default)
export DB_URL=postgres://postgres:postgres@localhost:5432/case_folder_development

# 3) Point at your external services (defaults shown)
export MAIN_PATIENT_SERVICE_BASE_URL=http://localhost:5151
export MAIN_WORKER_SERVICE_BASE_URL=http://localhost:5152
export MAIN_PLACE_SERVICE_BASE_URL=http://localhost:5153
export MAIN_THING_SERVICE_BASE_URL=http://localhost:5154
export MAIN_EVENT_SERVICE_BASE_URL=http://localhost:5155

# 4) (Optional) Seed demo data — registers 3 buildings/4 rooms/5 cabinets
#    in the Place service, 6 patients in the Patient service, 9 folders
#    in the Thing service, and 9 initial move events in the Event service.
cargo run -- task seed

# 5) Start the server
cargo run -- start
#  → listening on http://localhost:5150

# 6) Hit the API
curl http://localhost:5150/healthz
curl http://localhost:5150/api/stats
curl http://localhost:5150/api/folders
```

## Container image

`Dockerfile` builds the server on `debian:13-slim` and runs it as a non-root
user on port 5150. Build from the repository root:

```sh
podman build -f case-folder/case-folder-service-with-rust/Dockerfile -t case-folder-service .
```

It has no database. Outside development it refuses to start without
`AUTH_SECRET`, and it needs the `MAIN_*_SERVICE_BASE_URL` settings to reach
its five upstream services.

## Stub mode (no upstream services required)

Set `USE_UPSTREAM_STUBS=1` to boot the API with **in-process stubs**
for every Main-X-Service, automatically seeded with the demo data
`cargo run -- task seed` would otherwise populate against real
services:

```bash
USE_UPSTREAM_STUBS=1 cargo run -- start
```

This is the easiest way to run the Svelte sibling locally and is
required for that subproject's Playwright e2e suite.

The seed task is idempotent — re-running it skips records that already
exist. If any external service is unreachable the task warns and falls
back to placeholder UUIDs so the rest of the demo still works.

## Routes at a glance

| Method | Path                              | Purpose                                                  |
| ------ | --------------------------------- | -------------------------------------------------------- |
| GET    | `/healthz`                        | Liveness — `{ "status": "ok" }`, no downstream calls     |
| GET    | `/api/stats`                      | Aggregate counters across every Main-X-Service           |
| GET    | `/api/folders?q=&nhs_number=`     | List folders (search or by NHS Number)                   |
| POST   | `/api/folders`                    | Create a folder (finds or creates the patient)           |
| GET    | `/api/folders/{id}`               | Show a single folder                                     |
| GET    | `/api/folders/{id}/history`       | Move events for one folder                               |
| GET    | `/api/patients?q=`                | List patients (snapshot-derived; `q` is an NHS Number)   |
| GET    | `/api/patients/{nhs}`             | Show a patient + their folders + history                 |
| GET    | `/api/places?q=&kind=`            | Buildings, rooms, cabinets — optionally filtered         |
| POST   | `/api/places`                     | Create a building, room, or cabinet                      |
| GET    | `/api/places/{id}`                | Show a single place                                      |
| GET    | `/api/workers?q=`                 | List/search workers                                      |
| GET    | `/api/moves?q=`                   | Global move audit log (free-text filter)                 |
| POST   | `/api/moves`                      | Record a move (writes Event Service + Thing Service)     |
| GET    | `/api/moves/{id}`                 | Show a single move                                       |
| GET    | `/api/volumes?q=`                 | List volumes (movable bundles of a patient's folders)    |
| POST   | `/api/volumes`                    | Create a volume for a patient                            |
| GET    | `/api/volumes/{id}`               | Show a volume + its member folders                       |
| PATCH  | `/api/volumes/{id}`               | Rename a volume                                          |
| POST   | `/api/volumes/{id}/folders`       | Assign a folder to the volume                            |
| DELETE | `/api/volumes/{id}/folders/{fid}` | Remove a folder from the volume                          |
| POST   | `/api/volumes/{id}/move`          | Move the whole volume (relocates every member folder)    |
| GET    | `/api/alerts`                     | Cross-building/geofence move alerts                      |
| GET    | `/api/workers/{id}`               | Show a single worker                                     |
| GET    | `/api/places/{id}/history`        | Cabinet presence-interval history                        |
| POST   | `/api/auth/request`               | Request an email magic link                              |
| POST   | `/api/auth/verify`                | Verify a magic-link token → session cookie               |
| GET    | `/api/auth/me`                    | Current session identity (always requires a session)     |
| POST   | `/api/auth/logout`                | Clear the session cookie                                 |

All `POST` endpoints accept `application/json` request bodies and
return the created resource at `201 Created` with a `Location` header.
Validation failures return `422 Unprocessable Entity` with
`{ "errors": { "field": "message" } }`. Unreachable upstream services
return `503 Service Unavailable` with `{ "error": "..." }`.

## Useful subcommands

```bash
cargo run -- start             # web server
cargo run -- routes            # print the route table
cargo run -- task              # list available tasks
cargo run -- task seed         # populate demo records across all services

# Tests (use stub clients — no real services needed)
cargo test                     # 23 unit tests; the 50 request tests report as ignored
DB_URL=postgres://postgres@localhost:5432/case_folder_test \
  cargo test -- --ignored      # the 50 request tests
```

The request tests need a Postgres database (`case_folder_test`
by default) for axa's boot, but no migrations run. Create it once
with `createdb case_folder_test`. Tests run serially
(`#[serial]`) and call `clean_db()` at the top of each test which
resets every in-process stub service.

## Layout

```
case-folder-service-with-rust/
├── AGENTS.md                       ← working agreements for collaborators
├── Cargo.toml
├── README.md                       ← this file
├── index.md                        ← documentation landing page
├── rust-toolchain.toml
├── spec/                           ← full specification (topic files + SDD)
└── src/
    ├── bin/main.rs                 ← cli::main entrypoint
    ├── lib.rs
    ├── app.rs                      ← defaults, routes, the CLI and the test boot
    ├── nhs.rs                      ← Modulus 11 validator + formatter
    ├── controllers/
    │   ├── mod.rs
    │   ├── healthz.rs              ← GET /healthz
    │   ├── auth.rs                 ← /api/auth/{request,verify,me,logout}
    │   ├── stats.rs                ← GET /api/stats + latest_move_per_folder helper
    │   ├── folders.rs              ← /api/folders[/{id}[/history]]
    │   ├── moves.rs                ← /api/moves[/{id}]
    │   ├── volumes.rs              ← /api/volumes[/{id}[/folders|/move]]
    │   ├── alerts.rs               ← GET /api/alerts (geofence/cross-building)
    │   ├── patients.rs             ← /api/patients[/{nhs}]
    │   ├── places.rs               ← /api/places[/{id}[/history]]
    │   └── workers.rs              ← /api/workers[/{id}]
    ├── responses/
    │   └── mod.rs                  ← serializable wire structs + error helpers
    ├── auth/                       ← magic-link tokens, session guard, mailer
    ├── initializers/
    │   ├── mod.rs
    │   ├── auth.rs                 ← loads auth settings + session layer
    │   ├── bootstrap_stubs.rs      ← USE_UPSTREAM_STUBS=1 in-process stub mode
    │   ├── main_patient_service_client.rs
    │   ├── main_place_service_client.rs
    │   ├── main_worker_service_client.rs
    │   ├── main_thing_service_client.rs
    │   └── main_event_service_client.rs
    ├── main_patient_service/       ← Client trait + Patient + http + stub
    ├── main_place_service/         ← Client trait + Place + http + stub + label_path
    ├── main_worker_service/        ← Client trait + Worker + http + stub
    ├── main_thing_service/         ← Client trait + Folder projection + http + stub
    ├── main_event_service/         ← Client trait + MoveEvent projection + http + stub
    ├── models/                     ← intentionally empty
    └── tasks/
        ├── mod.rs
        └── seed.rs                 ← registers seed data with all five services
```

## See also

- [spec/](spec/index.md) — full specification (domain, use cases, route detail, response shapes, regulatory checklist, examples)
- [AGENTS.md](AGENTS.md) — working agreements for human + AI collaborators
- [index.md](index.md) — documentation landing page
- [Sibling Svelte app](../case-folder-front-end-with-svelte) — same domain, different stack
