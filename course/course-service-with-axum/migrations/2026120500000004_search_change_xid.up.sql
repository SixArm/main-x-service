-- Search catch-up orders by the transaction that wrote each course, not by a
-- timestamp: a transaction can commit long after it stamped `updated_at`
-- (tasks.md AUD-C4, AUD-G9). The trigger covers every writer, raw SQL included.
-- A side table, so a stamp carried over by a restore can be rewritten without
-- touching `courses`, its `updated_at` or its digests.
CREATE TABLE course_search_changes (
    course_id UUID PRIMARY KEY REFERENCES courses(id) ON DELETE CASCADE,
    change_xid BIGINT NOT NULL
);
CREATE INDEX course_search_changes_xid ON course_search_changes (change_xid, course_id);

INSERT INTO course_search_changes (course_id, change_xid) SELECT id, 0 FROM courses;

CREATE OR REPLACE FUNCTION record_course_search_change()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO course_search_changes (course_id, change_xid)
    VALUES (NEW.id, pg_current_xact_id()::text::bigint)
    ON CONFLICT (course_id) DO UPDATE SET change_xid = EXCLUDED.change_xid;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER record_courses_search_change
    AFTER INSERT OR UPDATE ON courses
    FOR EACH ROW
    EXECUTE FUNCTION record_course_search_change();
