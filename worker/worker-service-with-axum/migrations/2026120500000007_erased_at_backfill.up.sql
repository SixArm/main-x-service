-- Mark the tombstones earlier erasures wrote (idempotent and narrow). Their
-- digests stay null until the record is erased again.
UPDATE workers w
   SET erased_at = w.deleted_at
 WHERE w.erased_at IS NULL
   AND w.deleted_at IS NOT NULL
   AND w.active = FALSE
   AND w.gender = 'unknown'
   AND w.content_hash IS NULL
   AND EXISTS (
       SELECT 1 FROM worker_names n
        WHERE n.worker_id = w.id
          AND n.family = '(erased)'
          AND n.is_primary = TRUE);
