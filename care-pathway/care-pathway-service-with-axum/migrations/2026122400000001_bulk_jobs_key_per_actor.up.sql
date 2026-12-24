-- An idempotency key belongs to the caller that sent it: another caller's equal
-- key used to be answered with the first caller's job. NULLS NOT DISTINCT, so
-- jobs submitted with no token (actor NULL) still share one scope; rows with no
-- key are left out and never collide.
DROP INDEX bulk_jobs_idempotency_idx;
CREATE UNIQUE INDEX bulk_jobs_idempotency_idx
    ON bulk_jobs (entity, kind, actor, idempotency_key) NULLS NOT DISTINCT
    WHERE idempotency_key IS NOT NULL;
