## 7. Non-Functional Requirements

| Attribute | Target |
|---|---|
| Scale | Millions of persons |
| Create latency (incl. dup-check + index + audit) | ≤ 50 ms p50 |
| Read | ≤ 5 ms p50 |
| Search | ≤ 100 ms p50 |
| Match | ≤ 500 ms p99 |
| Throughput | ≥ 1 000 req/sec single instance |
| Availability | HADR; stateless app tier; PostgreSQL replication |
| Fault tolerance | Graceful shutdown; connection pooling; health checks; non-root containers |
| Observability | OTLP traces / metrics / logs; `traceparent` per request; JSON logs in production |
| Background jobs | axa `BackgroundQueue` backed by **PostgreSQL** (`bg_pg`) — same database as application data; no external broker |
| Event bus | Durable **transactional outbox** (Phase 2, [event-bus.md](../../../agents/share/event-bus.md) §3) selected by `PERSON_EVENT_TRANSPORT` (`memory` default = in-memory publish; `outbox` = one `event_outbox` row written **in the same transaction** as each entity write, so no committed change loses its event and vice versa). The **Phase-3 relay** (T-21) drains unpublished rows to an `EventSink` and stamps `published_at`, enforcing the `PERSON_EVENT_RETENTION_DAYS` (default `7`) outbox row TTL; it runs only when the transport is `outbox` **and** `PERSON_EVENT_RELAY` is truthy (poll interval `PERSON_EVENT_RELAY_INTERVAL_SECS`, default `5`). The default sink logs each event (no broker); a real Fluvio `EventSink` (`FluvioSink`, behind this crate's own `fluvio` Cargo feature, off by default) landed 2026-08-03 (BUS-3, ported from case-service's BUS-1 reference) — `PERSON_FLUVIO_ENDPOINT` selects it over `LoggingSink`; an endpoint configured without the feature refuses to start the relay rather than silently falling back. |
| Security | Offline PASETO v4.public bearer verification against the auth-service published Ed25519 keys; key set from `PERSON_PASETO_KEYS` (JSON) or fetched once at boot from `PERSON_PASETO_KEYS_URL` (fetched set wins; fetch failure warns and falls back to the env path — the service **always boots**) and then **re-fetched periodically** (`PERSON_PASETO_KEYS_REFRESH_SECS`, default 3600, `0` disables) so a **key rotation needs no restart**; a failed refresh keeps the current keys; blanket `/api/*` enforcement middleware (T-1b), **default-off** behind `PERSON_REQUIRE_AUTH` with a public allow-list (health, OpenAPI/Swagger, metrics), with ABAC authorization inside the guard (shared `authentication-verifier` engine over the token's `attrs` claim; `PERSON_ABAC_POLICY`/`_FILE`, else the built-in default policy — read allow / mutation deny; a `PERSON_ABAC_POLICY_FILE` is **watched (15 s mtime poll) and hot-reloaded**, so a policy edit needs no restart, and a malformed edit falls back to the default rather than leaving the service unprotected; `401` = bad credential, `403` = policy denied); TLS at the edge |

### Outbox metrics

`GET /metrics.prom` MUST report the event outbox, whether or not a relay
runs: `person_outbox_pending` (unpublished rows, counted up to 100000),
`person_outbox_oldest_pending_age_seconds`, `person_outbox_sample_ok` (0 when
the backlog could not be read within two seconds) and
`person_outbox_send_failures_total` (failed sends by this process's relay).
A failed read MUST NOT fail the scrape.

### Rebuilding the search index

`person-service task search_reindex` MUST replace the index with every
active person that is not deleted, in one commit: until it succeeds, and if it
fails, the previous index stays. It is run with the service stopped, and MUST
leave the replica's catch-up watermark as it was.

### Duplicate candidates among namesakes

Duplicate detection and match score the top name-search hits (50, or 100 for
match) on family name and birth year. When that block is full they MUST also
score every person not deleted whose family name equals the probe's, ignoring
case, and who shares its birth date or first given name: those with the birth
date first, up to 1,000, with a warning at that limit.

### Request metrics

Every answer MUST be counted in `http_requests_total` on
`GET /metrics.prom`, labelled `method`, `path`, `status`, where `path` is the matched route
template, or `unmatched`: never a raw path. Refusals, rate limits,
timeouts and caught panics count too. `http_request_duration_seconds`
observes each one.

### Record metrics

`person_created_total`, `person_updated_total` and `person_deleted_total`
MUST count each committed write, a merge's soft-deleted duplicate under
deleted. `person_matched_total` counts match requests and `person_match_score`
observes each score a request produced; duplicate checks are not counted.
`person_search_duration_seconds` observes each REST search request.
