-- The keyword filter of GET /api/events (AUD-C10). A hash index, because a
-- keyword may be longer than a btree entry holds.
CREATE INDEX idx_event_text_values_keyword ON event_text_values USING hash (value)
    WHERE field = 'keyword';
CREATE INDEX idx_events_newest ON events (start_date DESC, id DESC)
    WHERE deleted_at IS NULL AND active = true;
