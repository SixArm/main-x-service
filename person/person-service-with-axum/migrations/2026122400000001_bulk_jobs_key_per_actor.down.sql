-- The old constraint allows one job per key whoever sent it, so the oldest job
-- keeps a key that several callers used. The others stay, without their key.
DROP INDEX bulk_jobs_idempotency_idx;
UPDATE bulk_jobs b
    SET idempotency_key = NULL
    WHERE EXISTS (
        SELECT 1 FROM bulk_jobs older
        WHERE older.entity = b.entity
          AND older.kind = b.kind
          AND older.idempotency_key = b.idempotency_key
          AND (older.created_at, older.id) < (b.created_at, b.id)
    );
ALTER TABLE bulk_jobs
    ADD CONSTRAINT bulk_jobs_entity_kind_idempotency_key_key UNIQUE (entity, kind, idempotency_key);
