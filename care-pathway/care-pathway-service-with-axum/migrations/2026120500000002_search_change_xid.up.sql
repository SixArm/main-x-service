-- Search catch-up orders by the transaction that wrote each care pathway, not
-- by a timestamp: a transaction can commit long after it stamped one
-- (tasks.md AUD-C4, AUD-G9). The trigger covers every writer, raw SQL included.
-- A side table, so a stamp carried over by a restore can be rewritten without
-- touching care_pathways or its digests. changed_at is here for the lag gauge,
-- because no statement advances care_pathways.updated_at.
CREATE TABLE care_pathway_search_changes (
    care_pathway_pid UUID PRIMARY KEY REFERENCES care_pathways(pid) ON DELETE CASCADE,
    change_xid BIGINT NOT NULL,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX care_pathway_search_changes_xid
    ON care_pathway_search_changes (change_xid, care_pathway_pid);

INSERT INTO care_pathway_search_changes (care_pathway_pid, change_xid)
    SELECT pid, 0 FROM care_pathways;

CREATE OR REPLACE FUNCTION record_care_pathway_search_change()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO care_pathway_search_changes (care_pathway_pid, change_xid, changed_at)
    VALUES (NEW.pid, pg_current_xact_id()::text::bigint, now())
    ON CONFLICT (care_pathway_pid)
    DO UPDATE SET change_xid = EXCLUDED.change_xid, changed_at = EXCLUDED.changed_at;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER record_care_pathways_search_change
    AFTER INSERT OR UPDATE ON care_pathways
    FOR EACH ROW
    EXECUTE FUNCTION record_care_pathway_search_change();
