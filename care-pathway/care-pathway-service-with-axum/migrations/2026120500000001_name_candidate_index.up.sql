-- Duplicate detection looks up namesakes by lower-cased name (AUD-M15).
CREATE INDEX IF NOT EXISTS idx_care_pathways_name_lower ON care_pathways (LOWER(name));
