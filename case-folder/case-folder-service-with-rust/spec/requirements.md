# Requirements (Axum edition)

> Part of the [Axum edition specification](index.md). These implement
> the product requirements in [root requirements](../../spec/requirements.md)
> (FR-/NFR- IDs referenced below). This file states the **API-level**
> requirements and acceptance criteria.

## API requirements

| ID    | Requirement                                                                                       | Root trace      |
| ----- | ------------------------------------------------------------------------------------------------- | --------------- |
| AR-1  | Expose a JSON API for folders, moves, places, patients, workers, stats, and a `/healthz` probe.   | FR-1..FR-9      |
| AR-2  | `POST /api/moves` records a move: snapshot worker, write Event audit log + update Thing cabinet.   | FR-1, NFR-2     |
| AR-3  | `POST /api/folders` finds-or-creates the patient upstream and creates the folder + initial event.  | FR-2            |
| AR-4  | All list endpoints use the `{ items, query? }` envelope; single resources are unwrapped.           | NFR-6           |
| AR-5  | Validate NHS Numbers (Modulus 11) and required fields server-side; reject with `422` field errors. | NFR-1           |
| AR-6  | `GET /api/stats` and `GET /api/patients/{nhs}` soft-fail to partial/snapshot data on upstream loss. | NFR-3           |
| AR-7  | All other endpoints hard-fail with `503` when an upstream is unreachable.                          | NFR-3           |
| AR-8  | Run fully against in-process stub upstreams via `USE_UPSTREAM_STUBS=1`.                            | NFR-7           |
| AR-9  | Own no local domain tables; proxy the five Main-X-Services; snapshot labels on write.              | NFR-4, NFR-2    |
| AR-10 | No HTML, templates, CSS, or client JS — JSON only.                                                | (scope)         |
| AR-11 | `GET /metrics.prom` counts every answer given, by status class only (never a path or caller), without a session. | (operations) |

## Acceptance criteria

- **AC-AR2:** `POST /api/moves` with a `worker_id` returns `201` +
  `Location` and the resulting `MoveEvent` carries snapshotted worker
  name + role; a blank `worker_id` with `moved_by` text snapshots the
  free text; both blank → `"Unknown porter"`.
- **AC-AR2a:** when the event is recorded but the folder's cabinet cannot
  be updated, `POST /api/moves` returns `503` naming the event; repeating
  it returns `201` and updates the cabinet (root design D-8).
- **AC-AR2b:** when the Main Place Service cannot look up
  `to_cabinet_id`, `POST /api/moves` and `POST /api/volumes/{id}/move`
  return `503`; when it knows no such cabinet, `422` on `to_cabinet_id`.
  Neither writes anything (root design D-8).
- **AC-AR2c:** when the Main Worker Service cannot look up `worker_id`,
  the same two endpoints return `503`; when `worker_id` is malformed or
  names no worker, `422` on `worker_id`. Neither writes anything, and the
  typed `moved_by` is never recorded in the worker's place. To record a
  free-text mover, leave `worker_id` out.
- **AC-AR3:** `POST /api/folders` for a new NHS Number creates the
  patient upstream and returns `201`; for an existing patient,
  `patient_name`/`date_of_birth` may be omitted.
- **AC-AR3a:** when the folder is created but its "Folder created" event
  cannot be recorded, `POST /api/folders` returns `503` naming the folder,
  not `201`. The folder stays. The message says not to create it again and
  to record the event with `POST /api/moves`.
- **AC-AR3b:** when the Main Thing Service cannot look up the requested
  volume, or cannot create the folder, `POST /api/folders` returns `503`.
  A folder is never filed outside a volume because the lookup failed. A
  volume id that names no volume is still ignored, and a title already
  taken is still a `422`.
- **AC-AR3c:** when the Main Place Service cannot look up `cabinet_id`,
  `POST /api/folders` and `POST /api/volumes` return `503`; a malformed or
  unknown `cabinet_id` is a `422`. Neither registers a patient or creates
  anything.
- **AC-AR3d:** a volume or place write the upstream service fails is a
  `503`: `POST /api/volumes`, `PATCH /api/volumes/{id}`, `DELETE
  /api/volumes/{id}/folders/{fid}` and `POST /api/places`. A volume title
  already taken stays a `422` on `title`, and a volume that does not exist
  a `404`.
- **AC-AR5:** an invalid NHS Number returns
  `422 { "errors": { "nhs_number": "…" } }`.
- **AC-AR6:** with the Main Patient Service down, `GET /api/patients/{nhs}`
  returns `200`, `patient: null`, `patient_service_match: false`, and the
  folders derived from Thing snapshots.
- **AC-AR7:** with the Main Thing Service down, `GET /api/folders`
  returns `503 { "error": "Main Thing Service unreachable: …" }`.
- **AC-AR8:** the request-test suite passes with no real upstreams.

Traceability to design lives in [design.md](design.md); delivery status
in [tasks.md](tasks.md).
