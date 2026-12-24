# Changelog

All notable changes to this crate are documented here.

Format: [Keep a Changelog](https://keepachangelog.com/en/1.0.0/);
versioning: [SemVer](https://semver.org/spec/v2.0.0.html). See also:
[`index.md`](./index.md), [`spec.md`](./spec/index.md), [`README.md`](./README.md).

## [Unreleased]

### Fixed — a merge kept an old copy of both records (UPD-3)

- A merge read both records before it locked them, so an edit committed in
  between was overwritten. It now locks both first, then decides on and folds
  what it reads.
- **Changed:** a merge whose record a concurrent delete or merge took first
  answers `404`, like any merge of a deleted record, not `409`
  `merge_conflict`.
- The audit rows of a merge, and of the links it moves, commit with it. They
  were written afterwards, so a crash or a failed write left a merge with no
  trail.
- A delete that waited for an erasure or another delete answers `404` and
  changes nothing, on REST, FHIR and gRPC. It used to rewrite the deletion
  time and the digests.
- An update that waited for an erasure or a delete answers `404` on REST and
  FHIR, not `500`.
- The duplicate gets a `replaced_by` link to the survivor.

### Fixed — an erasure left copies behind (UPD-4)

- Erasing a worker now also clears its rows in `event_outbox`, the `role` and
  the audit rows of its cross-service links, its assessments' audit rows,
  the review queue's
  evidence about it, and the events buffered in memory. The retention sweep
  does the same.
- An erasure, and each one the retention sweep makes, now emits `unlinked` for
  every cross-service link it withdraws and `deleted` if the worker was live.
  It emitted nothing, so the link graph kept the edges.
- A cross-service link created or withdrawn while its worker is erased or
  deleted answers `404` and writes nothing. Withdrawing an edge that another
  request just withdrew is `404` too.
- **Changed:** the audit row of a create, update, delete or link write commits
  with it, so an erasure cannot run between the two. A write whose audit row
  fails now fails too; it used to succeed with only a log line.
- **Added:** the erase response has `outbox_rows_cleared` and
  `also_held_by`. Records merged with the erased one may hold data copied
  from it and are not erased with it: erase each one `also_held_by` names to
  complete the erasure.

### Fixed — the merge response ignored masking (UPD-6)

- `POST /api/workers/merge` returned the whole survivor to a caller whose reads
  are masked. `main_worker` is now masked as `GET` masks it, and `null` where
  the policy denies the read. `transferred_data` is `null` unless the caller
  may read both records unmasked.
- `GET /api/workers/{id}/audit/disclosures` answers for a deleted worker. It was
  `404`. An unknown id gives an empty accounting, not `404`, as its audit trail
  does.

### Fixed — a masked caller could overwrite what it was not shown (UPD-2)

- With `WORKER_REQUIRE_AUTH` on, a caller who sees a worker masked could `PUT` the
  masked view back and store the redacted values over the real ones.
  **Changed:** `PUT /api/workers/{id}` and `PUT /fhir/Practitioner/{id}` now answer
  `403` when any of the record is masked for the caller, on the write or on the
  read. `mask:assessments` alone does not refuse them; it refuses
  `PUT /api/workers/{id}/assessments/{assessment_id}`, which could overwrite
  hidden scores and notes.
- These writes, and an assessment's withdrawal, take the record-level decision on the row they have locked. It was
  taken on an earlier read, so an edit in between could change what it was
  about.

### Fixed — routes that skipped the record-level decision

- With `WORKER_REQUIRE_AUTH` on, `GET /api/workers/{id}/export`, `/masked` and
  `/audit`, `POST /api/workers/merge` and `POST /api/workers/{id}/erase` ignored
  `resource.*` rules, so a caller refused a worker could still read or destroy
  it. They now answer `403` as `GET /api/workers/{id}` does. Merge needs the
  policy's leave on both records.
- The export honours `mask` obligations, and `/audit` leaves out
  `old_values` and `new_values` under one.
- `GET /api/audit/recent` and `GET /api/audit/user` now need the
  `destructive` permission (`access=admin` or `svc=true` by default). Any
  signed-in caller could read every record's snapshots there.
- The audit trail and erasure of a soft-deleted worker still work for a caller
  the policy allows. An id with no stored record needs the `destructive`
  permission.

### Fixed — a missing search index directory

- The service creates `SEARCH_INDEX_PATH` at boot. It failed to start when the
  directory did not exist, as on a fresh checkout.

### Changed — `axa` 0.25.0

- Upgraded to `axa` 0.25.0 and `axa-test` 0.16.0. TLS, database connections
  included, runs on `aws-lc-rs`.
- Fixed: a bulk job lost with its worker, which the queue now leaves
  `needs_review`, is marked `failed` instead of staying `running`. The queue adds
  `axa_queue.safe_to_repeat` itself at boot.

### Changed — `axa` 0.20 to 0.24 (AXA-24)

- Also `axa-test` 0.11 to 0.15. No source change was needed.
- Production now refuses to boot with a setting `axa` renamed
  (`DATABASE_URL`, `LOCO_ENV`, `BODY_LIMIT_BYTES`,
  `HEADER_READ_TIMEOUT_SECONDS`, `HTTP_CSP`); before, it was ignored.

### Changed (breaking) — a remote Fluvio broker needs TLS (BUS-4)

- Fluvio connections can now use mutual TLS: `WORKER_FLUVIO_TLS_DOMAIN`,
  `_TLS_CA_FILE`, `_TLS_CERT_FILE` and `_TLS_KEY_FILE`. A broker that is not
  on loopback and has none is refused, and the relay does not start,
  unless `WORKER_FLUVIO_ALLOW_INSECURE=true`. Before this, events always
  crossed the network in clear.

### Changed — a proven pair is flagged whatever its score (AUD-M18)

- A candidate whose evidence is `proven`, such as one sharing a unique
  identifier, now appears in `check-duplicates`, refuses a create with
  `409` and is queued `pending` by `deduplicate`, even when its score is
  low. It is never merged on that account.

### Changed — column encryption uses `aws-lc-rs`

- AES-256-GCM moved from `ring` to `aws-lc-rs`. The envelope is unchanged:
  a test opens one written by the earlier implementation.

### Changed — an erased record verifies (AUD-C14)

- Erasure stamps digests and the MAC over the tombstone instead of nulling
  them, and marks the row in the new `erased_at` column (two migrations).
  Records erased earlier are marked but stay `unhashed` until erased
  again.

### Fixed — record metrics never moved (AUD-M28)

- The `worker` created, updated, deleted and matched counters, the match-score
  histogram and the search-duration histogram were exported and never
  updated.

### Fixed — requests were not counted (AUD-M27)

- `http_requests_total` was declared and never incremented. So was `http_request_duration_seconds`. Both now update on every answer.

### Fixed — a write during an index rebuild failed as busy (AUD-M13)

- A rebuild holds the directory's write lock until it is committed or
  dropped, so another engine in the process waits for it.

### Fixed — background index writes block the runtime (AUD-M26)

- The retention sweep writes the search index on the blocking
  pool. `retention::sweep` takes `&Arc<SearchEngine>`.

### Added — batch deduplicate reaches the whole registry (AUD-M22)

- `deduplicate` takes `limit` and `after` and answers `next_after`, so
  successive calls take every active record as a probe; probes are also
  compared with their blocked candidates.

### Fixed — request-path index writes run off the runtime (AUD-M21)

- A handler's search index write waited for the writer lock and committed on
  a runtime thread. It now runs on the blocking pool, and the response still
  waits for it.

### Fixed — a merge moves cross-service links to the survivor (AUD-M24)

- The merged worker's links stayed on the retired record, so the survivor
  did not list them and erasing it did not withdraw them. They now move in
  the merge transaction. Where the survivor already holds the same link, the
  other is withdrawn. Links stranded by earlier merges are not repaired.

### Added — `deduplicate` says what it covered (AUD-M19)

- The response has `all_records_scanned` and `all_pairs_compared`. A scan
  reads only part of a large registry, and nothing said so before. The
  coverage itself is unchanged.

### Fixed — search catch-up blocked the async runtime

- Catch-up wrote the index on an async worker thread. A slow write could hold
  up other tasks, the one returning a database connection included, until
  requests timed out waiting for one. The write now runs off the runtime.
- Two search engines on one index directory in one process now share a write
  lock, instead of the second failing with `LockBusy`.

### Added — search catch-up (AUD-G9)

- Each replica now catches its search index up with writes made elsewhere or
  missed here, as person-service does. New migration, four
  `worker_search_*` metrics, `SEARCH_SYNC_INTERVAL_MS` and
  `SEARCH_SYNC_BATCH_SIZE`. The first start after upgrading reads every
  worker once.

### Fixed — stale names in search (AUD-G9)

- An update or merge added a second search document and kept the old one, so
  a worker was still found by a replaced name. Indexing now replaces the
  document. Run `task search_reindex` once to clear old copies.

### Fixed — default event topic (AUD-G13)

- The default topic is now `mxi-worker-events`; Fluvio refuses the dots used
  before, so the real-broker relay could not publish with the default.

### Fixed — duplicates missed by name-only candidate selection

- A worker sharing a tax ID, identifier or passport with a new record under a
  different family name was never compared. They are now, so a worker who
  changed family name is flagged and creating the new record can answer `409`
  (AUD-M17). Whether the pair is flagged is still the matcher's score.
- Migration `2026120500000003` indexes those values.

### Fixed — duplicates missed among namesakes

- When more workers matched a family name and birth year than the name search
  returns, a duplicate could be left out and not flagged.
  Namesakes sharing the birth date or first given name are now compared too,
  up to 1,000 (AUD-M15). A match response still holds at most 100. New index migration `2026120500000001`.

### Added — `task search_reindex`

- `worker-service task search_reindex` rebuilds the search index from the
  database in one commit. Stop the service first (AUD-M11).

### Fixed — concurrent writes left records out of the search index

- A write arriving while another was indexing failed with `LockBusy`: the
  record was saved but not indexed, so search and duplicate detection could
  not see it. Index writes now take turns (AUD-M10).
- To recover records already missed, run `task search_reindex` (below).

### Added — outbox metrics

- `/metrics.prom` now reports the event outbox backlog, the age of the next
  row to send, whether that read worked, and failed sends
  (`worker_outbox_*`, AUD-M6).

### Fixed — soft-deleted records were never verified

- `/api/records/verify` skipped every soft-deleted record, so an edit to one,
  or a deletion made directly in the database, went unreported. `integrity_resign` skipped them too, leaving their MACs on a retiring key; it now re-signs them, and stops on a row it cannot read.
- A deleted record whose digests were never restamped on deletion will now be
  reported as mismatched.

### Fixed — SIEM export counted rejected records as delivered

- A collector's OTLP partial success was ignored. The batch's `seq` range
  and rejected count are now kept in `siem_export_rejections` (run the
  migration), counted by `worker_siem_rejected_records_total` and logged as an
  error. They are not replayed; OTLP does not say which records they were.
- Redirects are no longer followed: a redirected export became a `GET` whose
  `200` read as delivery.
- A `2xx` with a body that is not an OTLP response now retains the cursor.

### Fixed — assessment writes against one another, and key rotation

- Key rotation rewrote each assessment from an earlier read, so it could undo
  an edit or a withdrawal. It now locks and re-reads each row. REST update and
  delete had the same race and now lock too; an edit that overlaps a
  withdrawal answers `404`.
- `assessment_reencrypt` examined only the newest 10,000 rows, so a key could
  look unused while rows still needed it. It now examines every row, reports
  `remaining` by key id and exits non-zero while any remain.
- **Breaking:** `limit:` is refused; use `batch:` for the batch size. A
  dry run that finds rows to move now exits non-zero.

### Fixed — erasure and retention against concurrent writes

- A retention sweep could erase a record that had been reactivated or
  restored after it was selected. Each candidate is now locked and re-checked;
  the report adds `records_requalified`.
- An erasure that overlapped an update could leave that update's names and
  other child rows behind. Erasure now locks the record first.
- A merge could write personal data back onto an erased survivor. A
  soft-deleted or erased record now takes no update or merge.
- Scheduled and CLI sweeps left purged records in the search index. They now
  remove them and report `search_removals_failed`. `retention::sweep` and
  `retention::spawn` take the search engine.

### Changed — outbound TLS prefers post-quantum key exchange

- TLS now uses `rustls` on `aws-lc-rs` with `prefer-post-quantum`, so the
  hybrid `X25519MLKEM768` is offered first; a peer without it still gets a
  classical group. PostgreSQL connections are **not** covered:
  `sqlx` still takes `ring`. See
  [post-quantum cryptography](../../spec/post-quantum-cryptography/main-x-service.md). Test: `tests/post_quantum_tls.rs`.

### Changed — signed cursor pagination on list, search, and review queue (`CUR-1`)

- `GET /api/workers`, `GET /api/workers/search`, and `GET /api/workers/review-queue` now page through `axa::cursor_pagination` (`CursorPage` + `CURSOR_KEY` via `src/cursor_key.rs`, initialised in `App::after_routes`) with `Link: rel="next"` headers and `MAX_LIMIT = 500` (refused with `422 invalid_page`, never clamped).
- Removed `?offset=` and `MAX_LIST_OFFSET` from the REST handlers (`src/api/rest/handlers.rs`) and removed the 500-row clamp in `db::review_queue::list` (`OFFSET $3` added); more-follow is decided before record-level ABAC visibility filtering so concealed/deleted rows do not end a cursor walk early. Added `tests/review_queue_paging.rs` and updated `tests/api_integration_test.rs`.

### Fixed — a merge no longer doubles a shared address

- The merge's address transfer, commented "not already present", pushed
  every address of the duplicate, so merging two records at one address
  left the survivor holding it twice. A held address is now skipped
  (compared as serialized, since `Address` has no `PartialEq`).

### Added — merge transfer unit tests

- `transfer_worker_data` carries across what the survivor lacks and skips
  what it already holds (identifiers, contacts, documents, emergency
  contacts, addresses), records the identifiers and tax id it moved, keeps
  a survivor's own tax id, keeps the duplicate's name as an old alias, and
  links the survivor to it.

### Added — relay drain and FHIR conversion tests

- `tests/relay_drain.rs`, ported from person: a failing sink publishes
  nothing, a working one stamps `published_at` without resending, and the
  retention purge removes published rows (the relay was 43% covered).
- FHIR conversion unit tests: contact points of every system and use,
  addresses, marital status and identifiers round-trip; an unknown or
  valueless contact point is dropped and an unknown use is none; marital
  status falls back to the first coding (the module was 76% covered).

### Added — the bulk links pull is tested as a privileged read

- `tests/bulk_links_enforced.rs`: with enforcement on and the default
  policy, a caller with no attributes or `access=write` is `403`, a
  machine peer or an admin is `200`, and no token is `401` (SEC-G1). The
  test fails if the pull is classified as an ordinary read.

### Fixed — a far-future `since` panicked the bulk links pull (SEC-M10)

- `GET /api/workers/links?since=2999-01-01T00:00:00Z` panicked into a
  `500`: the instant went through an `i64` of nanoseconds, which ends in
  2262. The conversions now go through seconds and the sub-second part,
  caller input converts fallibly (out of range ⇒ `422`), and both
  directions are total over the years `time` holds.

### Added — HTTP tests for the review queue, checkpoints, merge and 404s

- `tests/handlers_http.rs`: the review-queue list and decision endpoints
  (first writer wins: a second decision is `422`, an unknown id `404`);
  the audit checkpoint is honoured, and an altered one is named
  `rows_deleted`, `head_changed` or `anchor_missing` without touching the
  shared chain; a merge carries the duplicate's identifiers and addresses
  to the survivor and the duplicate stops being served; the audit listings
  answer; every single-worker endpoint is `404` for an unknown id, except
  erasure, which is idempotent and answers by design.

### Fixed — FHIR writes take the native validation

- `POST` and `PUT /fhir/Practitioner` skipped `validate_worker`, which
  `POST /api/workers` runs, so a FHIR write bypassed the required-field and
  format rules and the SEC-M1 input-size caps. They now answer a failure
  with a `422` `processing` `OperationOutcome`, one issue per problem.

### Fixed — FHIR writes take the record-level decision (SEC-G10)

- `PUT` and `DELETE /fhir/Practitioner/{id}` went straight to the
  repository, skipping the `authorize_record` check the REST writes run on
  the stored worker, so a `resource.*` policy (e.g. no writes to an
  inactive worker) was enforced on `/api/workers` and bypassed on `/fhir`.
  They now load the worker, refuse with an `OperationOutcome` when the
  policy does, and answer `404 not-found` for an unknown id instead of a
  `500`. New tests cover FHIR create/update/search/delete and
  `/fhir/metadata`.

### Added — HTTP tests for reading, changing and deleting assessments

- `tests/assessments_http.rs`: `GET`, `PUT` and `DELETE
  /api/workers/{id}/assessments/{assessment_id}` and the assessment
  profile had no HTTP test. Each is now driven against Postgres, and an
  assessment named under another worker's id is a `404` for read, update
  and delete alike, leaving it unchanged, so a caller allowed one worker
  cannot reach another's results by id. Status moves follow the
  transition rules (an illegal or unknown status is `422` and changes
  nothing); a deleted assessment is gone from reads and the profile.

### Added — GDPR residency and lawful-basis declarations (NW-6)

- `WORKER_DATA_RESIDENCY`, `WORKER_LAWFUL_BASIS`, `WORKER_ART9_CONDITION` and
  `WORKER_TRANSFER_SAFEGUARD`, each `undeclared` until set, are reported under
  `data_protection` at `GET /api/compliance` and recorded on every audited
  access, with `cross_border: true` when `X-Destination-Region` lies outside
  the declared residency. They record; they do not block.

### Fixed — FHIR reads are audited (T-27)

- With `WORKER_AUDIT_READS` on, `GET /fhir/Practitioner/{id}` writes the
  same `READ` audit row `GET /api/workers/{id}` writes, once the read is
  allowed, and a FHIR search writes one `SEARCH` row against the nil id,
  as REST search does. A read through FHIR used to leave no trace. With
  `WORKER_AUDIT_FAIL_CLOSED` on, a refused audit write is a `503`
  `OperationOutcome`.

### Security — record-level reads on the FHIR surface (T-26)

- With `WORKER_REQUIRE_AUTH` on, `GET /fhir/Practitioner/{id}` takes the
  REST read's record-level decision (a denial is a `403` `OperationOutcome`,
  a `mask` obligation returns the masked worker), and FHIR search leaves
  out a worker the caller may not read, counts only what it shows, and
  drops a masked worker that only a masked value would match. Nothing
  changes with the flag off.

### Security — SEC-G3 on every aggregate read (T-25)

- List, search, gRPC `ListWorkers`, `match`, `check-duplicates` and the
  create-time `409` apply the caller's record-level read visibility, as a
  single `GET` does: a record the policy denies is omitted (a duplicate
  candidate is dropped before scoring, so it never makes a create a
  `409`), and a `mask`-obligated one is masked, duplicate candidates with
  only the evidence aggregate. No change with `WORKER_REQUIRE_AUTH` off.

### Changed — axa 0.11

- `axa` 0.10 → 0.11 and `axa-test` 0.1 → 0.2. **Deploy settings change before
  the new binary goes out**: the database is `DB_URL`, not `DATABASE_URL`
  (production refuses to boot without it), and the test suites read `DB_URL`
  too. `HTTP_CSP`, `BODY_LIMIT_BYTES` and `HEADER_READ_TIMEOUT_SECONDS` are now
  `HTTP_CONTENT_SECURITY_POLICY`, `HTTP_REQUEST_BODY_LIMIT_BYTE_COUNT` and
  `HTTP_REQUEST_HEADER_READ_TIMEOUT_SECONDS`, and `LOCO_ENV` is not read.
- The health routes are `/_health/live`, `/_health/ready` and
  `/_health/startup`; `/_ping`, `/_health` and `/_readiness` answer `404`. The
  auth guard's public allow-list moved with them, and now also leaves
  readiness and startup public, so a probe needs no token.
- A database that cannot serve answers `503` with `Retry-After: 5`, not `500`.
  Responses carry `cross-origin-opener-policy`, `cross-origin-resource-policy`
  and `permissions-policy`, and a response that sets a cookie is `no-store`.

### Changed — axa 0.10

- `axa` 0.9 → 0.10. Its `testing` feature is gone: the test helpers come from
  the new `axa-test` 0.1 dev-dependency, imported as `axa_test::prelude` or
  `axa_test::TestServer`. Test code only; nothing at run time changes.

### Added

- Match evidence (`agents/share/match-evidence.md`) on every scored
  pair: `match`, `check-duplicates`, the create-time `409`, the batch
  scan and the stored review queue carry an `evidence` object
  (`weight_bits`, `fields_compared`, `contradictions`, `strength`,
  `components`). Review-queue rows store it in a new nullable `evidence`
  column (migration `2026110900000001_review_queue_evidence`). Evidence
  is weighed with value frequencies for given name, family name and
  birth date, counted over the registry once it holds 1 000 workers
  (T-24).

### Changed

- The batch scan marks a pair `automerged` only when its score clears
  `auto_merge_threshold` **and** its evidence is `proven`. A pair that
  merely agrees on name and birth date, or one with conflicting
  identifiers, stays `pending` whatever its score (T-24).
- The match score, `quality` and `score_breakdown` are the
  `worker-matcher` engine's. A component either worker lacks is left out
  of the score, not counted as `0`, so identical workers with no shared
  identifier score `1.0` and a second create of one is a `409`
  `duplicate_detected`. `quality` bands are now `certain` ≥ 0.90,
  `probable` ≥ 0.75; `score_breakdown` lists only the components both
  workers hold, under the matcher's names (T-23).

### Fixed

- A merge succeeds when the duplicate holds an identifier, which moves to
  the survivor. It failed every time on the identifier's unique key. A
  create or update carrying an identifier another worker holds answers
  `409` `conflict`, not `500` (T-22).
- The masked view masks emergency contacts' phone, SMS and fax numbers,
  as it does the record's own; they were shown whole (repo `tasks.md`
  SEC-G9).
