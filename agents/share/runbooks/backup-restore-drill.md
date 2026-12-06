# Runbook: timed backup and restore drill (`OPS-1`)

A backup nobody has restored is an unverified hypothesis. This runbook turns
the per-service PostgreSQL backup/PITR design ([`spec/availability` §7](../../../spec/availability/index.md#7-backups--disaster-recovery))
into a **timed, repeatable restore drill** covering:

1. Isolated PostgreSQL restore (`pg_dump -Fc` / PostgreSQL 18 continuous
   archiving & point-in-time recovery);
2. Cryptographic audit-chain, checkpoint, and record integrity verification
   with the deployment's keys;
3. Cold node-local Tantivy search rebuild (`SEARCH-1` catch-up);
4. Event outbox reconciliation and RPO/RTO sign-off.

Related OPS-1 runbooks: [`integrity-activation.md`](integrity-activation.md),
[`paseto-key-rotation.md`](paseto-key-rotation.md),
[`reconciliation-divergence.md`](reconciliation-divergence.md),
[`event-bus-outage-replay.md`](event-bus-outage-replay.md), and
[`bulk-job-recovery.md`](bulk-job-recovery.md).

---

## 1. Pre-requisites & secrets handling

- **PostgreSQL 18 toolchain:** `pg_dump`, `pg_restore`, `psql` (plus `initdb`
  and `pg_ctl` for local ephemeral drills), aligned with
  [PostgreSQL 18 Continuous Archiving and Point-in-Time Recovery (PITR)](https://www.postgresql.org/docs/18/continuous-archiving.html).
- **Required integrity keys:**
  - Active root MAC key file: `<P>_INTEGRITY_MAC_KEY_FILE` (for `person`,
    `PERSON_INTEGRITY_MAC_KEY_FILE`) plus any rotated retired keys in
    `<P>_INTEGRITY_MAC_KEYS_RETIRED`. Without these keys, MAC verification
    reports rows as `unverifiable` rather than confirming integrity.
  - Pre-outage external signed audit checkpoint captured from
    `GET /api/audit/checkpoint` (stored outside the database).
- **Isolated target:** NEVER restore over a live database. Always restore into
  a separate database or isolated cluster with `<P>_EVENT_RELAY` left off (or
  pointed at a staging topic) until outbox state is inspected.
- **No secrets in reports:** Never paste `DB_URL` passwords or integrity MAC
  hex keys into drill logs or acceptance tickets.

---

## 2. Step-by-step timed restore drill

Start the **RTO wall-clock timer** at Step 2 (`pg_restore` / PITR recovery
start) and stop it only after Steps 3–5 all return `PASS`.

### Step 1 — Select backup & pre-backup checkpoint (RPO reference)

- Locate the latest `pg_dump -Fc` archive or base backup + WAL target
  (`recovery_target_time`).
- Retrieve the most recent off-box external checkpoint (`anchor_id`, `head`,
  `mac`) from checkpoint storage ([`integrity-activation.md`](integrity-activation.md)).

### Step 2 — Restore into an isolated PostgreSQL instance

```sh
createdb -h <isolated-host> -U postgres person_restore
pg_restore --no-owner --no-privileges -d "$RESTORE_DB_URL" person_backup.dump
```

Record row counts on `persons`, `audit_log`, and `event_outbox`, and verify
they match the source snapshot or expected PITR target.

### Step 3 — Boot service with required keys & fresh search directory

Mount `<P>_INTEGRITY_MAC_KEY_FILE` (read-only) and point `SEARCH_INDEX_PATH` at
a **brand-new empty directory** (simulating loss of node-local Tantivy
volumes). Start the service against `$RESTORE_DB_URL` and wait for
`GET /_health/ready`.

### Step 4 — Verify audit chain, record integrity, and checkpoint

```sh
curl -fsS "http://127.0.0.1:${PORT}/api/audit/verify?limit=10000&after=0"
curl -fsS "http://127.0.0.1:${PORT}/api/records/verify?limit=500&after=00000000-0000-0000-0000-000000000000"
curl -fsS -X POST "http://127.0.0.1:${PORT}/api/audit/checkpoint/verify" \
  -H "content-type: application/json" -d @checkpoint.json
```

All three must report `verified: true` / `honoured: true` with zero `breaks`
and zero `mismatched` records. `verified: true` speaks only for the page read:
repeat each of the first two with `after=<next_after>` until `next_after` is
`null`, then compare the summed `rows` and `records` with the table counts. Investigate any `mismatched` or `breaks` entries
before admitting traffic.

### Step 5 — Verify cold search rebuild (`SEARCH-1`) and reconcile outbox

1. Poll `GET /metrics.prom` until `person_search_index_pending_records` reaches
   `0` and `person_search_index_lag_seconds` drops to `0`, then run a
   representative query against `GET /api/persons/search?q=<known-family>` and
   confirm the restored record ID is returned.
2. Inspect `event_outbox`:

```sql
SELECT count(*) AS total_rows,
       count(*) FILTER (WHERE published_at IS NULL) AS unpublished_rows,
       MAX(occurred_at) AT TIME ZONE 'UTC' AS recovery_point_reached_utc
FROM event_outbox;
```

- `recovery_point_reached_utc` is the **actual RPO** achieved by this backup.
- Any rows with `published_at IS NULL` will drain idempotently once the relay
  is enabled (`EVENT-1` / [`event-bus-outage-replay.md`](event-bus-outage-replay.md));
  `link-graph-service` deduplicates replays via `processed_events` (`GRAPH-2`).

---

## 3. Automated drill runner

[`scripts/run-restore-drill.py`](../../../scripts/run-restore-drill.py)
automates this entire procedure (including RPO/RTO timing and secret-safe
JSON/Markdown reporting):

```sh
# Self-contained local ephemeral rehearsal (throws away cluster & keys on exit):
python3 scripts/run-restore-drill.py --ephemeral --build \
  --output-json /tmp/drill.json --output-md /tmp/drill.md

# Staging / real backup archive drill. --ephemeral refuses --dump-file and the
# database URL flags (it takes its own backup), and no --output-* path may be
# the archive or the MAC key; both exit 2 before anything runs.
# Staging drill:
python3 scripts/run-restore-drill.py \
  --dump-file /path/to/person_backup.dump \
  --manifest /path/to/person_backup.manifest.json \
  --checkpoint-file /path/to/checkpoint.json \
  --restore-db-url "postgres://.../person_restore" \
  --mac-key-file /run/secrets/person_mac.key \
  --verify-family "KnownFamily" \
  --environment "staging-uk" \
  --accepted-by "Jane Doe (Deployment Owner)"
```

---

### Independent evidence

Nothing the restored copy says about itself shows what it should hold. Capture
these **with the backup**, and keep them away from the database:

- **Checkpoint** (`--checkpoint-file`): the body of
  `GET /api/audit/checkpoint` on the live service.
- **Manifest** (`--manifest`): the archive's digest and the row counts it was
  taken from. Take the counts from the same snapshot as the dump (writes
  stopped, or `pg_dump --snapshot`), or parity will fail honestly.

  ```json
  {"dump_sha256": "<sha256sum of the archive>",
   "row_counts": {"persons": 0, "audit_log": 0, "event_outbox": 0}}
  ```

- The deployment's MAC key (`--mac-key-file`) and a family name known to be in
  the backup (`--verify-family`).

Each control is `PASS`, `FAIL` or `UNVERIFIED`; the record's verdict is the
worst of them. A control with nothing to compare against is `UNVERIFIED`,
which is not an acceptance. Exit status: 0 `PASS`, 1 `FAIL`, 2 refused
arguments, 3 `UNVERIFIED`.

`audit_chain` and `records` are `PASS` only if every restored row was
checked (the runner reads every page); otherwise `UNVERIFIED`, with the counts
in the evidence column. Some rows cannot yet be checked, so a drill is
`UNVERIFIED` when:

- any person has no hash, which includes people erased before 2026-12-05;
- any audit row is unchained.

An erased person now carries digests of the tombstone (`AUD-C14`). Erasing an
older tombstone again stamps them.

---

## 4. Rehearsal baseline record (local developer environment, 2026-12-02)

> **Scope note:** This record was measured locally on an ephemeral PostgreSQL 18
> cluster (`127.0.0.1`) with a minimal synthetic dataset (`1` person, `2` audit
> rows, `2` outbox events) to prove the restore toolchain end-to-end. Production
> deployment owners MUST re-run the drill on production-sized backups in the
> target UK environment and sign off below.

- **Drill ID:** `ops1-20261202T041936Z` (**PASS**)
- **Environment:** `local-ephemeral-baseline` (`ephemeral` PostgreSQL 18)
- **Recovery point reached (RPO, max `event_outbox.occurred_at`):** `2026-12-02T04:19:39.250Z`
- **Elapsed recovery time (RTO, `pg_restore` start → all checks green):** `0.922 s`
  - `backup_pg_dump`: `0.664 s` (`83,950` bytes custom archive)
  - `restore_pg_restore`: `0.179 s`
  - `service_boot`: `0.675 s`
  - `integrity_verification` (`/api/audit/verify`, `/api/records/verify`, `/api/audit/checkpoint/verify`): `0.022 s`
  - `search_cold_rebuild` (`SEARCH-1` catch-up from empty index to `pending=0`, query `RestoredPhklzhgz`): `0.016 s`
  - `outbox_reconciliation`: `0.000 s` (`2` total / `2` unpublished rows intact)
- **Accepted by:** `PENDING — deployment owner sign-off required`

---

## 5. Deployment owner acceptance & `patient-flow` production gates

Every production sign-off MUST record who accepted the drill and confirm visibility
of the open **`patient-flow` P0 production gates** declared in
[`patient-flow/spec/tasks.md`](../../../patient-flow/spec/tasks.md#production-gates-p0--design-only-until-a-real-deployment):

| Gate | Requirement | Current repository status |
|---|---|---|
| `PF-T-G1` | Clinical safety case (DCB0129 / DCB0160) + named Clinical Safety Officer (CSO) | Open — organisational / deployment owner deliverable |
| `PF-T-G2` | Information Governance: DPIA, DSP Toolkit, retention schedule, subject-access slice | Open — controller / IG lead deliverable |
| `PF-T-G3` | Security activation: `PATIENT_FLOW_REQUIRE_AUTH` on, ABAC policy mounted, TLS 1.2+, masked corridor mode verified | Partial — code & corridor redaction (kiosk device identity, `?masked=1`, ABAC `mask`) implemented; live instance activation check via `scripts/check-nhs-wales-conformance.py --service patient-flow` required |
| `PF-T-G4` | Resilience: HA deployment + failover test + paper fallback procedure | Open — deployment topology & ward operational sign-off required |

### Drill acceptance sign-off template

- **Deployment / service:** `<service & environment>`
- **Backup source / WAL target:** `<archive or PITR timestamp>`
- **Recovery point reached (UTC):** `<timestamp>`
- **Elapsed recovery time (RTO):** `<duration>`
- **MAC & checkpoint keys verified:** `<yes/no + key id>`
- **Search rebuild verified:** `<yes/no + lag=0 timestamp>`
- **Event outbox reconciled:** `<yes/no + unpublished count>`
- **Accepted by (Deployment Owner):** `<name, role, date>`
