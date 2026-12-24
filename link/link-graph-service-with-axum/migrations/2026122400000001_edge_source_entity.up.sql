-- The entity type whose service asserted the edge (spec §10.1), so a
-- reconciliation pass touches only the edges its source is authoritative
-- for. `from_ref` cannot say: a symmetric edge is stored person-first
-- whichever side asserted it.
ALTER TABLE edges ADD COLUMN source_entity TEXT;
-- A directed edge is asserted by its from side. Which side asserted an
-- existing symmetric edge was never recorded, so it stays NULL, which no
-- pass deletes, until a pass settles it.
UPDATE edges SET source_entity = split_part(from_ref, ':', 1) WHERE directed;
