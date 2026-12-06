## 7. Non-Functional Requirements

| Attribute | Target |
|---|---|
| Scale | Millions of places, thousands of data sources |
| Create latency | ≤ 50 ms p50 |
| Read | ≤ 5 ms p50 |
| Search | ≤ 100 ms p50 |
| Geo-radius search | ≤ 200 ms p50 |
| Match | ≤ 500 ms p99 |
| Throughput | ≥ 1 000 req/sec single instance |
| Availability | HADR; stateless app tier; PostgreSQL replication |
| Fault tolerance | Graceful shutdown; connection pooling; health checks; non-root containers |
| Observability | OTLP traces / metrics / logs; `traceparent` per request |
| Background jobs | axa `BackgroundQueue` backed by **PostgreSQL** (`bg_pg`) — same database as application data; no external broker |
| Security | Offline PASETO v4.public bearer verification against the auth-service published Ed25519 keys — opt-in per handler, plus blanket `/api/*` enforcement middleware (default-off, `PLACE_REQUIRE_AUTH`; public allow-list: health, OpenAPI/Swagger, `/metrics.prom`) with ABAC authorization inside the guard (shared `authentication-verifier` engine over the token's `attrs` claim; `PLACE_ABAC_POLICY`/`_FILE`, else the built-in default policy — read allow / mutation deny; `401` = bad credential, `403` = policy denied). Key set: `PLACE_PASETO_KEYS_URL` set ⇒ fetched once over HTTP at boot (fetched set wins; fetch failure warn-logs and falls back — the service always boots); unset/blank ⇒ `PLACE_PASETO_KEYS` env key set, else empty reject-all. TLS at the edge |

### Outbox metrics

`GET /metrics.prom` MUST report the event outbox, whether or not a relay
runs: `place_outbox_pending` (unpublished rows, counted up to 100000),
`place_outbox_oldest_pending_age_seconds`, `place_outbox_sample_ok` (0 when
the backlog could not be read within two seconds) and
`place_outbox_send_failures_total` (failed sends by this process's relay).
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
5 seconds: undeleted places are indexed again and deleted ones removed. A
change that commits late MUST still be read, and a failed index write MUST NOT
move the replica's cursor past it. Indexing a place again MUST replace its
document, and after a merge the survivor MUST be indexed as stored.

### Rebuilding the search index

`place-service task search_reindex` MUST replace the index with every
place that is not deleted, in one commit: until it succeeds, and if it
fails, the previous index stays. It is run with the service stopped.

### Duplicate candidates among namesakes

Duplicate detection scores the top 50 name-search hits. When that block is
full it MUST also score every place not deleted with exactly the probe's
name (ignoring case), up to 1,000, and warn when it reaches that limit. It
returns at most the 50 best.

### Duplicate candidates by identifier

Every place not deleted that carries one of the probe's GLNs, in
`global_location_number` or as a GLN identifier, MUST be scored whatever its
name (up to 1,000). The GLN short-circuit reads both places a
GLN can be, ignoring blank values.

### Request metrics

Every answer MUST be counted in `http_requests_total` on
`GET /metrics.prom`, labelled `method`, `path`, `status`, where `path` is the matched route
template, or `unmatched`: never a raw path. Refusals, rate limits,
timeouts and caught panics count too. `http_request_duration_seconds`
observes each one.

### Record metrics

`place_created_total`, `place_updated_total` and `place_deleted_total`
MUST count each committed write, a merge's soft-deleted duplicate under
deleted. `place_matched_total` counts match requests and `place_match_score`
observes each score a request produced; duplicate checks are not counted.
`place_search_duration_seconds` observes each REST search request.