- The duplicate check on create finds a family name of more than one
  word, and a worker created a moment before. `POST
  /api/workers/deduplicate` honours a `threshold` below the configured
  one (T-21).
- Two concurrent merges can no longer both apply. `merge` locks both
  records and checks they are still active before writing; the loser
  answers `409` `merge_conflict` and changes nothing (repo `tasks.md`
  SEC-B5b).
- `POST /api/workers/merge` refuses to merge a record into itself, with
  `422`. It used to apply the survivor and then soft-delete the same
  record, so the request deleted it and answered `500` (repo `tasks.md`
  SEC-B5b).
- Masking no longer panics on a value with a multi-byte character.
  `mask_value`, which masks tax ids, identifier values, document numbers and contact values, cut the string at a byte offset, so a value such as `"€€€€€€"`
  made the masked view, and any masked list or search holding that
  record, answer `500`. It now counts characters (repo `tasks.md`
  SEC-M9).
- The outbox relay's ack stamps `published_at` from this process's clock,
  the clock `purge_published` builds its retention cutoff on. It took
  Postgres `CURRENT_TIMESTAMP`, so drift between the two clocks purged
  delivered rows early or kept them late by the drift.

- Address retention (`scrub_addresses`, `count_unscrubbable_addresses`)
  measures "older than N days" on this process's clock, the clock that
  stamped `audit_log."timestamp"` (the chain hashes it, so the database
  cannot). It compared with Postgres `now()`, so an application clock
  behind the database's scrubbed addresses early by the drift, and one
  ahead kept them past their retention.

