## 10. Persistence

PostgreSQL 18+ via **sqlx**, with no ORM (since 2026-11-08). The rules, from the family's `spec/tech-stack/index.md` §5.2:

- **All SQL is in `src/db/`.** `repositories.rs` (the worker repository,
  the record-integrity reads and the `integrity_resign` MAC writes),
  `audit.rs` (the hash-chained audit log, the checkpoint reads, the
  address-retention scrub, the MAC re-sign), `assessments.rs` (including
  the assessment half of `/api/records/verify`), `outbox.rs` (including
  the relay's poll, ack and retention purge), `entity_links.rs`,
  `review_queue.rs`, `erasure.rs` (the statements of a GDPR erasure) and
  `mod.rs` (the pool and the migrator). Nothing outside that directory
  runs a statement, except tests. `models.rs` holds plain row structs,
  one field per column, with no behaviour.
- **Every statement is a `sqlx::query!` / `query_as!` / `query_scalar!`
  literal**, 91 of them, checked at compile time against the schema. The
  check data is committed in `.sqlx/` and the build reads it offline
  (`SQLX_OFFLINE=true`); `scripts/ci-check.sh test-db` runs `cargo sqlx
  prepare --check` against a freshly migrated database. Regenerate after
  any query or migration change with `cargo sqlx prepare --
  --all-targets` against a migrated database.
- **No dynamic SQL.** There is no `QueryBuilder`, `raw_sql` or
  `AssertSqlSafe` in this crate, and no `ci/sql-allowlist.txt` entry.
  Optional filters are static parameters (`$1::text IS NULL OR …`), and
  erasure's child-table sweep has one literal statement per table.
- **Transactions.** A helper that runs several statements takes
  `&mut PgConnection` or an `axa::sqlx::Db`, so it runs inside the
  caller's transaction. A create's or update's child rows, its digest
  stamp, its `event_outbox` row and its audit row commit with the
  `workers` row, as a soft delete's do; a link write's edge, outbox row and
  audit row commit together, under the worker's row lock; a
  merge's row locks, survivor update, duplicate soft delete, outbox rows
  and audit rows commit together; an erasure commits whole. The audit chain's advisory
  lock, head read and insert run on one connection. An update or soft
  delete that matches no row is an error.
- **Record digests are stamped over the record as stored** (INT-V1),
  read back inside the write's transaction, so a fresh or updated record
  verifies. Before, they covered the value the caller sent, which
  storage does not keep exactly (an address's `use_type` is not stored, a
  time of death is truncated to microseconds), so such a record failed
  `/api/records/verify`. An assessment is still hashed over the row it
  writes, in the same statement, and comes back through `RETURNING`.
- **Verification covers soft-deleted records** (AUD-C11).
  `/api/records/verify` and `integrity_resign` read each worker with
  `read_for_verification`, not `get_by_id`, which hides a deleted one.
- **An erased record MUST verify** (AUD-C14). Erasure marks the row
  `erased_at` and stamps all three digests over the finished tombstone,
  which holds no erased content, in the erasure's transaction. An edit to a
  tombstone is a mismatch. Retention and soft-delete export know a tombstone
  by `erased_at`, never by its digests. A tombstone written before
  2026-12-05 is marked by the backfill and counts `unhashed` until it is
  erased again.
- **Timestamps** are `chrono` in the worker rows, as in the domain
  model. The audit trail, the assessments, the outbox, the entity links
  and the review queue hand `time` types to the code above `src/db/`,
  filled from `chrono` twins (`*Raw`) at the edge of `src/db/`, so the
  audit chain's and the assessment digest's pre-images and every
  serialized row are unchanged. Every sqlx error is `Error::Database`
  carrying sqlx's message.
- **Migrations** are plain SQL in sqlx's reversible flat layout,
  `migrations/<version>_<name>.up.sql` / `.down.sql`, embedded by
  `sqlx::migrate!` (`db::MIGRATOR`) and tracked in `_sqlx_migrations`.
  `worker-service db migrate | down [steps] | reset | status` and the
  boot auto-migrate run them through `axa::sqlx`. A database migrated
  before 2026-11-08 tracks its migrations in another table and must be
  recreated.

### 10.1 Tables

`workers`, `worker_names`, `worker_identifiers`, `worker_addresses`,
`worker_contacts`, `worker_links`, `organizations`,
`organization_addresses`, `organization_contacts`,
`organization_identifiers`, `worker_match_scores`, `entity_links`,
`worker_assessments`, `review_queue`, `event_outbox`, `audit_log`.

> **`review_queue.evidence`** (JSONB, nullable; migration
> `2026110900000001_review_queue_evidence`) holds the pair's match
> evidence as the scan computed it (match-evidence.md §5): written on
> insert and refreshed with the score on the re-scan upsert, returned by
> the list and decision endpoints. Rows queued before the migration are
> `NULL` and read as no evidence.

> `worker_links` holds **within-entity** links to other worker records
> (a matcher signal). `entity_links` (§10.3) holds **cross-service**
> outbound edges (never a matcher signal). They are separate tables by
> the §5.1 partition rule.

> **`workers.gender` casing.** The column carries a CHECK constraint
> admitting only `'male' | 'female' | 'other' | 'unknown'`. The
> repository writes the lowercased enum token (see §13 BUG-1); the read
> path lowercases before parsing, so a legacy PascalCase row still
> round-trips. `m20260723_000002_normalize_worker_gender_case` is the
> one-way data migration that repairs such rows on a deployment whose
> table was created without the constraint.

### 10.2 Extensions

Required: `pg_stat_statements`, `uuid-ossp`, `pgcrypto`, `pg_trgm`,
`citext`, `unaccent`.

### 10.3 `entity_links` (cross-service write side)

A worker merge moves the merged record's live edges to the survivor in the
merge transaction ([cross-service linking §5.3](../../../agents/share/cross-service-linking.md)).
Each move or withdrawal is audited in that transaction, and emits `linked` or `unlinked`
under the `outbox` transport.

Worker's outbound cross-service edges (domain model §5.4). Per the shared
[cross-service linking §4.1](../../../agents/share/cross-service-linking.md)
schema. The far endpoint is an opaque `EntityRef` URN in `to_ref` — there
is **no** foreign key across services; `from_pid` is a local FK to
`workers`.

```sql
CREATE TABLE entity_links (
    id           UUID PRIMARY KEY,
    from_pid     UUID NOT NULL,          -- this worker (FK, local)
    kind         TEXT NOT NULL,          -- 'same_identity' | 'employed_by'
    to_ref       TEXT NOT NULL,          -- EntityRef URN: 'person:…' | 'organization:…'
    role         TEXT,                   -- job title (employed_by)
    confidence   DOUBLE PRECISION,       -- 1.0 operator-asserted; <1 suggested
    provenance   TEXT NOT NULL,          -- operator | import | matcher_suggested
    valid_from   DATE,                   -- affiliation start (nullable)
    valid_to     DATE,                   -- affiliation end ("former …")
    created_at   TIMESTAMPTZ NOT NULL,
    deleted_at   TIMESTAMPTZ,            -- soft-delete (withdrawn edge)
    UNIQUE (from_pid, kind, to_ref, valid_from)   -- idempotent upsert key
);
```

### 10.4 Bulk import / export

Worker adopts the uniform bulk import/export contract — async `bg_pg`
jobs, JSONL/CSV/Parquet formats, idempotent upsert-by-key import,
keyless-row → duplicate-detection → review-queue routing, per-row error
report, and masked-by-default audited export — fixed verbatim in
[`bulk import / export`](../../../agents/share/bulk-import-export.md)
(the `bulk_jobs` table §3, the five endpoints §4, the formats §5, the
import semantics §6, the error contract §7, the export privacy/audit
posture §8). This section declares **only what Worker differs on**
(shared doc §10); nothing else is restated.

**Stable key(s) (upsert).** Per shared §6/§10, import upserts in place
when a declared stable key matches an existing record; otherwise the row
runs normal duplicate detection (§6 → review queue, `provenance =
import`). Worker's stable keys, in order:

1. **A scheme-scoped person-level identifier** — the `(identifier_type,
   system, value)` triple of any `Identifier` whose scheme is one the
   worker-matcher short-circuits on deterministically: one of the 42
   national person-identifier schemes (e.g. `SSN`, `NPI`) or `tax_id`
   (the `TAX`-type identifier surfaced by `effective_tax_id`). These are
   the *person-level* schemes only; **organisation-level codes (NHS ODS,
   GLN, employer/department codes) are NOT stable keys** — two workers at
   one practice share them, so upsert-by-key on them would merge
   colleagues (worker-matcher scope §2; matcher partition mirrors §5.1).
2. **The record `pid`** (the worker UUID) when a row carries one — an
   exact re-export → re-import round-trip.

A row with neither a known person-level identifier nor a `pid` is
**keyless**: it takes the duplicate-detection path, never a silent
create-on-collision.

**CSV column set + flattening** (per shared §5; JSONL remains the
lossless reference — prefer it when fidelity matters):

- **Scalar columns** (one each): `id`, `active`, `worker_type`, `name.family`,
  `name.use_type`, `gender`, `birth_date`, `tax_id`, `deceased`,
  `deceased_datetime`, `marital_status`, `multiple_birth`,
  `managing_organization`, `created_at`, `updated_at`.
- **JSON-encoded arrays / arrays-of-objects**: `name.given`, `name.prefix`,
  `name.suffix`, `identifiers`, `additional_names`, `telecom`, `documents`,
  `emergency_contacts`, `addresses`, `photo`, and `links` (`WorkerLink`).

> **NW-14 delivery note (2026-12-02):** Whole-workforce bulk **export**
> (`POST /api/workers/export`, `GET /api/workers/export/{id}`,
> `GET /api/workers/bulk-jobs`, `GET /api/workers/bulk-jobs/{id}`, plus
> `bulk_jobs` table and `bulk_artifact_sweep` task) is implemented for
> JSONL, CSV, and TSV (`src/bulk/`), with streaming temp-file spooling,
> per-record ABAC filtering and obligations, `masking_profile=full` and
> `include_soft_deleted=true` gated to `Action::Destructive`, and
> delivery-gating `EXPORT` audit rows (`WorkerBulkExport`). Bulk **import**
> (`POST /api/workers/import`) and S3/Parquet remain deferred under T-11.

**Export sensitivity.** Worker is **personal data** (demographics, DOB,
national identifiers, credentials, emergency contacts — compliance §12,
[privacy](../../../agents/share/privacy.md)). Beyond the shared default:

- Export is **masked by default**; the `masking_profile` matches the
  single-record read/masking rules. A **full / unmasked** bulk export
  requires **elevated authorisation** (HR-admin / credentialing-officer,
  not read-only; API §9 roles) and may never reveal more than the caller
  could read one record at a time.
- `include_soft_deleted` defaults `false` and is gated.
- **Every export is audited** — actor, filter, format, row count,
  masking profile, timestamp — written even for a zero-row export, since
  a bulk extract of worker personal data is itself a HIPAA / GDPR
  compliance event. The single-subject GDPR export is the `filter = one
  pid` special case of this machinery.

### 10.5 `worker_assessments` (aptitude / personality / psychometric / selection)

One row per administration of one instrument to one worker (domain model
§5.5). The per-scale outcomes ride in a `results` JSONB array rather
than a child table: an assessment is always read and written whole,
never queried field-by-field, so a child table would buy nothing and
cost a join on every read.

```sql
CREATE TABLE worker_assessments (
    id              UUID PRIMARY KEY,
    worker_id       UUID NOT NULL,        -- the assessed worker
    category        VARCHAR NOT NULL,     -- aptitude | personality | psychometric | selection
    instrument      VARCHAR NOT NULL,     -- the named test
    provider        VARCHAR,              -- publisher / administering provider
    status          VARCHAR NOT NULL DEFAULT 'scheduled',
    administered_on DATE,
    expires_on      DATE,                 -- results stop counting as current
    administered_by VARCHAR,
    notes           VARCHAR,              -- sensitive: redacted under `mask`
    results         JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at      TIMESTAMPTZ           -- soft-delete (withdrawn record)
);
CREATE INDEX worker_assessments_worker_idx
    ON worker_assessments (worker_id, administered_on DESC) WHERE deleted_at IS NULL;
CREATE INDEX worker_assessments_category_idx
    ON worker_assessments (category) WHERE deleted_at IS NULL;
```

`category` and `status` store the domain enums' lowercase wire tokens
(as the family does elsewhere), so the vocabulary can grow by data
migration rather than DDL. A stored token or `results` payload that has
drifted outside the domain vocabulary is surfaced as a `500` with a
message by `db::assessments::to_domain` — never a panic (security
invariant 2).

Migration: `m20260723_000001_create_worker_assessments`
(`migrations/2026072300000001_create_worker_assessments/{up,down}.sql`).

#### Column-level AEAD encryption (`NW-5`, 2026-12-02)

When `WORKER_DATA_ENCRYPTION_KEY_FILE` (preferred) or
`WORKER_DATA_ENCRYPTION_KEY` is configured (`src/compliance/data_encryption.rs`),
`worker_assessments.results` (`JSONB`) and `worker_assessments.notes` (`VARCHAR`)
are encrypted at the application persistence boundary (`src/db/assessments.rs`)
before row digests/MACs are computed:

- **Cipher & KDF:** AES-256-GCM (`aws_lc_rs::aead`) with fresh 96-bit OS CSPRNG
  nonces per write and HKDF-SHA256 domain subkeys
  (`mxi/worker-service/data-encryption/assessment-results/v1` and
  `assessment-notes/v1`), zeroizing raw key material immediately after key
  expansion. Strictly separate from `WORKER_INTEGRITY_MAC_KEY*`.
- **Row & column AAD binding:** `worker-service\x1fworker_assessments\x1f<field>\x1f<id>\x1f<worker_id>`
  prevents ciphertext splicing across rows, workers, or columns.
- **Storage envelopes:** `results` stores
  `{"_enc":"v1","alg":"aes-256-gcm","kid":"<kid>","ct":"<base64url>"}`;
  `notes` stores `"enc:v1:<kid>:<base64url>"`. Unconfigured deployments stay
  plaintext; legacy plaintext rows stay readable until migrated via
  `cargo run -- task assessment_reencrypt op:apply`, while any encrypted
  envelope fails closed if its key is missing/destroyed (enabling
  cryptographic erasure, accompanied by `audit_snapshot` redaction on
  `audit_log` mutations). Key rotation is supported via
  `WORKER_DATA_ENCRYPTION_KEY_ID` + `WORKER_DATA_ENCRYPTION_KEYS_RETIRED`
  and `cargo run -- task encryption_key`.
- **Writes against one another:** REST update and delete lock the row from
  their read to their commit, rotation locks, re-reads and re-classifies each
  row before rewriting it, and no update clears a withdrawal. So none of the
  three undoes another.
- **Retiring a key:** `assessment_reencrypt` walks every row, withdrawn ones
  included, by id in batches of `batch:` (default 500; there is no cap on the
  rows examined). Its report's `remaining` counts rows by the key id they
  still need, and it exits non-zero while any row is off the active key or
  unreadable. A key MUST NOT be destroyed until the task exits zero with every
  instance already writing under the active key.
- **Search & matching policy:** Encrypted assessment columns are never
  indexed in Tantivy full-text search and never projected into
  `worker-matcher` (`spec/05-domain-model.md`); listing/filtering uses
  unencrypted metadata (`worker_id`, `category`, `status`,
  `administered_on`, `expires_on`).

### 10.6 Client address on audit rows

`audit_log.ip_address` holds what `axa::client::ClientAddr` resolved: the
connecting peer, or, when that peer is listed in `TRUSTED_PROXIES`, the rightmost
`X-Forwarded-For` entry not written by a listed proxy. A caller cannot choose it
by sending the header. With `TRUSTED_PROXIES` unset, a service behind a proxy
records the proxy's address. gRPC resolves it by the same rule from the peer
address and request metadata.

It is `NULL` where no request is behind the row: system actions. Erasure clears a
row's old and new values, not its `ip_address`, which is the caller's address and
not the data subject's.
