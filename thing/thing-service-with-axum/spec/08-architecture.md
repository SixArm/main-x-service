## 8. Architecture

### 8.1 Module layout

```
src/
├── lib.rs                 # Library root
├── models/
│   ├── thing.rs           # Thing
│   ├── identifier.rs      # ThingIdentifier + IdentifierType
│   └── consent.rs         # Consent
├── matching/
│   ├── name.rs            # Jaro-Winkler
│   ├── description.rs     # Jaro-Winkler
│   ├── url.rs             # scheme/case-normalized comparison
│   ├── identifier.rs      # PropertyValue exact match + deterministic detection
│   ├── phonetic.rs        # Soundex
│   └── scoring.rs         # compute_match, MatchWeights, MatchConfidence
├── validation/            # boundary validators + normalisers
├── privacy/               # masking + GDPR export
├── api/                   # REST only — no gRPC code exists (T-3);
│                          # the Tonic dep + GRPC_PORT setting are
│                          # unwired scaffolding, not a stub server
```

### 8.2 Layering rules

- `api/*` depends on `models`, `matching`, `validation`, `privacy`.
- `matching` MUST NOT depend on `api`.
- `models` are leaves.

### 8.3 Trait-based abstraction

| Trait | Implementations |
|---|---|
| (No `Matcher` trait yet — `compute_match` is a free function) | — |
| `EventProducer` | `InMemoryEventPublisher` (Fluvio planned) |

A `ThingMatcher` trait is an open question (OQ-2).

**Search catch-up (`tasks.md` AUD-G9):** `search_sync::spawn` reads, every
`SEARCH_SYNC_INTERVAL_MS` (default `1000`; `0` turns it off), up to
`SEARCH_SYNC_BATCH_SIZE` (default `200`) changes per page in
`(change_xid, id)` order. A trigger records `change_xid`, the writing
transaction's id, in `thing_search_changes` on every `things` write; a
write that changes only a child table without touching `things` is not seen.
The cursor is saved in `.search_sync_watermark.json` inside
`SEARCH_INDEX_PATH` and never passes the oldest transaction running when a
pass began. A cursor ahead of the database (a restore or a new cluster) is
discarded, and ids carried over by a logical restore are re-stamped. A
replica with no cursor reads every thing. `GET /metrics.prom` reports
`thing_search_index_lag_seconds`, `thing_search_index_pending_records`,
`thing_search_index_failures_total` and `thing_search_sync_batches_total`.
