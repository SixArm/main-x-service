-- Mark the tombstones earlier erasures wrote (idempotent and narrow). Their
-- digests stay null until the record is erased again.
UPDATE persons p
   SET erased_at = p.deleted_at
 WHERE p.erased_at IS NULL
   AND p.deleted_at IS NOT NULL
   AND p.active = FALSE
   AND p.gender = 'unknown'
   AND p.content_hash IS NULL
   AND EXISTS (
       SELECT 1 FROM person_names n
        WHERE n.person_id = p.id
          AND n.family = '(erased)'
          AND n.is_primary = TRUE);
