-- Records merged away, so an edge that arrives later still names the
-- survivor (spec §10.8; tasks.md AUD-M25). Topics are independent, a
-- rebuild replays them in any order, and a service's bulk read can carry
-- the retired id.
CREATE TABLE merge_redirects (
    from_ref TEXT PRIMARY KEY,
    to_ref   TEXT NOT NULL,
    CHECK (from_ref <> to_ref)
);
CREATE INDEX merge_redirects_to ON merge_redirects (to_ref);
