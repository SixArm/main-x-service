## 13. Tasks

- [x] **CUR-1 — Signed cursor pagination on `GET /api/persons`, `GET /api/persons/search`, and `GET /api/persons/review-queue`.** *(done 2026-12-03)* Replaced bounded `?offset=` pagination (`MAX_SEARCH_OFFSET`, `search_offset_within_bound`, `limit.min(100)`, and `review_queue::list`'s 500-row clamp) with `axa::cursor_pagination::CursorPage` + `CURSOR_KEY` (`src/cursor_key.rs`, init in `App::after_routes`), returning `Link: rel="next"` while more rows follow (decided before ABAC visibility filtering) and refusing `limit=0`, `limit > 500`, or forged/mismatched cursors with `422 invalid_page`. Verified by `page_tests`, `tests/api_integration_test.rs`, and `tests/review_queue_paging.rs` (repo `tasks.md` CUR-1).
- [x] **NW-13 — Controller-configured retention and scheduled purge.** *(done 2026-12-02)* `src/compliance/retention.rs` + `src/tasks/retention_sweep.rs` enforce `PERSON_RETENTION_INACTIVE_DAYS`, `PERSON_RETENTION_DELETED_DAYS`, `PERSON_RETENTION_DECEASED_DAYS`, and `PERSON_AUDIT_RETENTION_DAYS` (with `PERSON_RETENTION_SWEEP_SECS` and `PERSON_RETENTION_BATCH_SIZE`): aged records are purged via `erasure::erase_with_basis(..., "retention_schedule", Some(rule))` and expired `audit_log` rows have PII/snapshots redacted (`redacted_at = now()`) while preserving `prev_hash`, `prev_hash_sha3`, `hash`, `hash_sha3`, `mac`, `ip_commitment`, and `seq` so `/api/audit/verify` keeps verifying linkage; active posture is exposed under `retention` on `GET /api/compliance`. Verified by unit tests and `db_retention_sweep_purges_records_and_audit_rows_while_keeping_chain_verifiable` against Postgres (repo `tasks.md` NW-13, NHS Wales NWS-A8, NWS-A6).
- [x] **A merge no longer doubles a shared address.** *(done 2026-11-21)* The merge copied every address of the duplicate although its comment said "not already present", so the survivor held a shared address twice. A held address is now skipped; a unit test in `src/api/rest/handlers.rs` fails without the fix.

- [x] **SEC-M10 — a far-future `since` no longer panics.** *(done 2026-11-21)* `GET /api/persons/links?since=2999-…` panicked into a `500` through an `i64`-nanosecond conversion that ends in 2262. `db/convert.rs` now converts through seconds and the sub-second part; caller input is fallible (`422` out of range). `tests/bulk_links_since.rs` fails without the fix. Repo `tasks.md` SEC-M10.

- [x] **SEC-G10 — FHIR writes take the record-level decision and validation.** *(done 2026-11-21)* `PUT` and `DELETE /fhir/Patient/{id}` now load the stored person and run `authorize_record` on it, as the REST writes do, so a `resource.*` policy cannot be bypassed through FHIR; an unknown id is `404 not-found`. FHIR create and update now run `validate_person` (including the SEC-M1 caps), answering a `422` `processing` outcome with one issue per problem. `tests/fhir_write_abac.rs` fails without the fix: an inactive person was rewritten with `200`. Repo `tasks.md` SEC-G10.

- [x] **NW-7 — SIEM export of the audit trail via OTLP/HTTP JSON Logs.** *(done 2026-12-02)* `src/compliance/siem_export.rs` ships committed `audit_log` rows monotonically by `seq` to `PERSON_SIEM_ENDPOINT` (`POST .../v1/logs`, optional `PERSON_SIEM_BEARER_TOKEN_FILE`, persistent `siem_export_cursor` table via `2026120200000002_siem_export_cursor`), carrying integrity hashes/MACs (`prev_hash`, `prev_hash_sha3`, `hash`, `hash_sha3`, `mac`) and governance context while omitting `old_values`/`new_values` snapshots; non-loopback plain `http://` is refused unless `PERSON_SIEM_ALLOW_INSECURE=true`. Verified by DB-free unit + loopback HTTP tests and DB-gated retry/cursor tests (repo `tasks.md` NW-7, NHS Wales NWS-A6).
- [x] **NW-6 — GDPR residency and lawful-basis declarations.** *(done 2026-11-20)* `DataProtection` in `src/compliance/mod.rs`, ported from care-pathway: `PERSON_DATA_RESIDENCY`, `PERSON_LAWFUL_BASIS`, `PERSON_ART9_CONDITION`, `PERSON_TRANSFER_SAFEGUARD`, reported under `data_protection` at `GET /api/compliance` and stamped on each audited access with a `cross_border` flag (repo `tasks.md` NW-6, NHS Wales NWS-H1). Read through a lookup so tests need no process environment. Verified by unit tests (conservative cross-border rule, including `ukraine` not being inside `uk`), the DB suites, and the integration test on `GET /api/compliance`; the same code is verified live in worker. Also corrects the module docs, which still listed erasure and record integrity as not adopted.

- [x] **2026-09-07 — prost 0.13 → 0.14 / tonic 0.12 → 0.14 migration.**
  A Dependabot `prost` bump exposed that tonic 0.12 cannot compile
  against prost 0.14 generated code (60 `E0277`/well-formedness errors
  in the gRPC stub). tonic 0.14 turned out to have split prost codegen
  out of the core crate into `tonic-prost` (runtime codec,
  `tonic_prost::ProstCodec`) + `tonic-prost-build` (the `build.rs`
  codegen, replacing `tonic_build::compile_protos`), so the fix is the
  whole gRPC stub moving to `tonic = "0.14"` + `tonic-prost = "0.14"` +
  `tonic-prost-build` together, not merely bumping `prost`. This also
  **removed** the PRO-H9 `otlp-test-tonic = { package = "tonic" }`
  rename (T-6's note below): the in-process OTLP collector tests'
  `tonic = "0.14"` dev-dependency no longer collides with a
  `tonic = "0.12"` main dependency, since both are 0.14 now. New SOUP
  register row for `tonic-prost`; the `tonic`/`prost` rows' notes
  updated to match. See `CHANGELOG.md` for the full verification list.
- [x] **2026-08-21 — TSV bulk format + fuzzed row decoders.**
  `BulkFormat::Tsv` is accepted for import and export alongside `jsonl`,
  `csv`, and (export-only) `parquet`. TSV shares the CSV codec rather
  than forking it — the codec takes a `delimiter: u8` and
  `BulkFormat::delimiter()` is the one place mapping format → byte. The
  **streaming** import path (SEC-B2) threads the delimiter through
  `RowStream::new` as well, since that is what actually runs for an
  uploaded file; a TSV that only worked through the buffered `decode`
  would pass tests and fail in production, so there is a streaming TSV
  test specifically. The delimiter is declared by the caller, never
  inferred. A new `bulk_decoders` fuzz target drives both delimiters and
  the JSONL split/parse path over arbitrary bytes, pinning never-panic,
  decode determinism, and the §7 per-row error contract.

Spec-driven work breakdown. Each task has an acceptance criterion;
tick the box when an automated test or clearly described manual check
confirms the criterion is met. Tasks small enough to land in a single
PR; split larger tasks (`T-12a`, `T-12b`).

- [x] **BLK-2: CSV format wiring + keyless-row → duplicate-detection →
  review-queue routing.** `BulkFormat` gains `Csv`; `process_import_job` /
  `process_export_job` take a `format` param and dispatch to `jsonl` or
  `csv` (the worker reads `job.format`; stored artifact filenames carry
  the matching extension). A row with no strong identifier, no `tax_id`,
  and no explicit `id` (`stable_key::is_keyless`, plus the new
  `row_has_explicit_id` — needed because `Person::id` defaults to a fresh
  UUID on parse, so the parsed record alone can't tell "no id given" from
  "an id was given") runs the same search-blocking + matcher duplicate
  detection `POST /check-duplicates` uses; a likely duplicate
  (`IMPORT_REVIEW_THRESHOLD = 0.7`) still creates the row (never withhold
  legitimate data) and inserts a `review_queue` pair with the new
  `provenance = "import"` column (migration
  `2026080200000001_review_queue_provenance`; `operator` for existing
  interactive/batch-scan rows, never touched by a re-scan upsert). DB-gated
  tests: keyless-duplicate creates + queues for review (asserts the pair,
  its provenance, and its detection method), CSV import creates a keyed
  row, CSV export round-trips; extended the existing JSONL import/export
  suite for the new signatures. Green: `cargo test --lib` (304 pass),
  `cargo test -- --ignored` against a real Postgres, `clippy --all-targets
  -D warnings`, `cargo fmt --check`. (Repo tasks.md BLK-2.)

- [x] **BLK-3: Parquet export (feature-gated).** *(done 2026-08-02)*
  `format: "parquet"` on `POST /api/persons/export` — **export-only**
  (`BulkFormat::is_export_only`; the import handler refuses it) and
  **feature-gated** behind this crate's own `parquet` Cargo feature (off
  by default; `arrow` 59.1.0 + `parquet` 59.1.0, matched release line).
  `BulkFormat::parse` recognises the token regardless of build
  configuration; `process_export_job` returns a clean `422` rather than a
  silent JSONL fallback when the feature is off. The person §10.6 CSV
  column-flattening declaration was extracted into a new shared
  `src/bulk/columns.rs` (used by both `csv.rs` and the new
  `parquet_format.rs`, §10.7) so the two formats' column sets cannot
  drift apart. `Scalar`/`Bool` columns become nullable Arrow
  `Utf8`/`Boolean` (a real null for an absent field); `Json` columns
  (arrays/arrays-of-objects) become non-nullable `Utf8` carrying the same
  JSON text CSV puts in its cells. DB-free tests (readable-bytes
  round-trip via `parquet`'s own Arrow reader: row count, scalar column,
  JSON-cell column, a genuine null for an absent scalar; empty-slice;
  bool-column typing) plus a DB-gated export round-trip. Also closed
  IEC 62304 §5.3.3 SOUP annotations for the three new direct dependencies
  (`arrow`, `parquet`, the dev-only `bytes` needed to read Parquet bytes
  back in tests — `parquet::file::reader::ChunkReader` has no
  `std::io::Cursor` impl). Green: `cargo build`/`test`/`clippy --all-targets
  -D warnings`/`fmt --check`, each run **twice** — default features and
  `--features parquet` — plus the DB-gated suite against a real Postgres
  under both. **Known gap, closed 2026-09-06:** family CI did not pass
  `--features parquet` to this crate, so the feature was exercised only
  by local runs. `scripts/ci-check.sh`'s `extra_test_features_for()` (the
  same seam `authentication-verifier`'s `fetch` already used) now passes
  `--features parquet` when running `cargo test` on this crate — a
  scripts-only change, no crate code touched. Verified locally: `cargo
  test --lib --features parquet` (358/358, unchanged pass count from
  default features + the parquet-gated tests already present). See
  `agents/share/bulk-import-export.md` §11 step 4.

- [x] **BLK-4: S3-compatible `ArtifactStore` (feature-gated).**
  *(done 2026-08-02)* Ported the care-pathway service's reference
  design (`agents/share/bulk-import-export.md` §12): `ArtifactStore`
  (`src/bulk/store.rs`) became `#[async_trait]` (`put`/`get`/
  `presigned_get`, the last defaulting to `None`) and gained
  `S3ArtifactStore` behind this crate's own `s3` Cargo feature (off by
  default; `aws-config`/`aws-sdk-s3`/`aws-credential-types` 1.x).
  `PERSON_BULK_ARTIFACT_BACKEND` selects `local` (default) or `s3`; an
  unknown value warns and falls back to local; `s3` without the feature
  is a clean error, never a silent local-storage fallback that would
  lose a deployment's export data. S3 config:
  `PERSON_BULK_S3_{BUCKET(required),ENDPOINT,REGION(default
  us-east-1),FORCE_PATH_STYLE(default on)}`; credentials from the
  standard AWS chain. `S3ArtifactStore::split_reference` refuses a
  reference naming a different bucket (IDOR guard); `presigned_get`
  clamps its TTL to `[1, 3600]` seconds. `AppState::new`
  (`src/api/rest/state.rs`) became `async fn … -> crate::Result<Self>`
  since the S3 client's credential resolution is async; both call sites
  (`app.rs`'s `after_routes`, `tests/common/mod.rs`) were already async.
  Test suite ported verbatim from care-pathway (local round-trip,
  missing-artifact error, no-presigned-URL-for-local, `is_safe_key`
  unit tests, unsafe-key rejection on `put`, outside-base rejection on
  `get`, without-the-feature error, unknown-backend fallback, the
  default/local backend names, foreign-bucket reference rejection,
  path-style default, and an `#[ignore]`d live-`MinIO` round-trip with
  its run command documented inline). SOUP register updated for the
  three new direct dependencies. Green:
  `cargo build`/`test`/`clippy --all-targets -D warnings`/`fmt --check`
  under default features, `--features s3`, `--features parquet`, and
  `--features s3,parquet`; `cargo deny check` shows the same
  pre-existing `rsa`/`jsonwebtoken`/loco-rs advisory as before (verified
  unrelated, not introduced here); the DB-gated suite
  (`scripts/ci-check.sh test-db`, 21+20+1 tests) against real Postgres,
  which exercises the real boot path through the now-async
  `AppState::new`. (Repo tasks.md BLK-4.)

- [x] **SEC-B10 (security): person merge audit in-transaction.** The merge
  `UPDATE` (survivor) + `DELETE` (duplicate) audit rows are now written on the
  merge transaction (`log_update_on`/`log_delete_on`) **before** commit, so a
  crash after commit can't lose them and an audit failure rolls the merge
  back (was best-effort post-commit). DB-gated test asserts both rows present.
  (Repo tasks.md SEC-B10.)

- [x] **SEC-B9 (security): wire the idempotency key.** Both submit handlers
  read an `Idempotency-Key` header; `create_or_get_idempotent` returns the
  original job (no re-store/re-enqueue) when the key already names one,
  backstopped by the `UNIQUE (entity, kind, idempotency_key)` constraint on
  the check-then-insert race. Blank key ⇒ absent; key-less ⇒ always creates.
  DB-gated same-key/keyless tests + pure key-trim test. (Repo tasks.md
  SEC-B9.)

- [x] **SEC-B8 (security): bulk audit gaps.** A successful import now writes
  a job-level `IMPORT` audit row (`log_import`) with the acting operator +
  reconciled counts; the export audit is written **before** the job finishes
  and its error **propagates**, so a failed audit blocks delivery (`failed`,
  no `download_url`). Actor threaded into both (fallback `system` only when
  no caller). Pure summary builders unit-tested. **Done (2026-08-05):**
  per-row audit actor threading — `PersonRepository::create`/`update`/
  `delete`/`merge` all now take an `&AuditContext` (no more hard-coded
  `AuditContext::default()` inside the repository); every request handler
  (REST `create_person`/`update_person`/`delete_person`/`merge_persons`,
  the FHIR `Patient` create/update/delete) builds it from the verified
  caller via the new `auth::audit_context_of` helper, and the bulk import
  pipeline threads the job's own actor (`bulk::worker::actor_audit_context`)
  into every per-row create/update it performs, including the keyless
  duplicate → review-queue path. `persons.created_by`/`updated_by`/
  `deleted_by` are stamped from the same actor (previously always `None`/
  hard-coded `"system"`). DB-gated tests assert the real actor — not
  `"system"` — lands on the `CREATE`/`UPDATE` audit rows for a direct
  repository call, a merge, and a bulk import row. (Repo tasks.md SEC-B8.)

- [x] **SEC-B3 (security): serialise bulk upsert (create-create race).**
  The per-row find→create/update now runs under a transaction-scoped
  advisory lock on the stable key (`pg_advisory_xact_lock(hashtext(key))`,
  `import_upsert_locked`), so two concurrent importers of the same key
  produce exactly one record (the second upserts the first's row). A
  `UNIQUE(system,value)` was rejected — the registry permits duplicate
  identifiers by design (dedup is a workflow). DB-gated concurrency test +
  pure lock-key test. (Repo tasks.md Phase 5 SEC-B3.)

- [x] **SEC-G8 (security): default-off exposure pin.** A named unit test
  pins that with `PERSON_REQUIRE_AUTH` off (the shipped default) the
  sensitive reads — a person's PII, GDPR export, audit trail, and
  `same_identity` links — are open without a token, so activation is a
  **tracked release gate** (see `agents/share/security.md` §4). (Repo
  tasks.md Phase 5 SEC-G8.)

- [x] **SEC-G3 (security): record-level read authz on `search_persons`.**
  The person search page was masked **only** by the client `mask_sensitive`
  query param, so a mask-only ABAC policy was defeated simply by omitting the
  param (and a deny had no effect) — the aggregate read revealed more than the
  equivalent single `GET /api/persons/{id}` (breaks `security.md` invariant
  #5). Search now runs `auth::read_visibility` (= `authorize_record(Read).ok()`,
  the case-service idiom) on every hit: a denied record is **omitted**
  (concealed, so its existence never leaks — not a whole-page `403`), and a
  `mask` obligation returns the masked view even when the client did not ask;
  the `mask_sensitive` convenience still masks on request. No-op when
  `PERSON_REQUIRE_AUTH` is off (pre-SEC-G3 behaviour preserved). The
  per-result decision is the pure `search_result_disposition`, unit-tested for
  the full omit/mask/full matrix. (Repo tasks.md Phase 5 SEC-G3.)

- [x] **SEC-G7 (security): bound the `search_persons` pagination offset.**
  `GET /api/persons/search` now rejects `offset > MAX_SEARCH_OFFSET` (10 000)
  with `400 OFFSET_TOO_LARGE` before asking the index for `offset + limit`
  hits (unbounded offset ⇒ CPU/memory `DoS`; the add could also overflow —
  now `saturating_add`). Pure `search_offset_within_bound` unit-tested +
  DB-gated `400` integration test. (Repo tasks.md Phase 5 SEC-G7.)

- [x] **SEC-M1 (security): input-size caps on the `Person` payload.**
  `validate_person` now bounds every scalar text field (`MAX_TEXT_LEN =
  1024`), string-array cardinality + per-entry length (`MAX_ARRAY_LEN = 256`
  / `MAX_ITEM_LEN = 512`), and the inner text + cardinality of the nested
  collections (names, `additional_names`, identifiers, addresses, telecom,
  documents, emergency_contacts, photo, tax_id, marital_status) → field-scoped
  `422` before persist/match, closing the O(n·m) matcher `DoS`. Factored into
  `person_size_caps`/`cap_*`. Unit tested. (Repo tasks.md Phase 5 SEC-M1.)

- [x] **SEC-B4 (security): bulk artifact hardening.** *(store confinement +
  IDOR + TTL done 2026-07-13; physical artifact deletion done 2026-08-05)*
  (1) `LocalFsArtifactStore` now **confines** `get` to the store's
  canonicalised base and validates keys with `is_safe_key` (no
  `..`/absolute), closing an arbitrary-file read via a crafted `file://`
  reference. (2) `GET /import|export/{id}` now returns `404` unless the
  caller **owns** the job (`is_job_owner`: `actor == sub`) or is elevated
  (`access=admin`/`svc=true`), closing an IDOR/BOLA on the status +
  download URL. (3) `create` stamps
  `expires_at = created_at + BULK_ARTIFACT_TTL_SECS` (7 days) and the
  status handler treats an expired job as `404` (`artifact_expired`).
  **Done 2026-08-05:** `ArtifactStore` gained a `delete` method
  (idempotent — an already-gone or never-written artifact is success, not
  an error), implemented for both backends (`LocalFsArtifactStore`,
  confined to the store base exactly like `get`; `S3ArtifactStore`, via
  `delete_object`, itself naturally idempotent). A new `src/bulk/sweep.rs`
  finds every `bulk_jobs` row past `expires_at` that has not yet been
  physically swept (`artifact_deleted_at IS NULL`), deletes its
  `input_url`/`result_url`/`error_report_url` artifacts, and stamps
  `artifact_deleted_at` so a swept row is never reprocessed. A per-job
  delete failure is logged and left unstamped for the next pass rather
  than failing the whole sweep. Migration
  `2026080500000001_bulk_jobs_artifact_deleted_at` adds the column plus a
  partial index (`WHERE artifact_deleted_at IS NULL`) matching the
  sweep's own query. Run via the new `bulk_artifact_sweep` loco task
  (`cargo run -- task bulk_artifact_sweep op:apply`; report-only by default,
  mirroring `integrity_resign`'s dry-run posture) — this crate has no
  in-process periodic-timer convention, so scheduling is external (cron /
  a `CronJob` / a systemd timer), the same posture the family already
  takes for other operator-triggered maintenance. Pure `job_needs_sweep`
  eligibility logic and `delete`'s idempotency are unit tested; a
  DB-gated test (`bulk::sweep::db_tests`) proves an expired job's
  artifact bytes are physically gone after a sweep pass, a non-expired
  job's artifact survives, and re-running the sweep is a safe no-op (the
  swept row no longer qualifies). (Repo tasks.md Phase 5 SEC-B4.)

- [x] **SEC-B2 (security): bound bulk import/export against OOM.** *(caps
  + fuzz done 2026-07-13; end-to-end streaming done 2026-08-05)* The
  import upload is read chunk-by-chunk and rejected `413` past
  `MAX_IMPORT_BYTES` (64 MiB) before materialisation (`spool_field_capped`
  / `exceeds_cap`); the pipeline rejects a load over `MAX_IMPORT_ROWS`
  (1M); a caller `limit` is clamped to `MAX_EXPORT_ROWS` (1M) via
  `clamp_export_limit`. proptest fuzzes the JSONL parse boundary (never
  panics on random / truncated-UTF-8 / giant input).

  **The import read path is now streaming end to end** — no stage holds
  the file, as bytes or as rows. Upload chunks go straight to a
  `SpooledUpload` temp file and from there through
  `ArtifactStore::put_stream` into the store; the worker opens the
  artifact with `ArtifactStore::get_stream`; `jsonl::LineReader` frames
  rows from an `AsyncRead` with a carry buffer; `csv::RowStream` runs the
  `csv` reader on a blocking task fed by bounded channels; and
  `process_import_stream` consumes one row at a time, applying the
  unchanged validate → dedupe → SEC-B3 locked-upsert per row. The two
  full-file buffers that made this "bounded buffering" rather than
  streaming — the upload `Vec<u8>` and the decoded `Vec<ImportRow>` — are
  gone. **Both caps were kept** (see `bulk::MAX_IMPORT_BYTES` /
  `MAX_IMPORT_ROWS` for the reasoning: the byte cap is now a work/storage
  ceiling rather than a memory one, and the row cap is now observed at the
  row that crosses it rather than before the first row), and a new
  `MAX_IMPORT_ROW_BYTES` (4 MiB) bounds a single JSONL row so one
  enormous unterminated line cannot grow the carry buffer to the whole
  file. `tests/bulk_streaming_memory.rs` **measures** the claim with a
  counting global allocator: ~0.19 MiB peak streaming ~312 MiB of JSONL
  (identical to the peak for a tenth of it), ~0.49 MiB for CSV, against
  ~32.7 MiB for the same rows through the old whole-buffer shape.
  (Repo tasks.md Phase 5 SEC-B2.)

- [x] **SEC-B5 (security): reject self-merge + lock merge participants.**
  `POST /merge` now rejects `main == duplicate` with `422` before any
  fetch (a self-merge tombstoned the record and lost its data);
  integration test `test_merge_into_self_is_rejected`. The repository
  `merge` transaction also locks both participant rows `FOR UPDATE`
  (id-ordered) and re-checks the duplicate is still active, closing the
  concurrent-merge TOCTOU. (Repo tasks.md Phase 5 SEC-B5.)

- [x] **T-1a — Flip peer verification to PASETO v4.public.** *(done
  2026-07-04)* Per
  [authentication-sessions.md](../../../agents/share/authentication-sessions.md)
  §5/§9: the family moved off RS256-JWT + JWKS.
  - [x] `authentication-verifier` 0.2 (path dep; PASETO-only) replaces
    the crates.io 0.1 RS256 version; direct `jsonwebtoken` dep dropped.
  - [x] [`AuthUser`] extractor + `GET /api/whoami` verify PASETO
    `v4.public` (Ed25519) bearer tokens offline — signature, footer
    `kid`, `iss`, `aud`, `exp` — via `bearer_claims` in
    `src/api/rest/auth.rs`.
  - [x] Verifier built from env at boot (`PERSON_PASETO_KEYS` key set as
    published at `/.well-known/paseto-keys`; `PERSON_TOKEN_ISSUER` /
    `PERSON_TOKEN_AUDIENCE`, defaults `authentication-service` /
    `main-x-service`); absent key set ⇒ empty set, every token rejected,
    service still boots.
  - **Acceptance:** DB-free unit tests in `src/api/rest/auth.rs` mint
    `v4.public` tokens in-process (throwaway Ed25519 key) and pin
    valid / missing / non-bearer / expired / tampered / no-key
    outcomes. Met: `cargo test --lib` green.
- [x] **T-1b — Blanket auth enforcement on `/api/*`.** *(done
  2026-07-04; remainders split to T-1c)*
  - [x] Require a valid PASETO bearer token on every route except the
    public allow-list (`/api/health`, loco `/_health` / `/_ping`,
    `/api-docs/openapi.json`, `/swagger-ui*`, `/metrics.prom`), gated
    by a default-off `PERSON_REQUIRE_AUTH` env flag with lenient
    parsing (`1`/`true`/`yes`/`on` ⇒ on; unset/blank/junk ⇒ off;
    family contract: `agents/share/jwt-enforcement.md`). Pure
    `auth::enforce` decision + `Enforcement` middleware state in
    `src/api/rest/auth.rs`, layered unconditionally on **both** router
    surfaces (`create_router` and the loco `after_routes` hook); the
    flag is snapshotted at router construction, so changing it
    requires a restart.
  - **Acceptance:** DB-free unit tests in `src/api/rest/auth.rs`
    (reusing the T-1a in-process token minting) pin the full
    enforcement matrix — off + no token ⇒ Ok; on + each public path ⇒
    Ok; on + protected + no token ⇒ `401`; on + protected + valid ⇒
    Ok; on + expired/tampered ⇒ `401` — plus the flag-parser
    semantics. Met: `cargo test --lib` green.
- [x] **T-1c — Auth follow-ups: boot-time key fetch + authorization.**
  *(fully done — the last open item below was closed by AU-1, 2026-08-01)*
  - [x] Fetch the key set over HTTP from the auth service at boot
    *(done 2026-07-04)*: new `PERSON_PASETO_KEYS_URL` env var —
    unset/blank ⇒ the `PERSON_PASETO_KEYS` env path exactly as before;
    set ⇒ fetch once at boot in `after_routes` via
    `Verifier::from_paseto_keys_url` (verifier `fetch` feature); on
    success the fetched key set **wins** over `PERSON_PASETO_KEYS`
    (`tracing::info!`); on any fetch failure `tracing::warn!` and fall
    back to the env path — the service **always boots**. Swapped into
    `AppState` via `with_verifier` **before** the enforcement
    middleware and shared-store state are built, so both router
    surfaces verify against it. Pinned by DB-free tokio
    tests in `src/api/rest/auth.rs`: fetch from a local ephemeral-port
    listener serving the in-process key set (minted token verifies),
    fallback on a dead port (no panic, token rejected), and the
    URL-unset ⇒ env-path precedence. **Superseded** by AU-1 (below,
    2026-08-01): the one-shot-fetch-only limitation this bullet
    originally noted ("no refresh loop") no longer holds — a
    process-wide `ReloadableVerifier` now re-fetches on
    `PERSON_PASETO_KEYS_REFRESH_SECS`, so a key rotation at the auth
    service is picked up without a restart.
  - [x] ABAC authorization *(done 2026-07-05; supersedes the earlier
    roles/RBAC-on-`roles`/`scope` sketch, per
    [authorization-attributes](../../../agents/share/authorization-attributes.md))*
    — inside the blanket guard (so only when `PERSON_REQUIRE_AUTH` is
    on), a verified token's `attrs` claim is evaluated by the shared
    engine in `authentication-verifier` 0.3: the action is derived
    from the HTTP method + this crate's destructive named POSTs
    (`auth::DESTRUCTIVE_POST_SUFFIXES`: `/merge`, `/deduplicate`,
    `/import`), and the policy — `PERSON_ABAC_POLICY` (inline JSON) /
    `PERSON_ABAC_POLICY_FILE` (path), unset/unparsable ⇒ warn-log +
    built-in default policy, read once at router construction —
    decides first-match-wins with default allow-read / deny-mutation.
    `401` = missing/bad credential; `403` = valid credential, policy
    denied (body carries the deciding rule). Acceptance met: DB-free
    unit tests in `src/api/rest/auth.rs` pin the §7 matrix — action
    derivation; empty `attrs` ⇒ GET ok / POST 403; `access=write` ⇒
    POST/PUT ok, DELETE + merge 403; `access=admin` ⇒ destructive ok;
    `svc=true` ⇒ everything; configured deny beats later allow;
    401-vs-403 split; bad policy JSON falls back to the default —
    `cargo test --lib` green. **Superseded** by AU-1 (below,
    2026-08-01): the policy is now a `ReloadablePolicy` an operator can
    edit on disk and have take effect without a restart.
  - [x] DB-gated request test (`#[ignore]`, Postgres): with
    `PERSON_REQUIRE_AUTH` set, an unauthenticated `GET /api/persons/…`
    returns `401` while `GET /api-docs/openapi.json` stays `200`.
    *(done 2026-08-01 via AU-1's `tests/enforcement.rs`, below — its own
    binary because the auth `OnceLock`s are process-wide: public paths
    stay open, a protected read/write without a token is `401`, a
    malformed bearer is `401` not `500`, a valid token with no
    attributes reads `200`/writes `403`, `access=write` creates, and
    forcing the flag off is asserted to fail the "protected" case.)*
  - **Acceptance:** valid token whose attributes satisfy the policy
    gets `2xx`; a valid token the policy denies gets `403`; no/bad
    token gets `401`. Key-set fetch from a stub auth service at boot,
    and the DB-gated request test, are both met (`cargo test --lib`
    green; `tests/enforcement.rs` green against Postgres). Activation
    (`PERSON_REQUIRE_AUTH=1`) remains the operational decision.
- [x] **AU-1 — PASETO key rotation and ABAC policy hot-reload without a
  restart.** *(done 2026-08-01; this crate is the axum-style reference,
  case-service the loco-style one)* Closes the "changing
  `PERSON_PASETO_KEYS_URL`/`PERSON_ABAC_POLICY_FILE` requires a restart"
  gap T-1a/T-1c/T-1b originally shipped with.
  - [x] The PASETO verifier moved out of `AppState` into a process-wide
    `ReloadableVerifier` read per request by both the blanket guard and
    the `AuthUser`/`MaybeAuthUser` extractors (previously two
    independent `Arc<Verifier>` snapshots that a rotation could only
    ever update one of).
  - [x] `spawn_key_refresh` re-fetches `PERSON_PASETO_KEYS_URL` every
    `PERSON_PASETO_KEYS_REFRESH_SECS` (default 3600; `0` disables;
    no-op when the URL is unset) and swaps the result in. A failed
    fetch **keeps the current key set** (a transient auth-service
    outage must not lock every caller out).
  - [x] `auth::policy()` is a `ReloadablePolicy`; `reload_policy()` +
    `spawn_policy_watcher` poll `PERSON_ABAC_POLICY_FILE`'s mtime every
    15s. A malformed edit falls back to the built-in default rather
    than leaving the service unprotected.
  - [x] New `tests/enforcement.rs` — the T-1c DB-gated activation proof
    (above).
  - **Acceptance:** met — new env var `PERSON_PASETO_KEYS_REFRESH_SECS`;
    `tests/enforcement.rs` green against Postgres 18.
- [x] **T-2 — Production Fluvio publisher.** *(superseded/done via BUS-3,
  2026-08-03 — see the "Durable event bus real broker (`FluvioSink`,
  BUS-3)" entry below)* `FluvioSink : EventSink` (the Phase-3 relay's
  broker seam, not literally an `EventProducer` impl as this task
  originally sketched — the relay/outbox architecture superseded that
  shape back in T-20/T-21) lives behind the `fluvio` Cargo feature,
  off by default. Failover is documented: an endpoint configured
  without the feature refuses to start the relay (logged `error`)
  rather than silently falling back to `LoggingSink`.
  - [x] Implement the real-broker sink behind feature flag `fluvio`.
  - [x] Document failover behaviour when the broker is unreachable.
  - **Acceptance (met differently than drafted):** no local-Fluvio-broker
    CI integration test exists — `tests/fluvio_relay.rs` is a
    feature-gated `#[ignore]`d live-broker round-trip verified by
    compiling under `--features fluvio`, matching the family-wide
    precedent (BLK-4's `s3_round_trip_against_a_live_endpoint`,
    case-service's BUS-1 reference); no automated stage in this repo
    stands up a broker.
- [x] **T-3 — Complete FHIR bundle handling.** *(done via T-11, below,
  2026-07-07)* `GET /fhir/Patient` / `GET /fhir/Person` already return a
  `searchset` `Bundle` (`src/api/fhir/bundle.rs`, `src/api/fhir/handlers.rs`);
  every non-2xx FHIR response is a `FhirOperationOutcome`. `POST` takes a
  bare resource body (not itself Bundle-wrapped), matching the family
  contract (`agents/share/fhir.md` §4) rather than this task's original
  "Bundle POST" phrasing.
  - [x] `Bundle` GET / search wrapping.
  - [x] OperationOutcome on malformed bundles.
  - **Acceptance (met differently than drafted):** no Touchstone FHIR
    validator run exists in this repo; correctness is pinned instead by
    T-11's DB-free unit tests (round-trip, missing-name rejection,
    metadata/CapabilityStatement-matches-routes).
- [x] **T-4 — FHIR capability statement endpoint.** *(done via T-11,
  below, 2026-07-07)* `GET /fhir/metadata` returns a `CapabilityStatement`
  (fhirVersion `5.0.0`) listing the `Patient` interactions
  (read/create/update/delete/search-type) and the nine supported search
  params; a unit test pins that it matches the mounted routes.
  - [x] `GET /fhir/metadata` returns a CapabilityStatement listing
    supported resources + interactions.
  - **Acceptance (met differently than drafted):** pinned by a unit test
    against the mounted routes rather than an external R5 schema
    validator.
- [ ] **T-5 — Dedup / merge / privacy integration tests.**
  - [ ] Real-time dedup on create.
  - [ ] Batch dedup + auto-merge.
  - [ ] Mask + export round-trip.
  - **Acceptance:** `cargo test --test api_integration_test` covers
    all three workflows.
- [~] **T-6 — gRPC implementation.** **Landed 2026-09-02 (repo
  `tasks.md` PRO-H11 — this crate is the reference; worker/event/thing
  follow as their own slices).**
  - [x] Promote stub to a working Tonic server: `proto/person.proto`
    (package `person`) + `build.rs` (`tonic-build`, pinned to the
    same 0.12 line as the main `tonic` dependency — the pre-existing
    `tonic-build = "0.14"` build-dependency was dead scaffolding with
    no `build.rs` and no `proto/` at all, mismatched with runtime
    `tonic 0.12`, and is now fixed rather than left as-is) +
    `src/api/grpc/service.rs` (`PersonGrpcService`), covering
    `CreatePerson` / `GetPerson` / `ListPersons` / `DeletePerson`.
    Deliberately **not** the full REST surface in this slice: no
    `UpdatePerson` RPC, no match/merge/search/bulk/FHIR over gRPC. The
    proto `Person` message is also a deliberate **partial** projection
    (id, name, gender, birth date, tax id, timestamps) — not every
    field the domain model carries (identifiers, addresses, telecom,
    documents, emergency contacts, links); extending it is follow-up,
    not a silently-dropped requirement.
  - [x] **No duplicated business logic.** Every RPC delegates into the
    exact functions REST already calls: `crate::validation::validate_person`
    (`CreatePerson`), the shared duplicate-detection core
    (`check_duplicates_internal`, bumped from private to `pub(crate)`
    rather than copied), the same `PersonRepository` trait methods
    (`create`/`get_by_id`/`list_active`/`delete`), and
    `auth::authorize_record` + `crate::privacy::mask_person` for
    `GetPerson`'s record-level ABAC + masking, matching
    `handlers::get_person`'s own logic exactly.
  - [x] **Auth parity, not an unauthenticated side door.**
    `grpc_enforce` (gRPC metadata → `authentication_verifier::Claims`
    → the same `Policy::evaluate`) is the blanket-guard counterpart of
    REST's `auth::enforce`, gated by the same `PERSON_REQUIRE_AUTH`
    flag — turning enforcement on protects both surfaces together.
    `GetPerson`/`DeletePerson` additionally run `authorize_record`
    against the loaded record, same as REST's single-record handlers.
    **Documented, not silently missing:** the HIPAA §164.528
    disclosure-accounting audit row REST writes on every read is not
    yet written on the gRPC path (needs a gRPC-side `AccessContext`
    equivalent — client IP/user-agent arrive differently than through
    an Axum extractor); `ListPersons` applies only the blanket `Read`
    check, not REST's SEC-G3 per-record read-visibility filtering/masking.
  - [x] **Verified live, not merely compiled.**
    `tests/grpc_integration_test.rs` binds a real
    `tonic::transport::Server` on an OS-assigned port (the same
    `TcpListener::bind("127.0.0.1:0")` + `serve_with_incoming` pattern
    `tests/otlp_collector` already used) and drives it with a real
    `PersonServiceClient` over an actual HTTP/2 connection: a
    Create→Get→List→Delete→Get(`NOT_FOUND`) round trip against the
    same database/search-index REST integration tests use, plus a
    blank-family-name → `INVALID_ARGUMENT` proof (the shared validator
    actually runs) and a malformed-id → `INVALID_ARGUMENT` proof (not
    `INTERNAL`). All three pass against a real Postgres
    (`scripts/ci-check.sh test-db person/person-service-with-axum`,
    full suite green). `grpcurl` was not additionally run by hand —
    not installed in this sandbox (`brew install` blocked by
    directory ownership) — but the automated test proves the identical
    claim the spec's original acceptance criterion named
    (`PersonService.GetPerson` round-trips a record over a real
    network connection), and does so repeatably in CI rather than as a
    one-off manual check.
  - **Acceptance:** `grpcurl` against `PersonService.GetPerson`
    round-trips a record — satisfied by `tests/grpc_integration_test.rs`
    (above); a literal `grpcurl` CLI run is optional local confirmation,
    not additionally exercised.
- [x] **T-7 — Spec-drift CI check.** *(resolved 2026-09-05.)*
  - [x] Fail PR if `src/matching/**` or `src/models/person.rs`
    changes without a `spec/` edit (allowlist in `.spec-allow`). New
    `scripts/spec-drift-check.sh` + `.spec-allow`, adapted from the
    sibling `person-matcher-rust-crate`'s reference implementation of
    the same discipline — with one fix on the way over. That reference
    anchors its patterns as if the crate were the repository root
    (`watched_pattern='^src/matcher\.rs$'`), but `git diff --name-only`
    always returns paths relative to the **monorepo** root regardless
    of the script's own working directory — *(verified: running the
    reference script for real against this repo's history produces
    diffs like `person/person-matcher-rust-crate/src/matcher.rs`,
    which its own `^src/matcher\.rs$` pattern cannot match, so that
    script's own stated acceptance criterion does not actually hold
    against this monorepo)*. This crate's copy anchors both the
    watched and spec patterns with its own path prefix
    (`person/person-service-with-axum/`) instead, so the check is
    genuinely functional here. A `.github/workflows/spec-drift.yml`
    is included for documentation parity with the reference and with
    this crate's own other `.github/workflows/*.yml` files — like
    those, it is nested under a subcrate directory rather than the
    repository root, so GitHub Actions does not discover or run it in
    this monorepo (the root `.github/workflows/ci.yml` is what
    actually runs); the workflow documents the intended wiring and the
    script itself is directly runnable from a contributor machine.
  - **Acceptance:** `bash scripts/spec-drift-check.sh main HEAD`
    exits non-zero on a code-only PR. **Verified directly** (not
    inferred) with three real, temporary commits against this repo's
    actual history, each reverted afterward: (1) a code-only change to
    `src/matching/mod.rs` with no `spec/` edit ⇒ exit `1`; (2) the same
    change plus a `spec/13-tasks.md` edit ⇒ exit `0`
    ("watched files AND spec/ both changed"); (3) the code-only change
    alone, with a matching pattern added to `.spec-allow` ⇒ exit `0`
    ("all watched changes match .spec-allow patterns"). `shellcheck`
    flags one info-level `SC2086` (an unquoted `printf` expansion) at
    the same line the reference implementation carries unchanged —
    left as-is to match the copy source; quoting it would trade the
    per-line indentation in the diagnostic output for no functional
    gain.
