## 8. Architecture

### 8.1 Module layout

```
src/
├── lib.rs                 # Library root
├── main.rs                # Binary entry point (REST + gRPC API)
├── models/
│   ├── place.rs           # Place
│   ├── address.rs         # PostalAddress
│   ├── geo.rs             # GeoCoordinates + Haversine
│   ├── place_type.rs      # PlaceType enum
│   ├── identifier.rs      # PlaceIdentifier + IdentifierType (GLN, FIPS, GNIS, OSM)
│   ├── amenity.rs         # AmenityFeature
│   ├── opening_hours.rs   # OpeningHoursSpecification + DayOfWeek
│   └── consent.rs         # Consent (GDPR)
├── matching/
│   ├── name.rs            # Jaro-Winkler
│   ├── address.rs         # Weighted-field comparison
│   ├── geo.rs             # Haversine + sigmoid decay + within_radius
│   ├── identifier.rs      # Exact + has_gln_match
│   ├── phonetic.rs        # Soundex
│   └── scoring.rs         # compute_match, MatchWeights, MatchConfidence
├── validation/            # boundary validators + address normalisation
├── privacy/               # masking + GDPR export
├── api/                   # REST + gRPC (stub)
```

### 8.2 Layering rules

- `api/*` depends on `models`, `matching`, `validation`, `privacy`.
- `matching` MUST NOT depend on `api`.
- `models` are leaves.

### 8.3 Trait-based abstraction

| Trait | Implementations |
|---|---|
| (No `Matcher` trait yet — `compute_match` is a free function) | — |
| `EventProducer` | `InMemoryEventPublisher` (legacy, memory transport) |
| `relay::EventSink` | `LoggingSink` (default, no-broker) · `FluvioSink` (real broker, `fluvio` Cargo feature, off by default — BUS-3, T-12c) |

**Search catch-up (`tasks.md` AUD-G9):** `search_sync::spawn` reads, every
`SEARCH_SYNC_INTERVAL_MS` (default `1000`; `0` turns it off), up to
`SEARCH_SYNC_BATCH_SIZE` (default `200`) changes per page in
`(change_xid, id)` order. A trigger records `change_xid`, the writing
transaction's id, in `place_search_changes` on every `places` write; a
write that changes only a child table without touching `places` is not seen.
The cursor is saved in `.search_sync_watermark.json` inside
`SEARCH_INDEX_PATH` and never passes the oldest transaction running when a
pass began. A cursor ahead of the database (a restore or a new cluster) is
discarded, and ids carried over by a logical restore are re-stamped. A
replica with no cursor reads every place. `GET /metrics.prom` reports
`place_search_index_lag_seconds`, `place_search_index_pending_records`,
`place_search_index_failures_total` and `place_search_sync_batches_total`.
