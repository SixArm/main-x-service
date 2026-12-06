-- Search catch-up orders by the transaction that wrote each thing, not by a
-- timestamp: a transaction can commit long after it stamped `updated_at`
-- (tasks.md AUD-C4, AUD-G9). The trigger covers every writer, raw SQL included.
-- A side table, so a stamp carried over by a restore can be rewritten without
-- touching `things`, its `updated_at` or its digests.
CREATE TABLE thing_search_changes (
    thing_id UUID PRIMARY KEY REFERENCES things(id) ON DELETE CASCADE,
    change_xid BIGINT NOT NULL
);
CREATE INDEX thing_search_changes_xid ON thing_search_changes (change_xid, thing_id);

INSERT INTO thing_search_changes (thing_id, change_xid) SELECT id, 0 FROM things;

CREATE OR REPLACE FUNCTION record_thing_search_change()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO thing_search_changes (thing_id, change_xid)
    VALUES (NEW.id, pg_current_xact_id()::text::bigint)
    ON CONFLICT (thing_id) DO UPDATE SET change_xid = EXCLUDED.change_xid;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER record_things_search_change
    AFTER INSERT OR UPDATE ON things
    FOR EACH ROW
    EXECUTE FUNCTION record_thing_search_change();
