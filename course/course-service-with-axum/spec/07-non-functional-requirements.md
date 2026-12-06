## 7. Non-Functional Requirements

- **Throughput:** ≥1000 req/s sustained on a single 4-core host for `GET /courses/{id}`.
- **Latency p95:** `GET /courses/{id}` ≤ 25 ms; `GET /courses/search` ≤ 100 ms; `POST /courses/match` ≤ 500 ms.
- **Bundle size (binary):** < 30 MB stripped.
- **Memory:** ≤ 256 MB resident for 1M courses + 5M instances indexed.
- **Search consistency:** a `POST /courses` MUST be observable via `GET /courses/search` immediately on subsequent requests (`SearchEngine::reload()` after every commit, matching person-service).

### 7.1 Authentication / authorization configuration

Read once at `AppState` construction (`App::after_routes`); restart to change. All optional — the service always boots and enforcement is **off by default**.

| Variable | Default | Notes |
|---|---|---|
| `COURSE_REQUIRE_AUTH` | off | Truthy (`1`/`true`/`yes`/`on`, case-insensitive) turns on the blanket `/api/*` + `/fhir/*` bearer-token guard. Anything else (incl. unset) ⇒ off. |
| `COURSE_PASETO_KEYS_URL` | — | URL of the auth service's `/.well-known/paseto-keys`; fetched once at boot. On success wins over `COURSE_PASETO_KEYS`; fetch failure logs a warning and falls back to the env path. |
| `COURSE_PASETO_KEYS` | empty (reject-all) | Ed25519 key-set JSON (OKP/Ed25519 form) via env. Used when the URL is unset/blank or its fetch fails. |
| `COURSE_PASETO_KEYS_REFRESH_SECS` | `3600` | Re-fetch interval for `COURSE_PASETO_KEYS_URL` (AU-2, `spawn_key_refresh`), so a rotated key reaches a running process without a restart. `0` disables the background refresh. A failed fetch keeps the current key set. |
| `COURSE_TOKEN_ISSUER` | `authentication-service` | Expected `iss` claim. |
| `COURSE_TOKEN_AUDIENCE` | `main-x-service` | Expected `aud` claim. |
| `COURSE_ABAC_POLICY` | built-in default | Inline ABAC policy JSON. Unparsable ⇒ warn-log + built-in default policy. |
| `COURSE_ABAC_POLICY_FILE` | built-in default | Path to an ABAC policy JSON file (used when `COURSE_ABAC_POLICY` is unset), polled every 15s for changes (AU-2, `spawn_policy_watcher`) so an edit reaches a running process without a restart. Unreadable/unparsable ⇒ warn-log + built-in default policy. |

### 7.2 Durable event bus configuration (T-21)

Transactional-outbox transport for the durable event bus ([`agents/share/event-bus.md`](../../../agents/share/event-bus.md)). Read once at `AppState` construction; restart to change. **Default `memory`** ⇒ behaviour-neutral (the in-memory `CourseEvent` publish is unchanged; the outbox is additive).

| Variable | Default | Notes |
|---|---|---|
| `COURSE_EVENT_TRANSPORT` | `memory` | `outbox` ⇒ write one `course_outbox` row **inside** each Course write's transaction (create/update/soft-delete/merge), so a committed change always has its event. `memory` and any unrecognised value ⇒ in-memory publish only, no outbox writes. |
| `COURSE_EVENT_RELAY` | `false` | Phase-3 relay worker toggle. Truthy (`1`/`true`/`yes`/`on`) spawns the background loop that drains unpublished `course_outbox` rows to the sink, stamps `published_at`, and purges old published rows. Only runs when the transport is `outbox`; off by default. |
| `COURSE_EVENT_RELAY_INTERVAL_SECS` | `5` | Relay poll interval in seconds (floored at 1). |
| `COURSE_EVENT_RETENTION_DAYS` | `7` | Outbox row TTL, **enforced** by the Phase-3 relay's retention sweep (published rows older than this are purged). |
| `COURSE_FLUVIO_ENDPOINT` | — (unset ⇒ `LoggingSink`) | The real broker's SC address (e.g. `127.0.0.1:9103`). Set ⇒ the relay selects `FluvioSink` (behind this crate's `fluvio` cargo feature) instead of `LoggingSink`. Set **without** the feature compiled in ⇒ the relay refuses to start at all (logged at `error`), never a silent `LoggingSink` fallback. |
| `COURSE_EVENT_TOPIC` | `mxi-course-events` | The Fluvio topic `FluvioSink` publishes to, per `agents/share/event-bus.md` §7's `mxi-<entity>-events` convention. |

