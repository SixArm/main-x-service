-- AUD-C14: an explicit erasure marker. A tombstone used to be known by its
-- null digests; erasure now stamps digests over the tombstone.
ALTER TABLE workers ADD COLUMN IF NOT EXISTS erased_at TIMESTAMPTZ;
