-- Search catch-up orders by the transaction that wrote each organization, not
-- by a timestamp: a transaction can commit long after it stamped one
-- (tasks.md AUD-C4, AUD-G9). The trigger covers every writer, raw SQL included.
-- A side table, so a stamp carried over by a restore can be rewritten without
-- touching organizations or its digests. changed_at is here for the lag gauge,
-- because no statement advances organizations.updated_at.
CREATE TABLE organization_search_changes (
    organization_pid UUID PRIMARY KEY REFERENCES organizations(pid) ON DELETE CASCADE,
    change_xid BIGINT NOT NULL,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX organization_search_changes_xid
    ON organization_search_changes (change_xid, organization_pid);

INSERT INTO organization_search_changes (organization_pid, change_xid)
    SELECT pid, 0 FROM organizations;

CREATE OR REPLACE FUNCTION record_organization_search_change()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO organization_search_changes (organization_pid, change_xid, changed_at)
    VALUES (NEW.pid, pg_current_xact_id()::text::bigint, now())
    ON CONFLICT (organization_pid)
    DO UPDATE SET change_xid = EXCLUDED.change_xid, changed_at = EXCLUDED.changed_at;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER record_organizations_search_change
    AFTER INSERT OR UPDATE ON organizations
    FOR EACH ROW
    EXECUTE FUNCTION record_organization_search_change();
