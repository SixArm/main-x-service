## Merge

- Merge confirmed duplicate records
- Auto-merge for high-confidence matches
- Select main record; transfer data from duplicate to main
- Transfers identifiers, fields, attributes, information, etc.
- Adds duplicate's name as "former" alias on main
- Creates link (Replaces) from main to duplicate
- Marks merged records as inactive (soft delete)
- Maintains merge history with transferred data snapshot
- Publishes Merged event

### Locking

A merge locks both records, in id order, and only then reads them. It decides
whether the caller may merge, and folds, using what it read under the lock. A
copy read earlier may be out of date, and folding it overwrites the edit made
since. A record deleted or merged away meanwhile refuses the merge.

One transaction holds the survivor, the duplicate's soft delete, any child rows
that move, the merge-history row, and, under the `outbox` transport, the events.
A soft delete changes only a live row, so a delete that waited for another
answers `404` and publishes nothing.