Merge emits a `merged` outbox row for the survivor (carrying the duplicate's pid in `merged_from`) plus a `deleted` row for the duplicate, atomically in one transaction. The Phase-3 relay worker (`src/relay.rs`) drains `course_outbox` (`Model::unpublished` / `mark_published`) to an `EventSink` — the default `LoggingSink` is the no-broker dev/CI sink — stamps `published_at`, and purges published rows past the retention window; it is spawned in `App::after_routes` and is a no-op unless `COURSE_EVENT_TRANSPORT=outbox` and `COURSE_EVENT_RELAY` are set. **The real-broker `FluvioSink` (BUS-3) has landed**, behind this crate's own `fluvio` cargo feature (off by default — a default build's dependency tree is unchanged); see §13 T-23. The only remaining Phase-3 follow-up is wiring the `CourseInstance` sub-resource onto the outbox.

### 7.3 Row-level integrity configuration (T-24)

Read by `src/compliance/mac.rs` where used (not cached at boot). **All
optional; default off** — with no key configured, no MAC is written and
`GET /api/records/verify` / `GET /api/audit/verify` report rows as
`mac_absent` rather than as mismatches.

| Variable | Default | Notes |
|---|---|---|
| `COURSE_INTEGRITY_MAC_KEY` | unset | The MAC root key (raw bytes, environment-sourced). |
| `COURSE_INTEGRITY_MAC_KEY_FILE` | unset | Path to a key file; takes precedence over `COURSE_INTEGRITY_MAC_KEY` and never falls back to it (`agents/share/security.md` invariant 1). |
| `COURSE_INTEGRITY_MAC_KEY_ID` | unset | The active key's id, carried in verification output so a rotation is auditable. |
| `COURSE_INTEGRITY_MAC_KEYS_RETIRED` | unset | Retired key material, still accepted for verifying rows written under an older key. |

### Outbox metrics

`GET /metrics.prom` MUST report the event outbox, whether or not a relay
runs: `course_outbox_pending` (unpublished rows, counted up to 100000),
`course_outbox_oldest_pending_age_seconds`, `course_outbox_sample_ok` (0 when
the backlog could not be read within two seconds) and
`course_outbox_send_failures_total` (failed sends by this process's relay).
A failed read MUST NOT fail the scrape.

### Concurrent search-index writes

Search-index writes arriving together MUST all be applied. The index
allows one writer at a time, so the service serialises them. A write that
still fails MUST be logged.

### Search catch-up

The index write runs on a blocking thread (`spawn_blocking`), never on the
async runtime, so a slow write cannot hold up a request waiting for a
database connection. Every engine a process opens
on one index directory shares one write lock, so they wait for each other
rather than fail with `LockBusy`; a rebuild holds it until it commits.
A request's own index write (REST and FHIR handlers) does the same,
through `search::index_off_runtime` / `delete_off_runtime`, and the response
waits for it (AUD-M21).

Each replica keeps its own index. A write the replica missed, or one made by
another replica or in SQL, MUST reach it without a rebuild, normally within
5 seconds: undeleted courses are indexed again and deleted ones removed. A
change that commits late MUST still be read, and a failed index write MUST NOT
move the replica's cursor past it. Indexing a course again MUST replace its
document, and after a merge the survivor MUST be indexed as stored.

### Rebuilding the search index

`course-service task search_reindex` MUST replace the index with every
course that is not deleted, in one commit: until it succeeds, and if it
fails, the previous index stays. It is run with the service stopped.

### Duplicate candidates among namesakes

Duplicate detection and match score the top 50 name-search hits. When that
block is full they MUST also score every course not deleted with exactly the
probe's name, ignoring case (from the probe's provider, when it names one), up
to 1,000, with a warning at that limit, and return at most the 50 best.
Batch deduplication keeps its own `max_candidates`.

### Request metrics

Every answer MUST be counted in `http_requests_total` on
`GET /metrics.prom`, labelled `path`, `status`, where `path` is the matched route
template, or `unmatched`: never a raw path. Refusals, rate limits,
timeouts and caught panics count too.
