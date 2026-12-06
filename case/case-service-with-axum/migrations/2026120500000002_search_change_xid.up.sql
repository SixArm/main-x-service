-- Search catch-up orders by the transaction that wrote each case, not
-- by a timestamp: a transaction can commit long after it stamped one
-- (tasks.md AUD-C4, AUD-G9). The trigger covers every writer, raw SQL included.
-- A side table, so a stamp carried over by a restore can be rewritten without
-- touching cases or its digests. changed_at is here for the lag gauge,
-- because no statement advances cases.updated_at.
CREATE TABLE case_search_changes (
    case_pid UUID PRIMARY KEY REFERENCES cases(pid) ON DELETE CASCADE,
    change_xid BIGINT NOT NULL,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX case_search_changes_xid
    ON case_search_changes (change_xid, case_pid);

INSERT INTO case_search_changes (case_pid, change_xid)
    SELECT pid, 0 FROM cases;

CREATE OR REPLACE FUNCTION record_case_search_change()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO case_search_changes (case_pid, change_xid, changed_at)
    VALUES (NEW.pid, pg_current_xact_id()::text::bigint, now())
    ON CONFLICT (case_pid)
    DO UPDATE SET change_xid = EXCLUDED.change_xid, changed_at = EXCLUDED.changed_at;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER record_cases_search_change
    AFTER INSERT OR UPDATE ON cases
    FOR EACH ROW
    EXECUTE FUNCTION record_case_search_change();
