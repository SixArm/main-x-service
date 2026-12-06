-- Duplicate detection looks up namesakes by lower-cased name (AUD-M15).
CREATE INDEX IF NOT EXISTS idx_organizations_name_lower ON organizations (LOWER(name));
