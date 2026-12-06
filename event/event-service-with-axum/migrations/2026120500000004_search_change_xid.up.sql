-- Search catch-up orders by the transaction that wrote each event, not by a
-- timestamp: a transaction can commit long after it stamped `updated_at`
-- (tasks.md AUD-C4, AUD-G9). The trigger covers every writer, raw SQL included.
-- A side table, so a stamp carried over by a restore can be rewritten without
-- touching `events`, its `updated_at` or its digests.
CREATE TABLE event_search_changes (
    event_id UUID PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
    change_xid BIGINT NOT NULL
);
CREATE INDEX event_search_changes_xid ON event_search_changes (change_xid, event_id);

INSERT INTO event_search_changes (event_id, change_xid) SELECT id, 0 FROM events;

CREATE OR REPLACE FUNCTION record_event_search_change()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO event_search_changes (event_id, change_xid)
    VALUES (NEW.id, pg_current_xact_id()::text::bigint)
    ON CONFLICT (event_id) DO UPDATE SET change_xid = EXCLUDED.change_xid;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER record_events_search_change
    AFTER INSERT OR UPDATE ON events
    FOR EACH ROW
    EXECUTE FUNCTION record_event_search_change();
