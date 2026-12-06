## 7. Non-Functional Requirements

| Attribute | Target |
|---|---|
| Scale | Millions of workers, thousands of organisations |
| Create latency | ≤ 50 ms p50 |
| Read | ≤ 5 ms p50 |
| Search | ≤ 100 ms p50 |
| Match | ≤ 500 ms p99 |
| Throughput | ≥ 1 000 req/sec single instance |
| Availability | HADR; stateless app tier; PostgreSQL replication |
| Fault tolerance | Graceful shutdown; connection pooling; health checks; non-root containers |
| Security | Offline PASETO v4.public bearer verification against the auth-service published Ed25519 keys; key set from `WORKER_PASETO_KEYS` (JSON) or fetched once at boot from `WORKER_PASETO_KEYS_URL` (fetched set wins; fetch failure warns and falls back to the env path — the service **always boots**); blanket `/api/*` enforcement implemented **default-off** behind `WORKER_REQUIRE_AUTH` (read at router construction — restart to change; public allow-list: health, OpenAPI/Swagger, metrics) with ABAC authorization inside the guard (shared `authentication-verifier` engine over the token's `attrs` claim; `WORKER_ABAC_POLICY`/`_FILE`, else the built-in default policy — read allow / mutation deny; `401` = bad credential, `403` = policy denied); TLS at the edge |
| Observability | OTLP traces / metrics / logs; `traceparent` per request |
| Background jobs | axa `BackgroundQueue` backed by **PostgreSQL** (`bg_pg`) — same database as application data; no external broker |
| Event bus | Durable event bus per [`agents/share/event-bus.md`](../../../agents/share/event-bus.md) §7. Transport selected by `WORKER_EVENT_TRANSPORT` (`memory` \| `outbox`, default `memory`). `outbox` (Phase 2) writes one `event_outbox` row **inside each write's transaction** (exactly-once relative to the DB). Phase 3 (`src/relay.rs`): a background relay loop drains `event_outbox` → `EventSink` → `mark_published` and periodically purges old rows, **gated by `WORKER_EVENT_TRANSPORT=outbox` AND `WORKER_EVENT_RELAY`** (truthy `1`/`true`/`yes`/`on`) — off by default ⇒ no loop. `WORKER_EVENT_RELAY_INTERVAL_SECS` (default `5`, floored at 1) is the drain-tick interval; `WORKER_EVENT_RETENTION_DAYS` (default `7`) is the outbox-row TTL, **enforced** by the relay's periodic `purge_published` when the relay runs. Consumers dedupe on the envelope `event_id` (at-least-once delivery). |

### Outbox metrics

`GET /metrics.prom` MUST report the event outbox, whether or not a relay
runs: `worker_outbox_pending` (unpublished rows, counted up to 100000),
`worker_outbox_oldest_pending_age_seconds`, `worker_outbox_sample_ok` (0 when
the backlog could not be read within two seconds) and
`worker_outbox_send_failures_total` (failed sends by this process's relay).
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
A request's own index write (REST, FHIR and gRPC handlers) does the same,
through `search::index_off_runtime` / `delete_off_runtime`, and the response
waits for it (AUD-M21).
So do the retention sweep (AUD-M26).

Each replica keeps its own index. A write the replica missed, or one made by
another replica or in SQL, MUST reach it without a rebuild, normally within
5 seconds: undeleted workers (inactive ones too) are indexed again and
deleted or erased ones removed. A change that commits late MUST still be
read, and a failed index write MUST NOT move the replica's cursor past it.
Indexing a worker again MUST replace their document.

### Rebuilding the search index

`worker-service task search_reindex` MUST replace the index with every
worker that is not deleted, in one commit: until it succeeds, and if it
fails, the previous index stays. It is run with the service stopped.

### Duplicate candidates among namesakes

Duplicate detection and match score the top name-search hits (50, or 100 for
match) on family name and birth year. When that block is full they MUST also
score every worker not deleted whose family name equals the probe's, ignoring
case, and who shares its birth date or first given name: those with the birth
date first, up to 1,000, with a warning at that limit.

### Request metrics

Every answer MUST be counted in `http_requests_total` on
`GET /metrics.prom`, labelled `method`, `path`, `status`, where `path` is the matched route
template, or `unmatched`: never a raw path. Refusals, rate limits,
timeouts and caught panics count too. `http_request_duration_seconds`
observes each one.

### Record metrics

`worker_created_total`, `worker_updated_total` and `worker_deleted_total`
MUST count each committed write, a merge's soft-deleted duplicate under
deleted. `worker_matched_total` counts match requests and `worker_match_score`
observes each score a request produced; duplicate checks are not counted.
`worker_search_duration_seconds` observes each REST search request.
