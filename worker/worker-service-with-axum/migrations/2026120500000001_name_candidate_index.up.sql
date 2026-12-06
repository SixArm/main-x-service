-- Duplicate detection looks up namesakes by lower-cased family name (AUD-M15).
CREATE INDEX IF NOT EXISTS idx_worker_names_family_lower ON worker_names (LOWER(family));
