-- Search catch-up orders by the transaction that wrote each person, not by a
-- timestamp: a transaction can commit long after it stamped `updated_at`
-- (tasks.md AUD-C4). The trigger covers every writer, raw SQL included.
-- A side table, so a stamp carried over by a restore can be rewritten without
-- touching `persons`, its `updated_at` or its digests.
CREATE TABLE person_search_changes (
    person_id UUID PRIMARY KEY REFERENCES persons(id) ON DELETE CASCADE,
    change_xid BIGINT NOT NULL
);
CREATE INDEX person_search_changes_xid ON person_search_changes (change_xid, person_id);

INSERT INTO person_search_changes (person_id, change_xid) SELECT id, 0 FROM persons;

CREATE OR REPLACE FUNCTION record_person_search_change()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO person_search_changes (person_id, change_xid)
    VALUES (NEW.id, pg_current_xact_id()::text::bigint)
    ON CONFLICT (person_id) DO UPDATE SET change_xid = EXCLUDED.change_xid;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER record_persons_search_change
    AFTER INSERT OR UPDATE ON persons
    FOR EACH ROW
    EXECUTE FUNCTION record_person_search_change();
