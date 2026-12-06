-- Look up courses by a deterministic identifier or provider course code
-- (AUD-M17).
CREATE INDEX IF NOT EXISTS idx_course_identifiers_key
    ON course_identifiers (property_id, LOWER(BTRIM(NORMALIZE(value, NFKC))));
CREATE INDEX IF NOT EXISTS idx_courses_provider_code_key
    ON courses (provider_id, UPPER(REGEXP_REPLACE(course_code, '\s', '', 'g')));