- [x] **T-8 — `db::audit` rename clean-up.** *(done 2026-06-15)*
  - [x] Verify no -era symbols remain in `src/db/audit.rs`.
  - **Acceptance:** `cargo check --lib` passes clean; legacy
    domain-specific symbols (e.g. `patient`, `mpi`) absent from
    `src/db/`. Met: a grep of `src/db/` finds zero `patient` / `mpi`
    symbols and `cargo check --lib` is clean.
- [x] **T-9 — Cross-service entity links (write side).** *(complete
  2026-07-15)* See §5.4, §8.6, §9.1, §10.4 and
  [cross-service linking](../../../agents/share/cross-service-linking.md).
  **`same_identity` landed 2026-07-10 (T-22); `works_at` / `member_of`
  affiliations 2026-07-14 (LNK-3); `linked`/`unlinked` events 2026-07-14
  (LNK-1); partition guard 2026-07-15.**
  - [x] Migration creating the `entity_links` table (§10.4 schema, with
    the `UNIQUE (from_pid, kind, to_ref, valid_from)` upsert key).
  - [x] `EntityRef` value type (parse / `Display` + `entity_type → service`
    map) — used via the shared `entity-ref` crate.
  - [x] Link endpoints: `POST` / `GET` / `DELETE`
    `/api/persons/{pid}/links`; create/upsert is optimistic (no
    cross-service call) and supports `same_identity` (person ↔ worker)
    and `works_at` / `member_of` (person → organization, temporal). LNK-3
    extended `validate_edge`'s permit set from `same_identity`-only to
    `{same_identity, works_at, member_of}`, relying on `EdgeKind::permits`
    for the endpoint check; accept/reject matrix unit-tested.
  - [x] Emit `linked` / `unlinked` events on the existing event
    envelope (LNK-1, 2026-07-14): `EventKind` gained `Linked`/`Unlinked` and
    `Envelope` an additive `data` field (`skip_serializing_if` — the CRUD
    wire shape stays byte-identical) carrying the §4.2 edge detail. Under
    `outbox` the edge upsert + its `linked`/`unlinked` envelope commit in one
    transaction (the outbox guarantee); under `memory` the in-memory
    `PersonEvent::Linked`/`Unlinked` is published (lossy dev signal). Unit
    tests pin the tokens, the frozen CRUD shape, and the `for_link` data
    shape; a DB-gated `linked_event_is_enqueued_to_the_outbox` pins the
    transactional enqueue.
  - [x] Partition guard (`agents/share/cross-service-linking.md` §7):
    cross-service links are never a matcher signal. Enforced structurally —
    `entity_links` live in their own table, never a field on the domain
    `Person`, so they cannot reach `to_matcher_person`; and the adapter also
    ignores the within-entity `Person.links`. Regression-guarded by the
    bridge test `links_are_not_a_matcher_signal` (adding link data does not
    move the match score).
  - **Acceptance:** the `validate_edge` accept/reject matrix (incl. the
    affiliation cases), the `linked`/`unlinked` emission (envelope + emit
    tests), and the matcher-partition guard are all tested (green).
