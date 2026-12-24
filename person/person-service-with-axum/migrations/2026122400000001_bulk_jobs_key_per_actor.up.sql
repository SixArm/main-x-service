-- An idempotency key belongs to the caller that sent it: another caller's equal
-- key used to be answered with the first caller's job. An index and not a
-- constraint, because only an index can leave out the rows with no key. NULLS NOT
-- DISTINCT, so jobs submitted with no token (actor NULL) still share one scope.
ALTER TABLE bulk_jobs DROP CONSTRAINT bulk_jobs_entity_kind_idempotency_key_key;
CREATE UNIQUE INDEX bulk_jobs_idempotency_idx
    ON bulk_jobs (entity, kind, actor, idempotency_key) NULLS NOT DISTINCT
    WHERE idempotency_key IS NOT NULL;
