-- Bulk import/export jobs (agents/share/bulk-import-export.md §3, NW-14).
-- Each async bulk operation is one row: an operator submits an export,
-- a `bg_pg` background worker drains it, and the row records status,
-- per-row counts, and artifact references.

CREATE TABLE bulk_jobs (
    id                  UUID PRIMARY KEY,
    kind                TEXT NOT NULL,                       -- import | export
    entity              TEXT NOT NULL,                       -- "worker"
    format              TEXT NOT NULL,                       -- jsonl | csv | tsv
    status              TEXT NOT NULL,                       -- queued|running|completed|completed_with_errors|failed
    params              JSONB NOT NULL DEFAULT '{}',         -- filter, masking_profile, ...
    rows_total          BIGINT,
    rows_processed      BIGINT NOT NULL DEFAULT 0,
    rows_created        BIGINT NOT NULL DEFAULT 0,
    rows_upserted       BIGINT NOT NULL DEFAULT 0,
    rows_to_review      BIGINT NOT NULL DEFAULT 0,
    rows_errored        BIGINT NOT NULL DEFAULT 0,
    actor               TEXT,                                -- bearer sub, if any
    idempotency_key     TEXT,                                -- client-supplied; dedupes a retried submit
    input_url           TEXT,                                -- uploaded source artifact
    result_url          TEXT,                                -- export output artifact
    error_report_url    TEXT,                                -- downloadable per-row errors (§7)
    created_at          TIMESTAMPTZ NOT NULL,
    updated_at          TIMESTAMPTZ NOT NULL,
    expires_at          TIMESTAMPTZ,                         -- artifact + row TTL
    artifact_deleted_at TIMESTAMPTZ,                         -- stamped by bulk_artifact_sweep
    UNIQUE (entity, kind, idempotency_key)                   -- retried submit => same job
);

CREATE INDEX bulk_jobs_kind_status ON bulk_jobs (kind, status, created_at DESC);

CREATE INDEX bulk_jobs_artifact_sweep
    ON bulk_jobs (expires_at)
    WHERE artifact_deleted_at IS NULL;
