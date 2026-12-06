-- A collector can accept a batch and reject some of its records (OTLP partial
-- success). They are not replayed, so what was rejected is recorded here
-- (tasks.md AUD-C8). OTLP does not say which records: the range is the batch's.
CREATE TABLE siem_export_rejections (
    id BIGSERIAL PRIMARY KEY,
    first_seq BIGINT NOT NULL,
    last_seq BIGINT NOT NULL,
    batch_records BIGINT NOT NULL,
    rejected_records BIGINT NOT NULL,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
