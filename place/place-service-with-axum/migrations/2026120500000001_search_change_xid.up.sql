-- Search catch-up orders by the transaction that wrote each place, not by a
-- timestamp: a transaction can commit long after it stamped `updated_at`
-- (tasks.md AUD-C4, AUD-G9). The trigger covers every writer, raw SQL included.
-- A side table, so a stamp carried over by a restore can be rewritten without
-- touching `places`, its `updated_at` or its digests.
CREATE TABLE place_search_changes (
    place_id UUID PRIMARY KEY REFERENCES places(id) ON DELETE CASCADE,
    change_xid BIGINT NOT NULL
);
CREATE INDEX place_search_changes_xid ON place_search_changes (change_xid, place_id);

INSERT INTO place_search_changes (place_id, change_xid) SELECT id, 0 FROM places;

CREATE OR REPLACE FUNCTION record_place_search_change()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO place_search_changes (place_id, change_xid)
    VALUES (NEW.id, pg_current_xact_id()::text::bigint)
    ON CONFLICT (place_id) DO UPDATE SET change_xid = EXCLUDED.change_xid;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER record_places_search_change
    AFTER INSERT OR UPDATE ON places
    FOR EACH ROW
    EXECUTE FUNCTION record_place_search_change();
