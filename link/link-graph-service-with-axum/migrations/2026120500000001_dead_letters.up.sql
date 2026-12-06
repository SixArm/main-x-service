-- Bus records that can never be applied (spec §10.3; tasks.md AUD-G4),
-- kept before their offset is committed so they are not lost.
CREATE TABLE dead_letters (
    id           BIGSERIAL PRIMARY KEY,
    topic        TEXT        NOT NULL,
    partition_id INTEGER     NOT NULL,
    offset_val   BIGINT      NOT NULL,
    reason       TEXT        NOT NULL,
    error        TEXT        NOT NULL,
    payload      BYTEA       NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- A redelivery is kept once. The payload is part of the key because a
-- recreated topic reuses offsets for different records.
CREATE UNIQUE INDEX dead_letters_record
    ON dead_letters (topic, partition_id, offset_val, sha256(payload));