- [x] **T-10 — Bulk import / export.** *(all five rollout steps done:
  1 & 3 on 2026-07-10; step 2 on 2026-08-02 as BLK-2 (below); step 4 on
  2026-08-02 as BLK-3 (above); step 5 on 2026-08-02 as BLK-4 (above) —
  this task's own Step 2/4/5 checkboxes went stale because the
  completing work landed under the repo `tasks.md` BLK-2/3/4 labels
  without a pass back through this file; found and reconciled during
  the 2026-08-04 documentation audit)* Person is the family **reference
  entity** for this capability. See §9.2, §10.5 and
  [bulk import/export](../../../agents/share/bulk-import-export.md).
  - [x] **Step 1 (JSONL reference core).**
    - [x] Migration `m20260710_000002_create_bulk_jobs` — `bulk_jobs`
      table (shared doc §3 schema, `UNIQUE (entity, kind,
      idempotency_key)` + `(kind, status, created_at)` index);
      registered. SeaORM entity `db::models::bulk_jobs`; persistence
      `db::bulk_jobs` (`create`, `set_input_url`, `set_status`,
      `finish_import`, `finish_export`, `find_by_id`, `list_recent`).
    - [x] The five endpoints (`bulk::handlers`, mounted on
      `persons_routes`, in OpenAPI): `POST /api/persons/import`
      (multipart, `202 {job_id}`, `dry_run`), `POST /api/persons/export`
      (JSON filter, `202`), `GET /api/persons/import/{id}` +
      `GET /api/persons/export/{id}` (status + counts +
      `errors_url`/`download_url`), `GET /api/persons/bulk-jobs`.
    - [x] `bg_pg` worker `bulk::worker::BulkJobWorker` (registered in
      `connect_workers`) draining `queued → running →
      completed | completed_with_errors | failed`; a thin adapter over
      the pure-ish `bulk::pipeline`.
    - [x] JSONL codec (`bulk::jsonl`, the lossless reference — person
      wire type per line, streaming). Artifact store abstraction
      (`bulk::store::ArtifactStore` + `LocalFsArtifactStore`,
      `PERSON_BULK_ARTIFACT_DIR`; S3 = deployment, deferred).
    - [x] **Stable key** (§10.1, `bulk::stable_key`): a strong
      scheme-scoped identifier (SSN/TAX/NPI/PPN) → `tax_id` → record
      `pid`. Per-row pipeline reuses the single-create validators;
      upsert-in-place on a stable-key match (idempotent re-import), else
      create; events + audit not bypassed (via the repository).
    - [x] Downloadable per-row error report
      (`row_number, field, code, message`; `bulk::error_report` → CSV);
      one bad row never aborts the load; counts reconcile
      (`rows_total = created + upserted + errored`; `to_review` = 0 until
      step 2).
    - [x] Export honours the person list/search filter and writes an
      export audit row (even zero-row).
    - **Acceptance:** DB-free unit (JSONL round-trip, stable-key
      precedence, error-report shape, store round-trip, enum
      round-trips) + DB-gated `#[ignore]` pipeline tests (create → idempotent
      re-upsert with error report; dry-run commits nothing; export JSONL
      round-trip). Met: `cargo test --lib` green (182 passed, 6 ignored);
      `cargo build`, `cargo clippy --all-targets --all-features`, and the
      migration clippy all clean (0).
  - [x] **Step 2** — CSV codec (flattening per §9.2: dotted single-nested,
    JSON-in-cell arrays) + keyless/unmatched rows → duplicate detection →
    review queue with `provenance = import`. *(done 2026-08-02 as
    **BLK-2**, above — see that entry for the full acceptance detail.)*
  - [x] **Step 3** — export masking + gating *(done 2026-07-10)*:
    `bulk::MaskingProfile` (`masked` default / `full`); `ExportParams`
    gains `masking_profile` + `include_soft_deleted`. `process_export_job`
    masks every record via `privacy::mask_person` under the default
    `Masked` profile (a default export never reveals more than the masked
    read view), returns the row count for the audit, and **rejects**
    `include_soft_deleted=true` as `Error::Validation` (not-yet-supported
    — the repository cannot list soft-deleted rows without a larger
    change, so the flag is refused, never leaked/ignored). The
    `POST /api/persons/export` handler accepts `masking_profile` (default
    `masked`; unknown ⇒ `400`) and `include_soft_deleted` (default
    `false`) and gates the **privileged** paths (`full` OR
    `include_soft_deleted`) behind elevated authorisation via
    `auth::authorize_record` (destructive action; no-op when
    `PERSON_REQUIRE_AUTH` is off, else `403` unless `access=admin` /
    `svc=true`); the default masked, active-only export stays open to any
    authorised caller. Per-export audit (`audit_export` →
    `AuditLogRepository::log_export`, `EXPORT` action) records actor,
    filter (`q`/`limit`/`offset`), format, masking profile,
    `include_soft_deleted`, and row count — even for a zero-row export.
    **Acceptance met:** DB-free unit tests (masking applied for `Masked` /
    skipped for `Full`; the privileged-path gate decision;
    `MaskingProfile` round-trip) + DB-gated `#[ignore]` tests (default
    export ⇒ masked JSONL + `EXPORT` audit row; `Full` ⇒ unmasked;
    `include_soft_deleted=true` rejected). `cargo test --lib` green (185
    passed, 8 ignored); `cargo build`, `cargo clippy --all-targets
    --all-features`, migration clippy all clean (0). **Deferred:** a real
    soft-deleted-record export query, and folding the single-record GDPR
    export into the `filter = one pid` special case.
  - [x] **Step 4** — Parquet **export-only**, feature-gated. *(done
    2026-08-02 as **BLK-3**, above.)*
  - [x] **Step 5** — S3-compatible artifact store; roll the contract to
    the other entities. *(the artifact-store half done 2026-08-02 as
    **BLK-4**, above, for this crate; "roll the contract to the other
    entities" is tracked family-wide, not per-crate — see
    `agents/share/bulk-import-export.md` §11 rollout step 6, which
    landed organization + case on 2026-08-03 without an S3 backend for
    either.)*
