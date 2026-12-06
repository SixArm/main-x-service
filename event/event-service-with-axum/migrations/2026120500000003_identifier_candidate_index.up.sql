-- Look up events by a shared identifier value (AUD-M17).
CREATE INDEX IF NOT EXISTS idx_event_identifiers_value_key
    ON event_identifiers (BTRIM(value));
