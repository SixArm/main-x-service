-- Duplicate detection looks up namesakes by lower-cased title (AUD-M15).
CREATE INDEX IF NOT EXISTS idx_cases_title_lower ON cases (LOWER(title));