- [x] **T-11 — FHIR R5 API** (`Patient` primary + `Person` alias) — adopt
  the family contract *(done 2026-07-07)*. **Done:** reconciled the
  unmounted `src/api/fhir/` prototype to the standard — `resourceType`
  flipped from non-standard `"Person"` to **`"Patient"`** (primary;
  `to_fhir_patient`) with a thin `/fhir/Person` demographic **alias**
  (`to_fhir_person`, same fields, `resourceType: "Person"`). Routes are
  **mounted** on both router surfaces (loco `after_routes` via
  `fhir::handlers::routes()` in `App::routes()`, and the hand-written
  `create_router` via `fhir_router(state)`), under the blanket
  auth+ABAC guard (`/fhir/*` not on the public allow-list; action from
  HTTP method). Surface: `GET/POST /fhir/Patient`,
  `GET/PUT/DELETE /fhir/Patient/{id}`, `GET /fhir/Person{,/{id}}` alias,
  `GET /fhir/metadata` (`CapabilityStatement`, fhirVersion 5.0.0,
  Patient interactions read/create/update/delete/search-type + the nine
  search params). Every non-2xx body is a `FhirOperationOutcome`; all
  responses are `application/fhir+json`. Writes reuse the repository
  (audit + events fire) and keep the Tantivy index in sync. 6 new
  DB-free unit tests (`to_fhir` ⇒ `Patient`, alias ⇒ `Person`,
  core-field round-trip, missing-name rejected, render selects type,
  metadata/CapabilityStatement matches routes); `cargo test --lib` green
  (139), `cargo clippy --lib` clean. **Gap:** PHI masked-read is not yet
  driven by ABAC masking obligations — FHIR reads return the full
  resource, consistent with the native default `GET /api/persons/{id}`
  (masking stays opt-in via the separate `/masked` endpoint); wiring
  `authorize_record`-style obligations into FHIR reads is deferred. The
  original detailed acceptance list follows.

  Original contract:
  the family contract
  ([`agents/share/fhir.md`](../../../agents/share/fhir.md)).
  **Reconcile the existing unmounted `src/api/fhir/` prototype**: switch
  the non-standard `resourceType: "Person"` to standard **`Patient`**
  (§3, `high` fidelity), keep a thin `/fhir/Person` alias endpoint for the
  demographic view, and **mount the routes** (the prototype defines
  handlers but wires none). Map the domain `Person` to `Patient`:
  `name`/`additional_names` → `name`, `gender` → `gender`, `birth_date` →
  `birthDate`, `deceased`/`deceased_datetime` → `deceased[x]`, `addresses`
  → `address`, `telecom` → `telecom`, `identifiers` → `identifier` (token
  `system|value`), `marital_status` → `maritalStatus`, `multiple_birth` →
  `multipleBirth[x]`, `managing_organization` → `managingOrganization`,
  `links` → `link`; `active`. Add `FhirOperationOutcome` errors (§5),
  searchset `Bundle` (§6), and `GET /fhir/metadata` `CapabilityStatement`
  (§7). FHIR routes join the existing Axum router under the blanket
  auth+ABAC guard (§8; `/fhir/*` guarded, action derived from HTTP method)
  and honour **masked reads** for PHI (§8). Supported search params:
  `_id`, `_lastUpdated`, `_count`, `identifier`, `name`, `family`,
  `given`, `birthdate`, `gender`.
  - **Acceptance:** tests cover domain↔`Patient` round-trip, each
    interaction, search→Bundle, `OperationOutcome` on 404/400/422, the
    `CapabilityStatement` matching the mounted routes, and masked-read.


