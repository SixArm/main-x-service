-- Duplicate detection looks up namesakes by lower-cased name (AUD-M15).
CREATE INDEX IF NOT EXISTS idx_events_name_lower ON events (LOWER(name));
