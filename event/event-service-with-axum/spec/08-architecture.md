## 8. Architecture

### 8.1 Module layout

```
src/
├── api/
│   ├── mod.rs               # ok, ApiProblem (responses)
│   ├── rest/                # /api/* — 18 endpoints
│   └── grpc/                # real Tonic server (T-6): mod.rs (serve + generated
│                             # proto module) + service.rs (EventGrpcService)
├── controllers/
│   └── fhir.rs              # mounted FHIR R5 Appointment routes + /fhir/metadata
├── fhir/                    # FHIR resources, conversions, OperationOutcome, Bundle, CapabilityStatement
├── models/                  # Event, Location, Party, Offer, …
├── db/                      # all SQL: row structs + repositories + audit + outbox
├── matching/                # algorithms + scoring + phonetic
├── search/                  # Tantivy index + query
├── streaming/               # legacy EventProducer trait + InMemoryEventPublisher (ring buffer) + the canonical Envelope/EventTransport
├── relay.rs                 # durable-bus relay: EventSink trait, LoggingSink, FluvioSink (fluvio feature)
├── compliance/               # keyed integrity: mac, record_integrity, audit_integrity
├── validation/              # boundary validators + normalisers
├── privacy/                 # masking + GDPR export + consent
├── config/                  # env loading + Config struct
├── metrics.rs               # Prometheus text-exposition (GET /metrics.prom)
├── error.rs
└── lib.rs
```

### 8.2 Layering rules

- `api/*` depends on `db`, `matching`, `search`, `streaming`,
  `validation`, `privacy`.
- `matching` and `search` MUST NOT depend on `api` or `db`
  repositories.
- `db` MUST NOT depend on `api`.
- `models` are leaves.

### 8.3 Trait-based abstraction

| Trait | Implementations |
|---|---|
| `EventRepository` | `PgEventRepository` |
| `EventMatcher` | `ProbabilisticMatcher`, `DeterministicMatcher` |
| `EventProducer` (legacy in-process ring buffer) | `InMemoryEventPublisher` — production delivery went a different route, below (the dead `FluvioProducer` stub was removed, PRO-H4) |
| `EventConsumer` | none — the dead `FluvioConsumer` stub was removed (PRO-H4) |
| `EventSink` (durable-bus relay, `src/relay.rs`, T-11) | `LoggingSink` (default, no broker); `FluvioSink` (BUS-3, real broker, behind the `fluvio` Cargo feature — off by default) |

### 8.4 Application state

`AppState` (`src/api/rest/state.rs`) holds `db`, `event_repository`,
`event_publisher`, `audit_log`, `search_engine`, `matcher`, `config`.

### 8.5 Data flow

**Create:** HTTP POST → Validation → Duplicate detection (blocking on
name + start-date) → Repository INSERT → Search Index → Event Publish
→ Audit Log → Response.

**Match:** HTTP POST → Search engine (date-window candidates) →
Repository GET → `Matcher::find_matches` → score + classify → Response.

**Merge:** HTTP POST → in one transaction: lock both → read both → transfer
data → update survivor → soft-delete duplicate → after commit: publish
`Merged` → update index → Response.

**Search catch-up (`tasks.md` AUD-G9):** `search_sync::spawn` reads, every
`SEARCH_SYNC_INTERVAL_MS` (default `1000`; `0` turns it off), up to
`SEARCH_SYNC_BATCH_SIZE` (default `200`) changes per page in
`(change_xid, id)` order. A trigger records `change_xid`, the writing
transaction's id, in `event_search_changes` on every `events` write; a
write that changes only a child table without touching `events` is not seen.
The cursor is saved in `.search_sync_watermark.json` inside
`SEARCH_INDEX_PATH` and never passes the oldest transaction running when a
pass began. A cursor ahead of the database (a restore or a new cluster) is
discarded, and ids carried over by a logical restore are re-stamped. A
replica with no cursor reads every event. `GET /metrics.prom` reports
`event_search_index_lag_seconds`, `event_search_index_pending_records`,
`event_search_index_failures_total` and `event_search_sync_batches_total`.

The service creates the index directory at boot when it is missing.