- [x] **T-20 — Durable event bus Phase 2 (transactional outbox).** *(done
  2026-07-08)* Per [event-bus.md](../../../agents/share/event-bus.md)
  §3/§5, closes the "DB committed, event lost" crash window by writing
  one `event_outbox` row **inside each write's transaction**. Additive
  and behaviour-neutral until activated: gated on `PERSON_EVENT_TRANSPORT`
  (`memory`, the default, keeps today's post-commit in-memory publish;
  `outbox` also enqueues the durable row). The relay worker
  (Phase 3) is now delivered (T-21); a real Fluvio sink landed
  2026-08-03 (BUS-3, below).
  - [x] `event_outbox` migration (`BIGSERIAL id`, unique `event_id`,
    `entity`/`entity_pid`/`kind`/`occurred_at`/`actor`/`schema_version`/
    JSONB `payload`/`published_at`; partial `WHERE published_at IS NULL`
    index) + its SeaORM entity (`db::models::event_outbox`).
  - [x] `db::outbox::OutboxInsert` — pure `from_envelope` /
    `for_event` / `for_merge` (DB-free), `insert_on(&impl
    ConnectionTrait)` (so the repo threads its **own** transaction), and
    the relay `recent` / `unpublished` / `mark_published` poll+ack.
  - [x] `streaming::Envelope` (canonical §4 shape; `entity: &'static
    str` with `#[serde(skip_deserializing, default)]`, `merged_from`,
    `for_merge`) + `EventTransport` / `transport()` reading
    `PERSON_EVENT_TRANSPORT`.
  - [x] Repository: a `transport` field + `enqueue_outbox<C:
    ConnectionTrait>`, integrated **inside** each write's transaction for
    `create`/`update`/`delete`; a new `merge(survivor, duplicate_id)`
    that in **one** transaction applies the survivor update, soft-deletes
    the duplicate, and enqueues a `Merged` (+`merged_from`) row for the
    survivor and a `Deleted` row for the duplicate. The `/api/persons/merge`
    handler calls `repository.merge(...)` (dropping the old
    update+delete+separate-Merged-publish).
  - **Config:** `PERSON_EVENT_TRANSPORT` (`memory` | `outbox`, default
    `memory`); `PERSON_EVENT_RETENTION_DAYS` (outbox row TTL, default
    `7`, enforced by the Phase-3 relay — T-21).
  - **Acceptance:** DB-free unit tests pin the pure `from_envelope`
    column mapping, `for_merge` (kind=`merged` + `merged_from`), and
    transport parsing; a DB-gated `#[ignore]` test asserts `create` and
    `merge` write the entity rows + the right outbox rows in one
    transaction. Met: `cargo test --lib` green (157 passed, 2 ignored);
    `cargo clippy --lib --tests` clean.


- [x] **T-21 — Durable event bus Phase 3 (outbox relay + retention).**
  *(done 2026-07-08)* Per [event-bus.md](../../../agents/share/event-bus.md)
  §5/§6, the background relay that drains unpublished `event_outbox` rows
  to the durable bus and enforces retention. Copy-adapted from the
  `organization-service` reference (`src/relay.rs`).
  - [x] `src/relay.rs`: the `EventSink` trait (the broker seam) +
    `LoggingSink` (default no-broker sink), `drain_once` (poll
    `Model::unpublished` → `EventSink::send` → `Model::mark_published`,
    at-least-once, stop-on-first-error to keep per-pid order),
    `purge_published` (delete published rows older than
    `PERSON_EVENT_RETENTION_DAYS`), the config parsers, and `spawn`.
  - [x] Wired: `pub mod relay;` in `lib.rs`; `crate::relay::spawn(ctx.db
    .clone())` in `app.rs::after_routes`, gated internally on
    transport=`outbox` **and** `PERSON_EVENT_RELAY`, so the default
    (`memory`) boot is unchanged (no relay loop).
  - **Config:** `PERSON_EVENT_RELAY` (truthy to run the loop, default
    off); `PERSON_EVENT_RELAY_INTERVAL_SECS` (poll interval, default `5`,
    floored at `1`); `PERSON_EVENT_RETENTION_DAYS` (now enforced,
    default `7`).
  - **Delivered (broker-gated):** a real `FluvioSink` `impl EventSink`
    behind the `fluvio` cargo feature landed 2026-08-03 — see BUS-3
    below.
  - **Acceptance:** three DB-free unit tests (logging sink never fails;
    capturing sink records `(entity, key)`; config defaults). Met:
    `cargo test --lib` green (160 passed, 2 ignored); `cargo clippy
    --lib --tests` clean. Default (no `PERSON_EVENT_RELAY`) ⇒ no relay
    loop, behaviour unchanged.


- [x] **T-22 — Cross-service links: `same_identity` write side.**
  *(done 2026-07-10)* Per
  [cross-service-linking.md](../../../agents/share/cross-service-linking.md)
  §4.1/§4.2/§9 (rollout step 2 — the backbone edge), person is the
  reference originator of the `same_identity` (person ↔ worker) edge;
  worker's symmetric side is the follow-up.
  - [x] Migration `m20260710_000001_create_entity_links` — `entity_links`
    table (§4.1 schema) with the idempotent-upsert
    `UNIQUE(from_pid, kind, to_ref, valid_from) NULLS NOT DISTINCT` index
    and the `from_pid` active index; registered in the migrator.
  - [x] SeaORM entity `db::models::entity_links`; persistence
    `db::entity_links` (`upsert` — idempotent, revives a soft-deleted
    row; `list_active`; `find_active`; `list_all_active(since)`;
    `soft_delete`). Depends on the shared `entity-ref` crate.
  - [x] `api::rest::links`: `validate_edge` (DB-free — accepts only
    `same_identity` person → worker), the operator `LinkView` and the
    canonical §4.2 `EdgeDetail`, and the handlers `create_link` /
    `list_links` / `delete_link` / **`bulk_links`**
    (`GET /api/persons/links[?since=]` → `{ "edges": [EdgeDetail…] }`),
    mounted on both router surfaces. Writes gated at the person
    record-level (`authorize_record`) and audited (`person_link`).
  - **Deferred:** cross-service `linked`/`unlinked` **event** emission —
    the durable `Envelope` has no link kind / `data` and the in-memory
    `PersonEvent::Linked` carries only person `Uuid`s, so neither carries
    the §4.2 edge `data` without a cross-cutting refactor; the bulk
    endpoint is the aggregator's sync path (§8).
  - **Acceptance:** six DB-free `validate_edge` unit tests (accept
    `same_identity` person→worker; reject `subject_of`,
    `same_identity`→non-worker, non-`same_identity` kind, malformed ref,
    unknown kind) + a DB-gated `#[ignore]` round-trip (upsert →
    idempotent re-upsert → bulk-list asserts the canonical
    `edge_id`/`edge_kind`/`from_ref=person:<id>` shape → soft-delete).
    Met: `cargo test --lib` green (166 passed, 3 ignored); `cargo build`
    and `cargo clippy --all-targets --all-features` clean (0).

- [x] **2026-07-19 — Stored review queue + decision endpoints.** Persist
  the batch-dedup candidates (`review_queue` migration + the shared
  raw-SQL `db/review_queue` module: normalized-pair upsert / list /
  first-writer-wins decide), report stored rows from the scan, and add
  `GET /api/persons/review-queue` + `POST
  /api/persons/review-queue/{id}/decision`. Front-end `/review` board
  loads the stored queue on mount and drag records decisions.
  **Acceptance:** serde pins for the decision wire tokens; the person
  crate's env-gated DB round-trip (`tests/review_queue_db.rs` — the
  module is byte-identical family-wide) green against Postgres 18;
  `cargo test --lib` + clippy pedantic clean; FE svelte-check / vitest /
  Playwright green.

