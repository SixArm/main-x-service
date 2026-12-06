-- Search catch-up orders by the transaction that wrote each worker, not by a
-- timestamp: a transaction can commit long after it stamped `updated_at`
-- (tasks.md AUD-C4, AUD-G9). The trigger covers every writer, raw SQL included.
-- A side table, so a stamp carried over by a restore can be rewritten without
-- touching `workers`, its `updated_at` or its digests.
CREATE TABLE worker_search_changes (
    worker_id UUID PRIMARY KEY REFERENCES workers(id) ON DELETE CASCADE,
    change_xid BIGINT NOT NULL
);
CREATE INDEX worker_search_changes_xid ON worker_search_changes (change_xid, worker_id);

INSERT INTO worker_search_changes (worker_id, change_xid) SELECT id, 0 FROM workers;

CREATE OR REPLACE FUNCTION record_worker_search_change()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO worker_search_changes (worker_id, change_xid)
    VALUES (NEW.id, pg_current_xact_id()::text::bigint)
    ON CONFLICT (worker_id) DO UPDATE SET change_xid = EXCLUDED.change_xid;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER record_workers_search_change
    AFTER INSERT OR UPDATE ON workers
    FOR EACH ROW
    EXECUTE FUNCTION record_worker_search_change();