### Changed

- **Persistence moves from SeaORM to sqlx** (spec §10, §13 SQ-1; the
  repo's `spec/tech-stack/index.md` §5). Every statement is a
  `query!` / `query_as!` / `query_scalar!` literal in `src/db/`, 91 of
  them, checked against the committed `.sqlx/` data; the SQL that lived
  in handlers, compliance, the relay and the integrity task (record
  verification, erasure, checkpoints, the address scrub, the MAC
  re-sign, the relay purge) moved in. Optional filters are static
  parameters and erasure's table sweep is one literal per table, so
  there is no `QueryBuilder` and no allowlist entry. The 24 migrations
  move unchanged into sqlx's flat layout, names kept, and the
  `migration/` crate is gone; `pg_dump --schema-only` of a database
  migrated each way is identical apart from the bookkeeping table, so a
  database the old code migrated must be recreated. The hash chain and
  checkpoints, address retention, record and assessment digests and
  MACs, ABAC masking, `same_identity` links, gRPC, FHIR, the outbox,
  the review queue, merge and consent behave as before; every
  serialized row keeps its shape. Unique normal dependencies fall from
  389 to 350. `SeaOrmWorkerRepository` is now `PgWorkerRepository`.
- A database error's text is sqlx's own message
  (`Database error: error returned from database: …`) rather than
  SeaORM's wrapping of it (`Database error: Execution Error: …`). An
  update or soft delete that matches no row is still `None of the
  records are updated`.
- A new worker's `created_at` and `updated_at` are the write
  transaction's `CURRENT_TIMESTAMP`, not this process's clock (two
  readings of it, before), so they are equal now that the digest stamp
  is an `UPDATE` the `updated_at` trigger sees.
- The relay poll's `FOR UPDATE SKIP LOCKED`, pinned before on the SQL
  text SeaORM generated, is pinned by a DB test that holds rows in one
  transaction and polls from another.

### Fixed

- **INT-V1: a fresh or updated record failed `/api/records/verify`.**
  Its digests covered the worker the caller sent, but storage does not
  keep that exactly: an address's `use_type` is not stored and a time of
  death is truncated to microseconds. Create, update and merge now stamp
  all three digests over the record read back inside the write's
  transaction (`stamp_digests`). The new DB test
  `a_written_record_verifies` (a fresh, an assessed and an updated
  record verify, a row edited in SQL is flagged) failed on the SeaORM
  code and passes.
- **WK-D1: telecom, links, name and identifier uses, and `OTHER`/`ODS`
  identifiers could not be stored.** The name and identifier uses, the
  identifier type, a contact's system and use, and a link's type were
  written in their Rust `Debug` spelling (`Official`, `Other`, `Phone`,
  `Seealso`), which the tables' lowercase CHECK constraints refuse, so
  any create or update carrying one answered `500`. They are now
  written as their serde wire tokens (`official`, `OTHER`, `phone`), and
  a link type as the column spells it (`replaced_by` for the wire's
  `replacedby`), and read back case-insensitively. The JSON API is
  unchanged. A new migration, `2026110800000001_identifier_type_ods`,
  adds `ODS` to the identifier-type CHECK, which never listed it. The DB
  test `enum_columns_round_trip` answered `500` before and passes;
  `a_written_record_verifies` now carries telecom, links and every use.
- **WK-E1: erasure kept `content_mac`.** It nulled the two digests but
  left the MAC, a keyed digest of the erased content. It is nulled with
  them (`tests/erasure_db.rs`, `erasure_nulls_the_mac_with_the_hashes`).
- **WK-E2: erasure redacted audit rows before taking the chain lock,**
  so a row about the subject appended in between committed unredacted.
  `db::audit::lock_chain` now takes it first, on the erasure's
  transaction, as person and case do. The DB test holds the lock in a
  second session until `pg_locks` shows the erasure waiting, appends a
  row, and checks it was redacted; it redacted one row instead of two
  before the fix. `AuditLogRepository::log_access_on` writes an access
  row on the caller's connection.
- **WK-A1: undated assessments listed first.** `list_for_worker` orders
  `administered_on DESC NULLS LAST`, as its doc and the API spec say;
  Postgres sorts `NULL` first under `DESC`.
- **WK-A2: a capped `/api/records/verify` checked arbitrary
  assessments.** The assessment half read `LIMIT n` with no `ORDER BY`.
  It now takes the newest, `updated_at DESC, id DESC`. The DB test edits
  the newest of twelve assessments and asks for `limit=3`; it was missed
  before and is caught now.
- **WK-E3: an erased worker could not be reassembled.** Erasure wrote
  its `(erased)` tombstone name with `is_primary` left at `false`, so
  any read of the deleted row through the repository failed with
  "Worker has no primary name". The live REST and gRPC reads skip
  deleted rows, so they were unaffected. The tombstone is now inserted
  primary, and the new migration
  `2026110800000002_erased_tombstone_name_primary` flags tombstones
  earlier erasures wrote (only a given-name-less `(erased)` name on a
  retired, unhashed row of a worker with no primary name). The digests
  stay NULL (WK-E1); nothing is rehashed. A new
  `db::repositories::stored_record` reads a row deleted or not. DB tests
  `an_erased_record_reassembles_as_its_tombstone` (failed before) and
  `the_backfill_flags_an_old_non_primary_tombstone` (failed with the
  migration emptied); the HTTP erasure test now also asserts the
  tombstone is primary, and failed before.
- **WK-F1: FHIR sent `replacedby` for a `replaced-by` link.** The
  `Practitioner.link.type` code was the `LinkType` `Debug` name
  lowercased. Each variant is now mapped to its FHIR R5 `link-type`
  code (`replaced-by`, `replaces`, `refer`, `seealso`). The inbound
  conversion reads no links, so there is nothing to accept there. Unit
  test `every_link_type_is_sent_as_its_fhir_code` failed before.
- **WK-V1: the worker half of a capped `/api/records/verify` was not
  stable.** It ordered by `updated_at DESC` alone; it now orders
  `updated_at DESC, id DESC`, a total order since `id` is the primary
  key. DB test `tied_updated_at_rows_are_read_in_id_order` (twelve rows
  sharing one `updated_at`, `limit` 5) read the wrong rows before.

### Added

- Request limits per client through `axa::ratelimit`, in
  `src/client_limits.rs`, both off unless set: `RATE_LIMIT_PER_MINUTE`
  counts a client's requests, and `LOCKOUT_AFTER_FAILURES` the `401`s it
  earns in fifteen minutes. A client past either gets a `429` problem with
  `Retry-After`. Behind a proxy, `TRUSTED_PROXIES` must list it. A bad
  value stops the service at boot.

### Changed

- Handlers take `Json`, `Path` and `Query` from `axa::extract` instead of
  axum. A request they cannot read is answered with a problem whose
  `detail` says what was wrong, without quoting what was sent, where
  axum's rejection reached the caller as a bare status. Statuses are
  unchanged. FHIR handlers keep axum's.

### Changed

- API version negotiation comes from `axa::versioning` (axa's `versioning`
  feature). The crate's own version module is gone; it behaved the same,
  serving only `1.0` on `/api` paths. **An unsupported `Accepts-version`
  is now an RFC 9457 problem**, with `code` `unsupported_api_version` and
  `requested` and `supported` as members, where it was a plain JSON
  `{error, requested, supported}`.

### Changed

- **OTLP export comes from `axa::opentelemetry`** (axa's `opentelemetry`
  feature). `src/observability.rs` and its direct `opentelemetry*` and
  `tracing-opentelemetry` dependencies are gone. `App::init_logger` starts
  export, `App::with_telemetry` layers the request metric and `traceparent`
  header, and `App::on_shutdown` sends what is queued.
- **Breaking for deployments:** an unset `OTLP_ENDPOINT` now means export
  is off, where it meant `http://localhost:4317`. Plain `http` to a host
  other than this one stops the service at boot unless
  `OTLP_ALLOW_INSECURE=true`. The exported request span is axa's
  `http-request`, where it was `http.server.request`.

### Changed

- **Breaking: responses are bare JSON, and errors are RFC 9457 problems.**
  The `{success, data, error}` `ApiResponse` envelope is gone: a success is
  the payload itself, and an error is `application/problem+json` with
  `type`, `title`, `status`, `detail`, a lowercase `code` (`not_found`,
  `duplicate_detected`, `validation`, …) and, where there is context,
  `errors` (a duplicate `409` carries its candidates there). A `500` has no
  `detail` and its cause is logged, where the old body sent the database
  error text. The assessment endpoints, which answered errors as a bare
  `{"error": …}` (with `details` on a validation `422`), answer the same
  problems, the validation list in `errors`. Statuses are unchanged, and FHIR
  errors stay `OperationOutcome`. `src/api/mod.rs` has `ok` and `ApiProblem`
  in place of `ApiResponse` and `ApiError`. See `spec/restful` §1.3.

### Changed

- axa 0.6.1. Every error axa answers is an RFC 9457 problem,
  `application/problem+json`, with `code` in place of `error` and `detail` in
  place of `description`. Axum's own refusals, such as an unknown route's `404`,
  are problems too, and a violated unique or foreign key constraint answers
  `409`, not `500`. Successes, this service's own envelope, and FHIR errors do
  not change.

### Security

- **An audit row keeps the caller's address for a week.** `WORKER_AUDIT_ADDRESS_RETENTION_DAYS`
  sets the limit, and an hourly sweep removes the address after it. New rows are chain
  format `p2`, which binds a salted commitment to the address, so the row keeps verifying
  once the address has gone. Needs the `audit_address_commitment` migration.
- **`/api/compliance/sbom` needs a verified caller,** even with `WORKER_REQUIRE_AUTH` off.
- **Audit rows now record the client's address.** `ip_address` was `NULL` on every
  row. Mutations, reads, link and assessment writes, erasures, and gRPC calls now
  carry the address from `axa::client::ClientAddr`, which believes
  `X-Forwarded-For` only from a peer listed in `TRUSTED_PROXIES`. **Set
  `TRUSTED_PROXIES` in production behind a proxy**, or every row records the
  proxy's address.
- **Worker mutations now audit the real actor.** `WorkerRepository`'s `create`,
  `update`, `merge`, and `delete` take an `AuditContext`, as person's do. Their
  rows used to say `system` whoever called, and now carry the bearer `sub`.

### Changed — Loco replaced by axa

- **Loco removed.** The service is now plain Axum plus shared helpers from
  [`axa`](https://github.com/publicprojects-io/axa). `App` holds ordinary
  functions, and `config/*.yaml` is gone: settings come from the environment
  (`APP_ENV`, `PORT`, `DATABASE_URL`, and the others listed in `axa::config`).
- **CORS is off in production** unless `CORS_ALLOWED_ORIGINS` lists origins.
- Production gains a 60-second request timeout and HSTS, and every response
  gains `x-content-type-options`, `x-frame-options`, and `referrer-policy`.
  `x-powered-by` is gone. Loco's `If-None-Match` comparison is also gone, which
  changes nothing here: this service sets no `ETag` of its own.

### Changed

- MSRV raised 1.96 → 1.97 (current stable 1.99 minus two; `ci/msrv.txt`).

### Added — optional Keycloak bearer acceptance; PASETO is now a feature (KC-1, 2026-09-29)

`keycloak` cargo feature (off by default): the blanket guard, the
`AuthUser` / `MaybeAuthUser` extractors and the gRPC server also accept an
`Authorization: Bearer <Keycloak access token>`, verified by
`authentication-verifier`'s `keycloak` module and mapped onto the same
`Claims`, so ABAC, masking and audit are unchanged. Configured by
`WORKER_KEYCLOAK_URL` / `_REALM` / `_AUDIENCES` / `_ROLE_MAP[_FILE]` /
`_REQUIRE_VERIFIED_EMAIL`; unset URL => off; a malformed configuration logs
an error and leaves Keycloak off (fail-closed, service still boots). A token
beginning `v4.` is a PASETO; anything else is offered to Keycloak. An
unmapped Keycloak role grants nothing. New `auth::request_claims`,
`auth::token_claims` and `auth::enforce_request` (async) are what the
middleware, extractors and gRPC use; the sync `enforce` / `bearer_claims`
remain for the PASETO tests.

PASETO verification (`Verifier`, the boot key fetch, the rotation refresh)
moved behind the `paseto` feature, **on by default**, so a default build is
unchanged. `--no-default-features --features keycloak` builds a service with
no PASETO code. New `tests/keycloak_guard.rs` (DB-free) pushes real RS256
Keycloak-shaped tokens, served by a local OIDC provider
(`authentication_verifier::test_idp`), through the real guard: editor may
read/write but not delete/merge, admin may, unmapped roles are read-only,
expired / wrong-audience / garbage / PASETO-shaped-junk are 401. See
`agents/share/runbooks/keycloak-sso.md`.

### Fixed — prost 0.14 / tonic 0.14 migration (tonic-prost split) (2026-09-07)

A Dependabot `prost` 0.13.5 → 0.14.4 bump broke `src/api/grpc/`: tonic
0.12's generated-code shape does not compile against prost 0.14. tonic
0.14 split its prost codec out of the core crate into `tonic-prost`
(the runtime `ProstCodec`, which generated server/client code now
names directly) + `tonic-prost-build` (the `build.rs` codegen crate,
replacing `tonic-build`), so the real fix is moving the whole gRPC
stub to `tonic = "0.14"` + `tonic-prost = "0.14"` + `tonic-prost-build`
together, mirroring person-service's identical fix.

This also **removes** the PRO-H9 `otlp-test-tonic = { package = "tonic",
version = "0.14" }` rename: it existed only to dodge a version
collision between the main gRPC stub's `tonic = "0.12"` and the OTLP
collector tests' `tonic = "0.14"`; with both now on 0.14 there is
nothing to rename, so `tests/otlp_collector/mod.rs` goes back to a
plain `use tonic::{...}`. New SOUP register row for `tonic-prost`
(`compliance/soup.tsv`); the existing `tonic`/`prost` rows' notes
updated to match. See `spec/13-tasks.md` for the task record and
`AGENTS.md`'s OTLP/gRPC sections for the updated adaptation notes.

Verified: `cargo build --all-targets`, `cargo test --lib` (316
passed) + `cargo test --test otlp_export --test otlp_middleware` (4
passed), `cargo clippy --all-targets -- -D warnings`, `cargo fmt
--check`, `cargo bench --no-run`, `cargo deny check` all clean.

### Fixed — doc drift: stale MSRV 1.95/N-3 reference (2026-09-06)

`Cargo.toml` already declares `rust-version = "1.96"` (matching
`ci/msrv.txt` and the repository's current **N-2** policy), but the
`[0.6.0] - 2026-08-27` entry below still says `"1.95"` and "current stable minus
three" — the policy in effect when that entry was written, since
tightened. That entry is left as-written (a dated record of what was
true then); this entry is the correction, matching the pattern already
used elsewhere in the family (e.g. course-service T-29,
authentication-verifier AV-3, organization-matcher). No behaviour
change — `Cargo.toml`, `ci/msrv.txt`, and `scripts/ci-check.sh msrv`
already agreed on 1.96 before this change.

### Fixed — FHIR `Practitioner` round-trip fidelity: five dropped fields now parse back (T-19)

`from_fhir_worker` (the FHIR→domain half of the `/fhir/Practitioner`
conversion) carried five `TODO`s: identifiers always decoded to
`IdentifierType::Other` regardless of what `to_fhir_worker` encoded, and
`additional_names`, `marital_status`, `multiple_birth`, and
`managing_organization` were silently dropped — so a client reading a
`Practitioner`, editing an unrelated field, and writing it back lost
that data. All five now round-trip: identifier type is recovered from
`Identifier.type.coding[0].code` via `IdentifierType`'s own
`#[serde(rename_all = "UPPERCASE")]` + `#[serde(other)]` derive (a
correction to the task's original wording, which named
`Identifier.system` — that field never carried the type vocabulary on
the way out); additional names reuse a new shared `parse_one_fhir_name`
helper over every name entry after the first; marital status prefers
`maritalStatus.text`, falling back to the coding's `code`;
multiple-birth handles both the boolean and integer choice-element
forms; managing organization strips the `Organization/` reference
prefix and parses the remainder as the UUID the internal field actually
is. New unit tests `round_trip_preserves_previously_dropped_fields` and
`unrecognised_fhir_identifier_type_code_is_other` (`src/api/fhir/mod.rs`,
DB-free). `Worker.links` is a real, **unmarked** sixth round-trip gap in
the same function, left open as a follow-up rather than fixed alongside
these five. See spec/13-tasks.md T-19.

### Added — DB-gated round-trip test for the review-queue persistence module (T-18)

`src/db/review_queue.rs` (normalized-pair upsert / list / first-writer-
wins decide) carried no test of its own, and this crate's `tests/`
directory had no `review_queue_db.rs` — "byte-identical to person's
tested module" (the 2026-07-19 task's acceptance note) was not "tested
here", and in fact no longer holds: worker's module has since drifted
from person's (no `provenance` column, unboxed `DecideOutcome::Decided`).
New `tests/review_queue_db.rs` covers insert, pair-order normalization,
re-scan upsert, the first-writer-wins `decide` path, and the
pending-status list filter against a real migrated Postgres, following
this crate's own `DATABASE_URL`-gated pattern
(`tests/gender_normalization_db.rs`) rather than person's bespoke
env var.

### Fixed — `ProbabilisticMatcher::threshold()` now reflects the configured threshold (T-17)

`ProbabilisticMatcher::threshold()` returned a hard-coded `0.85`
regardless of the matcher's actual `MatchingConfig`, while the real
`is_match`/`classify_match` path correctly read
`MatchingConfig::threshold_score`. No caller of `.threshold()` existed,
so this was latent rather than a live bug, but the answer was wrong the
moment anything called it or `MATCHING_THRESHOLD` was set to a
non-default value. Added `ProbabilisticScorer::threshold_score()`
(returning the same field `is_match` already reads) and had
`ProbabilisticMatcher::threshold()` delegate to it. New unit tests in
both layers pin a non-default `0.42` round-trip. See spec/13-tasks.md
T-17.

### Removed — dead `FluvioProducer`/`FluvioConsumer` stub types (T-16)

Both `todo!()`d on every method with zero callers anywhere in the
crate — leftover scaffolding from before the Phase-3 outbox relay
(`src/relay.rs`) superseded this shape entirely. `src/streaming/
consumer.rs` (its only content) is deleted; `FluvioProducer` is removed
from `src/streaming/producer.rs`; the now-pointless consumer-side trait
is removed from `src/streaming/mod.rs`. `EventProducer` and
`InMemoryEventPublisher` are unaffected. See spec/13-tasks.md T-16.

### Added — a real gRPC server (T-6, repo `tasks.md` PRO-H11)

`src/api/grpc/` is a working `tonic::transport::Server`, replacing the
commented-out stub — following person-service's reference
implementation for this repo's gRPC rollout. `proto/worker.proto`
defines `WorkerService` (`CreateWorker` / `GetWorker` / `ListWorkers` /
`DeleteWorker`), compiled by a new `build.rs` (`tonic-build`, already
correctly pinned to the 0.12 line matching the main `tonic`
dependency — unlike person-service's, which needed fixing from a
mismatched 0.14). `App::after_routes` spawns the server on `GRPC_PORT`
(config `server.grpc_port`, default `50051`) alongside the REST
router, sharing a cloned `AppState`; a bind/serve failure is logged,
not fatal.

Every RPC delegates to the exact same code REST's handlers call — no
duplicated business logic: `crate::validation::validate_worker`, the
duplicate-detection core (`handlers::check_duplicates_internal`,
bumped from private to `pub(crate)` rather than copied), the same
`WorkerRepository` trait methods (no `AuditContext` parameter here,
unlike person's — audit logging is wired internally via the
repository's `with_*` builders), and `auth::authorize_record` +
`crate::privacy::mask_worker` for `GetWorker`'s record-level ABAC +
masking. A new `grpc_enforce` function (`src/api/grpc/service.rs`) is
the gRPC counterpart of REST's blanket-guard `auth::enforce`, gated by
the same `WORKER_REQUIRE_AUTH` flag, so enabling enforcement protects
both API surfaces together. `worker_type` parses via the domain enum's
existing `serde` implementation rather than a hand-rolled second
mapping.

The proto `Worker` message is a deliberate partial projection —
identification + core demographic + workforce fields (id, family/given
name, gender, `worker_type`, birth date, tax id, timestamps) — not a
1:1 mirror of every field the domain model or REST carry; extending
it, adding `UpdateWorker`, and porting REST's disclosure-accounting
audit row + per-record masking to the gRPC surface are documented
follow-up (spec §13 T-6), not silent gaps.

Verified live, not merely compiled: `tests/grpc_integration_test.rs`
binds the server on an OS-assigned port and drives it with a real
`WorkerServiceClient` over an actual HTTP/2 connection — a
Create→Get→List→Delete→Get(`NOT_FOUND`) round trip against the same
database/search-index the REST integration suite uses, plus a blank
family name → `INVALID_ARGUMENT` proof, an unrecognised `worker_type`
→ `INVALID_ARGUMENT` proof, and a malformed id → `INVALID_ARGUMENT`
proof (not `INTERNAL`). All pass against a real Postgres
(`scripts/ci-check.sh test-db worker/worker-service-with-axum`, full
DB-gated suite green). `cargo test --lib` 312/312 (was 311, +1 — a
SOUP-register test gained a required `prost` annotation);
`cargo fmt --check` / `cargo clippy --all-targets -- -D warnings`
clean.

**Fixed after landing, ported from person-service the same day:**
`build.rs`'s doc comment (copied from person-service's) claimed
`tonic_build::compile_protos` "shells out to a bundled `protoc`" —
wrong on both crates. CI's runner has no `protoc` installed and failed
on every job touching this crate; local builds masked it because this
developer's machine already had `protoc` on `PATH`. Fixed by adding
`protoc-bin-vendored` as a build-dependency and pointing `PROTOC` at
it in `build.rs` before compiling.

## [0.6.0] - 2026-08-27

### Added — declared MSRV (Rust 1.95)

- `Cargo.toml` now declares `rust-version = "1.95"`, the repository's
  **current stable minus three** floor
  (`spec/rust-msrv-n-minus-3/index.md`). Sourced from `ci/msrv.txt` and
  enforced by `scripts/ci-check.sh msrv`, which asserts the declared
  value matches that file and then compiles the crate — `--all-targets`,
  so benches and tests count — against the 1.95 toolchain. Behaviour is
  unchanged; what changes is that the floor is now a checked claim
  rather than an unstated assumption.

### Added — `GET /api/workers`, a genuine database-backed list endpoint (link-graph T-31 follow-up)

Mirrors the identical fix landed in the sibling `person-service` — see
that crate's `CHANGELOG.md` for the full investigation (a live
server test found `/persons/search?q=*` unreliable for enumeration
because a Tantivy index can drift from the database it's paired with,
regardless of whether the query grammar's `q=*`→`AllQuery` mapping
itself is correct). `worker-service` had the identical gap: no
database-backed way to list its own collection, only the
Tantivy-backed `/workers/search`.

- **`src/api/rest/handlers.rs`** — `list_workers` (`GET /api/workers`),
  `ListQuery`, `ListResponse`, sourced from
  [`WorkerRepository::list_active`](src/db/repositories.rs) — never the
  search index. Mirrors `search_workers`'s existing `mask_sensitive`
  masking; adds its own `MAX_LIST_OFFSET` (`10_000`) bound, since
  `search_workers` predates that hardening pass and does not yet share
  it (not touched here — a separate change).
- **`src/db/repositories.rs`** — `WorkerRepository::list_active` gained
  `.order_by_asc(workers::Column::Id)`, for the same reason as person's:
  an unordered `LIMIT`/`OFFSET` can skip or duplicate rows across pages,
  which is exactly the correctness property a "list everything" endpoint
  exists to provide.
- **`src/api/rest/mod.rs`** — `GET /api/workers` wired onto the existing
  `POST /api/workers` route (both router surfaces) and the OpenAPI
  registry.
- Tests: `tests/api_integration_test.rs` —
  `test_list_workers_paginates_every_created_record_exactly_once` (seven
  workers with genuinely distinct surnames, paged with a smaller limit,
  every id seen exactly once) and
  `test_list_workers_rejects_out_of_bound_offset`. Both pass against a
  real migrated Postgres. **Also verified against a live running
  server**: 21 real workers created via `POST /api/workers`, enumerated
  across 4 pages via `GET /api/workers?limit=6&offset=…`, all 21 seen,
  zero missing, zero duplicates.
- Consumed by `link-graph-service`'s T-31 suggestion job
  (`src/suggest/job.rs`), which switched from `search?q=*&…` to this
  endpoint in the same fix.

### Removed — dead `WorkerRepository::search` SQL method (QA-CUST-SQL)

Audited for the same MySQL-placeholder footgun fixed in
`authentication-service` (`Expr::cust_with_values("LOWER(email) = ?", …)`
— a `?` placeholder Postgres rejects). This crate's `search()`
(`src/db/repositories.rs`) already spelled `"LOWER(family) LIKE $1"` —
Postgres-style — so the specific defect did not apply. But `grep -rn`
across the crate (handlers, tests, benches — this crate has no bulk
module) found **zero callers**: `/api/workers/search` goes through
Tantivy, not this method, and no test ever exercised it either. Rather
than leave a plausible-looking, DB-syntax-unverified method sitting
unregarded, it is removed — along with its now-orphaned `escape_like`
SEC-G4 helper and `Expr`/`cust_with_values` import, which existed only
to support it. Verified: `scripts/ci-check.sh test-db` still green
(34/34), `cargo fmt --check`, and
`cargo clippy --all-targets -- -D warnings` clean.

### Fixed — cross-service link endpoints now use the uniform response envelope (2026-08-03)

`POST`/`GET`/`DELETE /api/workers/{pid}/links` previously returned bare
JSON bodies while every other worker REST endpoint wraps in
`{success,data,error}` (`ApiResponse<T>`) — a front-end client that
unwraps `.data` would have silently read these as `undefined`. Fixed;
the bulk aggregator endpoint (`GET /api/workers/links`) is unchanged
(still bare, for the link-graph aggregator's HTTP client). New DB-gated
regression test pins the wrapped shape end-to-end.

### Added — durable event bus Phase 3, `FluvioSink` (BUS-3, 2026-08-03)

Ported from the case-service BUS-1 reference implementation.

- **`FluvioSink`** (`src/relay.rs`), a real-broker `impl EventSink` behind
  a new, off-by-default `fluvio` Cargo feature — a default build's
  dependency tree and behaviour are unchanged. One producer per topic,
  held for the sink's lifetime, partitioned by record `pid`.
- **Sink selection in `relay::spawn`**: `WORKER_FLUVIO_ENDPOINT` unset ⇒
  `LoggingSink` (unchanged default); set ⇒ `FluvioSink` against
  `WORKER_EVENT_TOPIC` (default `mxi.worker.events`); set **without** the
  `fluvio` feature compiled in ⇒ the relay refuses to start at all
  (logged at `error`) rather than silently falling back to `LoggingSink`
  and marking rows published without reaching a real broker. The initial
  connection retries indefinitely rather than falling back.
- **`compose.fluvio.yaml` + `Dockerfile.fluvio-cli`**: a local Fluvio
  SC+SPU broker for opt-in manual testing only; not wired into any
  automated CI stage.
- **`tests/fluvio_relay.rs`**: a `#![cfg(feature = "fluvio")]`-gated,
  `#[ignore]`d live-broker round-trip test. Verified today by compiling
  under `--features fluvio` (no automated run in this repo stands up a
  live broker). Connects directly via `DATABASE_URL` rather than through
  `loco_rs::testing::prelude::request` — this crate's dev-dependencies do
  not enable loco's `testing` feature (a structural difference from
  case), so the test follows this crate's own existing DB-gated
  `src/db/repositories.rs::tests` pattern instead.
- SOUP register (`compliance/soup.tsv`) gained a `fluvio` row.
- No behavioural change to a default build: `cargo build --lib`,
  `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, and
  `cargo test --lib` are unaffected; the same checks pass under
  `--features fluvio` too, which is the actual proof the `fluvio` 0.50
  API is used correctly.

### Changed — loco-rs 1.0.1 (2026-08-02)

- **loco-rs 0.16.4 → 1.0.1**: sea-orm 1.1 → 2.0, sea-orm-migration →
  2.0, sea-query → 1.0. Feature renames applied: `auth_jwt` → `auth`,
  `bg_pg` → `worker`.
- **21 raw `Statement` call sites** across `src/db/audit.rs`,
  `src/compliance/erasure.rs`, `src/db/review_queue.rs`,
  `src/api/rest/handlers.rs`, and three test files move to the `_raw`
  variants.
- **`with-bigdecimal`** added to the `sea-orm` feature list — the same
  `BigDecimal` match-score columns as person-service, same fix.
- **`DatabaseConnection::Disconnected`**, removed in sea-orm 2.0, was
  `tests/common/mod.rs`'s stand-in for "a connection that errors if
  touched" in the no-DB test router. Replaced with an empty
  `MockDatabase`, added as a `mock`-feature dev-dependency.
- A `useless_conversion` in `src/db/outbox.rs` from a now-redundant
  `.into()`.
- No pre-existing `EntityTrait`-import gap here (unlike person-service)
  — this crate's `db/models.rs` submodules already glob-import the
  prelude per-module.
- No behavioural change; verified with the full DB-gated suite (33
  tests, unchanged count) against a freshly migrated Postgres 18.

### Added — key rotation and policy hot-reload without a restart (2026-08-01)

AU-1, following the person service (the axum-style reference).

- **One reloadable verifier.** The PASETO verifier left `AppState` for a
  process-wide `ReloadableVerifier` that the blanket guard **and** the
  `AuthUser` / `MaybeAuthUser` extractors read per request. This crate held it in **two** places — the state *and* a copy captured by the enforcement layer — so a rotation could have updated one and not the other.
- **`spawn_key_refresh`** re-fetches `WORKER_PASETO_KEYS_URL` every
  `WORKER_PASETO_KEYS_REFRESH_SECS` (default 3600; `0` disables; a no-op
  when the URL is unset), so a key rotation needs no restart. A failed
  fetch **keeps the current key set** — a transient auth-service outage
  must not lock every caller out.
- **`policy()` is a `ReloadablePolicy`**, with `reload_policy()` and
  **`spawn_policy_watcher`** polling `WORKER_ABAC_POLICY_FILE`'s mtime
  every 15 s. A malformed edit falls back to the built-in default rather
  than leaving the service unprotected.
- **`tests/enforcement.rs`** — the activation proof, in its own binary
  because the auth `OnceLock`s are process-wide. With
  `WORKER_REQUIRE_AUTH=1` over the real router: public paths stay open, a
  protected read and write without a token are `401`, a malformed bearer
  is `401` (not a 500), a valid token with no attributes reads `200` and
  writes `403` — the 401/403 split the ABAC contract requires — and
  `access=write` creates. Mutation-checked: forcing the flag off fails it.
- New environment variable: `WORKER_PASETO_KEYS_REFRESH_SECS`.


### Added — `Config::from_env` now loads the environment (2026-07-23)

- `Config::from_env` was a stub (`// TODO: Implement environment
  variable loading`) that returned `Config::default()` and ignored the
  process environment entirely — so `DATABASE_URL`, `SERVER_PORT`, and
  every other documented variable had **no effect**. It now layers the
  environment (and a best-effort `.env`) over the defaults.
- Variables: `DATABASE_URL`, `DATABASE_MAX_CONNECTIONS`,
  `DATABASE_MIN_CONNECTIONS`, `SERVER_HOST`, `SERVER_PORT`,
  `GRPC_PORT`, `SEARCH_INDEX_PATH`, `SEARCH_CACHE_SIZE_MB`,
  `MATCHING_THRESHOLD`, `OTLP_SERVICE_NAME`, `OTLP_ENDPOINT`,
  `RUST_LOG`, `STREAMING_BROKER_URL`, `STREAMING_TOPIC`.
- A blank or whitespace-only value counts as **unset** (an empty
  `SERVER_HOST` must not bind the server to nothing). A malformed typed
  value is **refused** with `Error::Config` naming the variable and its
  raw value, rather than silently falling back to a default the
  operator did not ask for.
- Pinned by five unit tests against a pure `Config::from_source` seam
  (defaults, every variable, blank-as-unset, malformed-by-name,
  whitespace tolerance) — no process-environment mutation, so they are
  parallel-safe and need no `unsafe` (`std::env::set_var` is `unsafe`
  in the 2024 edition, which this crate forbids).

### Fixed — `workers.gender` persisted in the wrong case (2026-07-23)

- `src/db/repositories.rs` wrote the bare `Debug` form of `Gender`
  (`"Male"`, `"Unknown"`) at all three write sites, but the `workers`
  table's CHECK constraint admits only
  `'male' | 'female' | 'other' | 'unknown'`. Against a constrained
  schema **every worker create and update failed** with
  `violates check constraint "workers_gender_check"`. Now lowercased at
  all three writers, matching what the search index and the FHIR
  surface already did (and what the sibling person-service already
  fixed).
- The read parser lowercases before matching, so rows written by the
  old path on an unconstrained deployment still round-trip rather than
  silently reading back as `Unknown`.
- Pinned DB-free by
  `db::repositories::tests::gender_is_persisted_as_a_constraint_legal_token`
  (every variant must persist as a constraint-legal *and* serde-canonical
  token). Unblocks the DB-gated outbox tests, which were red for this
  reason.
- **Data migration** `m20260723_000002_normalize_worker_gender_case`
  lowercases any legacy capitalized rows. Idempotent, and a no-op on a
  correctly-constrained schema (where such rows could never have been
  written); it exists for deployments whose `workers` table lacks the
  constraint. Values still outside the vocabulary after lowercasing are
  deliberately left untouched rather than silently rewritten — the
  `up.sql` carries the query to find them. `down` is a documented
  no-op. Pinned by the DB-gated `tests/gender_normalization_db.rs`,
  which runs the migration's real SQL and proves the repair by
  re-adding the constraint.

### Added — workforce assessments (2026-07-23)

Aptitude, personality, psychometric, and selection tests recorded
against a worker (spec §5.5 / §6.9 / §9.2 / §10.5, task T-10).

- **Domain model** `src/models/assessment.rs`: `AssessmentCategory`
  (aptitude / personality / psychometric / selection) × the 13
  `AssessmentScale` dimensions they measure — numerical and verbal
  reasoning, problem-solving, logical thinking; work style, team
  compatibility, introversion/extraversion; behavioural style, emotional
  intelligence, cognitive ability; job simulation, skills assessment,
  judgement test. `AssessmentCategory::permits` encodes the one
  deliberate overlap: a psychometric assessment also accepts aptitude
  and personality scales. Plus `ScoreBand` (the norm-referenced
  10/30/70/90 percentile split), the `AssessmentStatus` lifecycle
  machine, `is_valid_on`, `mean_percentile`, and `masked`.
- **`worker_assessments` table** (migration `m20260723_000001`) with the
  per-scale outcomes as a `results` JSONB array + soft delete, and
  `src/db/assessments.rs` (insert / worker-scoped list + find / update /
  soft-delete; a drifted stored token or malformed payload is a mapped
  error, never a panic).
- **Endpoints** under `/api/workers/{id}/assessments` (create, list with
  `?category=&status=&valid_on=`, fetch, update, withdraw) plus the
  derived `GET /api/workers/{id}/assessment-profile` — the current
  reading per scale in each category, the scales *not* assessed, and the
  selection-suitability mean, all from real scores only. Mounted on both
  router surfaces and in the OpenAPI document.
- **Validation** (`validate_assessment`): instrument required,
  scale-must-suit-category, one reading per scale, percentile ∈ [0, 100],
  `0 ≤ raw ≤ max`, expiry not before administration, completion
  requiring its date and results, plus SEC-M1 caps — reported as one
  complete `422`.
- **Sensitivity**: worker-level ABAC on every route; the `mask`
  obligation honoured on **every** read path (single, list, profile —
  bands survive, scores and narratives do not); audit rows on both reads
  and mutations.

### Added — stored review queue + decision endpoints (2026-07-19)

- `review_queue` table (migration `m20260719_000001_create_review_queue`):
  the batch-dedup scan persists its candidate pairs (normalized pair
  order, UNIQUE upsert — re-scans refresh scores, decided rows keep
  their decision, ids stay stable) and the scan response now reports
  the **stored** rows.
- `GET /api/workers/review-queue[?status=&limit=]` — list the stored
  queue (newest first, cap 500).
- `POST /api/workers/review-queue/{id}/decision`
  (`{"status": "confirmed" | "rejected"}`) — decide a `pending` item;
  first-writer-wins in SQL, `404`/`422` on unknown/already-decided.

### Added — matcher-partition guard test (cross-service-linking §7)

- A bridge test (`tests/duplicate_detection.rs::links_are_not_a_matcher_signal`)
  pins the partition rule: cross-service links are **never** a matcher
  signal. Cross-service `entity_links` are structurally excluded (their own
  table, never a field on the domain `Worker`, so they never reach
  `to_matcher_worker`), and the adapter also ignores the within-entity
  `Worker.links`. The test adds link data to a record and asserts its match
  score is unchanged — a regression guard so a future edit that routed any
  link into the matcher input fails here. Closes the spec §13 T-10 partition
  acceptance box.

### Added — cross-service `linked` / `unlinked` events (LNK-1)

- Worker now **emits** its cross-service link events on the durable event
  envelope (previously deferred), mirroring person. `EventKind` gained
  `Linked` / `Unlinked`, and `Envelope` gained an **additive**
  `data: Option<Value>` field (`skip_serializing_if = "Option::is_none"`,
  so the existing CRUD/merge wire shape is byte-identical) carrying the §4.2
  edge detail the link-graph aggregator deserialises into its `LinkedEvent`.
  - `POST /api/workers/{id}/links` emits `linked`; `DELETE …/{link_id}`
    emits `unlinked`. Under `WORKER_EVENT_TRANSPORT=outbox` the edge upsert
    (or soft-delete) and its event are enqueued in **one transaction** (the
    outbox guarantee); under `memory` (dev) the in-memory
    `WorkerEvent::Linked`/`Unlinked` is published as a lossy signal.
  - Tests: token, frozen-CRUD-shape, and `for_link` edge-detail (aggregator
    seam) unit tests, plus a DB-gated `linked_event_is_enqueued_to_the_outbox`.
    (Repo tasks.md LNK-1.)

### Added — cross-service `employed_by` affiliation edge (LNK-3)

- The worker link endpoints now originate the **`employed_by`** affiliation
  edge (worker → organization, temporal, carrying a `role` job title) in
  addition to the `same_identity` backbone. `validate_edge`'s permit set went
  from `same_identity`-only to `{same_identity, employed_by}`, relying on the
  shared `entity-ref` registry's `EdgeKind::permits` for the endpoint check —
  so `employed_by` requires an **organization** target and person-originated
  `works_at`/`member_of` + case-originated `subject_of` are still rejected on
  the worker side. No schema or endpoint change (the `entity_links` table +
  endpoints + bulk pull are unchanged and already generic over kind).
  Accept/reject matrix unit-tested (`accepts_employed_by_worker_to_org`,
  `rejects_employed_by_to_non_org`, `rejects_kinds_worker_does_not_originate`).
  (Repo tasks.md LNK-3.)

### Added — cross-service `same_identity` write-side (LNK-2)

- Worker now originates the **`same_identity`** cross-service edge
  (worker → person, the inverse direction of person's person → worker),
  mirroring the person reference
  ([cross-service-linking.md](../../agents/share/cross-service-linking.md)
  §4.1/§4.2). New `entity_links` table (migration
  `2026071000000001_create_entity_links`, idempotent upsert on
  `(from_pid, kind, to_ref, valid_from) NULLS NOT DISTINCT`), persistence
  (`src/db/entity_links.rs`: upsert/list/find/bulk/soft-delete over
  `crate::db::models::entity_links`), and endpoints in
  `src/api/rest/links.rs` on **both** router surfaces:
  - `POST /api/workers/{id}/links` — validate + optimistic upsert (no
    cross-service call); `GET` lists a worker's active edges; `DELETE
    /api/workers/{id}/links/{link_id}` soft-deletes.
  - `GET /api/workers/links` — the aggregator's reconciliation pull
    (canonical §4.2 `EdgeDetail`, `{ "edges": [...] }`), gated as a
    **governed** read (`Action::Destructive`, SEC-G1) so a default
    read-only caller cannot dump every identity link.
  - `validate_edge` accepts **only** `same_identity` worker → person and
    rejects any other kind, a non-person target, or a malformed `to_ref`
    (pure, unit-tested matrix); depends on the shared `entity-ref` crate.
  - Record-level authz reuses `authorize_record` (no-op when
    `WORKER_REQUIRE_AUTH` is off); every mutation + bulk read writes a
    best-effort audit row (a new `AuditLogRepository::log_export` was added
    for the bulk surfacing). Cross-service `linked`/`unlinked` **event**
    emission is deferred (as on person); the bulk endpoint is the sync
    path. The link-graph aggregator adds worker to its reconcile list + a
    seam test in the same change.

### Security

- **SEC-M1: input-size caps on the `Worker` payload.** The validator
  enforced format/required rules but capped no field's *size*, so a single
  multi-megabyte text field or a huge array could be a CPU/memory `DoS`
  against the matcher's O(n·m) Jaro-Winkler / Levenshtein / Jaccard
  scoring, amplified across the `check-duplicates` / `deduplicate` scan.
  `validate_worker` now also bounds every scalar text field
  (`MAX_TEXT_LEN = 1024`), string-array cardinality + per-entry length
  (`MAX_ARRAY_LEN = 256` / `MAX_ITEM_LEN = 512`), and the inner text +
  cardinality of the nested collections (names + `additional_names`,
  `identifiers`, `addresses`, `telecom`, `documents`,
  `emergency_contacts` incl. their nested telecom/address, `photo`,
  `tax_id`, `marital_status`) — field-scoped `422`s *before*
  persist/match. Factored into `worker_size_caps` / `cap_*` helpers. Unit
  tested.

- **SEC-G6: trailing slash can no longer downgrade a destructive POST.**
  `derive_action` classified `/merge` / `/deduplicate` / `/import` via
  `path.ends_with`, so a trailing slash (`POST …/merge/`) fell through to
  `Write` — a non-admin `access=write` caller could reach a destructive op.
  The path is now `trim_end_matches('/')`-normalised first. Test extended.

- **SEC-B6: relay claims outbox rows with `FOR UPDATE SKIP LOCKED`.** The
  Phase-3 relay drained via a plain unlocked `SELECT … WHERE published_at IS
  NULL`, so with more than one instance every relay would **double-ship** the
  same rows. `drain_once` now runs in a transaction and `unpublished` claims
  rows with `FOR UPDATE SKIP LOCKED` (a second relay skips locked rows; the
  lock releases on commit). Delivery stays at-least-once (consumers dedupe on
  `event_id`).
- **SEC-G4: escape `LIKE` wildcards in the repository name search.** The
  fallback `search` (`db/repositories.rs`) built its pattern as
  `format!("%{}%", query.to_lowercase())` with no escaping, so `%` matched
  every row and `_`×N forced expensive scans (wildcard injection / DoS;
  the value was already a bound parameter). It now escapes `\`/`%`/`_` via
  a new `escape_like` helper. Unit test `escape_like_neutralises_wildcards`.

### Changed — API versioning moved from URL to header (2026-07-07)

- REST URLs are now version-free (`/api/workers`, not `/api/v1/workers`).
  API versioning is selected with the `Accepts-version` request header
  (default `1.0`), per
  [`agents/share/api-versioning.md`](../../agents/share/api-versioning.md).
  New `src/api/rest/version.rs` (`require_version_mw`) negotiates the
  version on `/api/*` (unsupported explicit version ⇒ `406`; resolved
  version echoed on the response), layered next to the auth guard on both
  the standalone Axum `create_router` and the loco `after_routes` surfaces.

### Added — authz: record-level resource attributes + obligations (2026-07-05)

- Record-level ABAC (verifier 0.3 → 0.6). Beyond the coarse blanket
  guard, `GET`/`PUT`/`DELETE /api/v1/workers/{id}` run a second, finer
  decision after loading the record: `auth::worker_resource_attrs`
  derives `resource.active` / `resource.deceased` / `resource.managing_org`
  and `auth::authorize_record` calls `Policy::evaluate_with_context`
  (gated on `WORKER_REQUIRE_AUTH`, a no-op when off). `PUT`/`DELETE`
  evaluate the **stored** record. Deployments can write e.g. "deny
  write on an inactive worker's record unless `access=admin`".
- Also supplies **environment attributes** (`env.hour` / `env.after_hours`,
  UTC) and honours the **`mask` obligation** on `GET` (returns
  `mask_worker`). New `auth::MaybeAuthUser` extractor + module-level
  `auth::policy()` / `require_auth()` accessors. DB-free tests for the
  resource-attribute mapping and the working-hours derivation.

### Added — authz: ABAC policy authorization inside the blanket guard

- ABAC authorization landed (spec §13 T-1b, the authorization sub-item
  — supersedes the earlier RBAC roles sketch of HR-admin /
  credentialing-officer / read-only / service; family contract:
  `agents/share/authorization-attributes.md`). When
  `WORKER_REQUIRE_AUTH` is on, a verified PASETO token is further
  checked by the shared policy engine in `authentication-verifier`
  0.3: the request's action is derived from the HTTP method plus the
  crate's destructive named POSTs (`auth::DESTRUCTIVE_POST_SUFFIXES`
  — `/merge`, `/deduplicate`, `/import`), and the policy is evaluated
  over the token's new `attrs` claim, first-match-wins, defaulting to
  allow-read / deny-mutation.
- New env vars `WORKER_ABAC_POLICY` (inline JSON) and
  `WORKER_ABAC_POLICY_FILE` (path), read once at router construction
  (restart to change); unset or unparsable ⇒ `tracing::warn!` + the
  built-in default policy (`svc=true` ⇒ everything; `access=admin` ⇒
  destructive+write; `access=write` ⇒ write) — the service always
  boots.
- `auth::enforce` now takes the HTTP method and the policy and
  returns `403` (with the deciding-rule reason) for a valid token the
  policy denies; `401` remains missing/bad credential.
- DB-free unit tests pin the family §7 matrix: action derivation,
  empty-`attrs` read-only default, `access=write` / `access=admin` /
  `svc=true` tiers, deny-beats-later-allow, 401-vs-403, bad-policy
  fallback.
- Flag off ⇒ behaviour-neutral: no authn and no authz, exactly as
  before.

### Added — boot-time PASETO key-set fetch (`WORKER_PASETO_KEYS_URL`; spec §13 T-1b fetch item)

- New `WORKER_PASETO_KEYS_URL` env var: when set, the auth-service
  published Ed25519 key set (`/.well-known/paseto-keys`) is fetched
  **once at boot** via `Verifier::from_paseto_keys_url` (the
  `authentication-verifier` `fetch` feature, now enabled in
  Cargo.toml). On success the fetched key set **wins** over
  `WORKER_PASETO_KEYS` (logged at `info`); on any fetch failure
  (network / HTTP / parse) a `warn` is logged and the verifier falls
  back to the `WORKER_PASETO_KEYS` env path — the service **always
  boots**; auth-service downtime never prevents startup. Unset/blank
  URL ⇒ prior behaviour exactly. One-shot fetch — no refresh loop
  (periodic refresh is a spec §15 roadmap note).
- Wired in `App::after_routes`: the verifier is resolved
  (`state::verifier_from_env_or_fetch`) and swapped into `AppState`
  via `with_verifier` **before** the enforcement middleware and the
  shared-store state are built, so both router surfaces (the
  `apply_enforcement` layer and the `AuthUser` extractor) verify
  against the fetched key set. Issuer/audience still come from
  `WORKER_TOKEN_ISSUER` / `WORKER_TOKEN_AUDIENCE` (same defaults).
- New DB-free tokio tests in `src/api/rest/auth.rs` (reusing the
  in-process PASETO minting helpers): a local ephemeral-port HTTP
  listener serves the key set and a token signed by that key verifies;
  a dead port falls back to the env path without panicking; URL-unset
  uses the env path (precedence).
- Authorization has since landed as ABAC (see the top entry), not
  RBAC — the spec §13 T-1b authorization item is complete.

### Added — blanket auth enforcement (default off; spec §13 T-1b)

- Blanket `/api/*` auth enforcement per the family contract in
  `agents/share/jwt-enforcement.md`: when `WORKER_REQUIRE_AUTH` is
  truthy (`1`/`true`/`yes`/`on`, case-insensitive; unset/blank/`0`/junk
  ⇒ off — the default), every route on **both** router surfaces (the
  standalone Axum `create_router` and the loco router built in
  `App::after_routes`) requires a valid PASETO `v4.public` bearer token
  and returns `401` otherwise.
- New in `src/api/rest/auth.rs`: pure, unit-testable `enforce(...)`
  decision; lenient `parse_bool` + `require_auth_from_env()` flag
  reader; `apply_enforcement(router, flag, verifier)` middleware layer.
  The flag and verifier are captured **at router construction** —
  changing `WORKER_REQUIRE_AUTH` requires a process restart. The layer
  sits beneath CORS so preflight `OPTIONS` is answered before
  enforcement.
- Public allow-list (`PUBLIC_PATHS` / `PUBLIC_PATH_PREFIXES`):
  `/_health`, `/_ping`, `/api/v1/health`, `/api-docs/openapi.json`,
  `/metrics.prom`, and `/swagger-ui*`. The `/fhir` surface is
  deliberately protected (worker PII).
- New DB-free unit tests pin the family test matrix: off + no token ⇒
  pass; on + public path ⇒ pass; on + protected + no token ⇒ `401`;
  on + valid token ⇒ pass; on + expired/tampered token ⇒ `401`; plus
  the flag-parser truthy/falsy table and a `/fhir`-is-protected pin.
- Boot-time key-set fetch has since landed (see the entry above);
  authorization has since landed as ABAC (top entry), completing
  spec §13 T-1b.

### Added — offline PASETO v4.public bearer verification

- New `src/api/rest/auth.rs`: `AuthUser` extractor + `GET /api/v1/whoami`
  verify **PASETO `v4.public`** (Ed25519) bearer tokens offline —
  signature, footer `kid`, `iss`, `aud`, `exp` — via `bearer_claims`,
  per the family-wide design in
  `agents/share/authentication-sessions.md` (§5; spec §13 T-1a).
  Authentication is opt-in per handler: any handler that takes an
  `AuthUser` argument requires a valid bearer token. Ported from the
  person-service implementation.
- New `authentication-verifier` monorepo path dependency (`0.2`,
  PASETO-only: `Verifier::from_paseto_keys_value`), carried on
  `AppState` as `verifier: Arc<Verifier>` (swap with
  `AppState::with_verifier`).
- The verifier is built from the environment at boot:
  `WORKER_PASETO_KEYS` (the Ed25519 key set the auth service publishes
  at `/.well-known/paseto-keys`), `WORKER_TOKEN_ISSUER` (default
  `authentication-service`), `WORKER_TOKEN_AUDIENCE` (default
  `main-x-service`). Absent/blank/unparseable key set ⇒ empty key set:
  every token is rejected but the service still boots.
- New DB-free unit tests in `src/api/rest/auth.rs` mint `v4.public`
  tokens in-process (throwaway Ed25519 key via `rusty_paseto` +
  `ed25519-dalek` dev-deps) and pin valid / missing / non-bearer /
  expired / tampered / no-key outcomes.
- Blanket `/api/*` enforcement landed in the same cycle (see the
  entry above); the spec §13 T-1b remainders were boot-time key-set
  fetch over HTTP and authorization — both since delivered
  (authorization as ABAC, top entry).

### Added — matcher bridge

- New `src/matching/adapter.rs` exposing
  `to_matcher_worker(&service::Worker) -> worker_matcher::Worker`.
  Projects the FHIR/schema.org-shaped service record into the matcher
  crate's builder shape: name flattening (`HumanName` → flat
  `given_name`/`family_name`/`middle_name`), telecom sampling
  (first phone / sms / email of each system),
  identifier routing by FHIR-style `system` URI (UK NHS via `https://fhir.nhs.uk/Id/nhs-number` → `uk_nhs_number`, US SSN, 40+ country slots
  with type-based fallbacks), NPI passthrough, ODS organisation codes and address field
  renaming (`state` → `county`, `postal_code` → `postcode`).
- `src/matching/mod.rs` now re-exports the sibling `worker-matcher` crate
  as `matcher_lib`, so callers can reach `MatchingEngine`,
  `MatchConfig`, `MatchResult`, `MatchBreakdown`, `Confidence`, and
  every public matcher type without taking a separate dependency.
- Field-routing rules are inline-documented in `adapter.rs` and
  pinned by `tests/duplicate_detection.rs`.
- Expanded identifier `system`-URI routing in `adapter.rs` to cover
  the remaining national schemes the matcher already scores
  deterministically: PL PESEL / PL NIP, RO CNP, UK NINO / UK CHI /
  UK H&C, IT Codice Fiscale, ES DNI, PT NIF, FI HETU, DK CPR, HR OIB,
  NO FNR, BG EGN, SI EMŠO, CN RRN, ZA ID, BE NN. Tokens are chosen
  not to collide (e.g. `nino` never overlaps `nir`); extraction into
  the `route_additional_scheme` helper keeps both functions within the
  pedantic line cap. A shared value in any covered scheme now drives a
  deterministic match instead of silently falling through. Pinned by
  new adapter unit tests and the new bridge test
  `shared_pesel_drives_match_via_pl_pesel_slot`.

### Added — tests

- New `tests/duplicate_detection.rs`. Black-box bridge tests that
  drive service records through `to_matcher_worker` and assert on
  the canonical `MatchingEngine::match_workers` output. Covers
  identical clones, name typos (Jaro-Winkler), deterministic
  short-circuits (national / strong identifiers), negative cases
  (unrelated records, divergent demographics), per-adapter field
  routing, and config-preset invariants (strict ⊆ lenient).

### Added — bridge benchmarks

- New `benches/bridge_bench.rs` (Criterion). Three groups:
  `bridge_adapter_only` (projection cost on minimal vs. rich
  records), `bridge_end_to_end` (adapter + engine call), and
  `bridge_one_to_many` (single query vs. 10 / 50 / 100 candidates).
  Regression guard for the duplicate-check hot path.

### Added — observability

- New `src/metrics.rs` exposing a process-wide `LazyLock<Metrics>`
  Prometheus registry. Standard counters
  (`worker_created_total` / `_updated_total` / `_deleted_total` /
  `_matched_total`, labeled `http_requests_total`) and histograms
  (`http_request_duration_seconds`, `worker_match_score`,
  `worker_search_duration_seconds`).
- New `GET /metrics.prom` route on the web router serving Prometheus
  text-exposition format (`text/plain; version=0.0.4`). The
  canonical `/metrics` continues to render the HTML dashboard;
  configure scrapers with `metrics_path: /metrics.prom`.

### Added — UI

- `assets/static/css/themes/` ships 39 standalone Lily Design System
  themes (light, dark, dracula, nord, cyberpunk, … + four
  United Kingdom NHS variants). The layout's theme picker now lists
  all 39; default is `light`. Selection swaps the `<link href>` of
  `<link id="lily-theme-css">` at runtime; persisted in
  `localStorage["lily-theme"]`. The command palette also lists all
  39 themes.

### Changed — Loco background jobs

- Dropped the `bg_redis` and `bg_sqlt` features from the `loco-rs`
  dependency. Background jobs are now backed exclusively by
  PostgreSQL (`bg_pg`), using the same database as application data
  — no external Redis broker. `config/development.yaml` and
  `config/production.yaml` updated to `queue.kind: Postgres` with
  `uri: DATABASE_URL`. Removes the `rusty-sidekiq` →
  `redis 0.22.3` future-incompat warning chain.

### Changed — documentation

- Reduced healthcare / clinical / patient / hospital / clinician /
  practitioner framing across spec.md, AGENTS.md, agents/*, README,
  CLAUDE.md, and index.md. Preserved: FHIR R5 resource and field
  names (e.g. `Patient.birthPlace`, `Practitioner` resource),
  national-identifier proper nouns (United Kingdom National Health
  Service Number, Australia IHI), paper citations, the
  `compliance-for-healthcare.md` doc, and `HIPAA` / `NHS` / `PHI`
  as compliance regimes.
- `spec.md §11 Testing Strategy` now lists the bridge integration
  tests; `agents/testing.md` gained a `## Bridge Integration Tests`
  section; `agents/restful.md` gained adapter + Prometheus blocks;
  `index.md` gained a worked example showing the canonical bridge
  in action.

### Fixed

- The worker-matcher crates.io 0.3.0 API drift (Sweden personnummer
  renamed from `se_personnummer` to `se_workernummer`,
  `united_kingdom_national_health_service_number` shortened to
  `uk_nhs_number`) is now caught at the matcher level by each
  matcher's `tests/adapter_contract.rs` — see the matcher
  CHANGELOG.

### Removed

- The unused `jsonwebtoken` dependency (never referenced in `src/` or
  `tests/`). The family auth design has pivoted from RS256 JWT / JWKS
  to cookie sessions + short-lived PASETO v4.public tokens (see
  `agents/share/authentication-sessions.md`); the still-pending auth
  task in `spec/13-tasks.md` T-1 now targets PASETO verification via
  the `authentication-verifier` crate.
- The stray backup file `src/api/rest/handlers.rs.bak` (accidentally
  committed; the live `handlers.rs` is unchanged).