- [x] **2026-08-03 — Durable event bus real broker (`FluvioSink`, BUS-3).**
  Per [event-bus.md](../../../agents/share/event-bus.md) §5/§8, the
  Phase-3 relay's real-broker sink, ported from case-service's BUS-1
  reference implementation. `FluvioSink` is a second `impl EventSink`
  alongside the existing `LoggingSink` (T-21), behind a new `fluvio`
  Cargo feature (off by default, so a default build's dependency tree
  and behaviour are unchanged). One producer per topic
  (`fluvio::Fluvio::connect_with_config` + `topic_producer`, held for
  the sink's lifetime), partitioned on the record `pid` per §7.
  - [x] `src/relay.rs`: `FluvioSink::connect(endpoint, topic)` +
    `impl EventSink`; `fluvio_endpoint()` (`PERSON_FLUVIO_ENDPOINT`) and
    `event_topic()` (`PERSON_EVENT_TOPIC`, default `mxi-person-events`);
    `build_sink` (feature-gated both ways so the call site is uniform)
    and `run_drain_loop` extracted so `spawn` selects between sinks.
  - [x] `spawn()` selects `FluvioSink` over `LoggingSink` when
    `PERSON_FLUVIO_ENDPOINT` is configured. An endpoint set **without**
    the `fluvio` feature refuses to start the relay (logged at `error`)
    rather than silently falling back to `LoggingSink` — that fallback
    would mark outbox rows `published_at` without ever reaching a real
    broker, the same silent-data-loss shape the bulk artifact-store's
    "no fallback on an explicit backend choice" rule exists to prevent
    (`agents/share/bulk-import-export.md` §12). The initial connection
    retries indefinitely for the same reason.
  - [x] `compose.fluvio.yaml` + `Dockerfile.fluvio-cli` provision a
    local SC+SPU broker (Fluvio's own documented Docker Compose layout,
    translated to this repo's Podman conventions; container names
    prefixed `mxi-person-fluvio-`, host ports offset +100 from
    case-service's so both crates' composes can run side by side).
    Neither is run by any automated stage in this repo.
  - [x] `tests/fluvio_relay.rs`: a `#![cfg(feature = "fluvio")]`-gated,
    `#[ignore]`d live-broker round-trip, run command documented inline —
    verified by compiling under `--features fluvio` (confirming correct
    API usage), not by an actual execution, matching the precedent
    already set by this crate's own
    `s3_round_trip_against_a_live_endpoint` (BLK-4) and by
    case-service's `fluvio_relay.rs` (BUS-1). Builds the outbox row
    directly via `db::outbox::OutboxInsert::for_event` +
    `tests/common::db()` rather than through a `create_and_emit`-style
    helper, since this crate's write path enqueues the outbox row
    inside `PersonRepository::create`/`update`/`delete` and has no
    single-call equivalent — a deliberate deviation from the
    case-service reference test's shape, documented inline in the test
    file's module docs.
  - [x] SOUP register (`compliance/soup.tsv`) updated.
  - **Acceptance:** `cargo build --lib` clean under default features and
    `--features fluvio`; `cargo clippy --all-targets -- -D warnings`
    clean both ways; `cargo fmt --check` clean; `cargo test --lib` green
    under both (311 passed, 21 ignored — same count both ways, the
    feature only adds compiled-out-by-default code plus one `#[ignore]`d
    integration test); `cargo deny check` shows only the same
    pre-existing `RUSTSEC-2023-0071` (rsa, via `jsonwebtoken` →
    `loco-rs`) advisory before and after, not a new one from `fluvio`'s
    tree; the full DB-gated suite reruns clean against real Postgres,
    zero regressions.


- [x] **PERSON-CONTACT-CASE — Fix `merge`/`use_type`/`telecom` writes
  rejected by the database.** *(done 2026-08-04; found writing TUT-2 in
  the repo `tasks.md`, whose premise depends on merge working)* Every
  merge of two *different* persons failed `500 DATABASE_ERROR` on the
  `patient_names_use_type_check` constraint: `src/db/repositories.rs`
  wrote `NameUse`/`IdentifierUse`/`ContactPointSystem`/
  `ContactPointUse`/`LinkType` via `format!("{:?}")` (`"Old"`,
  `"Phone"`, `"Replaces"`) into columns whose CHECK constraints accept
  only lowercase tags — no test caught it because no prior test posted
  a name/identifier with `use_type` set, and the only merge test was
  the self-merge rejection guard (SEC-B5), which exits before the
  insert.
  - [x] Write side switched to the pre-existing `enum_to_tag` helper
    (already correct for `person_addresses`/emergency-contact tables);
    read side switched to `tag_to_enum` instead of hand-rolled
    `PascalCase` match arms. `identifier_type`'s `Other` variant (Debug
    `"Other"`, CHECK `'OTHER'`) fixed the same way.
  - [x] `NameUse` and `LinkType` gained `PartialEq, Eq` for the
    regression test's assertions.
  - [x] New DB-gated
    `test_merge_two_persons_round_trips_alias_name_and_replaces_link`
    (`tests/api_integration_test.rs`) merges two real persons and
    re-fetches the survivor, pinning both the write (insert succeeds)
    and read (stored lowercase tags deserialize to the right enum
    variants) sides together.
  - **Residual, narrower gap — closed 2026-08-29 (PRO-P2).**
    `LinkType::ReplacedBy`'s `#[serde(rename_all = "lowercase")]`
    produced `"replacedby"`, not the CHECK's `'replaced_by'`.
    `ReplacedBy` now carries its own `#[serde(rename = "replaced_by")]`
    override (the other three variants — `Replaces`, `Refer`,
    `Seealso` — are already single lowercase words the blanket
    `rename_all` gets right). Pinned by a DB-free unit test
    (`models::person::tests::test_link_type_wire_tags_match_db_check_constraint`,
    asserting every variant's exact wire tag) and a new DB-gated
    integration test (`test_replaced_by_link_round_trips`,
    `tests/api_integration_test.rs`) that writes a `ReplacedBy` link via
    `PUT /api/persons/{id}` and re-fetches it — both green against a
    real Postgres 18 (`scripts/ci-check.sh test-db`).
  - **Acceptance:** the new DB-gated test is green against Postgres 18
    (`scripts/ci-check.sh test-db`); `cargo test --lib` unaffected.

- [x] **EX-4 — `seed_examples` CLI task.** *(done 2026-08-04)*
  `cargo run -- task seed_examples` loads the repository's shared demo
  fixture (`examples/data/persons.jsonl`, 50 rows including five
  deliberate duplicate pairs) into the `persons` table, for the
  tutorials (repo `tasks.md` EX-4).
  - [x] Inserts via the **model-layer create**
    (`db::repositories::SeaOrmPersonRepository::create`) rather than
    `POST /api/persons`, deliberately bypassing real-time duplicate
    detection — the normal create endpoint returns `409` on the second
    half of every duplicate pair (confirmed live by EX-1), which would
    silently drop half the fixture.
  - [x] No audit row or event is written by the seed itself; the
    tutorials that exercise duplicate detection, audit, and events do
    so against the seeded records afterward.
  - [x] Refuses to insert into a non-empty `persons` table (prints a
    message, exits cleanly), so a second run is a no-op.
  - [x] New `src/tasks/seed_examples.rs` (`parse_fixture`, `seed`,
    `SeedExamples`); DB-free unit tests parse the real fixture.
  - **Acceptance:** DB-gated `tests/seed_examples_db.rs` proves a first
    run seeds all 50 rows (including both halves of the
    "Okonkwo/Okonkow" duplicate pair) and a second run changes nothing;
    green against Postgres 18.

- [x] **T-32 (link-graph-service-with-axum LNK-4) — Cross-service
  `same_identity` review-queue bridge + promotion/rejection.** *(done
  2026-08-04)* The link-graph aggregator's periodic suggestion job
  (T-31, that crate's `spec/13-tasks.md`) already POSTs `matcher_suggested`
  `same_identity` edges to `create_link`, but that handler never touched
  `review_queue` — this task closes that gap on the person side, per
  [cross-service-linking.md](../../../agents/share/cross-service-linking.md)
  §5.2 and link-graph's `spec/16-open-questions.md` OQ-9(b).
  - [x] `LinkRequest` gained an optional `score_breakdown` field (only
    meaningful for `kind = "same_identity"` +
    `provenance = "matcher_suggested"`); the link-graph job now sends
    its T-29 `IdentityMatchScore` mapped to JSON there.
  - [x] `create_link` (`src/api/rest/links.rs`), after a successful
    `same_identity`/`matcher_suggested` edge write, best-effort writes a
    `review_queue` row via a new `db::review_queue::upsert_cross_service`
    — deliberately **not** `upsert`, whose pair-order normalization
    (correct for within-entity dedup, where the two ids are
    interchangeable) would silently swap the person/worker columns for
    roughly half of all pairs. `record_id_a` is always the person pid,
    `record_id_b` always the worker pid, stored exactly as given.
    `detection_method = "cross_service_same_identity"`,
    `match_quality` from a newly-extracted
    `models::review_queue::match_quality_for_score` (also now reused by
    the batch-dedup scan and `check_duplicates`, removing three copies
    of the same inlined `if`/`else`).
  - [x] **Design decision — where the write happens:** in person's own
    `create_link` handler, not a second call from link-graph's
    suggestion job. Keeps the write local to the service that owns
    `review_queue` (no other service writes into it today), keeps the
    aggregator's job exactly as simple as T-31 left it (one POST, no
    follow-up call whose failure would leave an edge with no queued
    review), and matches "the originating service owns the write"
    (design §4) extended to this service's own derived state.
  - [x] `review_decision`'s `confirmed` branch now also calls a new
    `links::promote_cross_service_link` (reasserts the edge via the
    same `upsert_and_emit` `create_link` itself uses —
    `provenance="operator", confidence=1.0` — idempotent on
    `entity_links`'s own `(from_pid, kind, to_ref, valid_from)` key, so
    it is the SAME edge id, not a second edge) and the `rejected`
    branch calls a new `links::reject_cross_service_link`
    (soft-delete + `unlinked`, via a new
    `entity_links::find_active_by_key` natural-key lookup, since a
    review row carries no `edge_id`). Both are gated on
    **both** `row.provenance == "matcher_suggested"` **and**
    `row.detection_method == "cross_service_same_identity"`, so an
    ordinary within-entity decision is completely unaffected — pinned
    by a DB-gated regression test, not merely asserted.
  - [x] New `tests/cross_service_link_review.rs` (DB-gated, 4 tests,
    real HTTP router via `tower::ServiceExt::oneshot`, exactly like
    `tests/api_integration_test.rs`): a suggestion POST produces the
    right review-queue row (fields + score breakdown); confirming
    promotes the same edge (not a duplicate); rejecting withdraws it;
    an ordinary `provenance="operator"`/`detection_method="batch_deduplication"`
    decision writes no `entity_links` edge at all (the regression pin).
  - **Acceptance:** `cargo fmt --check` / `cargo clippy --all-targets --
    -D warnings` clean; `cargo test --lib` 315 passed (was 314; +1 for
    `match_quality_for_score`'s boundary test); DB-gated suite green
    against Postgres 18 via `scripts/ci-check.sh test-db` (21 `--lib`
    DB tests + 25 `api_integration_test` + the 4 new
    `cross_service_link_review` tests, all passing; the pre-existing
    suites unaffected).
  - **Follow-up landed (T-33, link-graph, 2026-08-04):** "the
    suggestion job audits every POST it makes" turned out to already be
    true of `create_link`'s existing unconditional `person_link` audit
    write (no `provenance` special-case) — investigated rather than
    assumed, and pinned by a new
    `tests/cross_service_link_review.rs::matcher_suggested_link_creation_is_audited`
    DB-gated regression test rather than left as an unverified claim.
    No `src/` change was needed. `LINK_GRAPH_SUGGEST_MAX_CANDIDATES` /
    `_MAX_EDGES_PER_RUN` scale controls, the durable `suggestion_runs`
    audit table, and the never-auto-promoted-regardless-of-score
    governance test all live entirely on the link-graph side — see that
    crate's own `spec/13-tasks.md` T-33 entry.

- [x] **PRO-P2 (S) — Expose the hardcoded `0.85` matcher threshold.**
  *(done 2026-08-29)* `ProbabilisticMatcher::threshold()`
  (`src/matching/mod.rs`) returned a hardcoded `0.85` with a `// TODO:
  expose config properly` comment, instead of the threshold the
  matcher was actually built with (`MatchingConfig::threshold_score`,
  already a real, configurable field the underlying
  `ProbabilisticScorer::is_match`/`classify_match` honour — see
  `src/matching/scoring.rs`). A matcher constructed from a non-default
  config silently reported the wrong threshold.
  - [x] Added `ProbabilisticScorer::threshold_score()` — a getter over
    the scorer's own `MatchingConfig.threshold_score`.
  - [x] `ProbabilisticMatcher::threshold()` now delegates to
    `self.scorer.threshold_score()` instead of the literal `0.85`.
    Behaviour is unchanged for the default config (`threshold_score:
    0.85`); only a non-default config changes what this method reports.
  - **Acceptance:** `cargo fmt --check` / `cargo clippy --all-targets
    -- -D warnings` clean; `cargo test --lib` green (existing
    `matching::scoring` tests already cover `threshold_score` behaviour
    via `is_match`/`classify_match`, unaffected by this change since it
    only removes a duplicate hardcoded literal).

- [x] **T-33 (S) — Remove the dead `FluvioProducer`/`FluvioConsumer` stubs superseded by the outbox relay.** *(resolved 2026-09-05.)*
  `src/streaming/producer.rs`'s `FluvioProducer` and
  `src/streaming/consumer.rs`'s `FluvioConsumer` are `EventProducer`/
  `EventConsumer` trait impls whose every method is `todo!("Implement
  Fluvio …")` — they panic if ever invoked (verified:
  `grep -rn "todo!\|FIXME" src/` shows both files, and
  `grep -rn "FluvioProducer\|FluvioConsumer" src/ tests/` finds zero
  construction sites anywhere in the crate — dead code). The real
  production Fluvio path already exists and is live: `src/relay.rs`'s
  `FluvioSink : EventSink` (BUS-3, feature-gated `fluvio`, `spawn()`
  selects it over `LoggingSink`). Leaving the old stubs in place invites
  a future contributor to "finish" the wrong seam. Delete
  `FluvioProducer`/`FluvioConsumer` (and `EventConsumer` if nothing else
  implements it) or, if the trait seam is still wanted for a future
  non-outbox transport, replace the `todo!()` bodies with a clear
  `Error::Unsupported`/doc comment pointing at `relay::FluvioSink` as
  the actual production path.
  - **Acceptance:** `cargo build --lib` / `cargo clippy --all-targets --
    -D warnings` clean; `grep -rn "todo!" src/` returns nothing under
    `src/streaming/`; a doc comment or the file's removal makes clear
    `relay::FluvioSink` is the real broker sink.
  - **Resolved.** Deleted `src/streaming/consumer.rs` (its only content
    was the dead `FluvioConsumer`) and the `EventConsumer` trait it
    implemented (nothing else did); removed `FluvioProducer` from
    `src/streaming/producer.rs`, leaving `InMemoryEventPublisher` as the
    module's only `EventProducer`. Both files' module doc comments now
    point at `crate::relay::FluvioSink` as the real production transport
    rather than naming the removed stubs. `cargo build --lib` / `cargo
    clippy --all-targets -- -D warnings` clean; `grep -rn "todo!"
    src/streaming/` returns nothing; `cargo test --lib` unaffected (355
    passed, same count).

- [ ] **T-34 (M) — FHIR reads honour ABAC masking obligations (currently unmasked).**
  `src/api/rest/handlers.rs` calls `authorize_record` on every
  single-record read/write path (verified: `grep -n authorize_record
  src/api/rest/handlers.rs` hits lines 329/424/490/1962), and the gRPC
  `GetPerson` does the same (per `CHANGELOG.md`'s T-6 entry). `src/api/
  fhir/handlers.rs` has **zero** hits for `authorize_record` or
  `mask_person` (verified: `grep -n "authorize_record\|mask_person"
  src/api/fhir/handlers.rs` returns nothing) — `GET /fhir/Patient/{id}`
  and `GET /fhir/Person/{id}` always return the full, unmasked resource
  regardless of the caller's ABAC decision, a documented but untracked
  gap from T-11 ("PHI masked-read is not yet driven by ABAC masking
  obligations… deferred"). This is the exact class `security.md`
  invariant #5 (masking on every read path) calls out. Wire
  `auth::authorize_record`/`Decision::requires("mask")` into the FHIR
  `Patient`/`Person` GET handlers, honouring `mask` by returning the
  masked-projection resource, mirroring `handlers::get_person`'s pattern.
  - **Acceptance:** a DB-gated integration test proves a `mask`-obligated
    caller gets a redacted FHIR resource on `GET /fhir/Patient/{id}` and
    `GET /fhir/Person/{id}` (parity with the REST masked-view test); a
    denied caller gets `FhirOperationOutcome` `403`, not `200` full data.

- [ ] **T-35 (M) — `UpdatePerson` gRPC RPC (currently REST-only for updates).**
  `proto/person.proto` defines only `CreatePerson` / `GetPerson` /
  `ListPersons` / `DeletePerson` (verified: `grep -n "rpc " proto/
  person.proto` shows exactly those four); there is no `UpdatePerson`
  RPC, so a gRPC-only client cannot modify an existing record —
  documented in `src/api/grpc/service.rs`'s own module docs and this
  file's T-6 entry as deliberate-but-deferred, never tracked as its own
  actionable item. Add `UpdatePerson(UpdatePersonRequest) returns
  (Person)` delegating to the same `validation::validate_person` +
  `PersonRepository::update` + `auth::authorize_record(Action::Write,
  …)` path `handlers::update_person` already uses, matching the
  no-duplicated-business-logic rule the other four RPCs already follow.
  - **Acceptance:** `tests/grpc_integration_test.rs` gains an
    Update→Get round trip proving a field change persists and is visible
    over both gRPC and REST; a blank-family-name update ⇒
    `INVALID_ARGUMENT`, matching `CreatePerson`'s existing validation proof.

- [x] **T-36 (S) — HIPAA §164.528 disclosure-accounting audit row on the gRPC `GetPerson` read path.** *(resolved 2026-09-05.)*
  REST's `get_person` writes a disclosure-accounting audit row on every
  read (per `agents/restful.md`'s `/api/persons/{id}/audit/disclosures`
  endpoint and `compliance-for-healthcare.md` §2.1's §164.528
  obligation); the gRPC `GetPerson` explicitly does **not** — confirmed
  by `src/api/grpc/service.rs`'s own doc comment ("**not** yet write the
  HIPAA §164.528 disclosure-accounting row") and by `grep -n
  "disclosure\|AccessContext" src/api/grpc/service.rs` finding only the
  comment, no implementation. This is a real compliance gap, not
  cosmetic: a PHI read served over gRPC is invisible to
  `GET /api/persons/{id}/audit/disclosures`. Build the gRPC-side
  `AccessContext` equivalent (client IP/user-agent arrive via gRPC
  connection metadata rather than an Axum extractor — the crate's own
  docs flag this as the reason it was deferred) and call the same
  disclosure-logging path REST's `get_person` uses.
  - **Acceptance:** a DB-gated test drives `GetPerson` over gRPC and then
    asserts the person's disclosure-accounting audit trail
    (`/api/persons/{id}/audit/disclosures` or its repository-layer
    equivalent) recorded the read, matching the existing REST-path
    regression test's shape.
  - **Resolved.** Added `grpc_access_context` (`src/api/grpc/service.rs`)
    — the gRPC-metadata counterpart of the Axum
    `disclosure::AccessContext` `FromRequestParts` extractor, reading
    the same three headers (`x-purpose-of-use`, `x-disclosure-recipient`,
    `x-destination-region`) off `tonic::metadata::MetadataMap` instead.
    `GetPerson` now calls `disclosure::record_access` exactly as
    `crate::api::rest::handlers::get_person` does: only after
    `authorize_record` allows the read (so a denied request logs
    nothing), with the same entity type, action, and actor (the
    verified caller's `sub`), returning `Status::unavailable` if the
    write fails and `PERSON_AUDIT_FAIL_CLOSED` is on — the gRPC
    counterpart of REST's `503`. New DB-gated test
    `get_person_over_grpc_writes_a_disclosure_accounting_row`
    (`tests/grpc_integration_test.rs`) drives a real `GetPerson` call
    carrying both headers as gRPC metadata, then queries
    `AuditLogRepository::disclosures_for_entity` directly (the
    repository-layer equivalent named in this task's acceptance
    criterion) — asserting the row's `context` carries the declared
    recipient/purpose when `PERSON_AUDIT_READS` is on, and that no row
    was written when it is off, mirroring
    `tests/api_integration_test.rs`'s
    `test_disclosure_accounting_states_whether_it_is_complete` shape
    exactly (that gate is a process-wide `OnceLock`, so a test cannot
    flip it after the first read — both branches were verified by
    running the suite once with `PERSON_AUDIT_READS` unset and once
    with it set to `1`). Verified against a real Postgres 18 via
    `scripts/ci-check.sh test-db person/person-service-with-axum`: the
    full DB-gated suite passes (24 + 26 + 5 + 1 + 4 + 1 tests across
    the crate's suites, 0 failed); `cargo test --lib` unaffected (355
    passed, same count); `cargo build`/`clippy --all-targets -- -D
    warnings` clean.

- [x] **T-37 (S) — SEC-G3 per-record read-visibility filtering/masking on the gRPC `ListPersons` RPC.** *(resolved 2026-09-05.)*
  REST's `search_persons` runs `auth::read_visibility` per hit so a
  denied record is omitted and a `mask`-obligated one is redacted
  (SEC-G3, closed for REST/search). The gRPC `ListPersons` applies only
  the blanket `Read` check with no per-record filtering — confirmed by
  `grep -n "search_result_disposition\|read_visibility"
  src/api/grpc/service.rs` returning nothing, and documented in this
  file's T-6 entry ("`ListPersons` applies only the blanket `Read`
  check, not REST's SEC-G3 per-record read-visibility
  filtering/masking"). Under an ABAC policy denying some records but
  not others, `ListPersons` over-discloses relative to the equivalent
  REST `GET /api/persons/search` — the exact violation
  `security.md` invariant #5 exists to prevent, just not yet closed on
  this surface. Reuse the same pure `search_result_disposition` REST's
  search path already calls, per hit, in `list_persons`.
  - **Acceptance:** a DB-gated test sets a policy that denies/masks
    specific records and asserts `ListPersons` over gRPC omits/redacts
    exactly as `GET /api/persons/search` does for the same caller and
    dataset (a parity test against the existing SEC-G3 REST test).
  - **Resolved.** `crate::api::rest::handlers::search_result_disposition`
    and its `ResultDisposition` enum are now `pub(crate)` (same pattern
    as `check_duplicates_internal`'s earlier bump), and the gRPC
    `ListPersons` RPC (`src/api/grpc/service.rs`) calls
    `auth::read_visibility` + `search_result_disposition` per row
    exactly as REST's `list_persons`/`search_persons` do — a denied
    record is omitted, a `mask`-obligated one is redacted via
    `crate::privacy::mask_person`. (This RPC's proto has no
    client-requested `mask_sensitive` field, so only the ABAC
    obligation can trigger masking here, unlike REST's `ListQuery`.)
    New DB-gated test `list_persons_over_grpc_applies_sec_g3_disposition`
    (`tests/grpc_sec_g3.rs`, its own test binary — like
    `tests/enforcement.rs`, since `PERSON_REQUIRE_AUTH`/`PERSON_PASETO_KEYS`/
    `PERSON_ABAC_POLICY` are process-wide `OnceLock`s a shared binary
    could not safely flip) mints real PASETO tokens and a policy that
    denies reading a record under a specific (FK-valid, freshly
    inserted) organization and masks a deceased one, then asserts over
    a real `ListPersons` call: the denied record never appears, the
    masked one appears with `tax_id` redacted to its last 4 characters,
    and an unaffected record appears in full — the same three
    dispositions `search_result_disposition`'s own unit test pins.
    (The denial keys on `managing_org`, not `active`, because
    `active = false` would also drop the row from
    `PersonRepository::list_active`'s own `WHERE active = true` filter
    for a reason unrelated to the policy — indistinguishable from a
    false positive.) Along the way, found and documented (not
    silently worked around) an unrelated pre-existing gap: gRPC's
    `person_from_proto` never wires the proto `active` field into the
    created record at all — every gRPC create lands `active = true`
    regardless of what the client sent, unlike REST's `create_person`,
    which deserializes the full `Person` JSON. Out of this task's
    scope to fix; the test's fixtures set state via ground-truth SQL
    instead of relying on it. Verified against a real Postgres 18 via
    `scripts/ci-check.sh test-db person/person-service-with-axum`: the
    full DB-gated suite passes, 0 failed; `cargo test --lib` unaffected
    (355 passed, same count); `cargo build`/`clippy --all-targets --
    -D warnings` clean.

- [x] **KC-1: optional Keycloak bearer acceptance; PASETO as a feature
      (2026-09-29).** `paseto` (default) and `keycloak` (off) cargo
      features; `PERSON_KEYCLOAK_*` configuration; `request_claims` /
      `claims_from_token` / `enforce_request` shared by REST and gRPC;
      `tests/keycloak_guard.rs`. Verifier side: `authentication-verifier`
      KC-1; reference: organization-service.

- [x] **SQ-1: move from SeaORM to sqlx (2026-11-08).** Every statement
      is a `query!` / `query_as!` / `query_scalar!` literal in `src/db/`
      (101, `.sqlx/` committed), including the SQL that used to sit in
      handlers, compliance, bulk, the relay and the tasks; no
      `QueryBuilder`, no allowlist entry. The 22 migrations move
      unchanged into sqlx's flat layout and the `migration/` crate is
      removed; `pg_dump --schema-only` old vs new is identical apart from
      the bookkeeping table. Spec §10 has the rules.
      - **INT-V1 fixed here.** Digests covered the caller's value, not
        the stored record (an address's `use` is not stored; a time of
        death is truncated to microseconds), so a fresh record failed
        `/api/records/verify`. Create, update and merge now stamp over
        the record read back in the write's transaction. The DB test
        `a_written_record_verifies` failed on the SeaORM code and passes.
      - **Erasure (case's CS-G1, CS-E1): not affected.** It already ran
        in one transaction and dropped the record from the Tantivy index
        after the commit.
      - Kept as they were, and worth a task each: a soft delete rewrites
        only `content_hash`, leaving `content_hash_sha3` and
        `content_mac` stale (invisible today, since verification skips
        soft-deleted rows); erasure nulls the two digests but not
        `content_mac`; erasure's redaction sweep runs before the chain
        lock is taken (case took it first, in its CS-G1 fix); the SEC-B3
        import guard holds a pooled transaction while the repository
        takes others, so it needs a pool of at least two.
      - Unit tests 415, DB suite 76 (was 75). Unique normal dependencies
        393 → 354.

- [x] **PE-D1: a soft delete restamps every digest (2026-11-08).**
      `deleted_at` is in the pre-image, but a soft delete rewrote only
      `content_hash`. `apply_soft_delete_row` now ends in
      `stamp_digests`, over the stored row, on the write's transaction
      (delete and merge's duplicate half; the memory-transport delete is
      one transaction now too). DB test
      `tests/digests_and_erasure_db.rs::a_soft_delete_restamps_every_digest`
      reads the deleted row through `db::repositories::stored_record`
      and recomputes all three with a MAC key set.
- [x] **PE-E1: erasure nulls the MAC (2026-11-08).** `scrub_person`
      sets `content_mac` to NULL with the two hashes, for the hashes'
      own reason: the child rows are gone, so there is no record to
      certify, and NULL reads as "not hashed", not as tampered. DB test
      `erasure_nulls_the_mac_with_the_hashes`.
- [x] **PE-E2: erasure takes the chain lock before redacting
      (2026-11-08).** New `db::audit::lock_chain`, called on the
      erasure's transaction after the entity rows and before
      `redact_for_entity`, as case's CS-G1. DB test
      `erasure_redacts_an_audit_row_appended_while_it_waits`: a second
      session holds the lock, waits for `pg_locks` to show the erasure
      blocked on it, appends a chained row about the subject, releases;
      the row is redacted and the chain verifies.
- [x] **PE-B1: a bulk import runs on one connection (2026-11-08).**
      `PersonRepository` gains `get_by_id_on`, `create_on`,
      `update_on` (writes on the caller's transaction) and
      `after_commit` (in-memory event, audit row); `create` / `update`
      are those on a transaction of their own. `import_upsert_locked`
      takes the SEC-B3 lock, looks up and writes on one transaction.
      DB test `bulk::pipeline::db_tests::import_on_a_one_connection_pool_completes`
      timed out acquiring a second connection before.
      - Each new test failed with its fix reverted and passes with it.
        Unit tests 415, DB suite 80 (was 76).
- [x] **PE-E3: an erased record reassembles (2026-11-08).**
      `db::erasure::insert_tombstone_name` inserts the tombstone with
      `is_primary = TRUE`, so `assemble` finds a primary name on an
      erased row; migration
      `2026110800000001_erased_tombstone_name_primary` flags the
      tombstones earlier erasures wrote. Hashes and MAC stay NULL
      (PE-E1). DB tests `an_erased_record_reassembles_as_its_tombstone`
      (failed with "Person has no primary name" before) and
      `the_backfill_flags_an_old_non_primary_tombstone`.
- [x] **PE-G1: the gRPC list tests are deterministic (2026-11-08).**
      `tests/grpc_sec_g3.rs` lists the page starting at each fixture's
      SQL-derived position in `list_active`'s id order (asserted to be
      the fixture), instead of one 500-row request the 100-row cap
      truncated; it seeds 120 active persons ahead of the fixtures,
      which reproduced the failure before the fix. The round-trip test
      in `tests/grpc_integration_test.rs` gets the same fix.
      `MAX_LIST_LIMIT` is unchanged.
      - Unit tests 415, DB suite 82 (was 80).

- [x] **T-38 — The batch scan ignored a threshold below the
  matcher's.** *(Found and done 2026-11-09, by the same audit as event's
  T-22.)* `POST /api/persons/deduplicate` filtered through
  `find_matches`, which drops anything under the configured threshold
  first, so the request's `threshold` (documented default `0.7`) could
  only raise the cutoff. It now scores each pair and filters on the
  request's threshold. `tests/batch_threshold.rs` fails on the old
  handler.
- [x] **T-39 — A merge of a duplicate holding an identifier failed.**
  *(Found and done 2026-11-09, by worker's T-5 tests.)*
  `person_identifiers` is unique on `(system, value)` across the table,
  and the merge wrote the survivor's copy of the duplicate's identifiers
  while the duplicate's own rows were still there, so every such merge
  answered `500`. The merge now deletes the duplicate's identifier rows
  on its transaction first; the audit trail's DELETE row keeps them.
- [x] **T-40 — A unique-key violation answered `500`.** *(2026-11-09)*
  A create or update carrying an identifier another person holds failed
  on `person_identifiers`' key with a `500`. A unique violation is now
  `Conflict`, a `409` `conflict` naming the constraint, as the family's
  errors require. `tests/merge_identifiers.rs` covers both; each fails
  on the old code.
- [x] **T-41 — Carry match evidence; auto-merge only on `proven`.**
  *(2026-11-09; [match-evidence.md](../../../agents/share/match-evidence.md)
  §10 step 4.)* The batch scan flagged `automerged` on score alone, so
  two people sharing a name and birth date (score `1.0`) were marked for
  a merge. Every match surface now carries the matcher's `evidence`
  (`matching::evidence`, through the adapter), the scan flags
  `automerged` only for `proven` evidence
  (`auto_merge_permitted`), `review_queue` gains a nullable `evidence`
  column (`2026110900000001_review_queue_evidence`) written on insert
  and re-scan, and a re-scan returns an unsupported `automerged` flag to
  `pending`. Value frequencies (§7) come from the scan's own records, or
  for the interactive paths from a background-rebuilt cached table
  (`FrequencyCache`, `db::frequency`; floor `MIN_FREQUENCY_POPULATION`
  = 1 000, cap 200 000). The service's own score is unchanged. Tests:
  `matching::evidence` unit tests (consistent / proven / contradicted,
  no values in the JSON, the population floor, a common value weighing
  less), `tests/match_evidence.rs` (the three scan cases, the `409` and
  `check-duplicates` bodies, the DB scan), `tests/review_queue_db.rs`
  (evidence round trip, the `automerged` → `pending` re-scan).
- [x] **T-42 (S, security) — SEC-G3 on the duplicate paths.** *(Done
  2026-11-10.)* `POST /api/persons/match`, `POST
  /api/persons/check-duplicates` and the create-time `409` (and gRPC
  `CreatePerson`, which shares `check_duplicates_internal`) returned
  candidate records with no per-record read check, so a caller could
  learn of, and read, a record search would conceal. Candidates now pass
  through `readable_candidates`, the same `search_result_disposition`
  search uses: a denied one is dropped before it is scored, so it neither
  appears, counts in `total`, nor makes a create a `409`; a
  `mask`-obligated one comes back through `mask_person` with only the
  evidence aggregate (`MatchEvidence::aggregate_only`, case's
  `redact_evidence` precedent). No change with `PERSON_REQUIRE_AUTH` off.
  Tests: `readable_candidates_drops_denied_and_marks_masked`, and
  `tests/dedup_sec_g3.rs` (DB), which fails with the filter disabled.
- [x] **T-43 (S, security) — Record-level reads on the FHIR surface.**
  *(Done 2026-11-10; organization's ORG-T6 is the reference.)*
  `GET /fhir/Patient/{id}`, `GET /fhir/Person/{id}` and both FHIR searches
  returned records with no record-level decision, though REST
  `GET /api/persons/{id}` takes one (`agents/share/fhir.md` §8). With
  `PERSON_REQUIRE_AUTH` on, a FHIR read now takes REST's decision: a
  denial answers REST's status (`403`, or `401` with no credential) as an
  `OperationOutcome` (`forbidden` / `login`), and a `mask` obligation
  renders the masked person. FHIR search runs each hit through
  `read_visibility` and `search_result_disposition`, as REST search does:
  a denied record is left out and `total` counts only what is shown. A
  hit shown masked is also left out when the query touches a value
  masking hides (`query_touches_masked_value`: an identifier value
  `mask_person` changed, compared on letters and digits, four characters
  or more), so a search on an SSN cannot confirm it. No change with the
  flag off. FHIR reads are audited as REST reads are since T-44. Tests: `query_touching_a_masked_identifier_is_caught`,
  and `tests/fhir_sec_g3.rs` (DB, its own binary), which fails at the
  matching assertion with the read check, the search visibility check or
  the masked-value check disabled.
- [x] **T-44 (S, compliance) — Audit FHIR reads as REST reads are.**
  *(Done 2026-11-10; found while doing T-43.)* REST `GET
  /api/persons/{id}` and REST search write a read-audit row through
  `compliance::disclosure::record_access`; `GET /fhir/Patient/{id}`, the
  `/fhir/Person` alias and FHIR search wrote none, so a read through FHIR
  left no trace (HIPAA §164.312(b): reads are activity). They now take an
  `AccessContext` and call the same helper under the same condition: a
  no-op unless `PERSON_AUDIT_READS` is on (independent of
  `PERSON_REQUIRE_AUTH`); a read is recorded as `read` against the
  person, after the record-level decision allows it (a denied read
  disclosed nothing, as REST); a search as one `search` row against the
  nil id, before the index is asked; and a refused write under
  `PERSON_AUDIT_FAIL_CLOSED` refuses the read with a `503`
  `OperationOutcome` (`transient`), as REST refuses with a `503`.
  `tests/fhir_read_audit.rs` (DB, its own binary) shows a FHIR read and
  an alias read each write the row the REST read writes, and a FHIR
  search one `search` row; it fails at the read assertion with the read
  call disabled and at the search assertion with the search call
  disabled.

- [x] **AUD-C14: an erased record verifies (2026-12-05).** Reverses the
      digest half of PE-E1: digests are stamped over the tombstone rather
      than left null, and `erased_at` replaces the null-digest test for a
      tombstone. `tests/digests_and_erasure_db.rs`.

- [x] **Record-level decision on every route about a record (2026-12-24).**
      Export, the masked view, the per-person audit trail, merge and
      erasure skipped `authorize_record`, and the recent and per-user
      audit lists were open to any reader. See §6.6 and §6.7.
      `tests/record_decision_http.rs` (DB, its own binary) names each
      route that skips it, and fails on all of them without the fix.

- [x] **Merge under the lock, erasure of copies, masked merge response
      (2026-12-24; repo `tasks.md` UPD-3, UPD-4, UPD-6).** See §6.4, §6.6
      and §6.7. DB tests: `tests/merge_races.rs`, `tests/erasure_copies.rs`
      and `tests/record_decision_http.rs`; each fails with its fix undone.
      An update or a link write takes the same row lock, and the audit row
      of every record and link write commits with it.
      An erasure announces the edges it withdraws and the person it deletes:
      `tests/erasure_events.rs` (outbox, its own binary) and
      `tests/erasure_copies.rs` (memory).
      Open: an in-memory event is published after its write commits, so one
      racing an erasure can enter the buffer after it was cleared. Publishing
      earlier would announce writes that roll back.

- [x] **Bulk jobs belong to their submitter (2026-12-24).** The job list
      showed every caller's jobs to any reader, and an equal
      `Idempotency-Key` returned another caller's job. See §9.2 and §10.5.
      `a_bulk_job_is_its_submitters_own` in `tests/bulk_record_decision.rs`
      fails without each part.
- [x] **Bulk jobs take the record-level decision (2026-12-24; repo
      `tasks.md` UPD-2).** See §9.2. `tests/bulk_record_decision.rs` (DB, its
      own binary) fails with the import, dry-run, export or masking decision
      removed.

- [x] **A masked caller cannot replace the record (2026-12-24; repo
      `tasks.md` UPD-2).** See §6.6. `tests/masked_replacement.rs` (DB, its own
      binary) and `tests/bulk_record_decision.rs` cover `PUT` on REST and FHIR and
      the import row, and fails without the check or with it
      taken before the lock.
