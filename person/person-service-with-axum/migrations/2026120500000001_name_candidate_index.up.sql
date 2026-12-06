-- Duplicate detection looks up namesakes by lower-cased family name (AUD-M15).
CREATE INDEX IF NOT EXISTS idx_person_names_family_lower ON person_names (LOWER(family));
