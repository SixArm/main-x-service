CREATE TABLE siem_export_cursor (
    id SMALLINT PRIMARY KEY CHECK (id = 1),
    last_exported_seq BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
INSERT INTO siem_export_cursor (id, last_exported_seq) VALUES (1, 0);
